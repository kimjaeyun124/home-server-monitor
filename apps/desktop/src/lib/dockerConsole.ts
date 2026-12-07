import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { isDesktop } from "./notify";

/**
 * Docker 명령 입력줄: Docker 화면 아래 한 줄에 `docker` 명령을 입력하면 SSH로 서버에서 실행하고 출력을 실시간으로 보여 줍니다.
 * 접속 대상은 백엔드(Rust `docker_console.rs`)가 저장된 설정에서 읽고, 명령의 읽기 · 변경 · 위험 · 막힘 분류와 확인 절차도 백엔드가 다시 판정합니다.
 * 여기서는 그 결과를 보여 주고(`checkCommand`), 출력을 줄 단위로 모으고, 자동 완성 · 기록을 맡습니다.
 */

export type ConsoleLevel = "read" | "change" | "destructive" | "blocked";

export interface ConsoleCheck {
  /** 실행할 수 있는 명령인지(막힘이 아님) */
  ok: boolean;
  level: ConsoleLevel;
  /** 해석한 인자(맨 앞 `docker` 제외) */
  args: string[];
  /** 서버에 보낼 명령을 알아보기 쉽게 정리한 것 */
  display: string;
  message: string | null;
}

/** 위험한 명령은 확인과 함께 이 낱말을 입력해야 합니다(백엔드도 같은 낱말을 요구합니다). */
export const CONFIRM_WORD = "실행";

const messageOf = (error: unknown, fallback: string) => typeof error === "string" ? error : error instanceof Error ? error.message : fallback;

/** 입력한 명령을 분류만 합니다(서버에 아무것도 보내지 않습니다). */
export async function checkCommand(command: string): Promise<ConsoleCheck> {
  if (!isDesktop()) return { ok: false, level: "blocked", args: [], display: "", message: "Docker 명령 보내기는 데스크톱 앱에서만 쓸 수 있습니다." };
  try { return await invoke<ConsoleCheck>("docker_console_check", { command }); }
  catch (error) { return { ok: false, level: "blocked", args: [], display: "", message: messageOf(error, "명령을 확인하지 못했습니다.") }; }
}

// ── 출력(줄 단위) ───────────────────────────────────────────────────────────

export type OutStream = "stdout" | "stderr";
export interface OutLine { text: string; stream: OutStream }
/** 줄 수 · 한 줄 길이 상한(넘으면 오래된 줄부터 버립니다) */
export const MAX_LINES = 5000;
export const MAX_LINE_CHARS = 10_000;

export interface OutBuffer {
  lines: OutLine[];
  /** 상한 때문에 앞에서 버린 줄 수 */
  dropped: number;
  /** 덩어리가 `\r`로 끝나 다음 덩어리를 봐야 `\r\n`인지 알 수 있는 상태 */
  cr: boolean;
}

export const emptyBuffer = (): OutBuffer => ({ lines: [{ text: "", stream: "stdout" }], dropped: 0, cr: false });

/**
 * 출력 덩어리를 줄 단위로 이어 붙입니다(`buffer`를 직접 고칩니다).
 * 줄바꿈(`\n`, `\r\n`)은 새 줄, 단독 `\r`은 그 줄을 처음부터 다시 쓰기(진행 표시), `\f`(백엔드가 화면 지우기를 알리는 표시)는 지금까지의 출력 지우기입니다.
 */
export function appendOutput(buffer: OutBuffer, stream: OutStream, raw: string): void {
  let text = raw;
  if (buffer.cr) { buffer.cr = false; text = `\r${text}`; }
  text = text.replace(/\r\n/g, "\n");
  if (text.endsWith("\r")) { buffer.cr = true; text = text.slice(0, -1); }
  for (const part of text.split(/([\n\r\f])/)) {
    if (part === "") continue;
    if (part === "\n") { buffer.lines.push({ text: "", stream: "stdout" }); continue; }
    if (part === "\f") { buffer.lines = [{ text: "", stream: "stdout" }]; buffer.dropped = 0; continue; }
    const last = buffer.lines[buffer.lines.length - 1];
    if (part === "\r") { last.text = ""; continue; }
    if (last.text === "" || stream === "stderr") last.stream = stream;
    last.text += part;
    if (last.text.length > MAX_LINE_CHARS) last.text = `${last.text.slice(0, MAX_LINE_CHARS)} …(잘림)`;
  }
  if (buffer.lines.length > MAX_LINES) {
    const extra = buffer.lines.length - MAX_LINES;
    buffer.lines.splice(0, extra);
    buffer.dropped += extra;
  }
}

