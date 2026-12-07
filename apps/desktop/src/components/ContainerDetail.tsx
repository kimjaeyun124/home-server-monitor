import { useEffect, useMemo, useState } from "react";
import { getContainerHistory } from "../api";
import { readServerCredential } from "../native";
import type { AgentSnapshot, ConnectionState, ContainerAction, ContainerHistoryResponse, ContainerMetrics, ServerProfile } from "../types";
import { memoryLimit } from "../lib/docker";
import { containerKind, containerStatusLabel, containerUptimeText, formatAgo, formatDateTime, formatMemory, formatRate, formatRateText, formatSpan, niceCeil, tickLabel } from "../lib/format";
import { RANGE_LABEL, RANGE_MS } from "../lib/ranges";
import type { ContainerLive } from "../lib/useContainerLive";
import type { PendingAction } from "../lib/useContainerActions";
import { ContainerActions } from "./ContainerActions";
import { Icon } from "./Icons";
import { ConnectionBanner } from "./ConnectionBanner";
import type { StaleInfo } from "../lib/lastKnown";
import { Banner, MetricSection, type MetricSpec } from "./Metric";
import type { ChartPoint } from "./MetricChart";
import { PortsNotice, PortsSection } from "./Ports";
import type { PortSource } from "../lib/sshPorts";
import type { LinkContext } from "../lib/links";
import { StatusDot } from "./Sidebar";

interface ContainerDetailProps {
  container: ContainerMetrics | null;
  profile: ServerProfile;
  snapshot: AgentSnapshot | null;
  state: ConnectionState;
  live: ContainerLive | undefined;
  range: string;
  now: number;
  lastReceivedAt: number | null;
  retryAt: number | null;
  compact: boolean;
  onRetry: () => void;
  /** 에이전트가 컨테이너 시작·종료·재시작을 받는지 */
  controlEnabled: boolean;
  pending: PendingAction | undefined;
  onAction: (container: ContainerMetrics, action: ContainerAction) => void;
  /** 있으면 실행 중인 컨테이너 안에서 셸을 여는 "터미널" 단추를 보여 줍니다. */
  onTerminal?: (container: ContainerMetrics) => void;
  /** 있으면 "삭제…" 단추를 보여 줍니다(Docker 정리 화면에서 이 컨테이너를 고른 채로 엽니다). */
  onDelete?: (container: ContainerMetrics) => void;
  /** 있으면 "로그" 단추를 보여 줍니다(Docker 명령 입력줄에서 logs를 실행합니다). */
  onLogs?: (container: ContainerMetrics) => void;
  /** 포트 정보의 출처(구버전 에이전트면 SSH로 가져오기 안내) */
  portSource?: PortSource;
  /** 웹 포트를 브라우저로 여는 링크(Tailscale 주소가 기본) */
  links?: LinkContext;
  onOpenSettings?: () => void;
  /** 지금 볼 수 없어 마지막으로 본 값을 보여 주는 중이면 그 이유(Docker 화면과 같습니다) */
  stale?: StaleInfo | null;
}

interface DetailPoint { t: number; cpu: number | null; mem: number | null; rx: number | null; tx: number | null; rd: number | null; wr: number | null }

const MiB = 1048576;

function rateSeries(points: DetailPoint[], key: "rx" | "tx" | "rd" | "wr", maxGapMs: number): ChartPoint[] {
  const out: ChartPoint[] = [];
  for (let index = 1; index < points.length; index += 1) {
    const previous = points[index - 1], current = points[index];
    const seconds = (current.t - previous.t) / 1000;
    const a = previous[key], b = current[key];
    out.push({ t: current.t, v: a == null || b == null || seconds <= 0 || b < a || current.t - previous.t > maxGapMs ? null : (b - a) / seconds });
  }
  return out;
}

function scaleFor(maxBytes: number): { top: number; unit: "MB/s" | "KB/s"; divisor: number } {
  if (maxBytes >= MiB) return { top: niceCeil(maxBytes / MiB), unit: "MB/s", divisor: MiB };
  return { top: niceCeil(Math.max(1, maxBytes / 1024)), unit: "KB/s", divisor: 1024 };
}

const MORE_KEY = "hsm.detailMore";
const readMore = () => { try { return window.localStorage.getItem(MORE_KEY) === "1"; } catch { return false; } };

