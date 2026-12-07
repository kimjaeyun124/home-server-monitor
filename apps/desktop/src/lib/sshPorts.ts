import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { AgentSnapshot, ContainerPort, ServerProfile } from "../types";
import { isDesktop } from "./notify";

/** SSH(`docker ps`)로 읽어 온 컨테이너 한 개의 포트 */
export interface SshPortRow { id: string; networkMode: string | null; ports: ContainerPort[] }

const message = (error: unknown) => typeof error === "string" ? error : error instanceof Error ? error.message : "포트를 가져오지 못했습니다.";

/** 서버에 SSH로 접속해 컨테이너별 포트를 읽어 옵니다(읽기 전용 `docker ps`). 접속 대상은 백엔드가 저장된 설정에서 읽습니다. */
export async function fetchSshPorts(serverId: string): Promise<SshPortRow[]> {
  if (!isDesktop()) throw new Error("SSH 포트 조회는 데스크톱 앱에서만 사용할 수 있습니다.");
  try { return await invoke<SshPortRow[]>("docker_ports_via_ssh", { serverId }); }
  catch (error) { throw new Error(message(error)); }
}

const sameContainer = (id: string, other: string) => id === other || (id.length >= 12 && other.length >= 12 && (id.startsWith(other) || other.startsWith(id)));

/** 에이전트가 포트를 보내지 않은 컨테이너에 SSH로 읽은 포트를 채웁니다. 에이전트가 보낸 값은 그대로 둡니다. */
export function withSshPorts(snapshot: AgentSnapshot | null, rows: SshPortRow[] | null): AgentSnapshot | null {
  if (!snapshot || !rows || !snapshot.docker.containers.some((container) => container.ports === undefined)) return snapshot;
  return {
    ...snapshot,
    docker: {
      ...snapshot.docker,
      containers: snapshot.docker.containers.map((container) => {
        if (container.ports !== undefined) return container;
        const row = rows.find((candidate) => sameContainer(container.id, candidate.id));
        return row ? { ...container, ports: row.ports, networkMode: container.networkMode ?? row.networkMode } : container;
      }),
    },
  };
}

/** 포트 정보를 어디서 얻는지: 에이전트가 보내거나, 구버전 에이전트라면 사용자가 켠 SSH 조회 */
export interface PortSource {
  /** 이 서버의 에이전트가 포트를 보내지 않는 구버전인지(컨테이너가 있고 `ports` 필드가 없음) */
  agentMissing: boolean;
  /** 이 서버에 SSH 사용자가 설정되어 있는지 */
  canUseSsh: boolean;
  /** 이 서버에서 SSH 포트 조회를 켰는지 */
  enabled: boolean;
  state: "idle" | "loading" | "ready" | "error";
  error: string | null;
  updatedAt: number | null;
  /** 처음 한 번 눌러 켭니다(서버 설정에 기억해 다음부터는 자동). */
  enable: () => void;
  refresh: () => void;
}

/** 실패한 뒤 자동으로 다시 시도하기까지 기다리는 시간(수동 새로고침은 바로). 인증 실패가 반복되어 서버 로그를 어지럽히지 않게 합니다. */
const RETRY_AFTER_MS = 15 * 60 * 1000;

interface Options {
  profile: ServerProfile | null;
  snapshot: AgentSnapshot | null;
  /** Docker 화면을 보고 있을 때만 접속합니다(보지 않는 동안에는 서버에 접속하지 않습니다). */
  active: boolean;
  onEnable: () => void;
}

/**
 * 구버전 에이전트(포트를 보내지 않음)를 쓰는 서버의 컨테이너 포트를 SSH로 가져옵니다.
 * - 사용자가 한 번 켠 서버에서만, Docker 화면을 보는 동안에만 접속합니다.
 * - 컨테이너 목록(ID 집합)이 바뀔 때만 다시 가져옵니다(포트는 컨테이너를 새로 만들 때만 바뀝니다). 실패하면 15분간 자동 재시도를 쉽니다.
 */
export function useSshPorts({ profile, snapshot, active, onEnable }: Options): { rows: SshPortRow[] | null; source: PortSource } {
  const [rows, setRows] = useState<SshPortRow[] | null>(null);
  const [state, setState] = useState<PortSource["state"]>("idle");
  const [error, setError] = useState<string | null>(null);
  const [updatedAt, setUpdatedAt] = useState<number | null>(null);
  const [nonce, setNonce] = useState(0);
  const fetchedKey = useRef<string | null>(null);
  const inflight = useRef(false);
  const retryAt = useRef(0);

  const serverId = profile?.id ?? null;
  const containers = snapshot?.docker.available ? snapshot.docker.containers : [];
  const agentMissing = containers.length > 0 && containers.some((container) => container.ports === undefined);
  const canUseSsh = !!profile?.sshUser?.trim() && isDesktop();
  const enabled = profile?.sshPorts === true;
  const idKey = useMemo(() => containers.map((container) => container.id).sort().join(","), [containers]);

  // 서버를 바꾸면 이전 서버의 값을 버립니다.
  useEffect(() => { setRows(null); setState("idle"); setError(null); setUpdatedAt(null); fetchedKey.current = null; retryAt.current = 0; }, [serverId]);

  useEffect(() => {
    if (!serverId || !active || !agentMissing || !canUseSsh || !enabled || inflight.current) return;
    if (fetchedKey.current === idKey || Date.now() < retryAt.current) return;
    inflight.current = true;
    setState((current) => current === "ready" ? current : "loading");
    const requested = idKey;
    void fetchSshPorts(serverId).then((result) => {
      setRows(result); setError(null); setState("ready"); setUpdatedAt(Date.now()); fetchedKey.current = requested; retryAt.current = 0;
    }).catch((cause) => {
      setError(cause instanceof Error ? cause.message : "포트를 가져오지 못했습니다."); setState("error"); fetchedKey.current = requested; retryAt.current = Date.now() + RETRY_AFTER_MS;
    }).finally(() => { inflight.current = false; setNonce((value) => value + 1); });
  }, [serverId, active, agentMissing, canUseSsh, enabled, idKey, nonce]);

  const refresh = useCallback(() => { fetchedKey.current = null; retryAt.current = 0; setNonce((value) => value + 1); }, []);
  const enable = useCallback(() => { onEnable(); refresh(); }, [onEnable, refresh]);

  return { rows, source: { agentMissing, canUseSsh, enabled, state, error, updatedAt, enable, refresh } };
}
