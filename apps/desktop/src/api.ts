import type { AgentSnapshot, ContainerAction, ContainerHistoryResponse, HistoryResponse, ServerProfile } from "./types";

const apiBase = (profile: ServerProfile) => profile.baseUrl.replace(/\/+$/, "");

async function request<T>(profile: ServerProfile, token: string, path: string, signal?: AbortSignal): Promise<T> {
  const response = await fetch(`${apiBase(profile)}${path}`, {
    headers: { Authorization: `Bearer ${token}`, Accept: "application/json" },
    ...(profile.cloudflareSshHost ? { redirect: "error", credentials: "omit" } : {}),
    signal,
  });
  if (!response.ok) {
    const message = response.status === 401 ? "접근 토큰을 확인해 주세요." : `에이전트가 요청을 거부했습니다 (${response.status}).`;
    throw new Error(message);
  }
  return response.json() as Promise<T>;
}

export interface ConnectionTestResult {
  latencyMs: number;
  hostname: string | null;
  /** 에이전트가 실제로 지표를 보내는지 항목별 확인 결과 */
  checks: Array<{ label: string; ok: boolean }>;
}

export async function testAgentConnection(profile: ServerProfile, token: string): Promise<ConnectionTestResult> {
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), 5000);
  const startedAt = performance.now();
  try {
    const result = await request<{ status: string; hostname?: string }>(profile, token, "/api/v1/health", controller.signal);
    if (result.status !== "ok") throw new Error("에이전트 상태가 정상 응답이 아닙니다.");
    const latencyMs = Math.round(performance.now() - startedAt);
    let checks: ConnectionTestResult["checks"] = [];
    try {
      const snapshot = await request<AgentSnapshot>(profile, token, "/api/v1/system/snapshot", controller.signal);
      checks = [
        { label: "CPU", ok: snapshot.system.cpu.usagePercent != null },
        { label: "메모리", ok: snapshot.system.memory.totalBytes != null },
        { label: "네트워크", ok: snapshot.system.networks.length > 0 },
        { label: "디스크", ok: snapshot.system.disks.length > 0 },
        { label: "Docker", ok: snapshot.docker.available },
      ];
    } catch { /* 상태 확인은 통과했으므로 항목 확인만 건너뜁니다. */ }
    return { latencyMs, hostname: result.hostname ?? null, checks };
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw new Error("연결 시간이 초과되었습니다.");
    if (profile.cloudflareSshHost && error instanceof TypeError) {
      throw new Error("터널을 열고 터미널에서 SSH 비밀번호를 입력한 뒤 다시 테스트하세요.");
    }
    throw error instanceof Error ? error : new Error("서버 연결에 실패했습니다.");
  } finally {
    window.clearTimeout(timeout);
  }
}

export const getSnapshot = (profile: ServerProfile, token: string, signal?: AbortSignal) => request<AgentSnapshot>(profile, token, "/api/v1/system/snapshot", signal);
export const getHistory = (profile: ServerProfile, token: string, range: string, signal?: AbortSignal) => request<HistoryResponse>(profile, token, `/api/v1/history?range=${encodeURIComponent(range)}`, signal);
export const getContainerHistory = (profile: ServerProfile, token: string, id: string, range: string, signal?: AbortSignal) => request<ContainerHistoryResponse>(profile, token, `/api/v1/docker/containers/${encodeURIComponent(id)}/history?range=${encodeURIComponent(range)}`, signal);

export async function getWebSocketTicket(profile: ServerProfile, token: string, signal?: AbortSignal): Promise<string> {
  const result = await request<{ ticket: string }>(profile, token, "/api/v1/auth/ws-ticket", signal);
  return result.ticket;
}

export function createAgentWebSocket(profile: ServerProfile, ticket: string): WebSocket {
  const url = new URL(`${apiBase(profile)}/api/v1/stream`);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.searchParams.set("ticket", ticket);
  return new WebSocket(url);
}

/** 컨테이너 제어 요청이 거부되거나 실패했을 때, 화면에 그대로 보여 줄 수 있는 한국어 메시지를 담습니다. */
export class AgentActionError extends Error {
  constructor(message: string, readonly status: number, readonly code: string | null) {
    super(message);
    this.name = "AgentActionError";
  }
}

function actionErrorMessage(status: number, code: string | null): string {
  if (code === "control-disabled") return "이 서버의 에이전트에서 컨테이너 제어가 꺼져 있습니다. 에이전트 설정에서 켜 주세요.";
  if (code === "proxy-forbidden") return "Docker 프록시가 컨테이너 제어를 허용하지 않습니다. docker-proxy 설정을 확인해 주세요.";
  if (code === "busy") return "이 컨테이너에서 다른 작업이 진행 중입니다.";
  if (code === "state-conflict") return "컨테이너의 현재 상태에서는 할 수 없는 작업입니다.";
  if (code === "rate-limited") return "요청이 너무 많습니다. 잠시 뒤에 다시 시도해 주세요.";
  if (code === "timeout") return "컨테이너 작업이 제한 시간 안에 끝나지 않았습니다. 상태를 확인해 주세요.";
  if (status === 401) return "접근 토큰을 확인해 주세요.";
  if (status === 404) return "컨테이너를 찾을 수 없습니다. 목록이 바뀌었는지 확인해 주세요.";
  if (status === 405 || status === 501) return "이 에이전트는 컨테이너 제어를 지원하지 않습니다. 에이전트를 업데이트해 주세요.";
  if (status >= 500) return "Docker 엔진이 작업을 처리하지 못했습니다.";
  return `에이전트가 요청을 거부했습니다 (${status}).`;
}

/** 컨테이너를 시작·종료·재시작합니다. 종료는 컨테이너가 정리되길 기다리느라 수십 초 걸릴 수 있습니다. */
export async function controlContainer(profile: ServerProfile, token: string, id: string, action: ContainerAction): Promise<void> {
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), 150_000);
  try {
    const response = await fetch(`${apiBase(profile)}/api/v1/docker/containers/${encodeURIComponent(id)}/${action}`, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, Accept: "application/json" },
      ...(profile.cloudflareSshHost ? { redirect: "error", credentials: "omit" } : {}),
      signal: controller.signal,
    });
    if (response.ok) return;
    let code: string | null = null;
    try { code = ((await response.json()) as { code?: string }).code ?? null; } catch { /* 본문이 없는 응답입니다. */ }
    throw new AgentActionError(actionErrorMessage(response.status, code), response.status, code);
  } catch (error) {
    if (error instanceof AgentActionError) throw error;
    if (error instanceof DOMException && error.name === "AbortError") throw new AgentActionError("에이전트가 제한 시간 안에 응답하지 않았습니다. 컨테이너 상태를 확인해 주세요.", 0, "timeout");
    throw new AgentActionError("에이전트에 연결하지 못했습니다.", 0, null);
  } finally {
    window.clearTimeout(timeout);
  }
}