export function ContainerDetail({ container, profile, snapshot, state, live, range, now, lastReceivedAt, retryAt, compact, onRetry, controlEnabled, pending, onAction, onTerminal, onDelete, onLogs, portSource, links, onOpenSettings, stale: staleInfo = null }: ContainerDetailProps) {
  const [history, setHistory] = useState<ContainerHistoryResponse["points"]>([]);
  const [historyLoaded, setHistoryLoaded] = useState(false);
  const [copied, setCopied] = useState(false);
  const [more, setMore] = useState(readMore);
  const toggleMore = () => setMore((open) => { try { window.localStorage.setItem(MORE_KEY, open ? "0" : "1"); } catch { /* 저장하지 못해도 이번 실행에서는 적용됩니다. */ } return !open; });
  const id = container?.id ?? null;
  const running = container?.state === "running";

  useEffect(() => {
    setHistory([]); setHistoryLoaded(false);
    if (!id || !running) return;
    let disposed = false;
    let pending = false;
    let token = "";
    const controller = new AbortController();
    const refresh = async () => {
      if (disposed || pending) return;
      pending = true;
      try {
        if (!token) token = await readServerCredential(profile.id);
        const response = await getContainerHistory(profile, token, id, range, controller.signal);
        if (!disposed) { setHistory(response.points); setHistoryLoaded(true); }
      } catch { if (!disposed) setHistoryLoaded(true); }
      finally { pending = false; }
    };
    void refresh();
    const timer = window.setInterval(() => { void refresh(); }, 10_000);
    return () => { disposed = true; window.clearInterval(timer); controller.abort(); };
  }, [profile.id, profile.baseUrl, id, running, range]);

  const cores = snapshot?.system.cpu.logicalCores ?? null;
  const hostTotal = snapshot?.system.memory.totalBytes ?? null;
  const limit = container ? memoryLimit(container, hostTotal) : null;
  const serverNow = snapshot && lastReceivedAt ? Date.parse(snapshot.collectedAt) + (now - lastReceivedAt) : now;
  const to = serverNow;
  const from = to - (RANGE_MS[range] ?? RANGE_MS["5m"]);
  const height = compact ? 96 : 120;
  const stale = state === "disconnected" || !!staleInfo;

  const points = useMemo<DetailPoint[]>(() => {
    const fromHistory = history.map((point): DetailPoint => ({ t: Date.parse(point.timestamp), cpu: point.cpuPercent, mem: point.memoryBytes, rx: point.networkReceivedBytes, tx: point.networkSentBytes, rd: point.blockReadBytes, wr: point.blockWriteBytes }));
    const lastHistory = fromHistory.length ? fromHistory[fromHistory.length - 1].t : 0;
    const tail = (live?.points ?? []).filter((point) => point.t > lastHistory);
    return [...fromHistory, ...tail];
  }, [history, live]);

  const specs = useMemo<MetricSpec[]>(() => {
    if (!container) return [];
    const maxGap = Math.max(45_000, (to - from) / 12);
    const hasData = points.length >= 2;
    const cpuPoints: ChartPoint[] = points.map((point) => ({ t: point.t, v: point.cpu == null ? null : cores ? point.cpu / cores : point.cpu }));
    const memPoints: ChartPoint[] = points.map((point) => ({ t: point.t, v: point.mem }));
    const rx = rateSeries(points, "rx", maxGap), tx = rateSeries(points, "tx", maxGap), rd = rateSeries(points, "rd", maxGap), wr = rateSeries(points, "wr", maxGap);
    const maxOf = (...lists: ChartPoint[][]) => Math.max(0, ...lists.flat().filter((point) => point.v != null && point.t >= from).map((point) => point.v as number));

    const base = (key: string, title: string): MetricSpec => ({ key, title, value: "—" });
    if (!running || container.state === "restarting") {
      const exited = container.state !== "restarting";
      const finished = container.finishedAt ? Date.parse(container.finishedAt) : NaN;
      const emptyTitle = exited ? "실행 중이 아님" : "재시작 반복 중";
      const emptyBody = exited
        ? `${Number.isFinite(finished) ? `${formatAgo(now - finished)}에 종료되었습니다` : "현재 실행 중이 아닙니다"}${container.exitCode != null ? `(종료 코드 ${container.exitCode})` : ""}. 다시 실행되면 그래프가 이어서 그려집니다.`
        : "컨테이너가 안정적으로 실행될 때까지 사용량을 표시하지 않습니다.";
      return ["CPU", "메모리", "네트워크", "디스크 I/O"].map((title, index) => ({ ...base(String(index), title), placeholder: "empty" as const, emptyTitle, emptyBody }));
    }

    const placeholder: MetricSpec["placeholder"] = hasData ? undefined : historyLoaded ? "empty" : "loading";
    const noHistory = { emptyTitle: "아직 기록이 없습니다", emptyBody: "에이전트가 이 컨테이너의 사용량을 수집하는 중입니다. 몇 초 안에 그래프가 나타납니다." };

    const cpuNow = container.cpuPercent == null ? null : cores ? container.cpuPercent / cores : container.cpuPercent;
    const cpuMax = niceCeil(Math.max(1, maxOf(cpuPoints) * 1.2));
    const cpu: MetricSpec = {
      key: "cpu", keepHeader: true, title: "CPU", value: cpuNow == null ? "—" : cpuNow.toFixed(1), unit: "%", value2: container.cpuPercent == null ? undefined : `${(container.cpuPercent / 100).toFixed(2)} 코어`,
      placeholder, ...noHistory,
      chart: { lines: [{ name: "CPU", role: "primary", points: cpuPoints }], min: 0, max: cpuMax, ticks: [`${tickLabel(cpuMax)}%`, `${tickLabel(cpuMax / 2)}%`, "0"], fill: true, formatValue: (value) => `${value.toFixed(1)}%`, ariaLabel: `${container.name} CPU 사용률 그래프` },
    };

    const memText = formatMemory(container.memoryBytes).split(" ");
    const memMax = limit ?? niceCeil(Math.max(1, maxOf(memPoints) * 1.4 / MiB)) * MiB;
    const memory: MetricSpec = {
      key: "memory", keepHeader: true, title: "메모리", value: memText[0], unit: memText[1], value2: limit ? `/ ${formatMemory(limit)} 제한` : "제한 없음",
      placeholder, ...noHistory,
      chart: { lines: [{ name: "메모리", role: "primary", points: memPoints }], min: 0, max: memMax, ticks: [formatMemory(memMax), formatMemory(memMax / 2), "0"], fill: true, threshold: limit ? { value: limit * 0.9, opacity: 0.7 } : null, formatValue: (value) => formatMemory(value), ariaLabel: `${container.name} 메모리 사용량 그래프` },
    };

    const netScale = scaleFor(maxOf(rx, tx));
    const rxNow = live?.rates.rx ?? [...rx].reverse().find((point) => point.v != null)?.v ?? null;
    const txNow = live?.rates.tx ?? [...tx].reverse().find((point) => point.v != null)?.v ?? null;
    const rxText = formatRate(rxNow);
    const network: MetricSpec = {
      key: "network", keepHeader: true, title: "네트워크", value: rxNow == null ? "—" : `↓ ${rxText.amount}`, unit: rxText.unit, value2: txNow == null ? undefined : `↑ ${formatRateText(txNow)}`, legend: ["수신", "송신"], placeholder, ...noHistory,
      chart: { lines: [{ name: "수신", role: "primary", points: rx }, { name: "송신", role: "secondary", points: tx }], min: 0, max: netScale.top * netScale.divisor, ticks: [`${tickLabel(netScale.top)} ${netScale.unit}`, tickLabel(netScale.top / 2), "0"], formatValue: (value) => formatRateText(value), ariaLabel: `${container.name} 네트워크 송수신 그래프` },
    };

    const diskScale = scaleFor(maxOf(rd, wr));
    const rdNow = live?.rates.rd ?? [...rd].reverse().find((point) => point.v != null)?.v ?? null;
    const wrNow = live?.rates.wr ?? [...wr].reverse().find((point) => point.v != null)?.v ?? null;
    const rdText = formatRate(rdNow);
    const disk: MetricSpec = {
      key: "disk", keepHeader: true, title: "디스크 I/O", value: rdNow == null ? "—" : `읽기 ${rdText.amount}`, unit: rdText.unit, value2: wrNow == null ? undefined : `쓰기 ${formatRateText(wrNow)}`, legend: ["읽기", "쓰기"], placeholder, ...noHistory,
      chart: { lines: [{ name: "읽기", role: "primary", points: rd }, { name: "쓰기", role: "secondary", points: wr }], min: 0, max: diskScale.top * diskScale.divisor, ticks: [`${tickLabel(diskScale.top)} ${diskScale.unit}`, tickLabel(diskScale.top / 2), "0"], formatValue: (value) => formatRateText(value), ariaLabel: `${container.name} 디스크 읽기 쓰기 그래프` },
    };
    return [cpu, memory, network, disk];
  }, [container, points, historyLoaded, running, cores, limit, from, to, now, live]);

  if (!container) {
    return <div className="content"><div className="state-block is-compact"><div className="state-title">컨테이너를 찾을 수 없음</div><div className="state-body">목록에서 사라졌거나 삭제된 컨테이너입니다. 목록으로 돌아가 다른 컨테이너를 선택하세요.</div></div></div>;
  }

  const kind = containerKind(container);
  const firstT = points.length ? points[0].t : null;
  const covered = running && container.state !== "restarting" && points.length >= 2 && firstT != null && firstT > from + (to - from) * 0.04;
  const showBanner = !running || container.state === "restarting";
  const finished = container.finishedAt ? formatDateTime(container.finishedAt) : null;
  const bannerTitle = container.state === "restarting" ? "재시작을 반복하고 있습니다" : "중지된 컨테이너";
  const bannerBody = container.state === "restarting"
    ? `${container.restartCount ? `재시작 ${container.restartCount}회 · ` : ""}${container.status}`
    : [finished && finished !== "—" ? `종료 ${finished}` : container.status, container.exitCode != null ? `종료 코드 ${container.exitCode}` : null, container.exitCode === 0 ? "정상 종료" : null].filter(Boolean).join(" · ");
  const info: Array<{ k: string; v: string; dot?: "green" | "orange" | "hollow"; mono?: boolean; copy?: boolean }> = [
    { k: "상태", v: `${containerStatusLabel(container)}${container.state === "exited" && container.exitCode != null ? ` (코드 ${container.exitCode})` : ""}`, dot: kind === "running" ? "green" : kind === "problem" ? "orange" : "hollow" },
    { k: "가동 시간", v: running ? containerUptimeText(container, now) : "—" },
    { k: "재시작 횟수", v: container.restartCount == null ? "—" : `${container.restartCount}회` },
    { k: "이미지", v: container.image, mono: true },
    { k: "컨테이너 ID", v: container.id.slice(0, 12), mono: true, copy: true },
    { k: "생성", v: formatDateTime(container.createdAt) },
    { k: "시작", v: formatDateTime(container.startedAt) },
    { k: "메모리 제한", v: limit ? formatMemory(limit) : "없음" },
  ];
  const startLabel = `${RANGE_LABEL[range] ?? range} 전`;

  return <div className="content">
    <ConnectionBanner disconnected={state === "disconnected"} stale={staleInfo} hasSnapshot={!!snapshot} lastReceivedAt={lastReceivedAt} retryAt={retryAt} now={now} onRetry={onRetry}/>
    <div className="content-body is-detail" style={{ opacity: stale ? 0.62 : 1 }}>
    {showBanner && <Banner><StatusDot kind={kind === "problem" ? "orange" : "hollow"}/><strong>{bannerTitle}</strong><span className="banner-text">{bannerBody}</span></Banner>}
    <div className="detail-actions">
      {controlEnabled
        ? <ContainerActions variant="detail" container={container} enabled={controlEnabled} pending={pending} onRun={onAction} onTerminal={onTerminal} onDelete={onDelete} onLogs={onLogs}/>
        : <>
          <span className="detail-hint"><Icon name="info" size={13}/>{snapshot?.docker.controlEnabled === false ? "시작·종료는 에이전트에서 켜야 합니다" : "시작·종료는 에이전트 업데이트가 필요합니다"}</span>
          <ContainerActions variant="detail" container={container} enabled={false} onRun={onAction} onTerminal={onTerminal} onDelete={onDelete} onLogs={onLogs}/>
        </>}
    </div>
    <section className="info-grid" aria-label="컨테이너 정보">
      {(more ? info : info.slice(0, 4)).map((item) => <div className="info-cell" key={item.k}>
        <span className="info-key">{item.k}</span>
        <span className={`info-value ${item.mono ? "is-mono" : ""}`}>{item.dot && <StatusDot kind={item.dot}/>}{item.v}
          {item.copy && <button className="copy-btn" aria-label={copied ? "복사됨" : "컨테이너 ID 복사"} title={copied ? "복사됨" : "컨테이너 ID 복사"} onClick={() => { void navigator.clipboard?.writeText(container.id).then(() => { setCopied(true); window.setTimeout(() => setCopied(false), 1400); }).catch(() => undefined); }}><Icon name={copied ? "check" : "copy"} size={12}/></button>}
        </span>
      </div>)}
    </section>
    <button type="button" className={`link-btn info-more ${more ? "is-open" : ""}`} aria-expanded={more} onClick={toggleMore}><Icon name="row-chevron" size={7}/>{more ? "간단히" : "자세히"}</button>
    <PortsSection container={container} links={links} notice={portSource?.agentMissing ? <PortsNotice source={portSource} now={now} onOpenSettings={onOpenSettings ?? (() => undefined)}/> : undefined}/>
    {covered && <div className="coverage"><Icon name="info" size={14}/>{RANGE_LABEL[range] ?? range} 중 {formatSpan(to - (firstT as number))}만 기록되어 있습니다. 에이전트가 수집한 구간만 표시합니다.</div>}
    <div className="metric-grid">
      {specs.map((spec) => <MetricSection key={spec.key} spec={spec} from={from} to={to} height={height} stale={stale} startLabel={startLabel} labelWidth={52}/>)}
    </div>
    </div>
  </div>;
}
