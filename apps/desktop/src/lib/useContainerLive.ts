import { useEffect, useRef, useState } from "react";
import type { AgentSnapshot } from "../types";

export interface LivePoint {
  t: number;
  /** 에이전트가 보낸 값 그대로(코어 합산 %) */
  cpu: number | null;
  mem: number | null;
  rx: number | null;
  tx: number | null;
  rd: number | null;
  wr: number | null;
}

export interface LiveRates { rx: number | null; tx: number | null; rd: number | null; wr: number | null }
export interface ContainerLive { points: LivePoint[]; rates: LiveRates }

const LIMIT = 450;

function rate(current: number | null, previous: number | null, seconds: number): number | null {
  if (current == null || previous == null || seconds <= 0 || current < previous) return null;
  return (current - previous) / seconds;
}

/** 스냅샷이 들어올 때마다 컨테이너별 표본을 쌓아 스파크라인과 초당 전송량을 계산합니다. */
export function useContainerLive(snapshot: AgentSnapshot | null, profileId: string | null, visible: boolean): Record<string, ContainerLive> {
  const store = useRef(new Map<string, LivePoint[]>());
  const [live, setLive] = useState<Record<string, ContainerLive>>({});

  useEffect(() => { store.current.clear(); setLive({}); }, [profileId]);

  useEffect(() => {
    if (!snapshot?.docker.available) return;
    // 컨테이너가 하나도 없다고 잠깐 보고된 경우(일시적인 읽기 실패일 수 있음)에는 쌓아 둔 표본을 지우지 않습니다.
    if (snapshot.docker.containers.length === 0 && store.current.size > 0) return;
    const t = Date.parse(snapshot.collectedAt);
    if (!Number.isFinite(t)) return;
    const next: Record<string, ContainerLive> = {};
    const seen = new Set<string>();
    for (const container of snapshot.docker.containers) {
      seen.add(container.id);
      let list = store.current.get(container.id) ?? [];
      if (container.state === "running") {
        const last = list[list.length - 1];
        if (!last || last.t < t) {
          // 이전 화면이 가진 배열은 그대로 두고 새 표본을 추가할 배열만 한 번 만듭니다.
          list = list.slice(1 - LIMIT);
          list.push({ t, cpu: container.cpuPercent, mem: container.memoryBytes, rx: container.networkReceivedBytes, tx: container.networkSentBytes, rd: container.blockReadBytes, wr: container.blockWriteBytes });
        }
      } else if (list.length) {
        list = [];
      }
      store.current.set(container.id, list);
      // 숨긴 동안에도 표본을 쌓아 복귀 후 그래프와 전송률이 이어지게 합니다.
      if (!visible) continue;
      const a = list[list.length - 2], b = list[list.length - 1];
      const seconds = a && b ? (b.t - a.t) / 1000 : 0;
      next[container.id] = { points: list, rates: { rx: a && b ? rate(b.rx, a.rx, seconds) : null, tx: a && b ? rate(b.tx, a.tx, seconds) : null, rd: a && b ? rate(b.rd, a.rd, seconds) : null, wr: a && b ? rate(b.wr, a.wr, seconds) : null } };
    }
    for (const id of store.current.keys()) if (!seen.has(id)) store.current.delete(id);
    if (visible) setLive(next);
  }, [snapshot?.collectedAt, snapshot?.docker.available, visible]);

  return live;
}