export interface VisibleOutput { lines: OutLine[]; /** 필터나 표시 개수 제한 때문에 보이지 않는 줄 수 */ hidden: number; total: number }

/** 화면에 그릴 줄: 필터에 맞는 줄 중 마지막 `limit`개(끝의 빈 줄은 뺍니다) */
export function visibleLines(buffer: OutBuffer, filter: string, limit: number): VisibleOutput {
  const needle = filter.trim().toLowerCase();
  let lines = buffer.lines;
  if (lines.length > 1 && lines[lines.length - 1].text === "") lines = lines.slice(0, -1);
  const total = lines.length === 1 && lines[0].text === "" ? 0 : lines.length;
  if (total === 0) return { lines: [], hidden: 0, total: 0 };
  if (needle) lines = lines.filter((line) => line.text.toLowerCase().includes(needle));
  const hidden = Math.max(0, lines.length - limit);
  return { lines: hidden ? lines.slice(hidden) : lines, hidden, total };
}

/** 복사용 전체 텍스트 */
export const bufferText = (buffer: OutBuffer): string => {
  const lines = buffer.lines.length > 1 && buffer.lines[buffer.lines.length - 1].text === "" ? buffer.lines.slice(0, -1) : buffer.lines;
  return lines.map((line) => line.text).join("\n");
};

// ── 실행 상태(앱이 떠 있는 동안 서버별로 보관합니다) ────────────────────────────

export type RunStatus = "running" | "done" | "failed" | "canceled" | "blocked";

export interface ConsoleRun {
  id: string;
  command: string;
  /** 서버에 보낸 명령을 정리한 것(백엔드가 알려 줍니다) */
  display: string;
  level: ConsoleLevel | null;
  status: RunStatus;
  exitCode: number | null;
  durationMs: number;
  startedAt: number;
  /** 중지를 눌렀고 끝나기를 기다리는 중 */
  stopping: boolean;
  /** ssh · docker 접근 오류를 풀어 쓴 안내, 시간 · 출력 한도 안내 */
  note: string | null;
  truncated: boolean;
  timedOut: boolean;
  buffer: OutBuffer;
  /** 화면이 다시 그릴 때를 알리는 값(buffer는 제자리에서 고쳐지므로) */
  version: number;
}

export interface ConsoleState {
  run: ConsoleRun | null;
  /** 최근에 실행한 명령(새것이 뒤). 메모리에만 두고 디스크에는 저장하지 않습니다(명령에 비밀 값이 들어갈 수 있습니다). */
  history: string[];
}

const EMPTY: ConsoleState = { run: null, history: [] };
const HISTORY_LIMIT = 50;
const NOTIFY_MS = 80;
const STOP_GRACE_MS = 6000;

interface OutputEvent { id: string; stream: OutStream; text: string }
interface DoneEvent { id: string; exitCode: number | null; durationMs: number; canceled: boolean; timedOut: boolean; truncated: boolean; note: string | null }
interface RunStarted { id: string; level: ConsoleLevel; display: string }

export interface RunOptions { confirmed?: boolean; typed?: string }

let counter = 0;
const newRunId = () => `c${Math.floor(Date.now()).toString(36)}${(counter += 1).toString(36)}`;

