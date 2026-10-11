package collector

import (
	"context"
	"path/filepath"
	"strings"
	"time"

	"github.com/shirou/gopsutil/v4/cpu"
	"github.com/shirou/gopsutil/v4/disk"
	"github.com/shirou/gopsutil/v4/host"
	"github.com/shirou/gopsutil/v4/load"
	"github.com/shirou/gopsutil/v4/mem"
	"github.com/shirou/gopsutil/v4/net"
	"github.com/shirou/gopsutil/v4/sensors"
	"home-server-monitor/agent/internal/model"
)

type System struct {
	lastNetwork  map[string]networkCounter
	lastDisk     map[string]diskCounter
	lastTemp     *float64
	lastTempRead time.Time
}

type networkCounter struct {
	received uint64
	sent     uint64
	readAt   time.Time
}

type diskCounter struct {
	read   uint64
	write  uint64
	readAt time.Time
}

type diskRate struct {
	read  *float64
	write *float64
}

func NewSystem() *System {
	return &System{lastNetwork: map[string]networkCounter{}, lastDisk: map[string]diskCounter{}}
}

func (c *System) Collect(ctx context.Context) model.SystemMetrics {
	now := time.Now().UTC()
	metrics := model.SystemMetrics{
		LoadAverage: model.LoadAverage{},
		CPU:         model.CPUMetrics{PerCorePercent: []float64{}},
		Networks:    []model.NetworkMetrics{},
		Disks:       []model.DiskMetrics{},
	}

	if info, err := host.InfoWithContext(ctx); err == nil {
		metrics.Hostname = nonEmpty(info.Hostname)
		osName := strings.TrimSpace(strings.Join([]string{info.Platform, info.PlatformVersion}, " "))
		metrics.OperatingSystem = nonEmpty(osName)
		metrics.KernelVersion = nonEmpty(info.KernelVersion)
	}
	if uptime, err := host.UptimeWithContext(ctx); err == nil {
		metrics.UptimeSeconds = &uptime
	}
	if averages, err := load.AvgWithContext(ctx); err == nil {
		metrics.LoadAverage = model.LoadAverage{OneMinute: &averages.Load1, FiveMinutes: &averages.Load5, FifteenMinutes: &averages.Load15}
	}

	c.collectCPU(ctx, &metrics.CPU)
	c.collectMemory(ctx, &metrics.Memory)
	c.collectNetworks(ctx, now, &metrics.Networks)
	c.collectDisks(ctx, now, &metrics.Disks)
	if c.lastTempRead.IsZero() || now.Sub(c.lastTempRead) >= 2*time.Second {
		c.lastTemp, c.lastTempRead = readCPUTemperature(ctx), now
	}
	metrics.CPU.TemperatureCelsius = c.lastTemp
	return metrics
}

func (c *System) collectCPU(ctx context.Context, result *model.CPUMetrics) {
	if values, err := cpu.PercentWithContext(ctx, 0, false); err == nil && len(values) > 0 {
		result.UsagePercent = floatPtr(values[0])
	}
	if values, err := cpu.PercentWithContext(ctx, 0, true); err == nil {
		result.PerCorePercent = values
	}
	info, err := cpu.InfoWithContext(ctx)
	if err == nil && len(info) > 0 {
		result.Model = nonEmpty(info[0].ModelName)
		result.FrequencyMHz = floatPtr(info[0].Mhz)
	}
	if count, err := cpu.CountsWithContext(ctx, false); err == nil && count > 0 {
		result.PhysicalCores = &count
	}
	if count, err := cpu.CountsWithContext(ctx, true); err == nil && count > 0 {
		result.LogicalCores = &count
	}
}

func (c *System) collectMemory(ctx context.Context, result *model.MemoryMetrics) {
	if memory, err := mem.VirtualMemoryWithContext(ctx); err == nil {
		result.TotalBytes = &memory.Total
		used := memory.Total - memory.Available
		result.UsedBytes = &used
		result.AvailableBytes = &memory.Available
		result.UsagePercent = floatPtr(memory.UsedPercent)
	}
	if swap, err := mem.SwapMemoryWithContext(ctx); err == nil {
		result.SwapTotalBytes = &swap.Total
		result.SwapUsedBytes = &swap.Used
		result.SwapUsagePercent = floatPtr(swap.UsedPercent)
	}
}

