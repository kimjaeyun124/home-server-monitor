package docker

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
	"sync"
	"time"

	containertypes "github.com/moby/moby/api/types/container"
	"github.com/moby/moby/client"
	"home-server-monitor/agent/internal/model"
)

type cpuSample struct {
	container uint64
	system    uint64
	readAt    time.Time
}

type Collector struct {
	client         *client.Client
	containers     []containertypes.Summary
	containerSince map[string]*time.Time
	lastListAt     time.Time
	previousCPU    map[string]cpuSample
}

func New(host string) (*Collector, error) {
	api, err := client.New(client.WithHost(host))
	if err != nil {
		return nil, fmt.Errorf("Docker SDK 초기화 실패: %w", err)
	}
	return &Collector{
		client:         api,
		containerSince: map[string]*time.Time{},
		previousCPU:    map[string]cpuSample{},
	}, nil
}

func (c *Collector) Close() error {
	if c.client == nil {
		return nil
	}
	return c.client.Close()
}

func (c *Collector) Collect(ctx context.Context, now time.Time) model.DockerMetrics {
	if c.client == nil {
		message := "Docker SDK를 사용할 수 없습니다."
		return model.DockerMetrics{Error: &message, Containers: []model.ContainerMetrics{}}
	}
	if len(c.containers) == 0 || c.lastListAt.IsZero() || now.Sub(c.lastListAt) >= 5*time.Second {
		if err := c.refreshContainers(ctx, now); err != nil {
			message := "Docker 엔진에 접근할 수 없습니다."
			return model.DockerMetrics{Error: &message, Containers: []model.ContainerMetrics{}}
		}
	}

	result := model.DockerMetrics{Available: true, Containers: make([]model.ContainerMetrics, 0, len(c.containers))}
	result.TotalContainers = len(c.containers)
	for _, item := range c.containers {
		metric := model.ContainerMetrics{
			ID: item.ID, Name: trimContainerName(item.Names), Image: item.Image,
			State: string(item.State), Status: item.Status,
		}
		if started := c.containerSince[item.ID]; started != nil {
			metric.StartedAt = started
		}
		if item.State == containertypes.StateRunning {
			result.RunningContainers++
		}
		result.Containers = append(result.Containers, metric)
	}
	result.StoppedContainers = result.TotalContainers - result.RunningContainers

	stats := c.collectRunningStats(ctx, now)
	var dockerCPU float64
	var dockerMemory uint64
	var cpuAvailable bool
	for index, item := range c.containers {
		if item.State != containertypes.StateRunning {
			continue
		}
		stat, ok := stats[item.ID]
		if !ok {
			continue
		}
		metric := &result.Containers[index]
		metric.CPUPercent = stat.cpuPercent
		metric.MemoryBytes = stat.memoryBytes
		metric.MemoryLimitBytes = stat.memoryLimitBytes
		metric.NetworkReceivedBytes = stat.networkReceivedBytes
		metric.NetworkSentBytes = stat.networkSentBytes
		metric.BlockReadBytes = stat.blockReadBytes
		metric.BlockWriteBytes = stat.blockWriteBytes
		if stat.cpuPercent != nil {
			dockerCPU += *stat.cpuPercent
			cpuAvailable = true
		}
		if stat.memoryBytes != nil {
			dockerMemory += *stat.memoryBytes
		}
	}
	if cpuAvailable {
		result.CPUPercent = &dockerCPU
	}
	if len(stats) > 0 {
		result.MemoryBytes = &dockerMemory
	}
	return result
}

func (c *Collector) refreshContainers(ctx context.Context, now time.Time) error {
	readCtx, cancel := context.WithTimeout(ctx, 2*time.Second)
	defer cancel()
	listed, err := c.client.ContainerList(readCtx, client.ContainerListOptions{All: true})
	if err != nil {
		return err
	}
	c.containers = listed.Items
	c.lastListAt = now
	c.containerSince = make(map[string]*time.Time, len(listed.Items))
	liveIDs := make(map[string]struct{}, len(listed.Items))
	var mutex sync.Mutex
	var workers sync.WaitGroup
	semaphore := make(chan struct{}, 8)
	for _, item := range listed.Items {
		if item.State != containertypes.StateRunning {
			continue
		}
		liveIDs[item.ID] = struct{}{}
		workers.Add(1)
		go func(id string) {
			defer workers.Done()
			select {
			case semaphore <- struct{}{}:
			case <-readCtx.Done():
				return
			}
			defer func() { <-semaphore }()
			inspectCtx, stop := context.WithTimeout(readCtx, 700*time.Millisecond)
			defer stop()
			inspection, inspectErr := c.client.ContainerInspect(inspectCtx, id, client.ContainerInspectOptions{})
			if inspectErr != nil || inspection.Container.State == nil || inspection.Container.State.StartedAt == "" || inspection.Container.State.StartedAt == "0001-01-01T00:00:00Z" {
				return
			}
			started, parseErr := time.Parse(time.RFC3339Nano, inspection.Container.State.StartedAt)
			if parseErr == nil {
				mutex.Lock()
				c.containerSince[id] = &started
				mutex.Unlock()
			}
		}(item.ID)
	}
	workers.Wait()
	for id := range c.previousCPU {
		if _, stillRunning := liveIDs[id]; !stillRunning {
			delete(c.previousCPU, id)
		}
	}
	return nil
}

