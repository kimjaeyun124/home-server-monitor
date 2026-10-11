import type { AgentSnapshot, ContainerHistoryResponse, HistoryResponse, ServerProfile } from "./types";

const apiBase = (profile: ServerProfile) => profile.baseUrl.replace(/\/+$/, "");

async function request<T>(profile: ServerProfile, token: string, path: string, signal?: AbortSignal): Promise<T> {
  const response = await fetch(`${apiBase(profile)}${path}`, {
    headers: { Authorization: `Bearer ${token}`, Accept: "application/json" },
    signal,
  });
  if (!response.ok) {
    const message = response.status === 401 ? "접근 토큰을 확인해 주세요." : `에이전트가 요청을 거부했습니다 (${response.status}).`;
    throw new Error(message);
  }
  return response.json() as Promise<T>;
}

export async function testAgentConnection(profile: ServerProfile, token: string): Promise<{ latencyMs: number; hostname: string | null }> {
  const controller = new AbortController();
  const timeout = window.setTimeout(() => controller.abort(), 5000);
  const startedAt = performance.now();
  try {
    const result = await request<{ status: string; hostname?: string }>(profile, token, "/api/v1/health", controller.signal);
    if (result.status !== "ok") throw new Error("에이전트 상태가 정상 응답이 아닙니다.");
    return { latencyMs: Math.round(performance.now() - startedAt), hostname: result.hostname ?? null };
  } catch (error) {
    if (error instanceof DOMException && error.name === "AbortError") throw new Error("연결 시간이 초과되었습니다.");
    throw error instanceof Error ? error : new Error("서버 연결에 실패했습니다.");
  } finally {
    window.clearTimeout(timeout);
  }
}

export const getSnapshot = (profile: ServerProfile, token: string, signal?: AbortSignal) => request<AgentSnapshot>(profile, token, "/api/v1/system/snapshot", signal);
export const getHistory = (profile: ServerProfile, token: string, range: string, signal?: AbortSignal) => request<HistoryResponse>(profile, token, `/api/v1/history?range=${encodeURIComponent(range)}`, signal);
export const getContainerHistory = (profile: ServerProfile, token: string, id: string, range: string, signal?: AbortSignal) => request<ContainerHistoryResponse>(profile, token, `/api/v1/docker/containers/${encodeURIComponent(id)}/history?range=${encodeURIComponent(range)}`, signal);

export async function getWebSocketTicket(profile: ServerProfile, token: string): Promise<string> {
  const result = await request<{ ticket: string }>(profile, token, "/api/v1/auth/ws-ticket");
  return result.ticket;
}

export function createAgentWebSocket(profile: ServerProfile, ticket: string): WebSocket {
  const url = new URL(`${apiBase(profile)}/api/v1/stream`);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  url.searchParams.set("ticket", ticket);
  return new WebSocket(url);
}
