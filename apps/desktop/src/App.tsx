import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { createAgentWebSocket, getContainerHistory, getHistory, getSnapshot, getWebSocketTicket, testAgentConnection } from "./api";
import { deleteServerCredential, loadConfig, persistConfig, readServerCredential, saveServer } from "./native";
import type { AgentSnapshot, AppConfig, ConnectionState, ContainerHistoryResponse, HistoryResponse, MetricHistoryPoint, ServerProfile } from "./types";
import type { MetricChartSeries } from "./components/MetricChart";
import { defaultConfig } from "./types";
import "./App.css";

type Page = "overview" | "docker" | "settings";
const HISTORY_RANGE_OPTIONS = [
  { value: "5m", label: "5분" },
  { value: "15m", label: "15분" },
  { value: "1h", label: "1시간" },
  { value: "6h", label: "6시간" },
  { value: "24h", label: "24시간" },
  { value: "7d", label: "7일" },
] as const;
const MetricChart = lazy(() => import("./components/MetricChart").then((module) => ({ default: module.MetricChart })));

function Icon({ name, size = 17 }: { name: string; size?: number }) {
  const paths: Record<string, ReactNode> = {
    overview: <><rect x="3" y="3" width="7" height="7" rx="1.4"/><rect x="14" y="3" width="7" height="7" rx="1.4"/><rect x="3" y="14" width="7" height="7" rx="1.4"/><rect x="14" y="14" width="7" height="7" rx="1.4"/></>,
    docker: <><rect x="3" y="6" width="18" height="14" rx="2"/><path d="M7 6V3h3v3m2 0V3h3v3m2 0V3h3v3M7 10h.01M11 10h.01M15 10h.01M7 14h.01M11 14h.01M15 14h.01M3 12H1m2 4H1m20-4h2c0 4-3 7-8 7H8"/></>,
    settings: <><circle cx="12" cy="12" r="3"/><path d="m19.4 15 .1.1 1.4 1.1-1.4 2.4-1.7-.7a8 8 0 0 1-1.7 1l-.3 1.8h-2.8l-.3-1.8a8 8 0 0 1-1.7-1l-1.7.7-1.4-2.4 1.4-1.1a7 7 0 0 1 0-2l-1.4-1.1 1.4-2.4 1.7.7a8 8 0 0 1 1.7-1l.3-1.8h2.8l.3 1.8a8 8 0 0 1 1.7 1l1.7-.7 1.4 2.4-1.4 1.1a7 7 0 0 1 0 2Z"/></>,
    server: <><rect x="3" y="3" width="18" height="8" rx="2"/><rect x="3" y="13" width="18" height="8" rx="2"/><path d="M7 7h.01M7 17h.01M11 7h6M11 17h6"/></>,
    plus: <path d="M12 5v14m-7-7h14"/>, arrow: <path d="m9 18 6-6-6-6"/>,
    refresh: <><path d="M20 7v5h-5M4 17v-5h5"/><path d="M5.6 9A7 7 0 0 1 18 6l2 2M4 16l2 2a7 7 0 0 0 12.4-3"/></>,
    collapse: <><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M9 4v16m5-11 3 3-3 3"/></>,
    terminal: <><rect x="3" y="4" width="18" height="16" rx="2"/><path d="m7 9 3 3-3 3m6 0h4"/></>,
    pause: <><path d="M8 5v14m8-14v14"/></>, play: <path d="m8 5 11 7-11 7z"/>,
    search: <><circle cx="10.8" cy="10.8" r="6.8"/><path d="m16 16 4.5 4.5"/></>, close: <path d="m6 6 12 12M18 6 6 18"/>, check: <path d="m5 12 4 4L19 6"/>, chevron: <path d="m7 10 5 5 5-5"/>,
    pulse: <path d="M3 12h4l3-8 4 16 3-8h4"/>, gauge: <><path d="M4.5 18a8.5 8.5 0 1 1 15 0"/><path d="m12 13 4-4M7 18h10"/></>, drive: <><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 14h18M7 17h.01M11 17h.01"/></>,
    network: <><circle cx="12" cy="5" r="2"/><circle cx="5" cy="18" r="2"/><circle cx="19" cy="18" r="2"/><path d="m11 7-5 9m7-9 5 9M7 18h10"/></>,
  };
  return <svg width={size + 2} height={size + 2} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{paths[name] ?? paths.server}</svg>;
}

function useAgent(profile: ServerProfile | null, refreshIntervalSeconds: number, retryNonce: number, historyRange: string, paused: boolean) {
  const [state, setState] = useState<ConnectionState>("idle");
  const [snapshot, setSnapshot] = useState<AgentSnapshot | null>(null);
  const [history, setHistory] = useState<HistoryResponse["points"]>([]);
  const [temperatureHistory, setTemperatureHistory] = useState<MetricHistoryPoint[]>([]);
  const [error, setError] = useState<string | null>(null);
  const pausedRef = useRef(paused);
  const temperatureHistoryRef = useRef<MetricHistoryPoint[]>([]);
  const lastProfileIdRef = useRef<string | null>(null);
  pausedRef.current = paused;

  useEffect(() => {
    if (lastProfileIdRef.current !== (profile?.id ?? null)) {
      temperatureHistoryRef.current = [];
      setTemperatureHistory([]);
      setHistory([]);
      lastProfileIdRef.current = profile?.id ?? null;
    }
    if (!profile) {
      setState("idle"); setSnapshot(null); setHistory([]); setTemperatureHistory([]); temperatureHistoryRef.current = []; setError(null);
      return;
    }
    let disposed = false;
    let socket: WebSocket | null = null;
    let retryTimer = 0;
    let historyTimer = 0;
    let retryCount = 0;
    let token = "";
    let lastUiUpdate = 0;

    const acceptSnapshot = (next: AgentSnapshot, force = false) => {
      if (disposed) return;
      if (!force && pausedRef.current) return;
      const now = performance.now();
      if (!force && now - lastUiUpdate < refreshIntervalSeconds * 1000) return;
      lastUiUpdate = now;
      setSnapshot(next);
      const temperature = next.system.cpu.temperatureCelsius;
      if (temperature != null && Number.isFinite(temperature)) {
        temperatureHistoryRef.current = [...temperatureHistoryRef.current, { timestamp: next.collectedAt, value: temperature }].slice(-1_000);
        setTemperatureHistory(temperatureHistoryRef.current);
      }
      setError(null); setState("connected");
    };
    const refreshHistory = async () => {
      if (!token || disposed) return;
      try {
        const response = await getHistory(profile, token, historyRange);
        if (!disposed && !pausedRef.current) setHistory(response.points);
      } catch { /* Historical data can be unavailable while live snapshots continue. */ }
    };
    const scheduleReconnect = () => {
      if (disposed) return;
      retryCount += 1;
      setState(retryCount >= 3 ? "disconnected" : "stale");
      const delay = Math.min(30_000, 1_000 * 2 ** Math.min(retryCount - 1, 5));
      retryTimer = window.setTimeout(connect, delay);
    };
    const connect = async () => {
      if (disposed) return;
      setState((current) => current === "connected" ? current : "connecting");
      try {
        if (!token) token = await readServerCredential(profile.id);
        acceptSnapshot(await getSnapshot(profile, token), true);
        await refreshHistory();
        window.clearInterval(historyTimer);
        historyTimer = window.setInterval(() => { void refreshHistory(); }, 10_000);
        const ticket = await getWebSocketTicket(profile, token);
        socket = createAgentWebSocket(profile, ticket);
        socket.onopen = () => { retryCount = 0; setState("connected"); setError(null); };
        socket.onmessage = (event) => {
          try {
            const message = JSON.parse(String(event.data)) as { type?: string; data?: AgentSnapshot } | AgentSnapshot;
            const data = "data" in message && message.data ? message.data : message as AgentSnapshot;
            if (data.system && data.docker) acceptSnapshot(data);
          } catch { setError("서버에서 읽을 수 없는 실시간 데이터를 받았습니다."); }
        };
        socket.onerror = () => setError("실시간 연결이 끊겼습니다. 다시 연결을 시도합니다.");
        socket.onclose = () => scheduleReconnect();
      } catch (cause) {
        if (disposed) return;
        setError(cause instanceof Error ? cause.message : "서버에 연결할 수 없습니다.");
        scheduleReconnect();
      }
    };
    void connect();
    return () => { disposed = true; window.clearTimeout(retryTimer); window.clearInterval(historyTimer); socket?.close(); };
  }, [profile?.id, profile?.baseUrl, refreshIntervalSeconds, retryNonce, historyRange]);
  return { state, snapshot, history, temperatureHistory, error };
}

