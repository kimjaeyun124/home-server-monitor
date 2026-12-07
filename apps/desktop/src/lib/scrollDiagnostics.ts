import { invoke } from "@tauri-apps/api/core";
import { isDesktop } from "./notify";

/**
 * 스크롤이 튀거나 화면이 밀린 일의 기록. 숫자와 요소 이름만 담고(서버 주소 · 이름 · 값은 담지 않습니다),
 * 데스크톱 앱에서는 ~/Library/Logs/Home Server Monitor/scroll.log 에 덧붙입니다. 평소에는 거의 아무것도 기록되지 않습니다.
 * 브라우저에서는 window.__scrollLog 에만 쌓입니다(시험용).
 */
export type ScrollEvent = { kind: "jump" | "shift" | "drop" | "collapse" | "restore" | "revert" | "giveup" } & Record<string, string | number | boolean | null | undefined>;

declare global { interface Window { __scrollLog?: string[] } }

const FLUSH_MS = 4000;
const MAX_PER_MINUTE = 60;
const KEEP = 200;

const pending: string[] = [];
let timer = 0;
let windowStart = 0;
let inWindow = 0;
let dropped = 0;

function flush() {
  timer = 0;
  if (!pending.length) return;
  const lines = pending.splice(0, 100);
  if (!isDesktop()) return;
  void invoke("append_diagnostics", { name: "scroll", lines }).catch(() => undefined);
  if (pending.length) timer = window.setTimeout(flush, FLUSH_MS);
}

export function recordScroll(event: ScrollEvent): void {
  const now = Date.now();
  if (now - windowStart > 60_000) {
    windowStart = now; inWindow = 0;
    if (dropped) { pending.push(`${new Date(now).toISOString()} {"kind":"dropped","count":${dropped}}`); dropped = 0; }
  }
  if (inWindow >= MAX_PER_MINUTE) { dropped += 1; return; }
  inWindow += 1;
  const line = `${new Date(now).toISOString()} ${JSON.stringify(event)}`;
  const log = (window.__scrollLog ??= []);
  log.push(line);
  if (log.length > KEEP) log.splice(0, log.length - KEEP);
  pending.push(line);
  if (!timer) timer = window.setTimeout(flush, FLUSH_MS);
}
