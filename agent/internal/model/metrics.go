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
	Available bool    `json:"available"`
	Error     *string `json:"error"`
	// ControlEnabled는 이 에이전트가 컨테이너 시작·종료·재시작 요청을 받는지 나타냅니다(기본 꺼짐).
	ControlEnabled    bool               `json:"controlEnabled"`
	TotalContainers   int                `json:"totalContainers"`
	RunningContainers int                `json:"runningContainers"`
	StoppedContainers int                `json:"stoppedContainers"`
	CPUPercent        *float64           `json:"cpuPercent"`
	MemoryBytes       *uint64            `json:"memoryBytes"`
	Containers        []ContainerMetrics `json:"containers"`
}

type ContainerMetrics struct {
	ID                   string   `json:"id"`
	Name                 string   `json:"name"`
	Image                string   `json:"image"`
	State                string   `json:"state"`
	Status               string   `json:"status"`
	CPUPercent           *float64 `json:"cpuPercent"`
	MemoryBytes          *uint64  `json:"memoryBytes"`
	MemoryLimitBytes     *uint64  `json:"memoryLimitBytes"`
	NetworkReceivedBytes *uint64  `json:"networkReceivedBytes"`
	NetworkSentBytes     *uint64  `json:"networkSentBytes"`
	BlockReadBytes       *uint64  `json:"blockReadBytes"`
	BlockWriteBytes      *uint64  `json:"blockWriteBytes"`
	// StartedAt은 가장 최근에 시작한 시각이며, 중지된 컨테이너에서는 마지막 실행의 시작 시각입니다.
	StartedAt    *time.Time `json:"startedAt"`
	CreatedAt    *time.Time `json:"createdAt"`
	RestartCount *int       `json:"restartCount"`
	// ExitCode와 FinishedAt은 실행 중이 아닌 컨테이너에만 채웁니다.
	ExitCode   *int       `json:"exitCode"`
	FinishedAt *time.Time `json:"finishedAt"`
	// Health는 healthcheck가 있는 컨테이너의 starting · healthy · unhealthy 값입니다.
	Health *string `json:"health"`
	// Ports는 호스트에 게시한 포트 매핑과 게시하지 않고 노출만 한 포트입니다. 호스트 네트워크를 쓰는 컨테이너는 비어 있습니다.
	Ports []ContainerPort `json:"ports"`
	// NetworkMode는 `host`, `bridge`, `none`, 사용자 네트워크 이름 등 Docker가 보고한 네트워크 방식입니다.
	NetworkMode string `json:"networkMode"`
}

// ContainerPort는 컨테이너 포트 하나입니다. 호스트에 게시하지 않았으면 HostPort가 0이고 HostIP는 비어 있습니다.
type ContainerPort struct {
	HostIP        string `json:"hostIp"`
	HostPort      uint16 `json:"hostPort"`
	ContainerPort uint16 `json:"containerPort"`
	Protocol      string `json:"protocol"`
}

type HistoryPoint struct {
	Timestamp                    time.Time `json:"timestamp"`
	CPUPercent                   *float64  `json:"cpuPercent"`
	MemoryPercent                *float64  `json:"memoryPercent"`
	TemperatureCelsius           *float64  `json:"temperatureCelsius"`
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