class ConsoleStore {
  private states = new Map<string, ConsoleState>();
  private owners = new Map<string, string>();
  private listeners = new Set<() => void>();
  private ready: Promise<void> | null = null;
  private unlisten: UnlistenFn[] = [];
  private timer = 0;

  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };

  state = (serverId: string): ConsoleState => this.states.get(serverId) ?? EMPTY;

  private emit() { window.clearTimeout(this.timer); this.timer = 0; this.listeners.forEach((listener) => listener()); }
  private emitSoon() { if (!this.timer) this.timer = window.setTimeout(() => this.emit(), NOTIFY_MS); }

  private put(serverId: string, change: Partial<ConsoleState>) { this.states.set(serverId, { ...this.state(serverId), ...change }); }

  private patchRun(serverId: string, change: Partial<ConsoleRun>, soon = false) {
    const run = this.state(serverId).run;
    if (!run) return;
    this.put(serverId, { run: { ...run, ...change, version: run.version + 1 } });
    if (soon) this.emitSoon(); else this.emit();
  }

  private ensureListeners(): Promise<void> {
    this.ready ??= (async () => {
      this.unlisten.push(await listen<OutputEvent>("docker-console-output", (event) => this.onOutput(event.payload)));
      this.unlisten.push(await listen<DoneEvent>("docker-console-done", (event) => this.onDone(event.payload)));
    })().catch((error) => { this.ready = null; throw error; });
    return this.ready;
  }

  private onOutput({ id, stream, text }: OutputEvent) {
    const serverId = this.owners.get(id);
    const run = serverId ? this.state(serverId).run : null;
    if (!serverId || !run || run.id !== id) return;
    appendOutput(run.buffer, stream, text);
    this.patchRun(serverId, {}, true);
  }

  private onDone(event: DoneEvent) {
    const serverId = this.owners.get(event.id);
    const run = serverId ? this.state(serverId).run : null;
    if (!serverId || !run || run.id !== event.id) return;
    this.owners.delete(event.id);
    const failed = !event.canceled && (event.timedOut || event.truncated || (event.exitCode != null && event.exitCode !== 0) || event.exitCode == null);
    this.patchRun(serverId, { status: event.canceled ? "canceled" : failed ? "failed" : "done", exitCode: event.exitCode, durationMs: event.durationMs, note: event.note, truncated: event.truncated, timedOut: event.timedOut, stopping: false });
  }

  /** 명령을 서버로 보냅니다. 백엔드가 분류 · 확인 절차를 다시 확인하고, 통과하지 못하면 "차단"으로 표시합니다. */
  async run(serverId: string, command: string, options: RunOptions = {}): Promise<void> {
    const value = command.trim();
    if (!value) return;
    const current = this.state(serverId).run;
    if (current?.status === "running") return;
    const id = newRunId();
    const run: ConsoleRun = { id, command: value, display: "", level: null, status: "running", exitCode: null, durationMs: 0, startedAt: Date.now(), stopping: false, note: null, truncated: false, timedOut: false, buffer: emptyBuffer(), version: 0 };
    this.owners.set(id, serverId);
    this.put(serverId, { run });
    this.emit();
    try {
      await this.ensureListeners();
      const started = await invoke<RunStarted>("docker_console_run", { serverId, request: { id, command: value, confirmed: options.confirmed === true, typed: options.typed ?? null } });
      const history = this.state(serverId).history.filter((item) => item !== value).concat(value).slice(-HISTORY_LIMIT);
      this.put(serverId, { history });
      this.patchRun(serverId, { display: started.display, level: started.level });
    } catch (error) {
      this.owners.delete(id);
      this.reject(serverId, value, messageOf(error, "명령을 보내지 못했습니다."), id);
    }
  }

  /** 보내지 않은 명령(막힘 · 거절)을 출력 패널에 이유와 함께 보여 줍니다. */
  reject(serverId: string, command: string, message: string, id = newRunId()) {
    const buffer = emptyBuffer();
    appendOutput(buffer, "stderr", message);
    this.put(serverId, {
      run: { id, command, display: "", level: null, status: "blocked", exitCode: null, durationMs: 0, startedAt: Date.now(), stopping: false, note: null, truncated: false, timedOut: false, buffer, version: 0 },
    });
    this.emit();
  }

  /** 중지: ssh를 끊습니다(서버 쪽 감시 스크립트가 docker를 끝냅니다). 끝났다는 알림이 오지 않아도 잠시 뒤 중지됨으로 표시합니다. */
  cancel(serverId: string) {
    const run = this.state(serverId).run;
    if (!run || run.status !== "running" || run.stopping) return;
    this.patchRun(serverId, { stopping: true });
    void invoke("docker_console_cancel", { id: run.id }).catch(() => false);
    window.setTimeout(() => {
      const now = this.state(serverId).run;
      if (now && now.id === run.id && now.status === "running") { this.owners.delete(run.id); this.patchRun(serverId, { status: "canceled", stopping: false, durationMs: Date.now() - run.startedAt }); }
    }, STOP_GRACE_MS);
  }

  /** 서버 하나의 실행 중인 명령을 중지합니다(Docker 화면을 떠날 때). */
  stopRunning(serverId: string) { this.cancel(serverId); }

  clear(serverId: string) {
    this.cancel(serverId);
    this.put(serverId, { run: null });
    this.emit();
  }
}

export const consoleStore = new ConsoleStore();

// ── 입력 도우미 ─────────────────────────────────────────────────────────────

/** 단어 하나를 입력줄에 넣을 형태로: 안전한 글자만 있으면 그대로, 아니면 작은따옴표로 감쌉니다. */
export const quoteWord = (word: string): string => /^[A-Za-z0-9_@%+=:,./~-]+$/.test(word) ? word : `'${word.replace(/'/g, "'\\''")}'`;

