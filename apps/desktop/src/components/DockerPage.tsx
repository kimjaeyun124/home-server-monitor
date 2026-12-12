import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { AgentSnapshot, ConnectionState, ContainerAction, ContainerMetrics } from "../types";
import { hostCpuPercent, memoryLimit, sortContainers, summarizeDocker, type SortDir, type SortKey } from "../lib/docker";
import { containerKind, containerStatusLabel, containerStatusSub, containerUptimeText, formatClock, formatMemory, formatMemoryTotal, formatPercentValue } from "../lib/format";
import type { ContainerLive } from "../lib/useContainerLive";
import type { PendingAction } from "../lib/useContainerActions";
import { ContainerActions } from "./ContainerActions";
import { CubeGlyph, Icon } from "./Icons";
import { PortChips, PortsNotice } from "./Ports";
import type { LinkContext } from "../lib/links";
import type { PortSource } from "../lib/sshPorts";
import type { StaleInfo } from "../lib/lastKnown";
import { ConnectionBanner } from "./ConnectionBanner";
import { Segmented } from "./Toolbar";
import { StatusDot } from "./Sidebar";

type Filter = "all" | "running" | "stopped" | "problem";

interface DockerPageProps {
  state: ConnectionState;
  snapshot: AgentSnapshot | null;
  live: Record<string, ContainerLive>;
  query: string;
  onClearQuery: () => void;
  stacked: boolean;
  now: number;
  lastReceivedAt: number | null;
  retryAt: number | null;
  onSelect: (id: string) => void;
  onRetry: () => void;
  onGoOverview: () => void;
  serverName: string;
  /** 에이전트가 컨테이너 시작·종료·재시작을 받는지 */
  controlEnabled: boolean;
  pending: Record<string, PendingAction>;
  onAction: (container: ContainerMetrics, action: ContainerAction) => void;
  /** 있으면 실행 중인 컨테이너마다 터미널 단추를 보여 줍니다. */
  onTerminal?: (container: ContainerMetrics) => void;
  /** 있으면 컨테이너마다 "로그" 단추를 보여 줍니다(Docker 명령 입력줄에서 logs를 실행합니다). */
  onLogs?: (container: ContainerMetrics) => void;
  /** 포트 정보의 출처(구버전 에이전트면 SSH로 가져오기 안내) */
  portSource?: PortSource;
  /** 웹 포트를 누르면 브라우저로 여는 링크(Tailscale 주소가 기본) */
  links?: LinkContext;
  onOpenSettings?: () => void;
  /** 지금 볼 수 없어 마지막으로 본 목록을 대신 보여 주는 중이면 그 이유(서버를 재시동하는 동안 · 앱을 켰는데 서버에 못 닿을 때). 이때 `snapshot`은 마지막으로 본 스냅샷입니다. */
  stale?: StaleInfo | null;
}

function sparkPath(samples: ContainerLive["points"], cores: number | null): string {
  // 결측치를 제외한 순서로 양 끝까지 균등하게 고릅니다. 전체 기록을 별도 배열로 복사하지 않습니다.
  let valid = 0;
  for (const sample of samples) if (sample.cpu != null) valid++;
  if (valid < 2) return "";
  const count = Math.min(valid, 40);
  const points: number[] = [];
  let cursor = 0, ordinal = 0;
  for (let i = 0; i < count; i++) {
    const target = Math.round((i / (count - 1)) * (valid - 1));
    if (valid === samples.length) {
      points.push(samples[target].cpu! / (cores || 1));
      continue;
    }
    while (cursor < samples.length) {
      const cpu = samples[cursor++].cpu;
      if (cpu == null) continue;
      if (ordinal++ === target) { points.push(cpu / (cores || 1)); break; }
    }
  }
  // 거의 놀고 있는 컨테이너의 작은 흔들림이 꽉 찬 스파이크처럼 보이지 않도록, 눈금 최댓값은 호스트의 4% 밑으로 내려가지 않게 합니다.
  const max = Math.max(Math.max(...points) * 1.15, 4);
  return points.map((value, index) => `${index ? "L" : "M"}${((index / (points.length - 1)) * 100).toFixed(1)} ${(19 - (value / max) * 18).toFixed(1)}`).join(" ");
}

function Spark({ path, className }: { path: string; className?: string }) {
  return <svg className={className} viewBox="0 0 100 20" preserveAspectRatio="none" aria-hidden="true"><path d={path} fill="none" vectorEffect="non-scaling-stroke"/></svg>;
}

