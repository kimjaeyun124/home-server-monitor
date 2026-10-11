export interface ServerProfile {
  id: string;
  name: string;
  baseUrl: string;
  tokenStored: boolean;
}

export interface AlertSettings {
  cpuPercent: number;
  memoryPercent: number;
  diskPercent: number;
  enabled: boolean;
}

export interface MenuBarSettings {
  enabled: boolean;
  notifyOnDisconnect: boolean;
}

export interface AppConfig {
  servers: ServerProfile[];
  activeServerId: string | null;
  refreshIntervalSeconds: number;
  alerts: AlertSettings;
  menuBar: MenuBarSettings;
}

export interface MetricHistoryPoint {
  timestamp: string;
  value: number;
}

export interface CpuMetrics {
  model: string | null;
  physicalCores: number | null;
  logicalCores: number | null;
  usagePercent: number | null;
  perCorePercent: number[];
  frequencyMHz: number | null;
  temperatureCelsius: number | null;
}

export interface MemoryMetrics {
  totalBytes: number | null;
  usedBytes: number | null;
  availableBytes: number | null;
  usagePercent: number | null;
  swapTotalBytes: number | null;
  swapUsedBytes: number | null;
  swapUsagePercent: number | null;
}

export interface NetworkMetrics {
  name: string;
  isUp: boolean;
  receivedBytes: number | null;
  sentBytes: number | null;
  receiveBytesPerSecond: number | null;
  sendBytesPerSecond: number | null;
}

export interface DiskMetrics {
  device: string;
  mountpoint: string;
  totalBytes: number | null;
  usedBytes: number | null;
  freeBytes: number | null;
  usagePercent: number | null;
  readBytesPerSecond: number | null;
  writeBytesPerSecond: number | null;
}

export interface ContainerMetrics {
  id: string;
  name: string;
  image: string;
  state: string;
  status: string;
  cpuPercent: number | null;
  memoryBytes: number | null;
  memoryLimitBytes: number | null;
  networkReceivedBytes: number | null;
  networkSentBytes: number | null;
  blockReadBytes: number | null;
  blockWriteBytes: number | null;
  startedAt: string | null;
}

export interface AgentSnapshot {
  collectedAt: string;
  system: {
    hostname: string | null;
    operatingSystem: string | null;
    kernelVersion: string | null;
    uptimeSeconds: number | null;
    loadAverage: { oneMinute: number | null; fiveMinutes: number | null; fifteenMinutes: number | null };
    cpu: CpuMetrics;
    memory: MemoryMetrics;
    networks: NetworkMetrics[];
    disks: DiskMetrics[];
  };
  docker: {
    available: boolean;
    error: string | null;
    totalContainers: number;
    runningContainers: number;
    stoppedContainers: number;
    cpuPercent: number | null;
    memoryBytes: number | null;
    containers: ContainerMetrics[];
  };
}

export interface HistoryResponse {
  points: Array<{ timestamp: string; cpuPercent: number | null; memoryPercent: number | null; networkReceiveBytesPerSecond: number | null; networkSendBytesPerSecond: number | null }>;
}

export interface ContainerHistoryResponse {
  points: Array<{
    timestamp: string;
    cpuPercent: number | null;
    memoryBytes: number | null;
    networkReceivedBytes: number | null;
    networkSentBytes: number | null;
    blockReadBytes: number | null;
    blockWriteBytes: number | null;
  }>;
}

export type ConnectionState = "idle" | "connecting" | "connected" | "stale" | "disconnected";

export const defaultConfig: AppConfig = {
  servers: [],
  activeServerId: null,
  refreshIntervalSeconds: 2,
  alerts: { cpuPercent: 90, memoryPercent: 90, diskPercent: 90, enabled: true },
  menuBar: { enabled: true, notifyOnDisconnect: true },
};
