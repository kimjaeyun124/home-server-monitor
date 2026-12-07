import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { isDesktop } from "./notify";

/** 한 서버에 열 수 있는 터미널 수(디자인 명세) */
export const MAX_TERMINALS_PER_SERVER = 8;

/** 백엔드(Rust)가 소유한 SSH 세션 한 개 */
export interface TerminalSession {
  id: number;
  serverId: string;
  /** 컨테이너 셸이면 그 컨테이너, 서버(호스트) 셸이면 null */
  containerId: string | null;
  containerName: string | null;
  login: string;
  host: string;
  port: number;
  /** 지금 출력을 받는 창의 라벨 */
  owner: string;
  /** 끝난 세션이면 종료 코드 */
  exitCode: number | null;
}

export interface TerminalRequest {
  serverId: string;
  containerId?: string;
  containerName?: string;
  cols: number;
  rows: number;
}

const message = (error: unknown) => typeof error === "string" ? error : error instanceof Error ? error.message : "터미널 작업에 실패했습니다.";

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isDesktop()) throw new Error("터미널은 Home Server Monitor 데스크톱 앱에서만 사용할 수 있습니다.");
  try { return await invoke<T>(command, args); }
  catch (error) { throw new Error(message(error)); }
}

export const openTerminal = (request: TerminalRequest) => call<TerminalSession>("terminal_open", { request });
export const writeTerminal = (id: number, data: string) => call<void>("terminal_write", { id, data });
export const resizeTerminal = (id: number, cols: number, rows: number) => call<void>("terminal_resize", { id, cols, rows });
export const closeTerminal = (id: number) => call<void>("terminal_close", { id });
export const listTerminals = (serverId?: string) => call<TerminalSession[]>("terminal_list", { serverId: serverId ?? null });

/** 설정에서 고를 수 있는 외부 터미널 앱과 설치 여부 */
export interface TerminalApp { id: string; name: string; installed: boolean }
export const listTerminalApps = () => call<TerminalApp[]>("terminal_apps");
/** 설정에서 고른 외부 터미널 앱의 새 창에서 서버 · 컨테이너 셸을 엽니다. 쓴 앱의 이름을 돌려줍니다. */
export const openExternalTerminal = (serverId: string, container?: { id: string; name: string }) => call<string>("open_terminal_app", { request: { serverId, containerId: container?.id ?? null, containerName: container?.name ?? null } });
export const detachTerminals = (serverId: string, activeId?: number | null) => call<void>("terminal_detach", { serverId, activeId: activeId ?? null });
export const returnTerminals = (serverId: string) => call<void>("terminal_return", { serverId });

export interface Attached { replay: Uint8Array; exitCode: number | null }

export function decodeBase64(data: string): Uint8Array {
  const binary = atob(data);
  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
  return bytes;
}

/** 이 창을 세션의 출력 수신 창으로 삼고 지금까지의 최근 출력을 받습니다. */
export async function attachTerminal(id: number): Promise<Attached> {
  const result = await call<{ replay: string; exitCode: number | null }>("terminal_attach", { id });
  return { replay: decodeBase64(result.replay), exitCode: result.exitCode };
}

type OutputHandler = (bytes: Uint8Array) => void;
type ExitHandler = (code: number) => void;
const outputs = new Map<number, OutputHandler>();
const exits = new Map<number, ExitHandler>();
let listening: Promise<void> | null = null;

/** 창마다 이벤트 수신기를 한 번만 두고 세션 id로 나눠 전달합니다. */
function ensureListeners(): Promise<void> {
  listening ??= (async () => {
    await listen<{ id: number; data: string }>("terminal-output", (event) => outputs.get(event.payload.id)?.(decodeBase64(event.payload.data)));
    await listen<{ id: number; code: number }>("terminal-exit", (event) => exits.get(event.payload.id)?.(event.payload.code));
  })().catch((error) => { listening = null; throw error; });
  return listening;
}

/**
 * 세션 출력을 구독합니다. 구독을 먼저 걸고 `attachTerminal`로 지난 출력을 받은 뒤 그 다음 출력을 이어 쓰므로 빠지거나 겹치는 부분이 없습니다.
 * 돌려주는 함수는 구독을 해제합니다.
 */
export async function subscribeTerminal(id: number, onOutput: OutputHandler, onExit: ExitHandler): Promise<() => void> {
  await ensureListeners();
  outputs.set(id, onOutput);
  exits.set(id, onExit);
  return () => {
    if (outputs.get(id) === onOutput) outputs.delete(id);
    if (exits.get(id) === onExit) exits.delete(id);
  };
}

/** 세션 목록이 바뀔 때마다(열림 · 닫힘 · 종료 · 창 이동) 바뀐 서버 id와 함께 호출됩니다. */
export async function onTerminalsChanged(handler: (serverId: string) => void): Promise<() => void> {
  if (!isDesktop()) return () => undefined;
  return listen<string>("terminal-changed", (event) => handler(event.payload));
}

/** 분리한 창에서 패널로 되돌렸을 때(메인 창에서 패널을 다시 엽니다). */
export async function onTerminalsReturned(handler: (serverId: string) => void): Promise<() => void> {
  if (!isDesktop()) return () => undefined;
  return listen<string>("terminal-returned", (event) => handler(event.payload));
}

/** 탭 이름: 서버 셸은 `사용자@호스트`, 컨테이너 셸은 `shell · 컨테이너`. 같은 이름이 또 있으면 (2), (3)을 붙입니다. */
export function tabLabels(sessions: TerminalSession[], hostLabel: string): Map<number, string> {
  const seen = new Map<string, number>();
  const labels = new Map<number, string>();
  for (const session of sessions) {
    const base = session.containerName ? `shell · ${session.containerName}` : `${session.login.split("@")[0]}@${hostLabel}`;
    const count = (seen.get(base) ?? 0) + 1;
    seen.set(base, count);
    labels.set(session.id, count > 1 ? `${base} (${count})` : base);
  }
  return labels;
}

/** 탭 이름에 쓰는 호스트 표기(서버 이름을 소문자로, 공백은 `-`) */
export const hostLabelFor = (serverName: string) => serverName.trim().toLowerCase().replace(/\s+/g, "-") || "server";