function formatBytes(value: number | null | undefined): string {
  if (value == null || !Number.isFinite(value)) return "사용할 수 없음";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let size = value; let unit = 0;
  while (size >= 1024 && unit < units.length - 1) { size /= 1024; unit += 1; }
  return `${size.toFixed(unit > 1 ? 1 : 0)} ${units[unit]}`;
}
function formatRate(value: number | null | undefined): string { return value == null || !Number.isFinite(value) ? "사용할 수 없음" : `${formatBytes(value)}/s`; }
function formatPercent(value: number | null | undefined): string { return value == null || !Number.isFinite(value) ? "—" : `${value.toFixed(1)}%`; }
function formatUptime(seconds: number | null | undefined): string {
  if (seconds == null) return "사용할 수 없음";
  const days = Math.floor(seconds / 86_400), hours = Math.floor((seconds % 86_400) / 3_600), minutes = Math.floor((seconds % 3_600) / 60);
  return days > 0 ? `${days}일 ${hours}시간` : `${hours}시간 ${minutes}분`;
}

function StatusBadge({ state }: { state: ConnectionState }) {
  const label = { idle: "서버 없음", connecting: "연결 중", connected: "연결됨", stale: "응답 지연", disconnected: "연결 끊김" }[state];
  return <span className={`status-badge status-${state}`}><i />{label}</span>;
}

function AddServerDialog({ onClose, onSaved, config }: { onClose: () => void; onSaved: (next: AppConfig) => void; config: AppConfig }) {
  const [name, setName] = useState(""), [address, setAddress] = useState(""), [port, setPort] = useState("8787"), [token, setToken] = useState("");
  const [message, setMessage] = useState(""), [busy, setBusy] = useState(false), [tested, setTested] = useState(false);
  const buildProfile = (): ServerProfile => {
    const raw = address.trim();
    const candidate = /^https?:\/\//i.test(raw) ? raw : `http://${raw}`;
    const parsed = new URL(candidate);
    if (!parsed.hostname || parsed.username || parsed.password || parsed.hash) throw new Error("서버 주소 형식을 확인해 주세요.");
    if (parsed.protocol === "http:" && !parsed.port) parsed.port = port;
    const baseUrl = `${parsed.origin}${parsed.pathname.replace(/\/+$/, "")}`;
    return { id: crypto.randomUUID(), name: name.trim() || parsed.hostname, baseUrl, tokenStored: true };
  };
  const testConnection = async () => {
    setMessage(""); setBusy(true);
    try { const result = await testAgentConnection(buildProfile(), token.trim()); setTested(true); setMessage(`연결됨 · 응답 ${result.latencyMs} ms${result.hostname ? ` · ${result.hostname}` : ""}`); }
    catch (cause) { setTested(false); setMessage(cause instanceof Error ? cause.message : "연결에 실패했습니다."); }
    finally { setBusy(false); }
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault(); setBusy(true); setMessage("");
    try {
      const profile = buildProfile();
      const result = await testAgentConnection(profile, token.trim());
      await saveServer(profile, token.trim(), config);
      onSaved({ ...config, servers: [...config.servers.filter((server) => server.id !== profile.id), profile], activeServerId: profile.id });
      setMessage(`${result.hostname ?? profile.name} 서버를 추가했습니다.`); onClose();
    } catch (cause) { setMessage(cause instanceof Error ? cause.message : "서버를 저장하지 못했습니다."); }
    finally { setBusy(false); }
  };
  return <div className="modal-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onClose()}><form className="server-dialog" onSubmit={submit} aria-labelledby="add-server-title">
    <div className="dialog-heading"><div><div className="eyebrow">연결 설정</div><h2 id="add-server-title">서버 추가</h2></div><button type="button" className="icon-button" onClick={onClose} aria-label="닫기"><Icon name="close"/></button></div>
    <p className="dialog-description">Ubuntu 서버에서 실행 중인 모니터링 에이전트의 주소와 인증 토큰을 입력하세요.</p>
    <label>서버 이름<input value={name} onChange={(event) => setName(event.target.value)} placeholder="예: G10" required/></label>
    <label>호스트 주소<input value={address} onChange={(event) => { setAddress(event.target.value); setTested(false); }} placeholder="192.168.0.10 또는 https://g10.tailnet.ts.net" required autoFocus/></label>
    <div className="form-row"><label>HTTP 에이전트 포트<input value={port} onChange={(event) => setPort(event.target.value)} inputMode="numeric" pattern="[0-9]{1,5}" required/></label><label>접근 토큰<input value={token} onChange={(event) => { setToken(event.target.value); setTested(false); }} type="password" autoComplete="off" placeholder="에이전트 토큰" required/></label></div>
    <div className="security-note"><span className="security-lock">⌑</span><span>접근 토큰은 이 Mac의 Keychain에 저장됩니다. 일반 설정 파일에는 기록하지 않습니다.</span></div>
    {!address.trim().startsWith("https://") && <div className="transport-warning">외부 네트워크에서는 Tailscale HTTPS 주소를 사용하세요. 일반 HTTP 연결은 네트워크에서 암호화되지 않습니다.</div>}
    {message && <div className={`form-message ${tested ? "success" : ""}`} role="status">{tested && <Icon name="check" size={14}/>} {message}</div>}
    <div className="dialog-actions"><button type="button" className="button-secondary" onClick={testConnection} disabled={busy || !address || !token}>{busy ? "확인 중…" : "연결 테스트"}</button><span className="action-spacer"/><button type="button" className="button-secondary" onClick={onClose}>취소</button><button type="submit" className="button-primary" disabled={busy || !address || !token}>{busy ? "저장 중…" : "추가"}</button></div>
  </form></div>;
}

