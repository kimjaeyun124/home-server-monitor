import { useMemo } from "react";
import { SERVER_PLATFORMS, type AgentSnapshot, type ConnectionState, type HistoryPoint } from "../types";
import { diskLabel, hostCpuPercent, sortContainers, summarizeDocker } from "../lib/docker";
import { containerKind, containerStatusLabel, containerStatusSub, formatDisk, formatDuration, formatMemory, formatPercentValue, formatRate, formatRateText, niceCeil, tickLabel } from "../lib/format";
import { RANGE_MS, RANGE_LABEL } from "../lib/ranges";
import { StatusDot } from "./Sidebar";
import { ConnectionBanner } from "./ConnectionBanner";
import { MetricSection, type MetricSpec } from "./Metric";
import type { ChartPoint } from "./MetricChart";

interface OverviewProps {
  platform?: string;
  state: ConnectionState;
  snapshot: AgentSnapshot | null;
  points: HistoryPoint[];
  range: string;
  now: number;
  lastReceivedAt: number | null;
  retryAt: number | null;
  compact: boolean;
  onRetry: () => void;
  onOpenDocker: () => void;
  onOpenContainer: (id: string) => void;
}

const MiB = 1048576;
const GiB = 1073741824;

function rateScale(maxBytes: number): { top: number; unit: "MB/s" | "KB/s"; divisor: number } {
  if (maxBytes >= MiB) return { top: niceCeil(maxBytes / MiB), unit: "MB/s", divisor: MiB };
  return { top: niceCeil(Math.max(1, maxBytes / 1024)), unit: "KB/s", divisor: 1024 };
}

/** 개요의 Docker 표에 보여 주는 최대 줄 수 */
const OVERVIEW_DOCKER_ROWS = 5;

