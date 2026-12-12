import { useEffect, useState } from "react";
import type { RangeOption } from "../components/Toolbar";

export type RangeId = "5m" | "15m" | "1h" | "6h" | "24h" | "7d";

export const OVERVIEW_RANGES: RangeOption[] = [
  { value: "5m", label: "5분" },
  { value: "1h", label: "1시간" },
  { value: "24h", label: "24시간" },
];

export const DETAIL_RANGES: RangeOption[] = [
  { value: "5m", label: "5분" },
  { value: "15m", label: "15분" },
  { value: "1h", label: "1시간" },
  { value: "6h", label: "6시간" },
  { value: "24h", label: "24시간" },
];

export const RANGE_MS: Record<string, number> = { "5m": 300_000, "15m": 900_000, "1h": 3_600_000, "6h": 21_600_000, "24h": 86_400_000, "7d": 604_800_000 };
export const RANGE_LABEL: Record<string, string> = { "5m": "5분", "15m": "15분", "1h": "1시간", "6h": "6시간", "24h": "24시간", "7d": "7일" };

export function useNow(intervalMs = 1000, enabled = true): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!enabled) return;
    // 화면 전용 시계입니다. 숨김 상태에서도 에이전트 구독과 메뉴 막대 알림은 유지합니다.
    let timer = 0;
    const update = () => setNow(Date.now());
    const schedule = () => {
      window.clearInterval(timer);
      if (!document.hidden) {
        update();
        timer = window.setInterval(update, intervalMs);
      }
    };
    schedule();
    document.addEventListener("visibilitychange", schedule);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", schedule);
    };
  }, [intervalMs, enabled]);
  return now;
}