function Overview({ snapshot, state, history, temperatureHistory, onAddServer }: { snapshot: AgentSnapshot | null; state: ConnectionState; history: HistoryResponse["points"]; temperatureHistory: MetricHistoryPoint[]; onAddServer: () => void }) {
  if (state === "idle") return <div className="empty-view"><div className="empty-server-icon"><Icon name="server" size={29}/></div><h1>서버 없음</h1><p>호스트 주소와 에이전트 토큰을 입력해 첫 번째 서버를 연결하세요.</p><button className="button-primary" onClick={onAddServer}>서버 추가…</button></div>;

  const system = snapshot?.system;
  const firstNetwork = system?.networks.find((network) => network.isUp) ?? system?.networks[0];
  const historySeries = (pick: (point: HistoryResponse["points"][number]) => number | null) => history.flatMap((point) => {
    const value = pick(point);
    return value == null || !Number.isFinite(value) ? [] : [{ timestamp: point.timestamp, value }];
  });
  const cpuPoints = historySeries((point) => point.cpuPercent);
  const memoryPoints = historySeries((point) => point.memoryPercent);
  const temperature = system?.cpu.temperatureCelsius;
  const networkSeries: MetricChartSeries[] = [
    { name: "수신", color: "#1677ff", points: historySeries((point) => point.networkReceiveBytesPerSecond) },
    { name: "송신", color: "#747b84", points: historySeries((point) => point.networkSendBytesPerSecond) },
  ];
  const cpuAverage = cpuPoints.length ? cpuPoints.reduce((sum, point) => sum + point.value, 0) / cpuPoints.length : null;
  const cpuMaximum = cpuPoints.length ? Math.max(...cpuPoints.map((point) => point.value)) : null;
  const memoryUsed = system?.memory.usedBytes;
  const memoryTotal = system?.memory.totalBytes;
  const diskList = system?.disks ?? [];
  const topContainers = [...(snapshot?.docker.containers ?? [])].sort((a, b) => (b.cpuPercent ?? -1) - (a.cpuPercent ?? -1));
  const uptime = (container: AgentSnapshot["docker"]["containers"][number]) => container.startedAt ? formatUptime(Math.max(0, Math.floor((Date.now() - Date.parse(container.startedAt)) / 1000))) : "—";
  return <div className="overview-content">
    <div className="metric-board">
      <section className="metric-panel"><div className="metric-panel-label">CPU</div><div className="metric-panel-reading"><strong>{formatPercent(system?.cpu.usagePercent)}</strong><small>평균 {formatPercent(cpuAverage)} · 최대 {formatPercent(cpuMaximum)}</small></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={cpuPoints} color="#1677ff" height={120}/></Suspense></section>
      <section className="metric-panel"><div className="metric-panel-label">CPU 온도</div><div className="metric-panel-reading"><strong>{temperature == null ? "—" : temperature.toFixed(0)}<small className="reading-unit">°C</small></strong><small>{temperature == null ? "센서 데이터를 사용할 수 없음" : `현재 ${temperature.toFixed(1)}° · 실제 센서 값`}</small></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={temperatureHistory} color="#1677ff" height={120}/></Suspense></section>
      <section className="metric-panel"><div className="metric-panel-label">메모리</div><div className="metric-panel-reading"><strong>{memoryUsed == null ? "—" : formatBytes(memoryUsed)}<small className="reading-unit">{memoryTotal == null ? "" : ` / ${formatBytes(memoryTotal)}`}</small></strong><small>{system?.memory.usagePercent == null ? "메모리 데이터를 기다리는 중" : `사용률 ${formatPercent(system.memory.usagePercent)} · 캐시 ${formatBytes(system.memory.totalBytes != null && system.memory.usedBytes != null && system.memory.availableBytes != null ? Math.max(0, system.memory.totalBytes - system.memory.usedBytes - system.memory.availableBytes) : null)}`}</small></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={memoryPoints} color="#1677ff" height={120}/></Suspense></section>
      <section className="metric-panel"><div className="metric-panel-label">네트워크</div><div className="metric-panel-reading"><strong>↓ {formatRate(firstNetwork?.receiveBytesPerSecond)} <small className="reading-unit">↑ {formatRate(firstNetwork?.sendBytesPerSecond)}</small></strong><small>{firstNetwork?.name ?? "인터페이스 대기 중"}</small></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={networkSeries[0].points} series={networkSeries} unit="rate" height={120}/></Suspense></section>
    </div>
    <section className="storage-section"><div className="section-heading"><h2>저장 공간</h2><span>{diskList.length ? `디스크 ${diskList.length}개` : "—"}</span></div>{diskList.length ? <div className="storage-grid">{diskList.map((disk) => <div className="storage-item" key={disk.mountpoint}><div className="storage-item-heading"><span><strong>{disk.mountpoint}</strong><small>{disk.device}</small></span><strong>{formatBytes(disk.usedBytes)} / {formatBytes(disk.totalBytes)}</strong></div><div className="storage-track"><i className={(disk.usagePercent ?? 0) >= 85 ? "warning" : ""} style={{ width: `${Math.min(100, disk.usagePercent ?? 0)}%` }}/></div><div className="storage-foot"><span>{formatPercent(disk.usagePercent)} 사용 · {formatBytes(disk.freeBytes)} 남음</span><span>읽기 {formatRate(disk.readBytesPerSecond)} · 쓰기 {formatRate(disk.writeBytesPerSecond)}</span></div></div>)}</div> : <div className="quiet-empty">디스크 데이터를 기다리는 중</div>}</section>
    <section className="overview-docker-section"><div className="section-heading"><h2>Docker</h2><span>{snapshot?.docker.available ? `${snapshot.docker.totalContainers}개 중 ${snapshot.docker.runningContainers}개 실행 중` : "Docker 정보를 사용할 수 없음"}<button className="text-button" onClick={() => window.dispatchEvent(new CustomEvent("hsm:navigate", { detail: "docker" }))}>모두 보기 <Icon name="arrow" size={13}/></button></span></div>{snapshot?.docker.available ? <div className="table-scroll"><table className="overview-docker-table"><thead><tr><th>이름</th><th>상태</th><th>CPU</th><th>메모리</th><th>가동 시간</th></tr></thead><tbody>{topContainers.map((container) => <tr key={container.id}><td><button className="container-open-button" onClick={() => window.dispatchEvent(new CustomEvent("hsm:container", { detail: container.id }))}><strong>{container.name}</strong><small>{container.image}</small></button></td><td><span className={`table-status ${container.state === "running" ? "is-running" : "is-stopped"}`}><i/>{container.status || container.state}</span></td><td>{container.state === "running" ? formatPercent(container.cpuPercent) : "—"}</td><td>{container.state === "running" ? formatBytes(container.memoryBytes) : "—"}</td><td>{uptime(container)}</td></tr>)}</tbody></table></div> : <div className="quiet-empty">{snapshot?.docker.error ?? "Docker 엔진 연결을 기다리는 중"}</div>}</section>
  </div>;
}

type ContainerLiveData = { points: MetricHistoryPoint[]; networkReceiveRate: number | null; networkSendRate: number | null; blockReadRate: number | null; blockWriteRate: number | null };
type ContainerLiveState = { time: number; cpuPercent: number | null; networkReceivedBytes: number | null; networkSentBytes: number | null; blockReadBytes: number | null; blockWriteBytes: number | null; data: ContainerLiveData };

function Sparkline({ points }: { points: MetricHistoryPoint[] }) {
  if (points.length < 2) return <span className="sparkline-empty"/>;
  const values = points.map((point) => point.value);
  const min = Math.min(...values), max = Math.max(...values), span = max - min || 1;
  const path = values.map((value, index) => `${index ? "L" : "M"}${(index / (values.length - 1) * 100).toFixed(1)},${(22 - (value - min) / span * 20).toFixed(1)}`).join(" ");
  return <svg className="table-sparkline" viewBox="0 0 100 24" preserveAspectRatio="none" aria-hidden="true"><path d={path}/></svg>;
}

