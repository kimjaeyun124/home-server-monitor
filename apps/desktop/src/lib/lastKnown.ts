import { useEffect, useRef } from "react";
import type { AgentSnapshot } from "../types";

/**
 * 마지막으로 정상으로 받은 Docker 목록을 기억해 두었다가, 지금 볼 수 없을 때 흐리게 보여 줍니다.
 * - 서버를 재시동하는 동안: 에이전트가 먼저 살아나도 Docker 엔진은 한참 뒤에 올라옵니다(엔진 응답 없음).
 * - 앱을 켰는데 서버에 아직 못 닿을 때: 이 Mac을 막 재시작해서 네트워크가 아직 안 올라온 경우 등.
 * 이럴 때 화면이 "엔진에 연결할 수 없음"이나 0개로 바뀌어 아무것도 못 보는 대신 마지막으로 본 목록과 시각을 보여 줍니다.
 * 서버별로 이 Mac의 localStorage에만 저장하고(컨테이너 이름 · 이미지 · 상태 · 포트 · 사용량 정도, 비밀 값 없음), 30일이 지나면 쓰지 않습니다.
 */
export interface LastKnown { snapshot: AgentSnapshot; /** 받은 시각(ms) */ at: number }

/** reason: offline = 서버에 닿지 않음(아직 한 번도 못 받음), engine = 서버는 응답하지만 Docker 엔진이 응답하지 않음 */
export interface StaleInfo { reason: "offline" | "engine"; at: number; /** 서버에 연결하는 중(아직 실패로 보지 않음) */ connecting: boolean }

const PREFIX = "hsm.lastDocker.";
const MAX_AGE_MS = 30 * 24 * 60 * 60 * 1000;
const SAVE_EVERY_MS = 20_000;

export const dockerHealthy = (snapshot: AgentSnapshot | null | undefined): snapshot is AgentSnapshot => !!snapshot && snapshot.docker.available && snapshot.docker.containers.length > 0;

function valid(value: unknown): value is LastKnown {
  if (!value || typeof value !== "object") return false;
  const { snapshot, at } = value as { snapshot?: AgentSnapshot; at?: unknown };
  return typeof at === "number" && Number.isFinite(at) && !!snapshot && typeof snapshot === "object" && !!snapshot.system?.cpu && Array.isArray(snapshot.docker?.containers) && snapshot.docker.available === true;
}

export function loadLastKnown(serverId: string, now: number = Date.now()): LastKnown | null {
  try {
    const raw = window.localStorage.getItem(PREFIX + serverId);
    if (!raw) return null;
    const parsed: unknown = JSON.parse(raw);
    return valid(parsed) && now - parsed.at <= MAX_AGE_MS && parsed.at <= now + 60_000 ? parsed : null;
  } catch { return null; }
}

export function saveLastKnown(serverId: string, value: LastKnown): void {
  try { window.localStorage.setItem(PREFIX + serverId, JSON.stringify(value)); } catch { /* 저장하지 못해도 이번 실행에서는 메모리에 있습니다. */ }
}

/** 설정에 없는 서버(삭제한 서버)의 기록을 지웁니다. */
export function pruneLastKnown(serverIds: string[]): void {
  try {
    const keep = new Set(serverIds.map((id) => PREFIX + id));
    for (const key of Object.keys(window.localStorage)) if (key.startsWith(PREFIX) && !keep.has(key)) window.localStorage.removeItem(key);
  } catch { /* 저장소를 못 쓰면 정리할 것도 없습니다. */ }
}

/** 지금 화면에 보여 줄 Docker 정보가 오래된 것이어야 하는지: 서버에 못 닿았는데 기억해 둔 목록이 있거나, 엔진이 응답하지 않을 때. 컨테이너가 정말 0개인 것은 오래된 정보가 아닙니다. */
export function staleDocker(snapshot: AgentSnapshot | null, lastKnown: LastKnown | null, connecting: boolean): StaleInfo | null {
  if (!lastKnown) return null;
  if (!snapshot) return { reason: "offline", at: lastKnown.at, connecting };
  if (!snapshot.docker.available) return { reason: "engine", at: lastKnown.at, connecting: false };
  return null;
}

/**
 * 서버별로 마지막 정상 Docker 목록을 돌려줍니다. 처음에는 저장해 둔 것을 읽고, 정상 스냅샷이 올 때마다 갱신하며 20초에 한 번만 저장합니다.
 * 돌려주는 값은 새 정상 스냅샷이 오기 전까지 같은 객체입니다.
 */
export function useLastKnownDocker(serverId: string | null, snapshot: AgentSnapshot | null): LastKnown | null {
  const memory = useRef<{ id: string | null; value: LastKnown | null; source: AgentSnapshot | null }>({ id: null, value: null, source: null });
  if (memory.current.id !== serverId) memory.current = { id: serverId, value: serverId ? loadLastKnown(serverId) : null, source: null };
  if (serverId && dockerHealthy(snapshot) && memory.current.source !== snapshot) memory.current = { id: serverId, value: { snapshot, at: Date.now() }, source: snapshot };
  const value = memory.current.value;
  const savedAt = useRef(0);
  useEffect(() => {
    if (!serverId || !value || value.snapshot !== snapshot) return;
    const now = Date.now();
    if (now - savedAt.current < SAVE_EVERY_MS) return;
    savedAt.current = now;
    saveLastKnown(serverId, value);
  }, [serverId, value, snapshot]);
  return value;
}