export function Overview({ platform, state, snapshot, points, range, now, lastReceivedAt, retryAt, compact, onRetry, onOpenDocker, onOpenContainer }: OverviewProps) {
  const isLoading = !snapshot && state !== "disconnected";
  const isDisconnected = state === "disconnected";
  const stale = isDisconnected;
  // 서버 시계를 기준으로 "지금"을 잡아 두 기기의 시각이 어긋나도 그래프가 잘리지 않게 합니다.
  const to = snapshot && lastReceivedAt ? Date.parse(snapshot.collectedAt) + (now - lastReceivedAt) : now;
  const from = to - (RANGE_MS[range] ?? RANGE_MS["5m"]);
  const height = compact ? 96 : 120;
  const system = snapshot?.system;
  const platformLabel = platform && SERVER_PLATFORMS.find((option) => option.value === platform)?.label;

  const series = useMemo(() => {
    const cpu: ChartPoint[] = [], temp: ChartPoint[] = [], mem: ChartPoint[] = [];
    const rx: ChartPoint[] = [], tx: ChartPoint[] = [];
    for (const point of points) {
      const t = Date.parse(point.timestamp);
      cpu.push({ t, v: point.cpuPercent });
      temp.push({ t, v: point.temperatureCelsius ?? null });
      mem.push({ t, v: point.memoryPercent });
      rx.push({ t, v: point.networkReceiveBytesPerSecond });
      tx.push({ t, v: point.networkSendBytesPerSecond });
    }
    return { cpu, temp, mem, rx, tx };
  }, [points]);

  const specs = useMemo<MetricSpec[]>(() => {
    const cpuNow = system?.cpu.usagePercent ?? null;
    const tempNow = system?.cpu.temperatureCelsius ?? null;
    const memTotal = system?.memory.totalBytes ?? null;
    const memUsed = system?.memory.usedBytes ?? null;
    const noData = !snapshot;
    const hasPair = (list: ChartPoint[]) => {
      let count = 0;
      return list.some((point) => point.v != null && ++count >= 2);
    };
    const placeholderFor = (list: ChartPoint[]): MetricSpec["placeholder"] => isLoading ? "loading" : noData ? "empty" : !hasPair(list) ? "loading" : undefined;
    const noDataText = { emptyTitle: "데이터 없음", emptyBody: "서버에 연결되면 표시됩니다." };

    const cpu: MetricSpec = {
      key: "cpu", title: "CPU", value: cpuNow == null ? "—" : String(Math.round(cpuNow)), unit: "%",
      placeholder: placeholderFor(series.cpu), ...noDataText,
      chart: { lines: [{ name: "CPU", role: "primary", points: series.cpu }], min: 0, max: 100, ticks: ["100%", "50%", "0%"], fill: true, formatValue: (value) => `${value.toFixed(1)}%`, ariaLabel: "CPU 사용률 그래프" },
    };

    const sensorMissing = !!snapshot && tempNow == null && !series.temp.some((point) => point.v != null);
    const temperature: MetricSpec = {
      key: "temp", title: "CPU 온도", value: tempNow == null ? "—" : String(Math.round(tempNow)), unit: "°C",
      placeholder: sensorMissing ? "empty" : placeholderFor(series.temp),
      emptyTitle: sensorMissing ? "온도 데이터 없음" : noDataText.emptyTitle,
      emptyBody: sensorMissing ? "에이전트가 CPU 온도 센서 값을 보고하지 않습니다." : noDataText.emptyBody,
      chart: { lines: [{ name: "온도", role: "primary", points: series.temp }], min: 30, max: 100, ticks: ["100°", "65°", "30°"], threshold: { value: 80, opacity: 0.7 }, formatValue: (value) => `${value.toFixed(1)}°`, ariaLabel: "CPU 온도 그래프, 경고 기준선 80도" },
    };

    const totalGb = memTotal ? memTotal / GiB : null;
    const memPoints: ChartPoint[] = memTotal ? series.mem.map((point) => ({ t: point.t, v: point.v == null ? null : (point.v / 100) * memTotal })) : [];
    const memory: MetricSpec = {
      key: "memory", title: "메모리", value: memUsed == null ? "—" : (memUsed / GiB).toFixed(1), unit: "GB", value2: totalGb == null || memUsed == null ? undefined : `/ ${tickLabel(totalGb)} GB`,
      placeholder: placeholderFor(memPoints), ...noDataText,
      chart: memTotal ? { lines: [{ name: "메모리", role: "primary", points: memPoints }], min: 0, max: memTotal, ticks: [`${tickLabel(memTotal / GiB)} GB`, tickLabel(memTotal / GiB / 2), "0"], fill: true, formatValue: (value) => formatMemory(value), ariaLabel: "메모리 사용량 그래프" } : undefined,
    };

    const networks = system?.networks ?? [];
    const hasRate = networks.some((item) => item.receiveBytesPerSecond != null);
    const rxNow = hasRate ? networks.reduce((sum, item) => sum + (item.receiveBytesPerSecond ?? 0), 0) : null;
    const txNow = hasRate ? networks.reduce((sum, item) => sum + (item.sendBytesPerSecond ?? 0), 0) : null;
    let visibleMax = 0;
    for (const line of [series.rx, series.tx]) {
      for (const point of line) if (point.t >= from && point.v != null) visibleMax = Math.max(visibleMax, point.v);
    }
    const scale = rateScale(visibleMax);
    const rxText = formatRate(rxNow);
    const network: MetricSpec = {
      key: "network", title: "네트워크", value: rxNow == null ? "—" : `↓ ${rxText.amount}`, unit: rxNow == null ? "MB/s" : rxText.unit, value2: txNow == null ? undefined : `↑ ${formatRateText(txNow)}`,
      legend: ["수신", "송신"],
      placeholder: placeholderFor(series.rx), ...noDataText,
      chart: { lines: [{ name: "수신", role: "primary", points: series.rx }, { name: "송신", role: "secondary", points: series.tx }], min: 0, max: scale.top * scale.divisor, ticks: [`${tickLabel(scale.top)} ${scale.unit}`, tickLabel(scale.top / 2), "0"], formatValue: (value) => formatRateText(value), ariaLabel: "네트워크 수신 및 송신 속도 그래프" },
    };
    return [cpu, temperature, memory, network];
  }, [series, snapshot, system, isLoading, from]);

  const disks = system?.disks ?? [];
  const docker = snapshot?.docker;
  const summary = useMemo(() => summarizeDocker(snapshot), [snapshot]);
  const rows = useMemo(() => docker?.available ? sortContainers(docker.containers, "status", "desc", summary.cores) : [], [docker, summary.cores]);
  /** 개요에는 문제 있는 것부터 몇 개만 보여 주고, 나머지는 Docker 화면에서 봅니다. */
  const shown = rows.slice(0, OVERVIEW_DOCKER_ROWS);
  const startLabel = `${RANGE_LABEL[range] ?? range} 전`;

  return <div className="content">
    <ConnectionBanner disconnected={isDisconnected} hasSnapshot={!!snapshot} lastReceivedAt={lastReceivedAt} retryAt={retryAt} now={now} onRetry={onRetry}/>
    <div className="content-body" style={{ opacity: isDisconnected && snapshot ? 0.62 : 1 }}>
      {system && <div className="overview-host">
        <span>{platformLabel || system.operatingSystem || system.hostname}{platformLabel && system.operatingSystem && !system.operatingSystem.startsWith(platformLabel) && ` · ${system.operatingSystem}`}</span>
        <span>{stale ? "마지막 확인 시 " : ""}가동 시간 <strong>{formatDuration(system.uptimeSeconds)}</strong></span>
      </div>}
      <div className="metric-grid">
        {specs.map((spec) => <MetricSection key={spec.key} spec={spec} from={from} to={to} height={height} stale={stale} startLabel={startLabel}/>)}
      </div>

      <section className="block" aria-label="저장 공간">
        <div className="block-head">
          <h2>저장 공간</h2>
          <span className="block-note">{snapshot && disks.length ? `볼륨 ${disks.length}개` : ""}</span>
        </div>
        <div className="volume-grid">
          {!snapshot && [0, 1].map((index) => <div className="volume" key={index}>
            <div className="volume-line"><span className="volume-name">—</span></div>
            <div className="bar"><div className="bar-fill" style={{ width: 0 }}/></div>
            <div className="volume-note">—</div>
          </div>)}
          {snapshot && disks.length === 0 && <div className="quiet">디스크 정보를 받지 못했습니다.</div>}
          {snapshot && disks.map((disk) => {
            const percent = disk.usagePercent ?? 0;
            const level = percent >= 95 ? "critical" : percent >= 85 ? "warning" : "normal";
            return <div className="volume" key={disk.mountpoint}>
              <div className="volume-line">
                <span><span className="volume-name">{diskLabel(disk.mountpoint)}</span>{" "}<span className="volume-mount">{disk.mountpoint} · {disk.device.replace(/^\/dev\//, "")}</span></span>
                <span>{formatDisk(disk.usedBytes)} <span className="muted">/ {formatDisk(disk.totalBytes)}</span></span>
              </div>
              <div className="bar" role="img" aria-label={`${diskLabel(disk.mountpoint)} 볼륨 ${Math.round(percent)}% 사용${level === "normal" ? "" : level === "warning" ? ", 주의" : ", 위험"}`}>
                <div className={`bar-fill is-${level}`} style={{ width: `${Math.min(100, percent)}%` }}/>
              </div>
              <div className="volume-note">
                {level !== "normal" && <StatusDot kind={level === "critical" ? "red" : "orange"}/>}
                {formatPercentValue(percent)} 사용 · {formatDisk(disk.freeBytes)} 남음{level === "warning" ? " · 주의 기준 85% 초과" : level === "critical" ? " · 위험 기준 95% 초과" : ""}
              </div>
            </div>;
          })}
        </div>
      </section>

      <section className="block" aria-label="Docker">
        <div className="block-head wrap">
          <h2>Docker</h2>
          <span className="block-links">
            <span className="block-note">{!snapshot ? "불러오는 중…" : !docker?.available ? "사용 불가" : `${summary.total}개 중 ${summary.running}개 실행 중`}</span>
            <button className="link" onClick={onOpenDocker}>모두 보기 ›</button>
          </span>
        </div>
        {!snapshot && <div className="skeleton" aria-label="컨테이너 불러오는 중"><i style={{ width: "46%" }}/><i style={{ width: "38%" }}/><i style={{ width: "52%" }}/></div>}
        {snapshot && !docker?.available && <div className="notice-box">
          <div className="notice-title">Docker 정보를 가져올 수 없음</div>
          <div className="notice-body">에이전트가 Docker 소켓을 읽을 권한이 있는지 확인하세요. 다른 지표는 정상적으로 수집 중입니다.</div>
        </div>}
        {snapshot && docker?.available && rows.length === 0 && <div className="quiet">컨테이너가 없습니다.</div>}
        {snapshot && docker?.available && rows.length > 0 && <div className="table-wrap"><div className={`ctable ${compact ? "is-narrow" : ""}`} role="table" aria-label="컨테이너 목록">
          <div className="ctable-row ctable-head" role="row">
            <span role="columnheader">이름</span><span role="columnheader">상태</span><span role="columnheader" className="num">CPU</span><span role="columnheader" className="num">메모리</span>
          </div>
          {shown.map((container) => {
            const kind = containerKind(container);
            const running = container.state === "running";
            const cpu = hostCpuPercent(container, summary.cores);
            const sub = containerStatusSub(container);
            return <div className={`ctable-row ${running ? "" : "is-dim"}`} role="row" key={container.id} onClick={() => onOpenContainer(container.id)}>
              <span role="cell" className="ellipsis">{container.name}{!compact && <>{" "}<span className="cell-image">{container.image}</span></>}</span>
              <span role="cell" className="cell-status"><StatusDot kind={kind === "running" ? "green" : kind === "problem" ? "orange" : "hollow"}/>{containerStatusLabel(container)}{!compact && sub && <span className="cell-sub">{sub}</span>}</span>
              <span role="cell" className="num">{running && cpu != null ? formatPercentValue(cpu, 1) : "—"}</span>
              <span role="cell" className="num">{running ? formatMemory(container.memoryBytes) : "—"}</span>
            </div>;
          })}
        </div>{rows.length > shown.length && <button className="more-row" onClick={onOpenDocker}>외 {rows.length - shown.length}개 · 모두 보기 ›</button>}</div>}
      </section>
    </div>
  </div>;
}
