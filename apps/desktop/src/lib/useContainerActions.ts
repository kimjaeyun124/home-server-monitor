import { useCallback, useEffect, useRef, useState } from "react";
import { controlContainer } from "../api";
import { readServerCredential } from "../native";
import type { AgentSnapshot, ContainerAction, ContainerMetrics, ServerProfile } from "../types";
import { ACTION_DONE } from "./docker";
import { eulReul } from "./korean";

/** 요청을 보낸 뒤 컨테이너 상태가 실제로 바뀔 때까지 보여 줄 진행 표시 */
export interface PendingAction {
  action: ContainerAction;
  /** 재시작 완료를 알아보기 위해 요청 시점의 마지막 시작 시각을 기억합니다. */
  startedAtBefore: string | null;
  /** 에이전트가 요청을 받아들였는지(그 뒤에는 상태가 바뀌길 기다립니다). */
  accepted: boolean;
}

const GIVE_UP_MS = 40_000;

function reachedGoal(container: ContainerMetrics, pending: PendingAction): boolean {
  if (pending.action === "stop") return container.state !== "running" && container.state !== "restarting";
  if (pending.action === "start") return container.state === "running";
  return container.state === "running" && container.startedAt !== pending.startedAtBefore;
}

/** 컨테이너 시작·종료·재시작을 요청하고, 상태가 바뀔 때까지의 진행 표시를 관리합니다. */
export function useContainerActions(profile: ServerProfile | null, snapshot: AgentSnapshot | null, notify: (message: string, durationMs?: number) => void) {
  const [pending, setPending] = useState<Record<string, PendingAction>>({});
  const token = useRef<{ serverId: string; value: string } | null>(null);
  const timers = useRef(new Map<string, number>());

  const forget = useCallback((id: string) => {
    window.clearTimeout(timers.current.get(id));
    timers.current.delete(id);
    setPending((current) => {
      if (!(id in current)) return current;
      const next = { ...current };
      delete next[id];
      return next;
    });
  }, []);

  // 서버를 바꾸면 진행 표시와 캐시한 토큰을 버립니다.
  useEffect(() => {
    token.current = null;
    timers.current.forEach((timer) => window.clearTimeout(timer));
    timers.current.clear();
    setPending({});
  }, [profile?.id]);
  useEffect(() => () => timers.current.forEach((timer) => window.clearTimeout(timer)), []);

  // 스냅샷에서 기대한 상태가 확인되면 진행 표시를 끝냅니다.
  useEffect(() => {
    if (!snapshot) return;
    for (const [id, item] of Object.entries(pending)) {
      const container = snapshot.docker.containers.find((candidate) => candidate.id === id);
      if (!container || (item.accepted && reachedGoal(container, item))) forget(id);
    }
  }, [snapshot, pending, forget]);

  const run = useCallback(async (container: ContainerMetrics, action: ContainerAction) => {
    if (!profile) return;
    setPending((current) => ({ ...current, [container.id]: { action, startedAtBefore: container.startedAt, accepted: false } }));
    timers.current.set(container.id, window.setTimeout(() => forget(container.id), GIVE_UP_MS));
    try {
      if (token.current?.serverId !== profile.id) token.current = { serverId: profile.id, value: await readServerCredential(profile.id) };
      await controlContainer(profile, token.current.value, container.id, action);
      setPending((current) => container.id in current ? { ...current, [container.id]: { ...current[container.id], accepted: true } } : current);
      notify(`${eulReul(container.name)} ${ACTION_DONE[action]}.`);
    } catch (error) {
      forget(container.id);
      notify(error instanceof Error ? error.message : "컨테이너 작업에 실패했습니다.", 4500);
    }
  }, [profile, forget, notify]);

  return { pending, run };
}
