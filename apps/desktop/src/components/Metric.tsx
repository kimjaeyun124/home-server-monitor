import type { ReactNode } from "react";
import { formatClock, formatWhen } from "../lib/format";
import type { StaleInfo } from "../lib/lastKnown";
import { Icon } from "./Icons";
import { MetricChart, type ChartLine } from "./MetricChart";

export interface ChartSpec {
  lines: ChartLine[];
  min: number;
  max: number;
  ticks: [string, string, string];
  fill?: boolean;
  threshold?: { value: number; opacity: number } | null;
  formatValue: (value: number, line: ChartLine) => string;
  ariaLabel: string;
}

export interface MetricSpec {
  key: string;
  title: string;
  value: string;
  unit?: string;
  value2?: string;
  stats?: string;
  legend?: [string, string];
  chart?: ChartSpec;
  placeholder?: "loading" | "empty";
  /** 그래프 자리표시 상태에서도 범례·통계를 유지(기록 없음/일부 기록) */
  keepHeader?: boolean;
  emptyTitle?: string;
  emptyBody?: string;
}

interface MetricSectionProps {
  spec: MetricSpec;
  from: number;
  to: number;
  height: number;
  stale: boolean;
  startLabel: string;
  labelWidth?: number;
}

/** 그래프 한 칸: 머리글(값 · 단위 · 통계/범례) + 차트 또는 상태 자리표시 */
export function MetricSection({ spec, from, to, height, stale, startLabel, labelWidth = 44 }: MetricSectionProps) {
  const showExtras = !spec.placeholder || !!spec.keepHeader;
  const legend = spec.legend && showExtras;
  return <section className="metric" data-metric={spec.key} aria-label={spec.title}>
    <div className="metric-head">
      <div className="metric-main">
        <h2>{spec.title}</h2>
        <div className="metric-value">
          <span className="metric-number">{spec.value}</span>
          {spec.unit && <span className="metric-unit">{spec.unit}</span>}
          {spec.value2 && <span className="metric-value2">{spec.value2}</span>}
        </div>
      </div>
      {legend && <div className="metric-legend">
        <span><i className={`legend-line ${stale ? "is-stale" : ""}`}/>{spec.legend![0]}</span>
        <span><i className={`legend-line is-secondary ${stale ? "is-stale" : ""}`}/>{spec.legend![1]}</span>
      </div>}
      {spec.stats && showExtras && <div className="metric-stats">{spec.stats}</div>}
    </div>
    {spec.chart && !spec.placeholder && <MetricChart key={startLabel}
      lines={spec.chart.lines} from={from} to={to} min={spec.chart.min} max={spec.chart.max} ticks={spec.chart.ticks}
      height={height} fill={spec.chart.fill} threshold={spec.chart.threshold} stale={stale} labelWidth={labelWidth}
      startLabel={startLabel} ariaLabel={spec.chart.ariaLabel} formatValue={spec.chart.formatValue}/>}
    {spec.placeholder === "loading" && <div className="chart-loading" style={{ height }}><Icon name="spinner" size={14} className="spin"/>데이터 수집 중…</div>}
    {spec.placeholder === "empty" && <div className="chart-empty" style={{ height }}><div className="chart-empty-title">{spec.emptyTitle}</div><div className="chart-empty-body">{spec.emptyBody}</div></div>}
  </section>;
}

export function Banner({ children, tone = "neutral" }: { children: ReactNode; tone?: "neutral" | "warning" }) {
  return <div className={`banner banner-${tone}`} role="status">{children}</div>;
}

/** 연결이 끊겼을 때 콘텐츠 위에 한 번만 보여 주는 안내. 콘텐츠는 62% 불투명으로 마지막 값을 유지합니다. */
export function DisconnectedBanner({ hasSnapshot, lastReceivedAt, retryAt, now, onRetry }: { hasSnapshot: boolean; lastReceivedAt: number | null; retryAt: number | null; now: number; onRetry: () => void }) {
  const retryText = retryAt ? `${Math.max(0, Math.ceil((retryAt - now) / 1000))}초 후 다시 시도합니다` : "다시 연결을 시도하고 있습니다";
  return <div className="content-banner"><Banner tone="warning">
    <Icon name="warning" size={16} className="banner-icon"/>
    <strong>서버에 연결할 수 없습니다</strong>
    <span className="banner-text">{hasSnapshot ? `마지막 수신 ${formatClock(lastReceivedAt)} · ${retryText}. 아래 값은 마지막으로 받은 데이터입니다.` : retryText}</span>
    <span className="grow"/>
    <button className="btn btn-sm" onClick={onRetry}>지금 재시도</button>
  </Banner></div>;
}

/**
 * 지금은 볼 수 없어서 마지막으로 본 Docker 목록을 흐리게 보여 줄 때의 안내.
 * 서버를 재시동하는 중이거나(엔진 응답 없음), 앱을 켰는데 서버에 아직 못 닿았을 때(연결 중 · 연결할 수 없음)입니다.
 */
export function StaleBanner({ stale, retryAt, now, onRetry }: { stale: StaleInfo; retryAt: number | null; now: number; onRetry: () => void }) {
  const when = formatWhen(stale.at, now);
  const retryText = retryAt ? `${Math.max(0, Math.ceil((retryAt - now) / 1000))}초 후 다시 시도합니다` : "다시 연결을 시도하고 있습니다";
  const engine = stale.reason === "engine";
  const title = engine ? "Docker 엔진이 응답하지 않습니다" : stale.connecting ? "서버에 연결하는 중입니다" : "서버에 연결할 수 없습니다";
  const body = engine
    ? `서버나 Docker가 다시 시작되는 중일 수 있어요. 아래는 ${when}에 마지막으로 본 목록입니다.`
    : `${stale.connecting ? "" : `${retryText}. `}아래는 ${when}에 마지막으로 본 목록입니다.`;
  return <div className="content-banner"><Banner tone="warning">
    {stale.connecting && !engine ? <Icon name="spinner" size={15} className="spin banner-spin"/> : <Icon name="warning" size={16} className="banner-icon"/>}
    <strong>{title}</strong>
    <span className="banner-text">{body}</span>
    <span className="grow"/>
    <button className="btn btn-sm" onClick={onRetry}>지금 재시도</button>
  </Banner></div>;
}