type statsValues struct {
	cpuPercent           *float64
	memoryBytes          *uint64
	memoryLimitBytes     *uint64
	networkReceivedBytes *uint64
	networkSentBytes     *uint64
	blockReadBytes       *uint64
	blockWriteBytes      *uint64
}

func (c *Collector) collectRunningStats(ctx context.Context, now time.Time) map[string]statsValues {
	result := make(map[string]statsValues)
	var mutex sync.Mutex
	semaphore := make(chan struct{}, 4)
	var workers sync.WaitGroup
	for _, item := range c.containers {
		if item.State != containertypes.StateRunning {
			continue
		}
		workers.Add(1)
		go func(containerID string) {
			defer workers.Done()
			select {
			case semaphore <- struct{}{}:
			case <-ctx.Done():
				return
			}
			defer func() { <-semaphore }()
			stats, err := c.readStats(ctx, containerID)
			if err != nil {
				return
			}
			mutex.Lock()
			result[containerID] = c.mapStats(containerID, stats, now)
			mutex.Unlock()
		}(item.ID)
	}
	workers.Wait()
	return result
}

func (c *Collector) readStats(ctx context.Context, id string) (containertypes.StatsResponse, error) {
	readCtx, cancel := context.WithTimeout(ctx, 1500*time.Millisecond)
	defer cancel()
	response, err := c.client.ContainerStats(readCtx, id, client.ContainerStatsOptions{Stream: false, IncludePreviousSample: false})
	if err != nil {
		// Older Docker engines do not accept the one-shot query parameter. Their
		// compatible endpoint returns a previous sample after a short interval.
		response, err = c.client.ContainerStats(readCtx, id, client.ContainerStatsOptions{Stream: false, IncludePreviousSample: true})
		if err != nil {
			return containertypes.StatsResponse{}, err
		}
	}
	defer response.Body.Close()
	var stats containertypes.StatsResponse
	if err := json.NewDecoder(io.LimitReader(response.Body, 2<<20)).Decode(&stats); err != nil {
		return containertypes.StatsResponse{}, err
	}
	return stats, nil
}

func (c *Collector) mapStats(id string, stats containertypes.StatsResponse, now time.Time) statsValues {
	values := statsValues{
		memoryBytes:      uintPtr(stats.MemoryStats.Usage),
		memoryLimitBytes: uintPtr(stats.MemoryStats.Limit),
	}
	var networkReceived, networkSent uint64
	for _, network := range stats.Networks {
		networkReceived += network.RxBytes
		networkSent += network.TxBytes
	}
	if len(stats.Networks) > 0 {
		values.networkReceivedBytes = uintPtr(networkReceived)
		values.networkSentBytes = uintPtr(networkSent)
	}
	var blockRead, blockWrite uint64
	blockAvailable := false
	for _, block := range stats.BlkioStats.IoServiceBytesRecursive {
		switch strings.ToLower(block.Op) {
		case "read":
			blockRead += block.Value
			blockAvailable = true
		case "write":
			blockWrite += block.Value
			blockAvailable = true
		}
	}
	if blockAvailable {
		values.blockReadBytes = uintPtr(blockRead)
		values.blockWriteBytes = uintPtr(blockWrite)
	}

	current := cpuSample{container: stats.CPUStats.CPUUsage.TotalUsage, system: stats.CPUStats.SystemUsage, readAt: now}
	previous := c.previousCPU[id]
	hasPrevious := false
	if stats.PreCPUStats.CPUUsage.TotalUsage > 0 && stats.PreCPUStats.SystemUsage > 0 {
		previous = cpuSample{container: stats.PreCPUStats.CPUUsage.TotalUsage, system: stats.PreCPUStats.SystemUsage}
		hasPrevious = true
	} else {
		_, hasPrevious = c.previousCPU[id]
	}
	if hasPrevious && current.container >= previous.container && current.system > previous.system {
		cpus := stats.CPUStats.OnlineCPUs
		if cpus == 0 {
			cpus = uint32(len(stats.CPUStats.CPUUsage.PercpuUsage))
		}
		if cpus > 0 {
			percent := (float64(current.container-previous.container) / float64(current.system-previous.system)) * float64(cpus) * 100
			if percent >= 0 && percent < 100_000 {
				values.cpuPercent = floatPtr(percent)
			}
		}
	}
	c.previousCPU[id] = current
	return values
}

func trimContainerName(names []string) string {
	if len(names) == 0 {
		return ""
	}
	return strings.TrimPrefix(names[0], "/")
}

func floatPtr(value float64) *float64 {
	if value < 0 || value != value {
		return nil
	}
	return &value
}

func uintPtr(value uint64) *uint64 { return &value }

func ErrorMessage(err error) string {
	if err == nil {
		return ""
	}
	if errors.Is(err, context.DeadlineExceeded) {
		return "Docker 엔진 응답 시간이 초과되었습니다."
	}
	return "Docker 엔진에 접근할 수 없습니다."
}
