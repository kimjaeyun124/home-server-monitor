package docker

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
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

// containerDetails는 inspect로 얻는 느리게 바뀌는 값입니다. 목록과 함께 5초마다 갱신합니다.
type containerDetails struct {
	startedAt    *time.Time
	createdAt    *time.Time
	finishedAt   *time.Time
	exitCode     *int
	restartCount *int
	health       string
}

type Collector struct {
	client      *client.Client
	containers  []containertypes.Summary
	details     map[string]containerDetails
	lastListAt  time.Time
	previousCPU map[string]cpuSample
	// forceRefresh는 컨테이너를 시작·종료한 뒤 다음 수집에서 목록을 곧바로 다시 읽게 합니다.
	forceRefresh atomic.Bool
}

func New(host string) (*Collector, error) {
	api, err := client.New(client.WithHost(host))
	if err != nil {
		return nil, fmt.Errorf("Docker SDK 초기화 실패: %w", err)
	}
	return &Collector{
		client:      api,
		details:     map[string]containerDetails{},
		previousCPU: map[string]cpuSample{},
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
	if c.forceRefresh.Swap(false) || len(c.containers) == 0 || c.lastListAt.IsZero() || now.Sub(c.lastListAt) >= 5*time.Second {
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
			Ports: mapPorts(item.Ports), NetworkMode: item.HostConfig.NetworkMode,
		}
		if detail, ok := c.details[item.ID]; ok {
			metric.StartedAt = detail.startedAt
			metric.CreatedAt = detail.createdAt
			metric.RestartCount = detail.restartCount
			if detail.health != "" && detail.health != string(containertypes.NoHealthcheck) {
				health := detail.health
				metric.Health = &health
			}
			if item.State != containertypes.StateRunning {
				metric.ExitCode = detail.exitCode
				metric.FinishedAt = detail.finishedAt
			}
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
	details := make(map[string]containerDetails, len(listed.Items))
	liveIDs := make(map[string]struct{}, len(listed.Items))
	var mutex sync.Mutex
	var workers sync.WaitGroup
	semaphore := make(chan struct{}, 8)
	for _, item := range listed.Items {
		if item.State == containertypes.StateRunning {
			liveIDs[item.ID] = struct{}{}
		}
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
			if inspectErr != nil {
				return
			}
			detail := parseInspection(inspection.Container)
			mutex.Lock()
			details[id] = detail
			mutex.Unlock()
		}(item.ID)
	}
	workers.Wait()
	c.details = details
	for id := range c.previousCPU {
		if _, stillRunning := liveIDs[id]; !stillRunning {
			delete(c.previousCPU, id)
		}
	}
	return nil
}

func parseInspection(inspection containertypes.InspectResponse) containerDetails {
	restartCount := inspection.RestartCount
	detail := containerDetails{createdAt: parseDockerTime(inspection.Created), restartCount: &restartCount}
	if inspection.State == nil {
		return detail
	}
	exitCode := inspection.State.ExitCode
	detail.startedAt = parseDockerTime(inspection.State.StartedAt)
	detail.finishedAt = parseDockerTime(inspection.State.FinishedAt)
	detail.exitCode = &exitCode
	if inspection.State.Health != nil {
		detail.health = string(inspection.State.Health.Status)
	}
	return detail
}

// parseDockerTime은 Docker가 "아직 없음"을 뜻하는 0001-01-01 값을 nil로 바꿉니다.
func parseDockerTime(value string) *time.Time {
	if value == "" || strings.HasPrefix(value, "0001-01-01") {
		return nil
	}
	parsed, err := time.Parse(time.RFC3339Nano, value)
	if err != nil {
		return nil
	}
	return &parsed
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

// 매 수집 때마다 큰 memory_stats.stats 맵과 사용하지 않는 블록 I/O 목록을 만들지 않습니다.
// 구형 엔진에서 사용하는 precpu_stats와 코어별 CPU 사용량은 그대로 읽습니다.
type dockerCounters struct {
	CPUStats    containertypes.CPUStats `json:"cpu_stats"`
	PreCPUStats containertypes.CPUStats `json:"precpu_stats"`
	MemoryStats struct {
		Usage uint64 `json:"usage"`
		Limit uint64 `json:"limit"`
	} `json:"memory_stats"`
	Networks map[string]struct {
		RxBytes uint64 `json:"rx_bytes"`
		TxBytes uint64 `json:"tx_bytes"`
	} `json:"networks"`
	BlkioStats struct {
		IoServiceBytesRecursive []containertypes.BlkioStatEntry `json:"io_service_bytes_recursive"`
	} `json:"blkio_stats"`
}

func (c *Collector) readStats(ctx context.Context, id string) (dockerCounters, error) {
	readCtx, cancel := context.WithTimeout(ctx, 1500*time.Millisecond)
	defer cancel()
	response, err := c.client.ContainerStats(readCtx, id, client.ContainerStatsOptions{Stream: false, IncludePreviousSample: false})
	if err != nil {
		// Older Docker engines do not accept the one-shot query parameter. Their
		// compatible endpoint returns a previous sample after a short interval.
		response, err = c.client.ContainerStats(readCtx, id, client.ContainerStatsOptions{Stream: false, IncludePreviousSample: true})
		if err != nil {
			return dockerCounters{}, err
		}
	}
	defer response.Body.Close()
	var stats dockerCounters
	if err := json.NewDecoder(io.LimitReader(response.Body, 2<<20)).Decode(&stats); err != nil {
		return dockerCounters{}, err
	}
	return stats, nil
}

func (c *Collector) mapStats(id string, stats dockerCounters, now time.Time) statsValues {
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
	previous, hasPrevious := c.previousCPU[id]
	if stats.PreCPUStats.CPUUsage.TotalUsage > 0 && stats.PreCPUStats.SystemUsage > 0 {
		previous = cpuSample{container: stats.PreCPUStats.CPUUsage.TotalUsage, system: stats.PreCPUStats.SystemUsage}
		hasPrevious = true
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

// mapPorts는 Docker가 IPv4 · IPv6로 나눠 보내는 같은 매핑을 한 줄로 합치고, 게시된 포트를 호스트 포트 순으로 앞에 둡니다.
func mapPorts(items []containertypes.PortSummary) []model.ContainerPort {
	type key struct {
		scope         string
		hostPort      uint16
		containerPort uint16
		protocol      string
	}
	seen := make(map[key]int, len(items))
	result := make([]model.ContainerPort, 0, len(items))
	for _, item := range items {
		address := ""
		if item.IP.IsValid() {
			address = item.IP.String()
		}
		wildcard := item.IP.IsValid() && item.IP.IsUnspecified()
		scope := address
		if wildcard {
			scope = "*"
		}
		identity := key{scope: scope, hostPort: item.PublicPort, containerPort: item.PrivatePort, protocol: item.Type}
		if index, ok := seen[identity]; ok {
			if wildcard && item.IP.Is4() {
				result[index].HostIP = address
			}
			continue
		}
		seen[identity] = len(result)
		result = append(result, model.ContainerPort{HostIP: address, HostPort: item.PublicPort, ContainerPort: item.PrivatePort, Protocol: item.Type})
	}
	sort.SliceStable(result, func(a, b int) bool {
		left, right := result[a], result[b]
		if (left.HostPort > 0) != (right.HostPort > 0) {
			return left.HostPort > 0
		}
		if left.HostPort != right.HostPort {
			return left.HostPort < right.HostPort
		}
		if left.ContainerPort != right.ContainerPort {
			return left.ContainerPort < right.ContainerPort
		}
		return left.Protocol < right.Protocol
	})
	return result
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