function DockerPage({ snapshot, state, profile, query, selectedId, onSelectContainer }: { snapshot: AgentSnapshot | null; state: ConnectionState; profile: ServerProfile | null; query: string; selectedId: string | null; onSelectContainer: (id: string | null) => void }) {
  const [historyRange, setHistoryRange] = useState("1h");
  const [filter, setFilter] = useState<"all" | "running" | "stopped" | "issues">("all");
  const [detailHistory, setDetailHistory] = useState<ContainerHistoryResponse["points"]>([]);
  const [detailError, setDetailError] = useState("");
  const [liveData, setLiveData] = useState<Record<string, ContainerLiveData>>({});
  const liveRef = useRef(new Map<string, ContainerLiveState>());
  useEffect(() => { liveRef.current.clear(); setLiveData({}); }, [profile?.id]);
  useEffect(() => {
    const currentSnapshot = snapshot;
    if (!currentSnapshot?.docker.available) return;
    const time = Date.parse(currentSnapshot.collectedAt);
    if (!Number.isFinite(time)) return;
    const next = new Map(liveRef.current);
    const rate = (current: number | null, previous: number | null, elapsed: number) => current == null || previous == null || current < previous || elapsed <= 0 ? null : (current - previous) / elapsed;
    for (const container of currentSnapshot.docker.containers) {
      const previous = next.get(container.id);
      const elapsed = previous ? (time - previous.time) / 1000 : 0;
      const points = container.cpuPercent == null ? previous?.data.points ?? [] : [...(previous?.data.points ?? []), { timestamp: currentSnapshot.collectedAt, value: container.cpuPercent }].slice(-36);
      const data: ContainerLiveData = {
        points,
        networkReceiveRate: previous ? rate(container.networkReceivedBytes, previous.networkReceivedBytes, elapsed) : null,
        networkSendRate: previous ? rate(container.networkSentBytes, previous.networkSentBytes, elapsed) : null,
        blockReadRate: previous ? rate(container.blockReadBytes, previous.blockReadBytes, elapsed) : null,
        blockWriteRate: previous ? rate(container.blockWriteBytes, previous.blockWriteBytes, elapsed) : null,
      };
      next.set(container.id, { time, cpuPercent: container.cpuPercent, networkReceivedBytes: container.networkReceivedBytes, networkSentBytes: container.networkSentBytes, blockReadBytes: container.blockReadBytes, blockWriteBytes: container.blockWriteBytes, data });
    }
    liveRef.current = next;
    setLiveData(Object.fromEntries([...next.entries()].map(([id, item]) => [id, item.data])));
  }, [snapshot?.collectedAt, snapshot?.docker.available]);
  const allContainers = snapshot?.docker.containers ?? [];
  const issueCount = Math.max(0, (snapshot?.docker.totalContainers ?? 0) - (snapshot?.docker.runningContainers ?? 0) - (snapshot?.docker.stoppedContainers ?? 0));
  const filterCounts = { all: snapshot?.docker.totalContainers ?? 0, running: snapshot?.docker.runningContainers ?? 0, stopped: snapshot?.docker.stoppedContainers ?? 0, issues: issueCount };
  const containers = allContainers.filter((item) => {
    const matchesQuery = `${item.name} ${item.image} ${item.id}`.toLowerCase().includes(query.toLowerCase());
    const isRunning = item.state === "running", isStopped = item.state === "exited" || item.state === "stopped";
    const matchesFilter = filter === "all" || filter === "running" && isRunning || filter === "stopped" && isStopped || filter === "issues" && !isRunning && !isStopped;
    return matchesQuery && matchesFilter;
  }).sort((a, b) => {
    const priority = (item: typeof a) => item.state === "running" ? 1 : item.state === "exited" || item.state === "stopped" ? 2 : 0;
    return priority(a) - priority(b) || (b.cpuPercent ?? -1) - (a.cpuPercent ?? -1);
  });
  const selectedContainer = snapshot?.docker.containers.find((item) => item.id === selectedId) ?? null;
  const running = allContainers.filter((item) => item.state === "running");
  const cpuSorted = [...running].sort((a, b) => (b.cpuPercent ?? -1) - (a.cpuPercent ?? -1));
  const memorySorted = [...running].sort((a, b) => (b.memoryBytes ?? -1) - (a.memoryBytes ?? -1));
  const topCpu = cpuSorted.slice(0, 5), topMemory = memorySorted.slice(0, 5);
  const cpuTotal = snapshot?.docker.cpuPercent ?? null, hostCpu = snapshot?.system.cpu.usagePercent ?? null;
  const memoryTotal = snapshot?.docker.memoryBytes ?? null, hostMemory = snapshot?.system.memory.totalBytes ?? null;
  const hostCpuCores = snapshot?.system.cpu.logicalCores ?? null;
  const dockerMemoryShare = memoryTotal != null && hostMemory ? memoryTotal / hostMemory * 100 : null;
  const dockerCpuShare = cpuTotal != null && hostCpuCores ? cpuTotal / hostCpuCores : null;
  const containerUptime = (item: AgentSnapshot["docker"]["containers"][number]) => item.startedAt ? formatUptime(Math.max(0, Math.floor((Date.now() - Date.parse(item.startedAt)) / 1000))) : "—";
  const rateLabel = (value: number | null | undefined) => value == null ? "—" : formatRate(value);
  useEffect(() => {
    if (!profile || !selectedContainer) { setDetailHistory([]); setDetailError(""); return; }
    let disposed = false;
    let pending = false;
    let token = "";
    const controller = new AbortController();
    const refreshHistory = async () => {
      if (disposed || pending) return;
      pending = true;
      try {
        if (!token) token = await readServerCredential(profile.id);
        const response = await getContainerHistory(profile, token, selectedContainer.id, historyRange, controller.signal);
        if (!disposed) { setDetailHistory(response.points); setDetailError(""); }
      } catch (error) {
        if (!disposed) setDetailError(error instanceof Error ? error.message : "컨테이너 기록을 불러오지 못했습니다.");
      } finally { pending = false; }
    };
    void refreshHistory();
    const timer = window.setInterval(() => { void refreshHistory(); }, 10_000);
    return () => { disposed = true; window.clearInterval(timer); controller.abort(); };
  }, [profile?.id, profile?.baseUrl, selectedContainer?.id, historyRange]);
  return <div className="docker-page-content">
    {state !== "connected" && <div className="docker-inline-status"><StatusBadge state={state}/>{snapshot?.docker.error ?? "서버 연결 상태를 확인하고 있습니다."}</div>}
    {snapshot?.docker.available ? selectedContainer ? <ContainerDetail container={selectedContainer} points={detailHistory} range={historyRange} onRangeChange={setHistoryRange} onBack={() => onSelectContainer(null)} error={detailError}/> : <>
      <section className="docker-summary-strip">
        <div className="docker-summary-block container-count-block"><div className="docker-summary-title">컨테이너</div><div className="container-counts"><div><strong>{snapshot.docker.totalContainers}</strong><small>전체</small></div><div><strong className="count-running">{snapshot.docker.runningContainers}</strong><small>실행 중</small></div><div><strong className="count-issue">{issueCount}</strong><small>문제</small></div><div><strong className="count-stopped">{snapshot.docker.stoppedContainers}</strong><small>중지</small></div></div><div className="container-state-bar"><i style={{ width: `${snapshot.docker.totalContainers ? snapshot.docker.runningContainers / snapshot.docker.totalContainers * 100 : 0}%` }}/><i style={{ width: `${snapshot.docker.totalContainers ? issueCount / snapshot.docker.totalContainers * 100 : 0}%` }}/><i style={{ width: `${snapshot.docker.totalContainers ? snapshot.docker.stoppedContainers / snapshot.docker.totalContainers * 100 : 0}%` }}/></div></div>
        <div className="docker-summary-block"><div className="docker-summary-heading"><span className="docker-summary-title">Docker CPU</span><small>호스트 {hostCpuCores == null ? "—" : `${hostCpuCores} 코어 = 100%`}</small></div><div className="docker-summary-reading"><strong>{formatPercent(dockerCpuShare)}</strong><span>{cpuTotal == null ? "—" : `${(cpuTotal / 100).toFixed(2)} 코어`}</span></div><div className="summary-track"><i style={{ width: `${Math.min(100, dockerCpuShare ?? 0)}%` }}/></div><div className="docker-summary-foot"><span><i className="legend-dot blue"/>Docker {formatPercent(dockerCpuShare)}</span><span><i className="legend-dot gray"/>기타 프로세스 {hostCpu == null || dockerCpuShare == null ? "—" : formatPercent(Math.max(0, hostCpu - dockerCpuShare))}</span></div></div>
        <div className="docker-summary-block"><div className="docker-summary-heading"><span className="docker-summary-title">Docker 메모리</span><small>호스트 {hostMemory == null ? "—" : `${formatBytes(hostMemory)} 기준`}</small></div><div className="docker-summary-reading"><strong>{formatBytes(memoryTotal)}</strong><span>{hostMemory == null ? "—" : ` / ${formatBytes(hostMemory)}`}</span></div><div className="summary-track"><i style={{ width: `${Math.min(100, dockerMemoryShare ?? 0)}%` }}/></div><div className="docker-summary-foot"><span><i className="legend-dot blue"/>Docker {formatBytes(memoryTotal)}</span><span><i className="legend-dot gray"/>기타 프로세스 {formatBytes(hostMemory != null && snapshot.system.memory.usedBytes != null ? Math.max(0, snapshot.system.memory.usedBytes - (memoryTotal ?? 0)) : null)}</span></div></div>
      </section>
      <section className="resource-ranking"><div className="section-heading"><h2>리소스 사용 상위</h2><span>실행 중인 컨테이너 · 막대는 가장 많이 쓰는 컨테이너 대비</span></div><div className="ranking-grid"><ResourceRanking title="CPU" items={topCpu.map((item) => ({ name: item.name, value: item.cpuPercent, display: formatPercent(item.cpuPercent), share: item.cpuPercent != null && cpuTotal ? `${(item.cpuPercent / cpuTotal * 100).toFixed(0)}%` : "—" }))} total={running.length} formatEmpty="CPU 기록 없음"/><ResourceRanking title="메모리" items={topMemory.map((item) => ({ name: item.name, value: item.memoryBytes, display: formatBytes(item.memoryBytes), share: item.memoryBytes != null && memoryTotal ? `${(item.memoryBytes / memoryTotal * 100).toFixed(0)}%` : "—" }))} total={running.length} formatEmpty="메모리 기록 없음"/></div></section>
      <section className="docker-table-section"><div className="docker-table-toolbar"><div className="section-heading"><h2>컨테이너</h2><div className="filter-pills" role="group" aria-label="컨테이너 상태 필터">{([ ["all", "전체"], ["running", "실행 중"], ["stopped", "중지"], ["issues", "문제"] ] as const).map(([value, label]) => <button key={value} className={filter === value ? "selected" : ""} onClick={() => setFilter(value)}>{label} <span>{filterCounts[value]}</span></button>)}</div></div><small>정렬: 상태 우선 · 내림차순</small></div>
        {containers.length ? <div className="table-scroll"><table className="docker-data-table"><thead><tr><th>이름</th><th>상태</th><th>CPU</th><th>메모리</th><th>네트워크 MB/s</th><th>디스크 I/O MB/s</th><th>가동 시간</th><th/></tr></thead><tbody>{containers.map((item) => {
          const live = liveData[item.id];
          const memoryPercent = item.memoryLimitBytes && item.memoryBytes != null ? Math.min(100, item.memoryBytes / item.memoryLimitBytes * 100) : 0;
          return <tr key={item.id} className="docker-row" onClick={() => onSelectContainer(item.id)}><td><button className="container-open-button"><strong>{item.name}</strong><small>{item.image}</small></button></td><td><span className={`table-status ${item.state === "running" ? "is-running" : item.state === "exited" || item.state === "stopped" ? "is-stopped" : "is-issue"}`}><i/>{item.status || item.state}</span></td><td><span className="cpu-cell"><Sparkline points={live?.points ?? []}/><strong>{item.state === "running" ? formatPercent(item.cpuPercent) : "—"}</strong></span></td><td><span className="memory-cell"><i><b style={{ width: `${memoryPercent}%` }}/></i><span>{item.state === "running" ? formatBytes(item.memoryBytes) : "—"}<small>{item.memoryLimitBytes ? ` / ${formatBytes(item.memoryLimitBytes)}` : ""}</small></span></span></td><td>↓ {rateLabel(live?.networkReceiveRate)} ↑ {rateLabel(live?.networkSendRate)}</td><td>R {rateLabel(live?.blockReadRate)} · W {rateLabel(live?.blockWriteRate)}</td><td>{containerUptime(item)}</td><td className="row-chevron">›</td></tr>;
        })}</tbody></table></div> : <div className="table-empty"><Icon name="docker" size={26}/><strong>{query || filter !== "all" ? "조건과 일치하는 컨테이너가 없습니다" : "컨테이너가 없습니다"}</strong><p>{query ? "검색어를 바꾸거나 지워 보세요." : "선택한 상태의 컨테이너가 없습니다."}</p></div>}
      </section>
    </> : <section className="docker-error-card"><div className="docker-error-icon"><Icon name="docker" size={24}/></div><div><h2>{snapshot?.docker.error ? "Docker 엔진에 연결할 수 없음" : "Docker 정보를 기다리는 중"}</h2><p>{snapshot?.docker.error ?? "에이전트가 Docker 엔진 정보를 수집하면 이 화면에 표시됩니다."}</p></div></section>}
  </div>;
}

