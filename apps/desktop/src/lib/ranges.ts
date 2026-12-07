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

export function useNow(intervalMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), intervalMs);
    return () => window.clearInterval(timer);
  }, [intervalMs]);
  return now;
}
