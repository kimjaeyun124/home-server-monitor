import { useServerPower } from "../lib/power";
import type { StaleInfo } from "../lib/lastKnown";
import { DisconnectedBanner, StaleBanner } from "./Metric";
import { PowerBanner } from "./Power";

interface ConnectionBannerProps {
  disconnected: boolean;
  hasSnapshot: boolean;
  lastReceivedAt: number | null;
  retryAt: number | null;
  now: number;
  onRetry: () => void;
  /** 마지막으로 본 Docker 목록을 대신 보여 주는 중이면 그 이유(연결 끊김 안내 대신 이 안내를 보여 줍니다) */
  stale?: StaleInfo | null;
}

/** 화면 위쪽 안내 한 줄. 재시동 · 종료 중이면 진행 상태를, 마지막 목록을 보여 주는 중이면 그 안내를, 그 밖에는 연결이 끊겼을 때만 끊김 안내를 보여 줍니다. */
export function ConnectionBanner({ disconnected, stale, ...rest }: ConnectionBannerProps) {
  const { state, dismiss } = useServerPower();
  if (state) return <PowerBanner state={state} onDismiss={dismiss}/>;
  if (stale) return <StaleBanner stale={stale} retryAt={rest.retryAt} now={rest.now} onRetry={rest.onRetry}/>;
  return disconnected ? <DisconnectedBanner {...rest}/> : null;
}