function ResourceRanking({ title, items, total, formatEmpty }: { title: string; items: Array<{ name: string; value: number | null; display: string; share: string }>; total: number; formatEmpty: string }) {
  const max = Math.max(0, ...items.map((item) => item.value ?? 0));
  return <div className="ranking-column"><div className="ranking-column-heading"><strong>{title}</strong><span>{title === "CPU" ? "호스트 대비 %" : "사용량"}</span></div>{items.length ? items.map((item) => <div className="ranking-row" key={item.name}><span className="ranking-name">{item.name}</span><i className="ranking-track"><b className={item.value === max && max > 0 ? "highlight" : ""} style={{ width: `${max ? Math.max(2, (item.value ?? 0) / max * 100) : 0}%` }}/></i><strong>{item.display}</strong><small>{item.share}</small></div>) : <div className="ranking-empty">{formatEmpty}</div>}{total > items.length && <div className="ranking-other">기타 {total - items.length}개</div>}</div>;
}

function ContainerDetail({ container, points, range, onRangeChange, onBack, error }: { container: AgentSnapshot["docker"]["containers"][number]; points: ContainerHistoryResponse["points"]; range: string; onRangeChange: (range: string) => void; onBack: () => void; error: string }) {
  const chartPoints = (value: (point: ContainerHistoryResponse["points"][number]) => number | null) => points.flatMap((point) => {
    const number = value(point);
    return number == null || !Number.isFinite(number) ? [] : [{ timestamp: point.timestamp, value: number }];
  });
  const ratePoints = (key: "networkReceivedBytes" | "networkSentBytes" | "blockReadBytes" | "blockWriteBytes") => points.slice(1).flatMap((point, index) => {
    const previous = points[index];
    const currentValue = point[key];
    const previousValue = previous[key];
    const elapsed = (Date.parse(point.timestamp) - Date.parse(previous.timestamp)) / 1000;
    return currentValue == null || previousValue == null || elapsed <= 0 || currentValue < previousValue ? [] : [{ timestamp: point.timestamp, value: (currentValue - previousValue) / elapsed }];
  });
  const memoryPercent = (point: ContainerHistoryResponse["points"][number]) => container.memoryLimitBytes && point.memoryBytes != null ? point.memoryBytes / container.memoryLimitBytes * 100 : null;
  const networkSeries: MetricChartSeries[] = [
    { name: "수신", color: "#4d8df5", points: ratePoints("networkReceivedBytes") },
    { name: "송신", color: "#46b889", points: ratePoints("networkSentBytes") },
  ];
  const diskSeries: MetricChartSeries[] = [
    { name: "읽기", color: "#9a78ec", points: ratePoints("blockReadBytes") },
    { name: "쓰기", color: "#ed9b55", points: ratePoints("blockWriteBytes") },
  ];
  const currentRates = (key: "networkReceivedBytes" | "networkSentBytes" | "blockReadBytes" | "blockWriteBytes") => {
    const values = ratePoints(key);
    return values.length ? values[values.length - 1].value : null;
  };
  const rateLabel = (value: number | null) => value == null ? "—" : formatRate(value);
  const cpuValues = chartPoints((point) => point.cpuPercent).map((point) => point.value);
  const cpuAverage = cpuValues.length ? cpuValues.reduce((sum, value) => sum + value, 0) / cpuValues.length : null;
  const cpuMaximum = cpuValues.length ? Math.max(...cpuValues) : null;
  const startedAt = container.startedAt ? new Date(container.startedAt) : null;
  const uptime = startedAt && Number.isFinite(startedAt.getTime()) ? formatUptime(Math.max(0, Math.floor((Date.now() - startedAt.getTime()) / 1000))) : "—";
  return <div className="container-detail">
    <div className="container-detail-heading"><button className="back-button" onClick={onBack} aria-label="컨테이너 목록으로 돌아가기">‹</button><div className="container-detail-title"><h2>{container.name}</h2><p>{container.image} · {container.status || container.state}</p></div><div className="detail-range" role="group" aria-label="컨테이너 기록 범위">{HISTORY_RANGE_OPTIONS.map(({ value, label }) => <button key={value} className={range === value ? "selected" : ""} onClick={() => onRangeChange(value)}>{label}</button>)}</div></div>
    <section className="container-info-grid"><InfoCell label="상태" value={<span className={`table-status ${container.state === "running" ? "is-running" : "is-stopped"}`}><i/>{container.status || container.state}</span>}/><InfoCell label="가동 시간" value={uptime}/><InfoCell label="재시작 횟수" value="—"/><InfoCell label="이미지" value={container.image}/><InfoCell label="컨테이너 ID" value={container.id.slice(0, 12)}/><InfoCell label="생성 시각" value="사용할 수 없음"/><InfoCell label="시작 시각" value={startedAt && Number.isFinite(startedAt.getTime()) ? startedAt.toLocaleString("ko-KR") : "사용할 수 없음"}/><InfoCell label="메모리 제한" value={container.memoryLimitBytes ? formatBytes(container.memoryLimitBytes) : "제한 없음"}/></section>
    <div className="detail-chart-grid">
      <section className="detail-chart"><div className="detail-chart-head"><div><h3>CPU</h3><strong>{formatPercent(container.cpuPercent)} <small>{container.cpuPercent == null ? "" : `${(container.cpuPercent / 100).toFixed(2)} 코어`}</small></strong></div><span>평균 {formatPercent(cpuAverage)} · 최대 {formatPercent(cpuMaximum)}</span></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={chartPoints((point) => point.cpuPercent)} height={120}/></Suspense></section>
      <section className="detail-chart"><div className="detail-chart-head"><div><h3>메모리</h3><strong>{formatBytes(container.memoryBytes)} <small>{container.memoryLimitBytes ? `/ ${formatBytes(container.memoryLimitBytes)} 제한` : ""}</small></strong></div><span>{container.memoryLimitBytes && container.memoryBytes != null ? `제한 대비 ${(container.memoryBytes / container.memoryLimitBytes * 100).toFixed(0)}%` : "제한 없음"}</span></div>{container.memoryLimitBytes ? <Suspense fallback={<div className="chart-loading"/>}><MetricChart points={chartPoints(memoryPercent)} color="#1677ff" height={120}/></Suspense> : <div className="chart-note">메모리 제한이 없어 사용률 그래프를 표시할 수 없습니다.</div>}</section>
      <section className="detail-chart"><div className="detail-chart-head"><div><h3>네트워크</h3><strong>↓ {rateLabel(currentRates("networkReceivedBytes"))} <small>↑ {rateLabel(currentRates("networkSentBytes"))}</small></strong></div><span>수신 · 송신</span></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={networkSeries[0].points} series={networkSeries} unit="rate" height={120}/></Suspense></section>
      <section className="detail-chart"><div className="detail-chart-head"><div><h3>디스크 I/O</h3><strong>읽기 {rateLabel(currentRates("blockReadBytes"))} <small>쓰기 {rateLabel(currentRates("blockWriteBytes"))}</small></strong></div><span>읽기 · 쓰기</span></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={diskSeries[0].points} series={diskSeries} unit="rate" height={120}/></Suspense></section>
    </div>
    {error && <p className="container-history-error">기록을 불러오지 못했습니다: {error}</p>}{!points.length && !error && <p className="container-history-error">수집된 기록을 기다리는 중입니다.</p>}
  </div>;
}

