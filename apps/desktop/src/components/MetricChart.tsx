import { useMemo, useRef, useState } from "react";

export interface ChartPoint { t: number; v: number | null }
export interface ChartLine { name: string; role: "primary" | "secondary"; points: ChartPoint[] }

interface MetricChartProps {
  lines: ChartLine[];
  /** X 범위(ms). to 는 "지금" */
  from: number;
  to: number;
  /** Y 범위. 눈금 라벨은 위·가운데·아래 3개 */
  min: number;
  max: number;
  ticks: [string, string, string];
  height: number;
  /** 첫 번째 선 아래를 면으로 채움 (CPU·메모리) */
  fill?: boolean;
  /** 점선 기준선 (예: 온도 80°, 메모리 제한의 90%) */
  threshold?: { value: number; opacity: number } | null;
  /** 연결이 끊긴 상태: 선은 secondary, 끊긴 지점에 점선 세로선 */
  stale?: boolean;
  labelWidth?: number;
  startLabel: string;
  ariaLabel: string;
  formatValue: (value: number, line: ChartLine) => string;
}

interface Reading { time: number; values: string[] }

const W = 600;
const H = 120;

/** Fritsch–Carlson 단조 3차 보간: 부드럽지만 값을 넘어서는 오버슈트가 없습니다. */
function monotonePath(points: Array<[number, number]>): string {
  const n = points.length;
  if (n < 2) return "";
  const dx: number[] = [], m: number[] = [];
  for (let i = 0; i < n - 1; i += 1) {
    dx.push(points[i + 1][0] - points[i][0]);
    m.push(dx[i] === 0 ? 0 : (points[i + 1][1] - points[i][1]) / dx[i]);
  }
  const tangent: number[] = new Array(n).fill(0);
  tangent[0] = m[0]; tangent[n - 1] = m[n - 2];
  for (let i = 1; i < n - 1; i += 1) tangent[i] = m[i - 1] * m[i] <= 0 ? 0 : (m[i - 1] + m[i]) / 2;
  for (let i = 0; i < n - 1; i += 1) {
    if (m[i] === 0) { tangent[i] = 0; tangent[i + 1] = 0; continue; }
    const alpha = tangent[i] / m[i], beta = tangent[i + 1] / m[i], sum = alpha * alpha + beta * beta;
    if (sum > 9) { const tau = 3 / Math.sqrt(sum); tangent[i] = tau * alpha * m[i]; tangent[i + 1] = tau * beta * m[i]; }
  }
  let path = `M${points[0][0].toFixed(1)} ${points[0][1].toFixed(1)}`;
  for (let i = 0; i < n - 1; i += 1) {
    const step = dx[i] / 3;
    path += ` C${(points[i][0] + step).toFixed(1)} ${(points[i][1] + tangent[i] * step).toFixed(1)} ${(points[i + 1][0] - step).toFixed(1)} ${(points[i + 1][1] - tangent[i + 1] * step).toFixed(1)} ${points[i + 1][0].toFixed(1)} ${points[i + 1][1].toFixed(1)}`;
  }
  return path;
}

function clockText(t: number, span: number): string {
  const date = new Date(t);
  const pad = (value: number) => String(value).padStart(2, "0");
  const clock = `${pad(date.getHours())}:${pad(date.getMinutes())}${span <= 3_600_000 ? `:${pad(date.getSeconds())}` : ""}`;
  return span > 86_400_000 ? `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${clock}` : clock;
}

