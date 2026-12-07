import type { ContainerMetrics } from "../types";

const NBSP = " ";

/** 메모리·전송 속도는 1024 기준(macOS 활동 상태 보기와 같은 표기), 디스크 용량은 1000 기준(Finder와 같은 표기). */
export function splitBytes(value: number, base = 1024): { amount: number; unit: string } {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let amount = value;
  let index = 0;
  while (amount >= base && index < units.length - 1) { amount /= base; index += 1; }
  return { amount, unit: units[index] };
}

function trimmed(amount: number, digits: number): string {
  const text = amount.toFixed(digits);
  return digits > 0 ? text.replace(/\.0+$/, "") : text;
}

/** 9.9 GB · 420 MB 처럼 값 하나를 한 줄로 */
export function formatMemory(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const { amount, unit } = splitBytes(value);
  return `${unit === "B" || unit === "KB" || unit === "MB" ? Math.round(amount) : amount.toFixed(1)} ${unit}`;
}

/** 호스트 총 메모리처럼 딱 떨어지는 값은 16 GB 로 표기 */
export function formatMemoryTotal(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const { amount, unit } = splitBytes(value);
  return unit === "GB" || unit === "TB" ? `${trimmed(amount, 1)} ${unit}` : formatMemory(value);
}

/** 디스크 용량: 412 GB · 1.72 TB · 1 TB */
export function formatDisk(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const { amount, unit } = splitBytes(value, 1000);
  const digits = unit === "TB" ? 2 : unit === "GB" ? (amount < 10 ? 1 : 0) : 0;
  return `${trimmed(amount, digits)} ${unit}`;
}

export function formatRate(value: number | null | undefined): { amount: string; unit: string } {
  if (value == null || !Number.isFinite(value)) return { amount: "—", unit: "" };
  const { amount, unit } = splitBytes(Math.max(0, value));
  return { amount: unit === "B" || unit === "KB" ? Math.round(amount).toString() : amount.toFixed(1), unit: `${unit}/s` };
}

export function formatRateText(value: number | null | undefined): string {
  const { amount, unit } = formatRate(value);
  return unit ? `${amount} ${unit}` : amount;
}

/** MB/s 단위 숫자 한 칸(표 셀용): 0 → 0, 0.02 → 0.02, 2.4 → 2.4, 12 → 12 */
export function formatMegabytes(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "—";
  const mb = value / 1048576;
  if (mb === 0) return "0";
  if (mb < 0.1) return mb.toFixed(2).replace(/0+$/, "").replace(/\.$/, "");
  return mb >= 10 ? Math.round(mb).toString() : mb.toFixed(1);
}

export function formatPercentValue(value: number | null | undefined, digits = 0): string {
  return value == null || !Number.isFinite(value) ? "—" : `${value.toFixed(digits)}%`;
}

export function formatDuration(seconds: number | null | undefined): string {
  if (seconds == null || !Number.isFinite(seconds)) return "—";
  const total = Math.max(0, Math.floor(seconds));
  const days = Math.floor(total / 86_400), hours = Math.floor((total % 86_400) / 3_600), minutes = Math.floor((total % 3_600) / 60);
  if (days > 0) return hours > 0 ? `${days}일 ${hours}시간` : `${days}일`;
  if (hours > 0) return minutes > 0 ? `${hours}시간 ${minutes}분` : `${hours}시간`;
  if (minutes > 0) return `${minutes}분`;
  return `${total}초`;
}

/** "3시간 10분" 처럼 기록 길이를 말할 때 */
export function formatSpan(milliseconds: number): string {
  const minutes = Math.max(1, Math.round(milliseconds / 60_000));
  const hours = Math.floor(minutes / 60), rest = minutes % 60;
  if (hours >= 24) { const days = Math.floor(hours / 24); return hours % 24 ? `${days}일 ${hours % 24}시간` : `${days}일`; }
  if (hours > 0) return rest ? `${hours}시간 ${rest}분` : `${hours}시간`;
  return `${minutes}분`;
}