const GROUP_SIZE = 12;

// 행마다 관찰자를 만들지 않고 근처 묶음만 그립니다. 카드 높이는 포트와 버튼 줄 수에 따라 다릅니다.
function DockerRowGroup({ start, count, stacked, render }: {
  start: number; count: number; stacked: boolean; render: (index: number) => ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const [nearby, setNearby] = useState(start < GROUP_SIZE * 2);
  const [focused, setFocused] = useState(false);
  const height = useRef(0);
  const mounted = nearby || focused;

  useEffect(() => {
    const group = ref.current!;
    const observer = new IntersectionObserver(([entry]) => {
      setNearby(entry.isIntersecting);
    }, { root: group.closest(".main-scroll"), rootMargin: "480px 0px" });
    observer.observe(group);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    if (!stacked || !mounted) return;
    const observer = new ResizeObserver(([entry]) => { height.current = entry.contentRect.height / count; });
    observer.observe(ref.current!);
    return () => observer.disconnect();
  }, [count, stacked, mounted]);

  return <div ref={ref} role={!stacked && mounted ? "rowgroup" : undefined} aria-hidden={!mounted || undefined}
    style={mounted ? undefined : { height: count * (stacked ? height.current || 112 : 56) }}
    onFocus={() => setFocused(true)}
    onBlur={(event) => { if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false); }}>
    {mounted && Array.from({ length: count }, (_, i) => render(start + i))}
  </div>;
}

const RANKING_KEY = "hsm.dockerRanking";
const readOpen = () => { try { return window.localStorage.getItem(RANKING_KEY) === "1"; } catch { return false; } };

function rankingRows(containers: ContainerMetrics[], key: "cpu" | "mem", cores: number | null, hostTotal: number | null) {
  const value = (item: ContainerMetrics) => key === "cpu" ? hostCpuPercent(item, cores) ?? 0 : item.memoryBytes ?? 0;
  const sorted = containers.filter((item) => item.state === "running").sort((a, b) => value(b) - value(a));
  const sum = sorted.reduce((total, item) => total + value(item), 0) || 1;
  const top = sorted.slice(0, 5), rest = sorted.slice(5);
  const max = top.length ? value(top[0]) || 1 : 1;
  const format = (amount: number) => key === "cpu" ? formatPercentValue(amount, 1) : formatMemory(amount);
  const rows = top.map((item, index) => {
    const limit = memoryLimit(item, hostTotal);
    const nearLimit = key === "mem" && limit != null && (item.memoryBytes ?? 0) / limit >= 0.9;
    return { id: item.id, name: item.name, value: format(value(item)), share: `${Math.round((value(item) / sum) * 100)}%`, width: (value(item) / max) * 100, tone: nearLimit ? "warning" : index === 0 ? "top" : "soft", strong: index === 0, open: true };
  });
  if (rest.length) {
    const restSum = rest.reduce((total, item) => total + value(item), 0);
    rows.push({ id: "rest", name: `기타 ${rest.length}개`, value: format(restSum), share: `${Math.round((restSum / sum) * 100)}%`, width: (restSum / max) * 100, tone: "soft", strong: false, open: false });
  }
  return rows;
}

