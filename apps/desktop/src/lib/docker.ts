import type { AgentSnapshot, ContainerAction, ContainerMetrics, ContainerPort } from "../types";
import { containerKind, type ContainerKind } from "./format";

export type SortKey = "name" | "status" | "cpu" | "mem";
export type SortDir = "asc" | "desc";

const RANK: Record<ContainerKind, number> = { problem: 0, stopped: 1, running: 2 };

/** 에이전트의 컨테이너 CPU는 docker stats 방식(코어 합산, 최대 코어 수 × 100%)이라 화면용 "호스트 대비 %"로 환산합니다. */
export function hostCpuPercent(container: Pick<ContainerMetrics, "cpuPercent">, cores: number | null | undefined): number | null {
  if (container.cpuPercent == null || !Number.isFinite(container.cpuPercent)) return null;
  return cores && cores > 0 ? container.cpuPercent / cores : container.cpuPercent;
}

/** 메모리 제한이 없으면 Docker는 호스트 총 메모리를 limit으로 돌려줍니다. */
export function memoryLimit(container: Pick<ContainerMetrics, "memoryLimitBytes">, hostTotal: number | null | undefined): number | null {
  const limit = container.memoryLimitBytes;
  if (limit == null || !Number.isFinite(limit) || limit <= 0) return null;
  if (hostTotal && limit >= hostTotal * 0.995) return null;
  return limit;
}

export interface DockerSummary {
  total: number;
  running: number;
  problem: number;
  stopped: number;
  cores: number | null;
  cpuHost: number | null;
  memoryBytes: number | null;
  hostCpu: number | null;
  hostMemoryUsed: number | null;
  hostMemoryTotal: number | null;
}

export function summarizeDocker(snapshot: AgentSnapshot | null): DockerSummary {
  const containers = snapshot?.docker.containers ?? [];
  const cores = snapshot?.system.cpu.logicalCores ?? null;
  const counts = { running: 0, problem: 0, stopped: 0 };
  for (const container of containers) counts[containerKind(container)] += 1;
  const dockerCpu = snapshot?.docker.cpuPercent ?? null;
  return {
    total: containers.length,
    ...counts,
    cores,
    cpuHost: dockerCpu == null ? null : cores ? dockerCpu / cores : dockerCpu,
    memoryBytes: snapshot?.docker.memoryBytes ?? null,
    hostCpu: snapshot?.system.cpu.usagePercent ?? null,
    hostMemoryUsed: snapshot?.system.memory.usedBytes ?? null,
    hostMemoryTotal: snapshot?.system.memory.totalBytes ?? null,
  };
}

/** "6/8 · 문제 1" */
export function dockerMetaText(snapshot: AgentSnapshot | null): string {
  if (!snapshot) return "";
  if (!snapshot.docker.available) return "연결 안 됨";
  const summary = summarizeDocker(snapshot);
  return summary.problem ? `${summary.running}/${summary.total} · 문제 ${summary.problem}` : `${summary.running}/${summary.total}`;
}

export function sortContainers(list: ContainerMetrics[], key: SortKey, dir: SortDir, cores: number | null | undefined): ContainerMetrics[] {
  const sign = dir === "asc" ? 1 : -1;
  const cpu = (item: ContainerMetrics) => hostCpuPercent(item, cores) ?? -1;
  return [...list].sort((a, b) => {
    if (key === "name") return a.name.localeCompare(b.name) * sign;
    if (key === "cpu") return (cpu(a) - cpu(b)) * sign;
    if (key === "mem") return ((a.memoryBytes ?? -1) - (b.memoryBytes ?? -1)) * sign;
    // 상태: 문제 → 중지 → 실행 중, 같은 상태 안에서는 CPU 높은 순
    const rank = RANK[containerKind(a)] - RANK[containerKind(b)];
    if (rank) return dir === "desc" ? rank : -rank;
    return cpu(b) - cpu(a) || a.name.localeCompare(b.name);
  });
}

export function diskLabel(mountpoint: string): string {
  if (mountpoint === "/") return "시스템";
  const last = mountpoint.split("/").filter(Boolean).pop() ?? mountpoint;
  const names: Record<string, string> = { data: "데이터", home: "홈", backup: "백업", backups: "백업", media: "미디어", storage: "스토리지", boot: "부트", var: "var", srv: "서비스" };
  return names[last.toLowerCase()] ?? last;
}

export const ACTION_LABEL: Record<ContainerAction, string> = { start: "시작", stop: "종료", restart: "재시작" };
export const ACTION_PROGRESS: Record<ContainerAction, string> = { start: "시작 중…", stop: "종료 중…", restart: "재시작 중…" };
export const ACTION_DONE: Record<ContainerAction, string> = { start: "시작했습니다", stop: "종료했습니다", restart: "재시작했습니다" };

/** 지금 상태에서 할 수 있는 작업. 일시정지·삭제 중·dead 컨테이너는 지원하지 않습니다. */
export function availableActions(container: Pick<ContainerMetrics, "state">): ContainerAction[] {
  switch (container.state) {
    case "running": return ["restart", "stop"];
    case "restarting": return ["stop"];
    case "exited":
    case "created": return ["start"];
    default: return [];
  }
}

export interface PortChip {
  text: string;
  title: string;
  kind: "published" | "exposed" | "host";
  /** 이 칩이 나타내는 포트(host 칩에는 없음) */
  port?: ContainerPort;
}

const WILDCARD = new Set(["", "0.0.0.0", "::"]);

function protocolSuffix(port: ContainerPort): string {
  return port.protocol && port.protocol !== "tcp" ? `/${port.protocol}` : "";
}

/** 호스트에 게시한 포트는 `호스트→컨테이너`, 게시하지 않은 포트는 컨테이너 포트만 보여 줍니다. */
export function portChips(container: Pick<ContainerMetrics, "ports" | "networkMode">): PortChip[] {
  const chips: PortChip[] = [];
  for (const port of container.ports ?? []) {
    const proto = port.protocol || "tcp";
    if (port.hostPort > 0) {
      const where = WILDCARD.has(port.hostIp) ? "모든 주소" : port.hostIp;
      chips.push({ text: `${port.hostPort}→${port.containerPort}${protocolSuffix(port)}`, title: `호스트 ${where}의 ${port.hostPort}번(${proto}) → 컨테이너 ${port.containerPort}번`, kind: "published", port });
    } else {
      chips.push({ text: `${port.containerPort}${protocolSuffix(port)}`, title: `컨테이너 ${port.containerPort}번(${proto}) — 호스트에 게시하지 않았습니다`, kind: "exposed", port });
    }
  }
  if (container.networkMode === "host") {
    chips.unshift({ text: "host", title: "호스트 네트워크: 컨테이너가 호스트의 포트를 직접 사용하므로 포트 매핑 목록이 없습니다.", kind: "host" });
  }
  return chips;
}
