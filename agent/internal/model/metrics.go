package model

import "time"

type Snapshot struct {
	CollectedAt time.Time     `json:"collectedAt"`
	System      SystemMetrics `json:"system"`
	Docker      DockerMetrics `json:"docker"`
}

type SystemMetrics struct {
	Hostname        *string          `json:"hostname"`
	OperatingSystem *string          `json:"operatingSystem"`
	KernelVersion   *string          `json:"kernelVersion"`
	UptimeSeconds   *uint64          `json:"uptimeSeconds"`
	LoadAverage     LoadAverage      `json:"loadAverage"`
	CPU             CPUMetrics       `json:"cpu"`
	Memory          MemoryMetrics    `json:"memory"`
	Networks        []NetworkMetrics `json:"networks"`
	Disks           []DiskMetrics    `json:"disks"`
}

type LoadAverage struct {
	OneMinute      *float64 `json:"oneMinute"`
	FiveMinutes    *float64 `json:"fiveMinutes"`
	FifteenMinutes *float64 `json:"fifteenMinutes"`
}

type CPUMetrics struct {
	Model              *string   `json:"model"`
	PhysicalCores      *int      `json:"physicalCores"`
	LogicalCores       *int      `json:"logicalCores"`
	UsagePercent       *float64  `json:"usagePercent"`
	PerCorePercent     []float64 `json:"perCorePercent"`
	FrequencyMHz       *float64  `json:"frequencyMHz"`
	TemperatureCelsius *float64  `json:"temperatureCelsius"`
}

type MemoryMetrics struct {
	TotalBytes       *uint64  `json:"totalBytes"`
	UsedBytes        *uint64  `json:"usedBytes"`
	AvailableBytes   *uint64  `json:"availableBytes"`
	UsagePercent     *float64 `json:"usagePercent"`
	SwapTotalBytes   *uint64  `json:"swapTotalBytes"`
	SwapUsedBytes    *uint64  `json:"swapUsedBytes"`
	SwapUsagePercent *float64 `json:"swapUsagePercent"`
}

type NetworkMetrics struct {
	Name                  string   `json:"name"`
	IsUp                  bool     `json:"isUp"`
	ReceivedBytes         *uint64  `json:"receivedBytes"`
	SentBytes             *uint64  `json:"sentBytes"`
	ReceiveBytesPerSecond *float64 `json:"receiveBytesPerSecond"`
	SendBytesPerSecond    *float64 `json:"sendBytesPerSecond"`
}

type DiskMetrics struct {
	Device              string   `json:"device"`
	Mountpoint          string   `json:"mountpoint"`
	TotalBytes          *uint64  `json:"totalBytes"`
	UsedBytes           *uint64  `json:"usedBytes"`
	FreeBytes           *uint64  `json:"freeBytes"`
	UsagePercent        *float64 `json:"usagePercent"`
	ReadBytesPerSecond  *float64 `json:"readBytesPerSecond"`
	WriteBytesPerSecond *float64 `json:"writeBytesPerSecond"`
}

type DockerMetrics struct {
	Available         bool               `json:"available"`
	Error             *string            `json:"error"`
	TotalContainers   int                `json:"totalContainers"`
	RunningContainers int                `json:"runningContainers"`
	StoppedContainers int                `json:"stoppedContainers"`
	CPUPercent        *float64           `json:"cpuPercent"`
	MemoryBytes       *uint64            `json:"memoryBytes"`
	Containers        []ContainerMetrics `json:"containers"`
}

type ContainerMetrics struct {
	ID                   string     `json:"id"`
	Name                 string     `json:"name"`
	Image                string     `json:"image"`
	State                string     `json:"state"`
	Status               string     `json:"status"`
	CPUPercent           *float64   `json:"cpuPercent"`
	MemoryBytes          *uint64    `json:"memoryBytes"`
	MemoryLimitBytes     *uint64    `json:"memoryLimitBytes"`
	NetworkReceivedBytes *uint64    `json:"networkReceivedBytes"`
	NetworkSentBytes     *uint64    `json:"networkSentBytes"`
	BlockReadBytes       *uint64    `json:"blockReadBytes"`
	BlockWriteBytes      *uint64    `json:"blockWriteBytes"`
	StartedAt            *time.Time `json:"startedAt"`
}

type HistoryPoint struct {
	Timestamp                    time.Time `json:"timestamp"`
	CPUPercent                   *float64  `json:"cpuPercent"`
	MemoryPercent                *float64  `json:"memoryPercent"`
	NetworkReceiveBytesPerSecond *float64  `json:"networkReceiveBytesPerSecond"`
	NetworkSendBytesPerSecond    *float64  `json:"networkSendBytesPerSecond"`
}

type HistoryResponse struct {
	Points []HistoryPoint `json:"points"`
}

type ContainerHistoryPoint struct {
	Timestamp            time.Time `json:"timestamp"`
	CPUPercent           *float64  `json:"cpuPercent"`
	MemoryBytes          *uint64   `json:"memoryBytes"`
	NetworkReceivedBytes *uint64   `json:"networkReceivedBytes"`
	NetworkSentBytes     *uint64   `json:"networkSentBytes"`
	BlockReadBytes       *uint64   `json:"blockReadBytes"`
	BlockWriteBytes      *uint64   `json:"blockWriteBytes"`
}

type ContainerHistoryResponse struct {
	Points []ContainerHistoryPoint `json:"points"`
}

func EmptySnapshot(now time.Time) Snapshot {
	return Snapshot{
		CollectedAt: now,
		System:      SystemMetrics{LoadAverage: LoadAverage{}, CPU: CPUMetrics{PerCorePercent: []float64{}}, Networks: []NetworkMetrics{}, Disks: []DiskMetrics{}},
		Docker:      DockerMetrics{Available: false, Containers: []ContainerMetrics{}},
	}
}
