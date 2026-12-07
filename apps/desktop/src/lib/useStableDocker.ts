import { useRef } from "react";
import type { AgentSnapshot } from "../types";

/**
 * 에이전트가 가끔 Docker 정보를 한 번 못 읽거나(엔진 응답이 늦을 때) 컨테이너 0개로 보내는 일이 있습니다. 그때마다 화면이
 * "엔진 연결 실패"로 바뀌었다가 돌아오면 목록이 잠깐 사라져 스크롤 위치가 맨 위로 가 버립니다. 이런 일시적인 값은 잠깐
 * 무시하고 마지막으로 받은 정상 목록을 그대로 보여 주고, DOCKER_BLIP_MS보다 오래 이어지면 그때 실제 상태를 보여 줍니다.
 */
export const DOCKER_BLIP_MS = 5000;

type DockerInfo = AgentSnapshot["docker"];

export interface DockerHold {
  source: AgentSnapshot | null;
  serverId: string | null;
  /** 마지막으로 받은 정상 Docker 정보 */
  good: DockerInfo | null;
  /** 정상이 아닌 값이 처음 이어지기 시작한 시각(ms). 정상이면 null */
  badSince: number | null;
  result: AgentSnapshot | null;
}

export const emptyHold: DockerHold = { source: null, serverId: null, good: null, badSince: null, result: null };

const healthy = (docker: DockerInfo) => docker.available && docker.containers.length > 0;

/** 새 스냅샷이 들어올 때만 다시 계산합니다(같은 스냅샷으로 다시 그리면 같은 결과 객체를 돌려줍니다). */
export function holdDocker(hold: DockerHold, snapshot: AgentSnapshot | null, serverId: string | null, now: number = Date.now()): DockerHold {
  if (hold.source === snapshot && hold.serverId === serverId) return hold;
  if (!snapshot) return { source: null, serverId, good: null, badSince: null, result: null };
  const sameServer = hold.serverId === serverId;
  const good = sameServer ? hold.good : null;
  if (healthy(snapshot.docker)) return { source: snapshot, serverId, good: snapshot.docker, badSince: null, result: snapshot };
  const badSince = sameServer && hold.badSince != null ? hold.badSince : now;
  const holding = good != null && now - badSince < DOCKER_BLIP_MS;
  return { source: snapshot, serverId, good, badSince, result: holding ? { ...snapshot, docker: good } : snapshot };
}

/** Docker 정보가 잠깐 비정상으로 와도 화면이 비워지지 않도록, 마지막 정상 목록을 몇 초 유지한 스냅샷을 돌려줍니다. */
export function useStableDocker(snapshot: AgentSnapshot | null, serverId: string | null): AgentSnapshot | null {
  const hold = useRef<DockerHold>(emptyHold);
  hold.current = holdDocker(hold.current, snapshot, serverId);
  return hold.current.result;
}