function InfoCell({ label, value }: { label: string; value: ReactNode }) { return <div className="info-cell"><span>{label}</span><strong>{value}</strong></div>; }

function SettingsPage({ config, snapshot, connectionState, onChange, onRemoveServer }: { config: AppConfig; snapshot: AgentSnapshot | null; connectionState: ConnectionState; onChange: (config: AppConfig) => void; onRemoveServer: (id: string) => void }) {
  const [section, setSection] = useState("일반");
  const sections = ["일반", "서버", "알림", "메뉴 막대"];
  const patch = (next: Partial<AppConfig>) => onChange({ ...config, ...next });
  return <div className="page-content settings-page"><div className="page-title-row"><div><div className="eyebrow">앱 환경설정</div><h1>설정</h1><p className="page-subtitle">연결, 데이터 갱신 및 알림을 관리합니다.</p></div></div><div className="settings-layout"><nav className="settings-nav" aria-label="설정 섹션">{sections.map((item) => <button key={item} className={section === item ? "selected" : ""} onClick={() => setSection(item)}>{item}</button>)}</nav><div className="settings-content">
    {section === "일반" && <section className="panel settings-panel"><div className="settings-panel-heading"><h2>일반</h2><p>데이터 갱신과 기본 표시를 설정합니다.</p></div><div className="setting-row"><div><strong>화면 갱신 주기</strong><span>실시간 데이터가 화면에 반영되는 간격입니다.</span></div><select value={config.refreshIntervalSeconds} onChange={(event) => patch({ refreshIntervalSeconds: Number(event.target.value) })}><option value={1}>1초</option><option value={2}>2초</option><option value={5}>5초</option><option value={10}>10초</option></select></div><div className="setting-row"><div><strong>모양</strong><span>macOS 시스템 설정을 따릅니다.</span></div><span className="setting-current">시스템 설정</span></div></section>}
    {section === "서버" && <section className="panel settings-panel"><div className="settings-panel-heading"><h2>등록된 서버</h2><p>인증 정보는 서버별로 Keychain에 보관합니다.</p></div>{config.servers.length ? config.servers.map((server) => <div className="server-setting-row" key={server.id}><span className="server-mini-icon"><Icon name="server" size={17}/></span><span className="server-setting-name"><strong>{server.name}</strong><small>{server.baseUrl}</small></span><span className="keychain-label">Keychain 저장</span><button className="text-danger" onClick={() => onRemoveServer(server.id)}>삭제</button></div>) : <div className="settings-empty">등록된 서버가 없습니다. 개요 화면에서 서버를 추가하세요.</div>}</section>}
    {section === "알림" && <section className="panel settings-panel"><div className="settings-panel-heading"><h2>알림 임계값</h2><p>기준을 넘으면 macOS 알림을 표시합니다.</p></div><div className="setting-row"><div><strong>시스템 알림</strong><span>서버 연결 및 자원 임계값 알림</span></div><label className="toggle"><input type="checkbox" checked={config.alerts.enabled} onChange={(event) => patch({ alerts: { ...config.alerts, enabled: event.target.checked } })}/><i/></label></div>{([["CPU 사용률", "cpuPercent"], ["메모리 사용률", "memoryPercent"], ["디스크 사용률", "diskPercent"]] as const).map(([label, key]) => <div className="setting-row" key={key}><div><strong>{label}</strong><span>알림 임계값</span></div><label className="threshold-input"><input type="number" min="50" max="100" value={config.alerts[key]} onChange={(event) => patch({ alerts: { ...config.alerts, [key]: Number(event.target.value) } })}/><span>%</span></label></div>)}</section>}
    {section === "메뉴 막대" && <section className="panel settings-panel"><div className="settings-panel-heading"><h2>메뉴 막대</h2><p>macOS 메뉴 막대에서 빠르게 확인할 정보를 선택합니다.</p></div><div className="setting-row"><div><strong>메뉴 막대 상태 표시</strong><span>연결 상태와 CPU·메모리 사용률을 아이콘 옆에 표시합니다.</span></div><label className="toggle"><input type="checkbox" checked={config.menuBar.enabled} onChange={(event) => patch({ menuBar: { ...config.menuBar, enabled: event.target.checked } })}/><i/></label></div><div className="setting-row"><div><strong>연결 끊김 알림</strong><span>서버와 연결이 끊기면 macOS 알림을 표시합니다.</span></div><label className="toggle"><input type="checkbox" checked={config.menuBar.notifyOnDisconnect} onChange={(event) => patch({ menuBar: { ...config.menuBar, notifyOnDisconnect: event.target.checked } })}/><i/></label></div><div className="menu-preview"><span className={`menu-preview-dot ${connectionState === "connected" ? "online" : "offline"}`}/><strong>CPU {formatPercent(snapshot?.system.cpu.usagePercent)}</strong><span>RAM {formatPercent(snapshot?.system.memory.usagePercent)}</span><span className="menu-preview-name">Home Server Monitor</span></div></section>}
  </div></div></div>;
}