func (c *System) collectNetworks(ctx context.Context, now time.Time, result *[]model.NetworkMetrics) {
	counters, err := net.IOCountersWithContext(ctx, true)
	if err != nil {
		return
	}
	interfaces := map[string]bool{}
	if stats, err := net.InterfacesWithContext(ctx); err == nil {
		for _, item := range stats {
			isUp := false
			for _, flag := range item.Flags {
				if strings.EqualFold(flag, "up") || strings.EqualFold(flag, "flagup") {
					isUp = true
				}
			}
			interfaces[item.Name] = isUp
		}
	}
	for _, counter := range counters {
		name := strings.ToLower(counter.Name)
		if name == "lo" || strings.HasPrefix(name, "docker") || strings.HasPrefix(name, "br-") || strings.HasPrefix(name, "veth") || strings.HasPrefix(name, "virbr") {
			continue
		}
		metric := model.NetworkMetrics{Name: counter.Name, IsUp: interfaces[counter.Name], ReceivedBytes: &counter.BytesRecv, SentBytes: &counter.BytesSent}
		if previous, ok := c.lastNetwork[counter.Name]; ok {
			elapsed := now.Sub(previous.readAt).Seconds()
			if elapsed > 0 && counter.BytesRecv >= previous.received && counter.BytesSent >= previous.sent {
				metric.ReceiveBytesPerSecond = floatPtr(float64(counter.BytesRecv-previous.received) / elapsed)
				metric.SendBytesPerSecond = floatPtr(float64(counter.BytesSent-previous.sent) / elapsed)
			}
		}
		(*result) = append(*result, metric)
		c.lastNetwork[counter.Name] = networkCounter{received: counter.BytesRecv, sent: counter.BytesSent, readAt: now}
	}
}

func (c *System) collectDisks(ctx context.Context, now time.Time, result *[]model.DiskMetrics) {
	ioCounters, _ := disk.IOCountersWithContext(ctx)
	rates := make(map[string]diskRate, len(ioCounters))
	for name, counter := range ioCounters {
		if previous, ok := c.lastDisk[name]; ok {
			elapsed := now.Sub(previous.readAt).Seconds()
			if elapsed > 0 && counter.ReadBytes >= previous.read && counter.WriteBytes >= previous.write {
				rates[name] = diskRate{
					read:  floatPtr(float64(counter.ReadBytes-previous.read) / elapsed),
					write: floatPtr(float64(counter.WriteBytes-previous.write) / elapsed),
				}
			}
		}
		c.lastDisk[name] = diskCounter{read: counter.ReadBytes, write: counter.WriteBytes, readAt: now}
	}
	partitions, err := disk.PartitionsWithContext(ctx, false)
	if err != nil {
		return
	}
	seen := map[string]bool{}
	for _, partition := range partitions {
		if partition.Mountpoint == "" || seen[partition.Mountpoint] || ignoredFilesystem(partition.Fstype) {
			continue
		}
		usage, err := disk.UsageWithContext(ctx, partition.Mountpoint)
		if err != nil {
			continue
		}
		seen[partition.Mountpoint] = true
		metric := model.DiskMetrics{Device: partition.Device, Mountpoint: partition.Mountpoint, TotalBytes: &usage.Total, UsedBytes: &usage.Used, FreeBytes: &usage.Free, UsagePercent: floatPtr(usage.UsedPercent)}
		if _, key, ok := findDiskCounter(partition.Device, ioCounters); ok {
			metric.ReadBytesPerSecond = rates[key].read
			metric.WriteBytesPerSecond = rates[key].write
		}
		*result = append(*result, metric)
	}
}

func readCPUTemperature(ctx context.Context) *float64 {
	readCtx, cancel := context.WithTimeout(ctx, 750*time.Millisecond)
	defer cancel()
	temperatures, err := sensors.TemperaturesWithContext(readCtx)
	if err != nil {
		return nil
	}
	for _, sensor := range temperatures {
		label := strings.ToLower(sensor.SensorKey)
		if strings.Contains(label, "cpu") || strings.Contains(label, "package") || strings.Contains(label, "tctl") || strings.Contains(label, "coretemp") {
			return floatPtr(sensor.Temperature)
		}
	}
	return nil
}

func ignoredFilesystem(fs string) bool {
	switch strings.ToLower(fs) {
	case "proc", "sysfs", "devtmpfs", "devpts", "tmpfs", "cgroup", "cgroup2", "overlay", "squashfs", "rpc_pipefs", "autofs", "tracefs", "securityfs", "pstore", "efivarfs", "debugfs", "mqueue", "fusectl", "nsfs":
		return true
	default:
		return false
	}
}

func findDiskCounter(device string, counters map[string]disk.IOCountersStat) (disk.IOCountersStat, string, bool) {
	base := filepath.Base(device)
	if counter, ok := counters[base]; ok {
		return counter, base, true
	}
	for name, counter := range counters {
		if strings.HasPrefix(base, name) {
			suffix := strings.TrimPrefix(base, name)
			if suffix != "" && strings.Trim(suffix, "0123456789") == "" {
				return counter, name, true
			}
		}
	}
	return disk.IOCountersStat{}, "", false
}

func nonEmpty(value string) *string {
	if value == "" {
		return nil
	}
	return &value
}

func floatPtr(value float64) *float64 {
	if value != value {
		return nil
	}
	return &value
}