export function DockerPage({ state, snapshot, stacked, live, query, onClearQuery, now, lastReceivedAt, retryAt, onSelect, onRetry, onGoOverview, serverName, controlEnabled, pending, onAction, onTerminal, onLogs, portSource, links, onOpenSettings, stale = null }: DockerPageProps) {
  const controlOn = controlEnabled && !stale; // 마지막 목록을 보여 주는 동안은 에이전트로 시작 · 종료 · 재시작을 보낼 수 없습니다.
  const hasActions = controlOn || !!onTerminal || !!onLogs;
  const [filter, setFilter] = useState<Filter>("all");
  const [sortKey, setSortKey] = useState<SortKey>("status");
  const [sortDir, setSortDir] = useState<SortDir>("desc");
  const [rankOpen, setRankOpen] = useState(readOpen);
  useEffect(() => { try { window.localStorage.setItem(RANKING_KEY, rankOpen ? "1" : "0"); } catch { /* 저장하지 못해도 이번 실행에서는 적용됩니다. */ } }, [rankOpen]);

  const docker = snapshot?.docker;
  const summary = useMemo(() => summarizeDocker(snapshot), [snapshot]);
  const cores = summary.cores;
  const hostTotal = summary.hostMemoryTotal;
  const isLoading = !snapshot && state !== "disconnected";
  const isUnreachable = !!snapshot && !docker?.available;
  const isEmpty = !!snapshot && !!docker?.available && docker.containers.length === 0;
  const isDisconnected = state === "disconnected";
  /** 서버에 닿지 않는데 보여 줄 목록도 없음(처음부터 연결이 안 됨) */
  const isOffline = !snapshot && isDisconnected;
  const dimmed = (isDisconnected && !!snapshot) || !!stale;
  const showData = !!docker?.available && docker.containers.length > 0;

  const containers = docker?.containers ?? [];
  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const filtered = containers.filter((item) => {
      const kind = containerKind(item);
      if (filter === "running" && kind !== "running") return false;
      if (filter === "stopped" && kind !== "stopped") return false;
      if (filter === "problem" && kind !== "problem") return false;
      return !needle || `${item.name} ${item.image} ${item.id}`.toLowerCase().includes(needle);
    });
    return sortContainers(filtered, sortKey, sortDir, cores);
  }, [containers, query, filter, sortKey, sortDir, cores]);

  const cpuRank = useMemo(() => rankOpen ? rankingRows(containers, "cpu", cores, hostTotal) : [], [rankOpen, containers, cores, hostTotal]);
  const memRank = useMemo(() => rankOpen ? rankingRows(containers, "mem", cores, hostTotal) : [], [rankOpen, containers, cores, hostTotal]);

  const dockerCpu = summary.cpuHost;
  const otherCpu = dockerCpu != null && summary.hostCpu != null ? Math.max(0, summary.hostCpu - dockerCpu) : null;
  const dockerMem = summary.memoryBytes;
  const otherMem = dockerMem != null && summary.hostMemoryUsed != null ? Math.max(0, summary.hostMemoryUsed - dockerMem) : null;

  const toggleSort = (key: SortKey) => {
    if (key === sortKey) setSortDir(sortDir === "asc" ? "desc" : "asc");
    else { setSortKey(key); setSortDir(key === "name" ? "asc" : "desc"); }
  };
  const filterOptions = [
    { value: "all", label: "전체" }, { value: "running", label: "실행 중" }, { value: "stopped", label: "중지" }, { value: "problem", label: "문제" },
  ];
  const filterCount: Record<Filter, number> = { all: summary.total, running: summary.running, stopped: summary.stopped, problem: summary.problem };
  // 칸: 이름 · 상태 · 포트 · CPU · 메모리 · (작업) · 화살표. 네트워크 · 디스크 I/O · 가동 시간은 상세 화면에 있습니다(상태 칸에는 가동 시간을 작게 보여 줍니다).
  const headers: Array<{ key: SortKey | null; label: string; align: "left" | "right"; hidden?: boolean }> = [
    { key: "name", label: "이름", align: "left" }, { key: "status", label: "상태", align: "left" }, { key: null, label: "포트", align: "left" },
    { key: "cpu", label: "CPU", align: "right" }, { key: "mem", label: "메모리", align: "right" },
    ...(hasActions ? [{ key: null, label: "작업", align: "right" as const, hidden: true }] : []),
    { key: null, label: "", align: "right" },
  ];
  const openRow = (id: string) => ({
    onClick: () => onSelect(id),
    onKeyDown: (event: React.KeyboardEvent) => { if (event.target === event.currentTarget && (event.key === "Enter" || event.key === " ")) { event.preventDefault(); onSelect(id); } },
  });

  const rowAt = (index: number) => {
    const item = visible[index];
    const running = item.state === "running";
    const liveItem = live[item.id];
    const limit = memoryLimit(item, hostTotal);
    const base = limit ?? hostTotal ?? item.memoryBytes ?? 1;
    const memPct = running && item.memoryBytes != null ? Math.min(100, (item.memoryBytes / base) * 100) : 0;
    return {
      item, running, kind: containerKind(item), cpu: running ? formatPercentValue(hostCpuPercent(item, cores), 1) : "—",
      spark: running && liveItem ? sparkPath(liveItem.points, cores) : "", mem: running ? formatMemory(item.memoryBytes) : "—", memLimit: running && limit ? `/ ${formatMemory(limit)}` : "",
      memPct, memWarn: running && limit != null && (item.memoryBytes ?? 0) / limit >= 0.9,
      status: containerStatusLabel(item), sub: containerStatusSub(item),
    };
  };

  const renderRows = (render: (row: ReturnType<typeof rowAt>, index: number) => ReactNode) => {
    const count = visible.length;
    const renderAt = (index: number) => render(rowAt(index), index);
    if (count <= 60) return Array.from({ length: count }, (_, index) => renderAt(index));
    return Array.from({ length: Math.ceil(count / GROUP_SIZE) }, (_, group) => {
      const start = group * GROUP_SIZE;
      return <DockerRowGroup key={start} start={start} count={Math.min(GROUP_SIZE, count - start)} stacked={stacked} render={renderAt}/>;
    });
  };

  return <div className="content">
    <ConnectionBanner disconnected={isDisconnected && !isOffline} stale={stale} hasSnapshot={!!snapshot} lastReceivedAt={lastReceivedAt} retryAt={retryAt} now={now} onRetry={onRetry}/>
    <div className="content-body is-docker" style={{ opacity: dimmed ? 0.62 : 1 }}>

    {(!isUnreachable && !isEmpty && !isOffline || isLoading) && <section className="dsum" aria-label="Docker 요약">
      <div className="dsum-filter">
        <div className="dsum-label">컨테이너</div>
        {isLoading
          ? <span className="dsum-loading">불러오는 중…</span>
          : <Segmented label="상태 필터" options={filterOptions} value={filter} onChange={(value) => setFilter(value as Filter)} dense trailing={(option) => <span className="seg-count"> {filterCount[option.value as Filter]}</span>}/>}
      </div>
      <div className="dsum-metric" title={cores ? `호스트 ${cores}코어 = 100% 기준 · 기타 프로세스 ${otherCpu == null ? "—" : `${otherCpu.toFixed(1)}%`}${summary.hostCpu == null ? "" : ` · 호스트 전체 ${Math.round(summary.hostCpu)}%`}` : undefined}>
        <button type="button" className={`dsum-label dsum-toggle ${rankOpen ? "is-open" : ""}`} aria-expanded={rankOpen} aria-controls="docker-ranking" title="눌러서 사용량 상위 보기" onClick={() => setRankOpen((open) => !open)}>Docker CPU<Icon name="row-chevron" size={7}/></button>
        <div className="dsum-value"><span className="dsum-big">{isLoading || dockerCpu == null ? "—" : dockerCpu.toFixed(1)}</span><span className="dsum-unit">%</span><span className="dsum-aux">{!isLoading && dockerCpu != null && cores ? `${((dockerCpu / 100) * cores).toFixed(2)} 코어` : ""}</span></div>
        <div className="share-bar" role="img" aria-label={`Docker CPU ${dockerCpu?.toFixed(1) ?? "—"}퍼센트${otherCpu == null ? "" : `, 기타 프로세스 ${otherCpu.toFixed(1)}퍼센트`}`}>{!isLoading && dockerCpu != null && <><span className="is-docker" style={{ width: `${Math.min(100, dockerCpu)}%` }}/><span className="is-other" style={{ width: `${Math.min(100 - Math.min(100, dockerCpu), otherCpu ?? 0)}%` }}/></>}</div>
      </div>
      <div className="dsum-metric" title={hostTotal ? `호스트 메모리 ${formatMemoryTotal(hostTotal)} 기준 · 기타 프로세스 ${formatMemory(otherMem)}${summary.hostMemoryUsed != null ? ` · 여유 ${formatMemory(Math.max(0, hostTotal - summary.hostMemoryUsed))}` : ""}` : undefined}>
        <button type="button" className={`dsum-label dsum-toggle ${rankOpen ? "is-open" : ""}`} aria-expanded={rankOpen} aria-controls="docker-ranking" title="눌러서 사용량 상위 보기" onClick={() => setRankOpen((open) => !open)}>Docker 메모리<Icon name="row-chevron" size={7}/></button>
        <div className="dsum-value"><span className="dsum-big">{isLoading || dockerMem == null ? "—" : formatMemory(dockerMem).split(" ")[0]}</span><span className="dsum-unit">{isLoading || dockerMem == null ? "GB" : formatMemory(dockerMem).split(" ")[1]}</span><span className="dsum-aux">{!isLoading && hostTotal ? `/ ${formatMemoryTotal(hostTotal)}` : ""}</span></div>
        <div className="share-bar" role="img" aria-label={`Docker 메모리 ${formatMemory(dockerMem)}${otherMem == null ? "" : `, 기타 프로세스 ${formatMemory(otherMem)}`}`}>{!isLoading && dockerMem != null && hostTotal ? <><span className="is-docker" style={{ width: `${(dockerMem / hostTotal) * 100}%` }}/><span className="is-other" style={{ width: `${((otherMem ?? 0) / hostTotal) * 100}%` }}/></> : null}</div>
      </div>
    </section>}

    {showData && <section className="list" aria-label="컨테이너 목록">
      <h2 className="sr-only">컨테이너</h2>
      {rankOpen && <section className="ranking" id="docker-ranking" aria-label="리소스 사용 상위">
        <div className="ranking-grid">
          {[{ title: "CPU", note: "호스트 대비 %", rows: cpuRank }, { title: "메모리", note: "사용량", rows: memRank }].map((group) => <div className="ranking-col" key={group.title}>
            <div className="ranking-head"><strong>{group.title}</strong><span>{group.note}</span></div>
            {group.rows.map((row) => <button key={row.id} className="ranking-row" aria-label={`${row.name} ${row.value}, 상세 보기`} disabled={!row.open} onClick={() => row.open && onSelect(row.id)}>
              <span className={`ranking-name ${row.strong ? "is-strong" : ""} ${row.open ? "" : "is-muted"}`}>{row.name}</span>
              <span className="ranking-track"><span className={`ranking-fill is-${row.tone}`} style={{ width: `${Math.min(100, row.width)}%` }}/></span>
              <span className={`ranking-value ${row.strong ? "is-strong" : ""}`}>{row.value}</span>
              <span className="ranking-share">{row.share}</span>
            </button>)}
          </div>)}
        </div>
        <p className="ranking-note">실행 중인 컨테이너 기준 · 막대는 가장 많이 쓰는 컨테이너 대비 · 오른쪽 %는 Docker 합계 중 비중</p>
      </section>}

      {portSource && <PortsNotice source={portSource} now={now} onOpenSettings={onOpenSettings ?? (() => undefined)}/>}

      {!stacked && visible.length > 0 && <div className="table-wrap"><div className={`dtable ${hasActions ? "has-actions" : ""}`} role="table" aria-label="컨테이너 표" aria-rowcount={visible.length + 1}>
        <div className="dtable-row dtable-head" role="row" aria-rowindex={1}>
          {headers.map((header, index) => <span key={index} role="columnheader" aria-sort={header.key && header.key === sortKey ? (sortDir === "asc" ? "ascending" : "descending") : header.key ? "none" : undefined} style={{ textAlign: header.align }}>
            {header.key ? <button className={`sort-btn ${header.key === sortKey ? "is-active" : ""}`} onClick={() => toggleSort(header.key!)}>{header.label}<span aria-hidden="true">{header.key === sortKey ? (sortDir === "asc" ? "↑" : "↓") : ""}</span></button> : header.hidden ? <span className="sr-only">{header.label}</span> : header.label}
          </span>)}
        </div>
        {renderRows((row, index) => {
          const up = containerUptimeText(row.item, now);
          return <div key={row.item.id} className="dtable-row dtable-body" role="row" aria-rowindex={index + 2} tabIndex={0} aria-label={`${row.item.name}, ${row.status}, 상세 보기`} {...openRow(row.item.id)}>
            <span role="cell" className="cell-name"><span className="cell-title">{row.item.name}</span><span className="cell-image">{row.item.image}</span></span>
            <span role="cell" className="cell-status"><span className="cell-state"><StatusDot kind={row.kind === "running" ? "green" : row.kind === "problem" ? "orange" : "hollow"}/>{row.status}<span className="cell-sub">{row.sub}</span></span>{up !== "—" && <span className="cell-uptime">{up}</span>}</span>
            <span role="cell" className="cell-ports"><PortChips container={row.item} links={links}/></span>
            <span role="cell" className="cell-cpu"><Spark className="spark" path={row.spark}/><span className={`cell-num ${row.running ? "" : "is-dim"}`}>{row.cpu}</span></span>
            <span role="cell" className="cell-mem"><span className="mini-bar"><span className={row.memWarn ? "is-warning" : ""} style={{ width: `${row.memPct}%` }}/></span><span className={`cell-mem-text ${row.running ? "" : "is-dim"}`}>{row.mem} <small>{row.memLimit}</small></span></span>
            {hasActions && <span role="cell" className="cell-actions"><ContainerActions variant="row" container={row.item} enabled={controlOn} pending={pending[row.item.id]} onRun={onAction} onTerminal={onTerminal} onLogs={onLogs}/></span>}
            <span role="cell" className="cell-chevron"><Icon name="row-chevron" size={8}/></span>
          </div>;
        })}
      </div></div>}

      {stacked && visible.length > 0 && <div className="stack">{renderRows((row) => {
        const up = containerUptimeText(row.item, now);
        return <div key={row.item.id} className="stack-row" role="button" tabIndex={0} aria-label={`${row.item.name}, ${row.status}, 상세 보기`} {...openRow(row.item.id)}>
          <span className="stack-top"><StatusDot kind={row.kind === "running" ? "green" : row.kind === "problem" ? "orange" : "hollow"}/><span className="stack-name">{row.item.name}</span><span className="stack-status">{[`${row.status} ${row.sub}`.trim(), up !== "—" ? up : ""].filter(Boolean).join(" · ")}</span></span>
          <span className="stack-metrics">
            <span className="stack-metric"><span className="stack-label">CPU</span><Spark className="spark is-flex" path={row.spark}/><span className={`cell-num ${row.running ? "" : "is-dim"}`}>{row.cpu}</span></span>
            <span className="stack-metric"><span className="stack-label">메모리</span><span className="mini-bar is-flex"><span className={row.memWarn ? "is-warning" : ""} style={{ width: `${row.memPct}%` }}/></span><span className={`cell-num is-wide ${row.running ? "" : "is-dim"}`}>{row.mem}</span></span>
          </span>
          {(hasActions || (row.item.ports?.length ?? 0) > 0 || row.item.networkMode === "host") && <span className="stack-foot"><span className="stack-ports"><PortChips container={row.item} budget={260} links={links}/></span>{hasActions && <ContainerActions variant="row" container={row.item} enabled={controlOn} pending={pending[row.item.id]} onRun={onAction} onTerminal={onTerminal} onLogs={onLogs}/>}</span>}
        </div>;
      })}</div>}

      {visible.length === 0 && <div className="no-results">조건과 일치하는 컨테이너가 없습니다. <button className="link" onClick={() => { setFilter("all"); onClearQuery(); }}>필터 지우기</button></div>}
    </section>}

    {isLoading && <section className="loading-list" aria-label="불러오는 중">
      <div className="loading-note"><Icon name="spinner" size={14} className="spin"/>컨테이너 목록과 사용량을 불러오는 중…</div>
      {[60, 45, 70, 50, 64, 40].map((width, index) => <div className="loading-row" key={index}><i style={{ width: `${width}%` }}/><i style={{ width: "70%" }}/><i style={{ width: "80%" }}/><i style={{ width: "80%" }}/><i style={{ width: "60%" }}/></div>)}
    </section>}

    {isOffline && <div className="state-block">
      <span className="state-icon is-warning"><CubeGlyph size={40} alert/></span>
      <div className="state-title">서버에 연결할 수 없음</div>
      <div className="state-body">{serverName}에 닿지 못해 Docker 목록을 아직 불러오지 못했습니다. 서버가 켜져 있는지, 이 Mac의 네트워크(Tailscale 포함)가 연결되어 있는지 확인해 주세요. 연결되면 자동으로 보여 드립니다.</div>
      <div className="state-hint">{retryAt ? `${Math.max(0, Math.ceil((retryAt - now) / 1000))}초 후 다시 시도합니다` : "다시 연결을 시도하고 있습니다"}</div>
      <div className="state-actions"><button className="btn" onClick={onRetry}>지금 재시도</button></div>
    </div>}

    {isUnreachable && <div className="state-block">
      <span className="state-icon is-warning"><CubeGlyph size={40} alert/></span>
      <div className="state-title">Docker 엔진에 연결할 수 없음</div>
      <div className="state-body">{docker?.error ?? "에이전트가 Docker 소켓에 접근하지 못했습니다(권한 거부)."} 서버의 CPU·메모리 등 다른 지표는 정상적으로 수집 중입니다.</div>
      <div className="state-hint">마지막 시도 {formatClock(snapshot?.collectedAt)} · 5초마다 자동으로 다시 시도합니다</div>
      <div className="state-actions"><button className="btn" onClick={onRetry}>지금 재시도</button><button className="btn" onClick={onGoOverview}>개요로 이동</button></div>
    </div>}

    {isEmpty && <div className="state-block is-compact">
      <span className="state-icon"><CubeGlyph size={40}/></span>
      <div className="state-title">컨테이너 없음</div>
      <div className="state-body">{serverName}의 Docker 엔진에는 연결되었지만 컨테이너가 없습니다. 컨테이너가 생기면 이 화면에 자동으로 나타납니다.</div>
    </div>}
    </div>
  </div>;
}