export function MetricChart({ lines, from, to, min, max, ticks, height, fill = false, threshold = null, stale = false, labelWidth = 44, startLabel, ariaLabel, formatValue }: MetricChartProps) {
  const plotRef = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<number | null>(null);
  const [pinned, setPinned] = useState<Reading | null>(null);
  const span = Math.max(1, to - from);
  const gapMs = Math.max(45_000, span / 12);

  const geometry = useMemo(() => {
    const x = (t: number) => ((t - from) / span) * W;
    const y = (v: number) => H - Math.min(1, Math.max(0, (v - min) / (max - min || 1))) * H;
    const series = lines.map((line, lineIndex) => {
      const segments: Array<Array<[number, number]>> = [];
      let current: Array<[number, number]> = [];
      let previous = -Infinity;
      for (const point of line.points) {
        if (point.v == null || !Number.isFinite(point.v) || point.t < from - gapMs) continue;
        if (current.length && point.t - previous > gapMs) { segments.push(current); current = []; }
        current.push([x(point.t), y(point.v)]);
        previous = point.t;
      }
      if (current.length) segments.push(current);
      const paths: string[] = [], areas: string[] = [];
      for (const segment of segments) {
        if (segment.length < 2) continue;
        const path = monotonePath(segment);
        paths.push(path);
        if (fill && lineIndex === 0) areas.push(`${path} L${segment[segment.length - 1][0].toFixed(1)} ${H} L${segment[0][0].toFixed(1)} ${H} Z`);
      }
      return { line, paths, areas };
    });
    return { areas: series[0]?.areas ?? [], strokes: series.reverse() };
  }, [lines, from, span, min, max, gapMs, fill]);

  const primary = lines[0]?.points ?? [];
  const firstT = primary.find((point) => point.v != null)?.t ?? null;
  let lastT: number | null = null;
  if (stale) {
    for (let i = primary.length - 1; i >= 0; i--) {
      if (primary[i].v != null) { lastT = primary[i].t; break; }
    }
  }
  const gapPercent = firstT != null && firstT > from + span * 0.04 ? Math.min(100, ((firstT - from) / span) * 100) : 0;
  const endPercent = stale && lastT != null && lastT < to - span * 0.05 ? ((lastT - from) / span) * 100 : null;
  const thresholdY = threshold ? H - Math.min(1, Math.max(0, (threshold.value - min) / (max - min || 1))) * H : 0;

  const nearest = (line: ChartLine, t: number): ChartPoint | null => {
    let best: ChartPoint | null = null, distance = Infinity;
    for (const point of line.points) {
      if (point.v == null || !Number.isFinite(point.v) || point.t < from || point.t > to) continue;
      const delta = Math.abs(point.t - t);
      if (delta < distance) { distance = delta; best = point; }
    }
    return best && distance <= gapMs ? best : null;
  };

  // 고정한 시각의 값만 복사합니다. 새 표본이 도착해도 선택한 데이터가 바뀌지 않습니다.
  const readingAt = (time: number): Reading | null => {
    let anchor: number | undefined;
    const values: string[] = [];
    for (const line of lines) {
      const point = nearest(line, time);
      if (point?.v == null) continue;
      anchor ??= point.t;
      values.push((lines.length > 1 ? line.name + " " : "") + formatValue(point.v, line));
    }
    return anchor == null ? null : { time: anchor, values };
  };

  const position = (event: React.MouseEvent) => {
    const box = plotRef.current!.getBoundingClientRect();
    return Math.min(1, Math.max(0, (event.clientX - box.left) / Math.max(1, box.width)));
  };
  const selection = pinned && pinned.time >= from && pinned.time <= to ? pinned : null;
  const reading = selection ?? (hover == null ? null : readingAt(from + hover * span));
  const hoverPercent = reading ? ((reading.time - from) / span) * 100 : 0;
  const choose = (next: Reading | null) => {
    setHover(null);
    setPinned(next);
  };
  const step = (backward: boolean, current?: number) => {
    for (let i = backward ? primary.length - 1 : 0; i >= 0 && i < primary.length; i += backward ? -1 : 1) {
      const { t, v } = primary[i];
      if (v == null || !Number.isFinite(v) || t < from || t > to) continue;
      if (current == null || (backward ? t < current : t > current)) return readingAt(t);
    }
    return null;
  };
  const onKey = (event: React.KeyboardEvent) => {
    if (event.key === "Escape") choose(null);
    else if (event.key === "Enter" || event.key === " ") {
      if (!event.repeat) choose(selection ? null : reading ?? step(true));
    } else if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
      const next = step(event.key === "ArrowLeft", reading?.time);
      if (next) choose(next);
    } else return;
    event.preventDefault();
  };

  return <div className={`chart ${stale ? "is-stale" : ""}`} style={{ "--chart-h": `${height}px`, "--label-w": `${labelWidth}px` } as React.CSSProperties}>
    <div className="chart-body">
      <div className="chart-plot" ref={plotRef} role="button" tabIndex={0}
        aria-pressed={!!selection} aria-label={ariaLabel + (selection ? " · " + clockText(selection.time, span) + " " + selection.values.join(", ") : " · 측정 시점 고정")}
        aria-keyshortcuts="ArrowLeft ArrowRight Enter Space Escape" onKeyDown={onKey}
        onMouseMove={(event) => { if (!selection) setHover(position(event)); }}
        onMouseLeave={() => setHover(null)}
        onClick={(event) => {
          const next = event.detail === 0 ? reading ?? step(true) : readingAt(from + position(event) * span);
          choose(selection && (event.detail === 0 || selection.time === next?.time) ? null : next);
        }}>
        <svg role="img" aria-label={ariaLabel} viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none">
          <line className="chart-grid" x1="0" y1="0.5" x2={W} y2="0.5"/>
          <line className="chart-grid" x1="0" y1="60" x2={W} y2="60"/>
          <line className="chart-base" x1="0" y1="119.5" x2={W} y2="119.5"/>
          {fill && geometry.areas.map((area, index) => <path key={index} className="chart-area" d={area}/>)}
          {threshold && <line className="chart-threshold" x1="0" y1={thresholdY} x2={W} y2={thresholdY} style={{ strokeOpacity: stale ? Math.min(threshold.opacity, 0.3) : threshold.opacity }}/>}
          {geometry.strokes.map(({ line, paths }) => paths.map((d, index) => <path key={`${line.name}-${index}`} className={`chart-line chart-line-${line.role}`} d={d}/>))}
          {endPercent != null && <line className="chart-gap-end" x1={(endPercent / 100) * W} y1="0" x2={(endPercent / 100) * W} y2={H}/>}
        </svg>
        {gapPercent > 0 && <div className="chart-nodata" style={{ width: `${gapPercent}%` }}>기록 없음</div>}
        {reading && <>
          <i className="chart-cursor" style={{ left: `${hoverPercent}%` }}/>
          <div className={`chart-tip ${hoverPercent > 62 ? "is-left" : ""}`} style={{ left: `${hoverPercent}%` }} role="presentation">
            <span>{clockText(reading.time, span)}{selection && " · 고정"}</span>
            {reading.values.map((value, index) => <strong key={index}>{value}</strong>)}
          </div>
        </>}
      </div>
      <div className="chart-axis-y" aria-hidden="true">{ticks.map((tick, index) => <span key={index}>{tick}</span>)}</div>
    </div>
    <div className="chart-axis-x" aria-hidden="true"><span>{startLabel}</span><span>지금</span></div>
  </div>;
}