export function formatAgo(milliseconds: number): string {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 5) return "방금";
  if (seconds < 60) return `${seconds}초 전`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}분 전`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours}시간 전`;
  return `${Math.floor(hours / 24)}일 전`;
}

export function formatClock(value: string | number | Date | null | undefined): string {
  if (value == null) return "—";
  const date = value instanceof Date ? value : new Date(value);
  if (!Number.isFinite(date.getTime())) return "—";
  return [date.getHours(), date.getMinutes(), date.getSeconds()].map((part) => String(part).padStart(2, "0")).join(":");
}

/** 오늘이면 시각만, 아니면 날짜와 시각: `14:02:10` · `11월 24일 14:02` */
export function formatWhen(value: number, now: number = Date.now()): string {
  const date = new Date(value);
  if (!Number.isFinite(date.getTime())) return "—";
  const today = new Date(now);
  if (date.getFullYear() === today.getFullYear() && date.getMonth() === today.getMonth() && date.getDate() === today.getDate()) return formatClock(date);
  const clock = [date.getHours(), date.getMinutes()].map((part) => String(part).padStart(2, "0")).join(":");
  return `${date.getMonth() + 1}월 ${date.getDate()}일 ${clock}`;
}

export function formatDateTime(value: string | null | undefined): string {
  if (!value) return "—";
  const date = new Date(value);
  if (!Number.isFinite(date.getTime()) || date.getFullYear() < 2000) return "—";
  const pad = (part: number) => String(part).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** 1-2-5 단위로 올림 (10, 20, 50 …) — 디자인 명세의 자동 스케일 규칙 */
export function niceCeil(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 1;
  const exponent = Math.floor(Math.log10(value));
  const base = 10 ** exponent;
  const fraction = value / base;
  const step = fraction <= 1 ? 1 : fraction <= 2 ? 2 : fraction <= 5 ? 5 : 10;
  return step * base;
}

export function tickLabel(value: number): string {
  return Number.isInteger(value) ? String(value) : value.toFixed(1).replace(/\.0$/, "");
}

export function hostName(baseUrl: string): string {
  try { return new URL(baseUrl).hostname; } catch { return baseUrl.replace(/^https?:\/\//, "").replace(/[:/].*$/, ""); }
}

/* ---------- 컨테이너 상태 ---------- */

export type ContainerKind = "running" | "problem" | "stopped";

export function containerKind(container: Pick<ContainerMetrics, "state" | "health">): ContainerKind {
  if (container.state === "restarting" || container.state === "dead" || container.health === "unhealthy") return "problem";
  if (container.state === "running") return "running";
  return "stopped";
}

export function containerStatusLabel(container: Pick<ContainerMetrics, "state" | "health">): string {
  if (container.health === "unhealthy" && container.state === "running") return "비정상";
  switch (container.state) {
    case "running": return "실행 중";
    case "restarting": return "재시작 중";
    case "paused": return "일시정지";
    case "dead": return "비정상 종료";
    case "created": return "생성됨";
    case "removing": return "삭제 중";
    default: return "중지됨";
  }
}

export function containerStatusSub(container: ContainerMetrics): string {
  if (container.state === "restarting") return container.restartCount ? `${container.restartCount}회` : "";
  if (container.state === "exited" || container.state === "dead") return container.exitCode != null ? `코드 ${container.exitCode}` : "";
  return "";
}

export function containerUptimeText(container: ContainerMetrics, now = Date.now()): string {
  if (container.state === "running" && container.startedAt) {
    const started = Date.parse(container.startedAt);
    return Number.isFinite(started) ? formatDuration((now - started) / 1000) : "—";
  }
  if ((container.state === "exited" || container.state === "dead") && container.finishedAt) {
    const finished = Date.parse(container.finishedAt);
    if (Number.isFinite(finished) && new Date(finished).getFullYear() >= 2000) return `${formatAgo(now - finished)} 종료`;
  }
  return "—";
}

export { NBSP };
