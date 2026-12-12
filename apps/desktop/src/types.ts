export const SERVER_PLATFORMS = [
  { value: "", label: "미지정" },
  { value: "ubuntu-server", label: "Ubuntu Server" },
  { value: "ubuntu-desktop", label: "Ubuntu Desktop" },
  { value: "proxmox", label: "Proxmox VE" },
  { value: "debian", label: "Debian" },
  { value: "linux", label: "기타 Linux" },
  { value: "other", label: "기타" },
];

export interface ServerProfile {
  /** 등록할 때 선택한 표시용 유형. 기능은 에이전트가 보고한 정보를 따릅니다. */
  platform?: string;
  id: string;
  name: string;
  baseUrl: string;
  tokenStored: boolean;
  /** 서버별 갱신 주기(초). 없으면 앱 기본값 */
  refreshIntervalSeconds?: number;
  /** 메뉴 막대에 이 서버의 값을 표시할지. 없으면 true */
  showsInMenuBar?: boolean;
  /** 터미널 · 재시동에 쓰는 SSH 사용자. 비어 있으면 이 서버의 터미널 · 전원 기능이 꺼집니다. */
  sshUser?: string;
  /** SSH 포트(기본 22) */
  sshPort?: number;
  /** SSH 호스트. 비어 있으면 에이전트 주소의 호스트를 씁니다. */
  sshHost?: string;
  cloudflareSshHost?: string;
  cloudflareAgentPort?: number;
  /** 컨테이너 셸을 열 때 서버에서 실행하는 docker 명령(기본 docker, 예: sudo docker) */
  dockerCommand?: string;
  /** 에이전트가 포트를 보내지 않는(구버전) 서버에서 SSH로 `docker ps`를 읽어 포트를 보여 줄지. 처음 한 번 사용자가 켜면 true */
  sshPorts?: boolean;
  /** Docker 정리(컨테이너 · 이미지 · 볼륨 삭제)를 SSH로 할 수 있게 할지. 사용자가 직접 켠 서버에서만 동작합니다(기본 꺼짐). */
  dockerCleanup?: boolean;
  /** Docker 화면의 명령 입력줄로 SSH를 통해 서버에 docker 명령을 보낼 수 있게 할지. 사용자가 직접 켠 서버에서만 동작합니다(기본 꺼짐). */
  dockerConsole?: boolean;
  /** Docker 컨테이너의 웹 포트 링크를 열 때 쓰는 주소(호스트 이름이나 IP). 비우면 Tailscale 주소(서버 주소 · SSH 호스트가 Tailscale일 때)를, 없으면 서버 주소를 씁니다. */
  linkHost?: string;
}

export interface AlertSettings {
  cpuPercent: number;
  memoryPercent: number;
  diskPercent: number;
  enabled: boolean;
}

export type MenuBarItemId = "cpu" | "temp" | "memory" | "network" | "disk" | "docker";

export interface MenuBarSettings {
  enabled: boolean;
  notifyOnDisconnect: boolean;
  /** 메뉴 막대 라벨에 넣을 값(최대 3개). 비면 아이콘만 표시 */
  labelItems?: MenuBarItemId[];
  showNames?: boolean;
  showIcon?: boolean;
  showBadge?: boolean;
  /** 패널 항목 순서(전체). 메뉴 막대 라벨도 이 순서대로 이어 붙입니다. */
  panelOrder?: MenuBarItemId[];
  /** 패널에서 숨긴 항목 */
  panelHidden?: MenuBarItemId[];
  /** 패널에 재시동 · 전원 끄기 메뉴를 보일지 */
  showPower?: boolean;
  /** 서버에서 실행할 명령(서버별 SSH 설정으로 실행). 비워 두면 기본값 */
  rebootCommand?: string;
  shutdownCommand?: string;
}

export interface TerminalSettings {
  /**
   * 터미널을 여는 프로그램. "terminal"(기본 맥북 터미널) · "ghostty"는 그 앱의 새 창에서 SSH로 접속하고,
   * "panel"은 이 앱 안의 하단 패널(보이기/숨기기 · 분리)을 씁니다.
   */
  app?: string;
  /** (패널 전용) 서버를 선택하면 터미널 패널을 자동으로 엽니다(기본 꺼짐 — 열 때 서버에 SSH 접속이 시작됩니다). */
  autoOpen?: boolean;
  fontFamily?: string;
  fontSize?: number;
}