function App() {
  const [config, setConfig] = useState<AppConfig>(defaultConfig);
  const [page, setPage] = useState<Page>("overview");
  const [sidebarCollapsed, setSidebarCollapsed] = useState(true);
  const [paused, setPaused] = useState(false);
  const [dockerQuery, setDockerQuery] = useState("");
  const [selectedContainerId, setSelectedContainerId] = useState<string | null>(null);
  const [showAdd, setShowAdd] = useState(false);
  const [notice, setNotice] = useState("");
  const [retryNonce, setRetryNonce] = useState(0);
  const [historyRange, setHistoryRange] = useState("5m");
  const alertLatch = useRef(new Set<string>());
  const previousConnection = useRef<ConnectionState>("idle");
  const previousContainers = useRef(new Map<string, string>());
  const isStatusWindow = new URLSearchParams(window.location.search).get("window") === "status";
  const activeProfile = useMemo(() => config.servers.find((server) => server.id === config.activeServerId) ?? config.servers[0] ?? null, [config]);
  const sidebarProfiles = activeProfile ? [activeProfile, ...config.servers.filter((server) => server.id !== activeProfile.id)] : config.servers;
  const monitor = useAgent(activeProfile, config.refreshIntervalSeconds, retryNonce, historyRange, paused);
  useEffect(() => { void loadConfig().then(setConfig).catch(() => setNotice("설정을 불러오지 못했습니다.")); }, []);
  useEffect(() => {
    const navigate = (event: Event) => { setPage((event as CustomEvent<Page>).detail); setSelectedContainerId(null); };
    const openContainer = (event: Event) => { setPage("docker"); setSelectedContainerId((event as CustomEvent<string>).detail); };
    window.addEventListener("hsm:navigate", navigate); window.addEventListener("hsm:container", openContainer);
    return () => { window.removeEventListener("hsm:navigate", navigate); window.removeEventListener("hsm:container", openContainer); };
  }, []);
  const updateConfig = useCallback((next: AppConfig) => { setConfig(next); void persistConfig(next).catch((error) => setNotice(error instanceof Error ? error.message : "설정을 저장하지 못했습니다.")); }, []);
  const retry = () => { setRetryNonce((value) => value + 1); };
  const removeServer = async (id: string) => { await deleteServerCredential(id).catch(() => undefined); updateConfig({ ...config, servers: config.servers.filter((server) => server.id !== id), activeServerId: config.activeServerId === id ? null : config.activeServerId }); };
  const activePageTitle = page === "overview" ? activeProfile?.name ?? "" : page === "docker" ? selectedContainerId ? monitor.snapshot?.docker.containers.find((item) => item.id === selectedContainerId)?.name ?? "Docker" : "Docker" : "설정";
  const dockerIssueCount = Math.max(0, (monitor.snapshot?.docker.totalContainers ?? 0) - (monitor.snapshot?.docker.runningContainers ?? 0) - (monitor.snapshot?.docker.stoppedContainers ?? 0));
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    void invoke("set_tray_status", {
      cpuPercent: monitor.snapshot?.system.cpu.usagePercent ?? null,
      memoryPercent: monitor.snapshot?.system.memory.usagePercent ?? null,
      connected: monitor.state === "connected",
      enabled: config.menuBar.enabled,
    }).catch(() => undefined);
  }, [monitor.snapshot?.system.cpu.usagePercent, monitor.snapshot?.system.memory.usagePercent, monitor.state, config.menuBar.enabled]);
  useEffect(() => {
    if (isStatusWindow) return;
    const wasConnected = previousConnection.current === "connected";
    if (wasConnected && monitor.state === "disconnected" && config.menuBar.notifyOnDisconnect) {
      void notifyDesktop("서버 연결 끊김", `${activeProfile?.name ?? "서버"}에 연결할 수 없습니다.`);
    }
    previousConnection.current = monitor.state;
    const snapshot = monitor.snapshot;
    if (!snapshot) return;
    const sendOnce = (key: string, title: string, body: string, value: number | null, threshold: number) => {
      const latched = alertLatch.current.has(key);
      if (value != null && value >= threshold && !latched) { alertLatch.current.add(key); void notifyDesktop(title, body); }
      if (value == null || value < threshold - 5) alertLatch.current.delete(key);
    };
    if (config.alerts.enabled) {
      const cpu = snapshot.system.cpu.usagePercent;
      const memory = snapshot.system.memory.usagePercent;
      sendOnce("cpu", "CPU 사용량 높음", `CPU 사용률이 ${formatPercent(cpu)}입니다.`, cpu, config.alerts.cpuPercent);
      sendOnce("memory", "메모리 사용량 높음", `메모리 사용률이 ${formatPercent(memory)}입니다.`, memory, config.alerts.memoryPercent);
      for (const disk of snapshot.system.disks) {
        const key = `disk:${disk.mountpoint}`;
        const value = disk.usagePercent;
        sendOnce(key, "디스크 공간 부족", `${disk.mountpoint} 사용률이 ${formatPercent(value)}입니다.`, value, config.alerts.diskPercent);
      }
    }
    if (snapshot.docker.available) {
      const current = new Map(snapshot.docker.containers.map((container) => [container.id, container.state]));
      if (config.alerts.enabled) for (const container of snapshot.docker.containers) {
        if (previousContainers.current.get(container.id) === "running" && container.state !== "running") {
          const key = `container:${container.id}`;
          if (!alertLatch.current.has(key)) { alertLatch.current.add(key); void notifyDesktop("Docker 컨테이너 중지", `${container.name} 상태: ${container.status || container.state}`); }
        }
        if (container.state === "running") alertLatch.current.delete(`container:${container.id}`);
      }
      previousContainers.current = current;
    }
  }, [monitor.state, monitor.snapshot, config.alerts, config.menuBar.notifyOnDisconnect, activeProfile?.name, isStatusWindow]);
  if (isStatusWindow) {
    const cpu = monitor.snapshot?.system.cpu.usagePercent;
    const memory = monitor.snapshot?.system.memory.usagePercent;
    return <div className="status-popover">
      <div className="popover-heading"><span className={`server-status-dot dot-${monitor.state}`}/><strong>{activeProfile?.name ?? "Home Server Monitor"}</strong><StatusBadge state={monitor.state}/></div>
      {activeProfile ? <><div className="popover-metrics"><div><span>CPU</span><strong>{formatPercent(cpu)}</strong></div><div><span>RAM</span><strong>{formatPercent(memory)}</strong></div></div><div className="popover-host">{monitor.snapshot?.system.hostname ?? "서버 정보를 기다리는 중"}<span>{monitor.snapshot?.system.operatingSystem ?? "—"}</span></div></> : <div className="popover-empty">서버를 추가하면 CPU와 RAM 상태가 표시됩니다.</div>}
      {monitor.error && <div className="popover-error">{monitor.error}</div>}
      <button className="popover-open" onClick={() => void invoke("show_main_window")}>대시보드 열기 <Icon name="arrow" size={14}/></button>
    </div>;
  }
  return <div className={`app-window ${sidebarCollapsed ? "sidebar-is-collapsed" : ""}`}>
    <aside className="sidebar"><div className="sidebar-top"><button className="collapse-button" aria-label={sidebarCollapsed ? "사이드바 펼치기" : "사이드바 접기"} onClick={() => setSidebarCollapsed((value) => !value)}><Icon name="collapse" size={15}/></button></div>
      <div className="sidebar-body"><div className="sidebar-section-label">서버</div>{sidebarProfiles.length ? <div className="server-list">{sidebarProfiles.map((server) => <div className={`server-entry ${activeProfile?.id === server.id ? "active" : ""}`} key={server.id}><button className="server-selector" aria-label={`${server.name} 선택`} onClick={() => updateConfig({ ...config, activeServerId: server.id })}><span className={`server-status-dot ${activeProfile?.id === server.id ? `dot-${monitor.state}` : "dot-idle"}`}/><span className="server-selector-copy"><strong>{server.name}</strong><small>{activeProfile?.id === server.id ? monitor.snapshot?.system.hostname ?? server.baseUrl.replace(/^https?:\/\//, "") : server.baseUrl.replace(/^https?:\/\//, "")}</small></span><span className="server-load">{activeProfile?.id === server.id ? formatPercent(monitor.snapshot?.system.cpu.usagePercent) : ""}</span></button>{activeProfile?.id === server.id && <nav className="main-nav" aria-label={`${server.name} 모니터링 메뉴`}><button className={page === "overview" ? "active" : ""} onClick={() => setPage("overview")}><Icon name="gauge" size={16}/><span>개요</span></button><button className={page === "docker" ? "active" : ""} onClick={() => setPage("docker")} title={monitor.snapshot?.docker.available ? `Docker · ${monitor.snapshot.docker.runningContainers}/${monitor.snapshot.docker.totalContainers} 실행 중 · 문제 ${dockerIssueCount}` : "Docker"}><Icon name="docker" size={16}/><span>Docker</span>{monitor.snapshot?.docker.available && <small>{monitor.snapshot.docker.runningContainers}/{monitor.snapshot.docker.totalContainers}</small>}{monitor.snapshot?.docker.available && dockerIssueCount > 0 && <i className="sidebar-alert-dot"/>}</button></nav>}</div>)}</div> : <div className="sidebar-no-server">등록된 서버 없음</div>}</div>
      <button className="sidebar-add" onClick={() => setShowAdd(true)}><Icon name="plus" size={14}/><span>서버 추가</span></button>
    </aside>
    <main className="main-area">
      <header className={`titlebar ${page === "settings" ? "settings-titlebar" : ""}`}>
        <div className="titlebar-leading">
          <div className={`toolbar-title ${page === "settings" ? "settings-title" : ""}`}>
            {activePageTitle && <><strong>{activePageTitle}</strong><small>{page === "overview" ? `${monitor.state === "connected" ? "연결됨" : monitor.state === "connecting" ? "연결 중" : monitor.state === "stale" ? "응답 지연" : "오프라인"} · ${config.refreshIntervalSeconds}초마다 갱신` : page === "docker" ? `${activeProfile?.name ?? "서버"} · ${monitor.snapshot?.docker.available ? "Docker 엔진 연결됨" : "Docker 연결 확인 중"} · ${config.refreshIntervalSeconds}초마다 갱신` : "서버와 알림 설정"}</small></>}
          </div>
          {page !== "settings" && activeProfile && <label className="toolbar-server-selector">
            <span className={`server-status-dot dot-${monitor.state}`}/>
            <select aria-label="서버 선택" value={activeProfile.id} onChange={(event) => updateConfig({ ...config, activeServerId: event.target.value })}>
              {config.servers.map((server) => <option key={server.id} value={server.id}>{server.name}</option>)}
            </select>
            <Icon name="chevron" size={13}/>
          </label>}
          {page !== "settings" && activeProfile && <nav className="compact-page-nav" aria-label="화면 선택">
            <button className={page === "overview" ? "selected" : ""} onClick={() => { setPage("overview"); setSelectedContainerId(null); }}><Icon name="pulse" size={13}/>개요</button>
            <button className={page === "docker" ? "selected" : ""} onClick={() => setPage("docker")}><Icon name="docker" size={13}/>Docker</button>
          </nav>}
        </div>
        <div className="titlebar-actions">
          {page === "docker" && <label className="toolbar-search"><Icon name="search" size={14}/><input value={dockerQuery} onChange={(event) => setDockerQuery(event.target.value)} placeholder="컨테이너 검색" aria-label="컨테이너 검색"/></label>}
          {page !== "settings" && activeProfile && <div className="range-control" role="group" aria-label="기록 범위">{HISTORY_RANGE_OPTIONS.map(({ value, label }) => <button key={value} className={historyRange === value ? "selected" : ""} onClick={() => setHistoryRange(value)}>{label}</button>)}</div>}
          {page !== "settings" && activeProfile && monitor.state !== "connected" && <button className="toolbar-icon-button" aria-label="다시 연결" onClick={retry}><Icon name="refresh" size={15}/></button>}
          {page !== "settings" && activeProfile && <button className="toolbar-icon-button" aria-label={paused ? "실시간 갱신 재개" : "실시간 갱신 일시 정지"} aria-pressed={paused} onClick={() => setPaused((value) => !value)}><Icon name={paused ? "play" : "pause"} size={15}/></button>}
          <button className={`toolbar-icon-button ${page === "settings" ? "selected" : ""}`} aria-label="설정" onClick={() => { setPage(page === "settings" ? "overview" : "settings"); setSelectedContainerId(null); }}><Icon name="settings" size={15}/></button>
        </div>
      </header>
      <div className="main-scroll">{page === "overview" ? <Overview snapshot={monitor.snapshot} state={monitor.state} history={monitor.history} temperatureHistory={monitor.temperatureHistory} onAddServer={() => setShowAdd(true)}/> : page === "docker" ? <DockerPage snapshot={monitor.snapshot} state={monitor.state} profile={activeProfile} query={dockerQuery} selectedId={selectedContainerId} onSelectContainer={setSelectedContainerId}/> : <SettingsPage config={config} snapshot={monitor.snapshot} connectionState={monitor.state} onChange={updateConfig} onRemoveServer={(id) => void removeServer(id)}/>}</div>
    </main>
    {showAdd && <AddServerDialog config={config} onClose={() => setShowAdd(false)} onSaved={(next) => { setConfig(next); void persistConfig(next).catch(() => setNotice("설정 파일을 저장하지 못했습니다.")); setNotice("서버를 추가했습니다."); window.setTimeout(() => setNotice(""), 2400); }}/>}
    {notice && <div className="toast" role="status">{notice}</div>}
  </div>;
}

async function notifyDesktop(title: string, body: string) {
  if (!("__TAURI_INTERNALS__" in window)) return;
  try {
    let granted = await isPermissionGranted();
    if (!granted) granted = (await requestPermission()) === "granted";
    if (granted) sendNotification({ title, body });
  } catch { /* Notification permission may be unavailable or denied. */ }
}

export default App;