/** 컨테이너 로그 보기: 최근 200줄 */
export const logsCommand = (name: string): string => `logs --tail 200 ${quoteWord(name)}`;

const TOP_COMMANDS = ["ps", "images", "logs", "stats", "inspect", "top", "port", "diff", "history", "info", "version", "events", "restart", "start", "stop", "pause", "unpause", "kill", "rename", "exec", "run", "rm", "rmi", "pull", "push", "tag", "build", "cp", "create", "commit", "save", "load", "export", "import", "search", "system", "container", "image", "volume", "network", "compose", "context"];
const GROUP_VERBS: Record<string, string[]> = {
  container: ["ls", "inspect", "logs", "rm", "start", "stop", "restart", "kill", "pause", "unpause", "top", "stats", "port", "diff", "exec", "prune"],
  image: ["ls", "rm", "pull", "prune", "inspect", "history", "tag"],
  volume: ["ls", "rm", "create", "inspect", "prune"],
  network: ["ls", "rm", "create", "inspect", "prune", "connect", "disconnect"],
  system: ["df", "info", "prune", "events"],
  compose: ["ps", "up", "down", "logs", "restart", "stop", "start", "pull", "config", "ls", "top"],
  context: ["ls", "inspect", "show", "use"],
};
const TAKES_CONTAINER = new Set(["logs", "restart", "stop", "start", "kill", "pause", "unpause", "inspect", "top", "stats", "port", "diff", "rm", "exec", "rename", "update", "wait", "cp", "commit", "export"]);
const TAKES_IMAGE = new Set(["rmi", "history", "run", "pull", "push", "tag", "save", "create"]);

export interface Completion {
  /** 입력창에 이미 있는 앞부분(공백 포함 없이) */
  base: string;
  candidates: string[];
  /** 한 번 눌렀을 때 입력창에 넣을 값: 후보가 하나면 완성형, 여럿이면 공통 앞부분 */
  value: string;
}

function commonPrefix(words: string[]): string {
  let prefix = words[0] ?? "";
  for (const word of words.slice(1)) { let index = 0; while (index < prefix.length && index < word.length && prefix[index].toLowerCase() === word[index].toLowerCase()) index += 1; prefix = prefix.slice(0, index); }
  return prefix;
}

/** Tab 자동 완성: 하위 명령 → (그룹이면 동작) → 컨테이너 · 이미지 이름. 따옴표가 들어 있거나 옵션(`-`로 시작)을 입력하는 중이면 하지 않습니다. */
export function complete(input: string, names: { containers: string[]; images: string[] }): Completion | null {
  if (/['"\\]/.test(input) || input.trim() === "") return null;
  const trailing = /\s$/.test(input);
  const tokens = input.trim().split(/\s+/);
  if (tokens[0] === "docker") tokens.shift();
  const typing = trailing ? "" : (tokens.pop() ?? "");
  const head = tokens;
  if (typing.startsWith("-")) return null;
  let pool: string[] = [];
  if (head.length === 0) pool = TOP_COMMANDS;
  else if (head.length === 1 && GROUP_VERBS[head[0]]) pool = GROUP_VERBS[head[0]];
  else {
    const verb = GROUP_VERBS[head[0]] ? head[1] : head[0];
    const group = GROUP_VERBS[head[0]] ? head[0] : "";
    if (group === "image" ? ["rm", "inspect", "history", "tag", "pull"].includes(verb) : TAKES_IMAGE.has(verb)) pool = names.images;
    else if (TAKES_CONTAINER.has(verb) && group !== "image") pool = names.containers;
  }
  const lower = typing.toLowerCase();
  const unique = Array.from(new Set(pool)).sort((a, b) => a.localeCompare(b));
  let candidates = unique.filter((word) => word.toLowerCase().startsWith(lower));
  if (candidates.length === 0 && typing.length >= 2 && head.length > 0) candidates = unique.filter((word) => word.toLowerCase().includes(lower));
  if (candidates.length === 0) return null;
  const base = head.join(" ");
  const join = (word: string) => (base ? `${base} ${word}` : word);
  if (candidates.length === 1) return { base, candidates, value: `${join(candidates[0])} ` };
  const prefix = commonPrefix(candidates);
  return { base, candidates: candidates.slice(0, 12), value: join(prefix.length > typing.length ? prefix : typing) };
}