export interface AppConfig {
  servers: ServerProfile[];
  activeServerId: string | null;
  refreshIntervalSeconds: number;
  alerts: AlertSettings;
  menuBar: MenuBarSettings;
  terminal?: TerminalSettings;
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

/** 컨테이너 포트 하나. 호스트에 게시하지 않았으면 hostPort가 0이고 hostIp는 빈 문자열입니다. */
export interface ContainerPort {
  hostIp: string;
  hostPort: number;
  containerPort: number;
  protocol: string;
}

export type ContainerAction = "start" | "stop" | "restart";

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
  /** 에이전트가 보내지 않는 구버전에서는 undefined */
  restartCount?: number | null;
  createdAt?: string | null;
  exitCode?: number | null;
  finishedAt?: string | null;
  health?: string | null;
  /** 포트·네트워크 방식은 이를 보내지 않는 구버전 에이전트에서는 undefined */
  ports?: ContainerPort[] | null;
  networkMode?: string | null;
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
    /** 에이전트가 컨테이너 시작·종료·재시작 요청을 받는지(기본 꺼짐). 구버전 에이전트에서는 undefined */
    controlEnabled?: boolean;
    containers: ContainerMetrics[];
  };
}

export type HistoryPoint = { timestamp: string; cpuPercent: number | null; memoryPercent: number | null; temperatureCelsius?: number | null; networkReceiveBytesPerSecond: number | null; networkSendBytesPerSecond: number | null };

export interface HistoryResponse {
  points: HistoryPoint[];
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

export const DEFAULT_REBOOT_COMMAND = "sudo -n systemctl reboot";
export const DEFAULT_SHUTDOWN_COMMAND = "sudo -n systemctl poweroff";
export const DEFAULT_TERMINAL_FONT = "SF Mono";

export const MENU_BAR_ITEMS: Array<{ id: MenuBarItemId; label: string; barDesc: string; panelDesc: string }> = [
  { id: "cpu", label: "CPU", barDesc: "사용률", panelDesc: "사용률 · 최근 추이" },
  { id: "temp", label: "온도", barDesc: "CPU 온도", panelDesc: "CPU 온도" },
  { id: "memory", label: "메모리", barDesc: "사용률", panelDesc: "사용량 / 전체" },
  { id: "network", label: "네트워크", barDesc: "수신 속도", panelDesc: "수신 · 송신 속도" },
  { id: "disk", label: "디스크", barDesc: "가장 높은 볼륨", panelDesc: "볼륨별 사용률" },
  { id: "docker", label: "Docker", barDesc: "문제 컨테이너 수", panelDesc: "실행 수 · 문제 컨테이너" },
];

export const defaultMenuBar: Required<MenuBarSettings> = {
  enabled: true,
  notifyOnDisconnect: true,
  labelItems: ["cpu", "temp", "memory"],
  showNames: false,
  showIcon: true,
  showBadge: true,
  panelOrder: ["cpu", "temp", "memory", "network", "disk", "docker"],
  panelHidden: [],
  showPower: true,
  rebootCommand: DEFAULT_REBOOT_COMMAND,
  shutdownCommand: DEFAULT_SHUTDOWN_COMMAND,
};

export const defaultConfig: AppConfig = {
  servers: [],
  activeServerId: null,
  refreshIntervalSeconds: 2,
  alerts: { cpuPercent: 90, memoryPercent: 90, diskPercent: 90, enabled: true },
  menuBar: { ...defaultMenuBar },
};

/** 저장된 설정에 없는 메뉴 막대 항목은 기본값으로 채웁니다. */
export function withMenuBarDefaults(menuBar: MenuBarSettings | undefined): Required<MenuBarSettings> {
  return { ...defaultMenuBar, ...(menuBar ?? {}) } as Required<MenuBarSettings>;
}

/** 앱 안의 패널을 쓰는 설정값 */
export const TERMINAL_PANEL = "panel";
/** 외부 터미널 앱 표시 이름(백엔드가 아는 앱과 같아야 합니다) */
export const TERMINAL_APP_NAMES: Record<string, string> = { terminal: "Terminal", ghostty: "Ghostty" };

export const defaultTerminal: Required<TerminalSettings> = { app: "terminal", autoOpen: false, fontFamily: DEFAULT_TERMINAL_FONT, fontSize: 12 };

export function withTerminalDefaults(terminal: TerminalSettings | undefined): Required<TerminalSettings> {
  return { ...defaultTerminal, ...(terminal ?? {}) } as Required<TerminalSettings>;
}
