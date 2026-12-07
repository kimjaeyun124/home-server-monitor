import { createContext, useCallback, useContext, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { eulReul, iGa } from "./korean";
import { isDesktop } from "./notify";

export type PowerAction = "reboot" | "shutdown";
export type PowerPhase = "sending" | "stopping" | "booting" | "off" | "reconnecting" | "done" | "overdue" | "failed";

/** 백엔드(Rust)가 소유한 재시동 · 종료 진행 상태. 모든 창이 같은 값을 봅니다. */
export interface PowerState {
  serverId: string;
  serverName: string;
  action: PowerAction;
  phase: PowerPhase;
  /** 실행한 `user@host · 명령` */
  command: string;
  startedAt: number;
  sentAt: number | null;
  stoppedAt: number | null;
  upAt: number | null;
  doneAt: number | null;
  /** 서버는 켜졌지만 에이전트가 끝내 응답하지 않았음 */
  agentMissing: boolean;
  error: { code: string; message: string } | null;
}

const message = (error: unknown) => typeof error === "string" ? error : error instanceof Error ? error.message : "전원 작업에 실패했습니다.";

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isDesktop()) throw new Error("서버 전원 제어는 Home Server Monitor 데스크톱 앱에서만 사용할 수 있습니다.");
  try { return await invoke<T>(command, args); }
  catch (error) { throw new Error(message(error)); }
}

export const startPower = (serverId: string, action: PowerAction) => call<void>("power_start", { serverId, action });
export const powerStatus = () => call<PowerState[]>("power_status");
export const dismissPower = (serverId: string) => call<void>("power_dismiss", { serverId });

/** 지켜보는 중인지(실패하거나 끝난 것은 아님) */
export const powerActive = (state: PowerState | null | undefined): boolean => !!state && state.phase !== "done" && state.phase !== "failed";

export const ACTION_NAME: Record<PowerAction, string> = { reboot: "재시동", shutdown: "전원 끄기" };

export interface PowerStep { label: string; status: "done" | "active" | "todo" | "failed"; at: number | null }

/** 디자인의 4단계(명령 전송 → 종료 확인 → 부팅 대기 → 다시 연결). 종료는 앞의 두 단계까지입니다. */
export function powerSteps(state: PowerState): PowerStep[] {
  const reboot = state.action === "reboot";
  const labels = reboot ? ["재시동 명령 전송", "서버 종료 확인", "부팅 대기", "다시 연결"] : ["종료 명령 전송", "서버 종료 확인"];
  const times = [state.sentAt, state.stoppedAt, state.upAt, state.doneAt];
  const stage = ({ sending: 0, stopping: 1, booting: 2, overdue: 2, off: 2, reconnecting: 3, done: 4, failed: -1 } as const)[state.phase];
  // 종료는 서버가 꺼진 상태에서 끝나므로 두 단계가 모두 끝난 것으로 봅니다.
  const reached = reboot ? stage : stage >= 2 || state.phase === "off" ? 2 : stage;
  const failedAt = state.phase === "failed" ? (state.sentAt == null ? 0 : state.stoppedAt == null ? 1 : labels.length - 1) : -1;
  return labels.map((label, index) => ({
    label,
    at: times[index] ?? null,
    status: failedAt === index ? "failed" : failedAt >= 0 && index > failedAt ? "todo" : index < reached || (state.phase === "failed" && index < failedAt) ? "done" : index === reached ? "active" : "todo",
  }));
}

/** 진행 중인 작업의 한 줄 제목(배너 · 패널 머리글) */
export function powerTitle(state: PowerState): string {
  const name = state.serverName;
  if (state.phase === "failed") return `${eulReul(name)} ${state.action === "reboot" ? "재시동" : "종료"}하지 못했습니다`;
  if (state.action === "reboot") return state.phase === "done" ? `${name} 재시동 완료` : `${name} 재시동 중`;
  return state.phase === "off" || state.phase === "reconnecting" || state.phase === "done" ? `${iGa(name)} 꺼졌습니다` : `${name} 종료 중`;
}

/** 메뉴 막대 라벨(숫자 대신 진행 상태 텍스트) */
export function powerBarText(state: PowerState): string {
  if (state.action === "reboot") return "재시동 중";
  return state.phase === "off" ? "꺼짐" : "종료 중";
}

/** 단계에 맞는 안내 문장 */
export function powerHint(state: PowerState): string {
  switch (state.phase) {
    case "sending": return "서버에 명령을 보내는 중입니다.";
    case "stopping": return "서버가 내려가기를 기다리는 중입니다.";
    case "booting": return "부팅을 기다리는 중입니다. 보통 1–2분 걸립니다. 5분 안에 다시 연결되지 않으면 알림으로 알려드립니다.";
    case "overdue": return "5분이 지났지만 아직 돌아오지 않았습니다. 서버 상태를 확인해 주세요. 계속 기다립니다.";
    case "off": return "서버를 다시 켜려면 서버의 전원 버튼을 직접 눌러야 합니다. 켜지면 자동으로 다시 연결합니다.";
    case "reconnecting": return "서버가 켜졌습니다. 에이전트가 응답하길 기다리는 중입니다.";
    case "done": return state.agentMissing ? "서버는 켜졌지만 에이전트가 아직 응답하지 않습니다. 에이전트 서비스를 확인해 주세요." : "다시 연결되었습니다.";
    case "failed": return state.error?.message ?? "알 수 없는 오류입니다.";
  }
}

/** 이 창이 아는 전원 작업 상태. 서버 id별로 하나씩이며, 끝나면 백엔드가 지웁니다. */
export function usePower(): { states: Record<string, PowerState>; dismiss: (serverId: string) => void } {
  const [states, setStates] = useState<Record<string, PowerState>>({});
  useEffect(() => {
    if (!isDesktop()) return;
    let cancelled = false;
    const off: Array<() => void> = [];
    void powerStatus().then((list) => { if (!cancelled) setStates(Object.fromEntries(list.map((item) => [item.serverId, item]))); }).catch(() => undefined);
    void listen<PowerState>("power-state", (event) => setStates((current) => ({ ...current, [event.payload.serverId]: event.payload }))).then((fn) => { if (cancelled) fn(); else off.push(fn); });
    void listen<string>("power-cleared", (event) => setStates((current) => { const next = { ...current }; delete next[event.payload]; return next; })).then((fn) => { if (cancelled) fn(); else off.push(fn); });
    return () => { cancelled = true; off.forEach((fn) => fn()); };
  }, []);
  const dismiss = useCallback((serverId: string) => {
    setStates((current) => { const next = { ...current }; delete next[serverId]; return next; });
    void dismissPower(serverId).catch(() => undefined);
  }, []);
  return { states, dismiss };
}

/** 현재 서버의 전원 작업 상태(없으면 null). 연결 끊김 배너 자리에 진행 상태를 보여 주는 데 씁니다. */
export const PowerContext = createContext<{ state: PowerState | null; dismiss: () => void }>({ state: null, dismiss: () => undefined });
export const useServerPower = () => useContext(PowerContext);
