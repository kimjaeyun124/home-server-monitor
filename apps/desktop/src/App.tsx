import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { createAgentWebSocket, getContainerHistory, getHistory, getSnapshot, getWebSocketTicket, testAgentConnection } from "./api";
import { deleteServerCredential, loadConfig, persistConfig, readServerCredential, saveServer } from "./native";
import type { AgentSnapshot, AppConfig, ConnectionState, ContainerHistoryResponse, MetricHistoryPoint, ServerProfile } from "./types";
import type { MetricChartSeries } from "./components/MetricChart";
import { defaultConfig } from "./types";
import "./App.css";

type Page = "overview" | "docker" | "settings";
const MetricChart = lazy(() => import("./components/MetricChart").then((module) => ({ default: module.MetricChart })));

function Icon({ name, size = 17 }: { name: string; size?: number }) {
  const paths: Record<string, ReactNode> = {
    overview: <><rect x="3" y="3" width="7" height="7" rx="1.4"/><rect x="14" y="3" width="7" height="7" rx="1.4"/><rect x="3" y="14" width="7" height="7" rx="1.4"/><rect x="14" y="14" width="7" height="7" rx="1.4"/></>,
    docker: <><rect x="3" y="6" width="18" height="14" rx="2"/><path d="M7 6V3h3v3m2 0V3h3v3m2 0V3h3v3M7 10h.01M11 10h.01M15 10h.01M7 14h.01M11 14h.01M15 14h.01M3 12H1m2 4H1m20-4h2c0 4-3 7-8 7H8"/></>,
    settings: <><circle cx="12" cy="12" r="3"/><path d="m19.4 15 .1.1 1.4 1.1-1.4 2.4-1.7-.7a8 8 0 0 1-1.7 1l-.3 1.8h-2.8l-.3-1.8a8 8 0 0 1-1.7-1l-1.7.7-1.4-2.4 1.4-1.1a7 7 0 0 1 0-2l-1.4-1.1 1.4-2.4 1.7.7a8 8 0 0 1 1.7-1l.3-1.8h2.8l.3 1.8a8 8 0 0 1 1.7 1l1.7-.7 1.4 2.4-1.4 1.1a7 7 0 0 1 0 2Z"/></>,
    server: <><rect x="3" y="3" width="18" height="8" rx="2"/><rect x="3" y="13" width="18" height="8" rx="2"/><path d="M7 7h.01M7 17h.01M11 7h6M11 17h6"/></>,
    plus: <path d="M12 5v14m-7-7h14"/>, arrow: <path d="m9 18 6-6-6-6"/>,
    refresh: <><path d="M20 7v5h-5M4 17v-5h5"/><path d="M5.6 9A7 7 0 0 1 18 6l2 2M4 16l2 2a7 7 0 0 0 12.4-3"/></>,
    search: <><circle cx="10.8" cy="10.8" r="6.8"/><path d="m16 16 4.5 4.5"/></>, close: <path d="m6 6 12 12M18 6 6 18"/>, check: <path d="m5 12 4 4L19 6"/>, chevron: <path d="m7 10 5 5 5-5"/>,
    pulse: <path d="M3 12h4l3-8 4 16 3-8h4"/>, drive: <><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M3 14h18M7 17h.01M11 17h.01"/></>,
    network: <><circle cx="12" cy="5" r="2"/><circle cx="5" cy="18" r="2"/><circle cx="19" cy="18" r="2"/><path d="m11 7-5 9m7-9 5 9M7 18h10"/></>,
  };
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{paths[name] ?? paths.server}</svg>;
}

function useAgent(profile: ServerProfile | null, refreshIntervalSeconds: number, retryNonce: number, historyRange: string) {
  const [state, setState] = useState<ConnectionState>("idle");
  const [snapshot, setSnapshot] = useState<AgentSnapshot | null>(null);
  const [history, setHistory] = useState<MetricHistoryPoint[]>([]);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!profile) {
      setState("idle"); setSnapshot(null); setHistory([]); setError(null);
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
      const now = performance.now();
      if (!force && now - lastUiUpdate < refreshIntervalSeconds * 1000) return;
      lastUiUpdate = now;
      setSnapshot(next);
      setError(null); setState("connected");
    };
    const refreshHistory = async () => {
      if (!token || disposed) return;
      try {
        const response = await getHistory(profile, token, historyRange);
        if (!disposed) setHistory(response.points.flatMap((point) => point.cpuPercent == null ? [] : [{ timestamp: point.timestamp, value: point.cpuPercent }]));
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
  return { state, snapshot, history, error };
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

function MetricCard({ title, value, unit, detail, icon, color, points }: { title: string; value: string; unit?: string; detail: string; icon: string; color: string; points: MetricHistoryPoint[] }) {
  return <section className="metric-card"><div className="metric-card-top"><span className="metric-title"><span className={`metric-icon ${color}`}><Icon name={icon}/></span>{title}</span><span className="metric-more">•••</span></div><div className="metric-value">{value}<span>{unit}</span></div><div className="metric-detail">{detail}</div><div className="metric-spark"><Suspense fallback={null}><MetricChart points={points} color={`var(--chart-${color})`} compact/></Suspense></div></section>;
}

function AddServerDialog({ onClose, onSaved, config }: { onClose: () => void; onSaved: (next: AppConfig) => void; config: AppConfig }) {
  const [name, setName] = useState("G10"), [address, setAddress] = useState(""), [port, setPort] = useState("8787"), [token, setToken] = useState("");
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

function Overview({ snapshot, state, error, history, historyRange, onHistoryRangeChange, onAddServer, onRetry }: { snapshot: AgentSnapshot | null; state: ConnectionState; error: string | null; history: MetricHistoryPoint[]; historyRange: string; onHistoryRangeChange: (range: string) => void; onAddServer: () => void; onRetry: () => void }) {
  const system = snapshot?.system;
  const firstNetwork = system?.networks.find((network) => network.isUp) ?? system?.networks[0];
  const cpu = system?.cpu.usagePercent, memory = system?.memory.usagePercent, temp = system?.cpu.temperatureCelsius;
  return <div className="page-content">
    <div className="page-title-row"><div><div className="eyebrow">시스템 모니터링</div><h1>개요</h1><p className="page-subtitle">서버 자원과 서비스 상태를 한눈에 확인합니다.</p></div><button className="button-secondary refresh-button" onClick={onRetry}><Icon name="refresh" size={15}/> 지금 새로고침</button></div>
    {state === "idle" ? <section className="empty-hero"><div className="empty-art"><div className="empty-art-server"><Icon name="server" size={34}/></div><span className="empty-art-pulse"/></div><h2>등록된 서버가 없습니다</h2><p>호스트 주소와 에이전트 토큰을 입력해 첫 번째 서버를 연결하세요.<br/>접근 토큰은 Keychain에 안전하게 저장됩니다.</p><button className="button-primary" onClick={onAddServer}><Icon name="plus" size={15}/> 서버 추가</button></section> : <>
      <div className={`connection-banner connection-${state}`}><span className="connection-indicator"><i/></span><div className="connection-copy"><strong>{state === "connected" ? `${system?.hostname ?? "서버"}에 연결됨` : state === "connecting" ? "서버에 연결하고 있습니다" : state === "stale" ? "서버 응답이 지연되고 있습니다" : "서버에 연결할 수 없습니다"}</strong><span>{state === "connected" ? `마지막 수신 ${snapshot?.collectedAt ? new Date(snapshot.collectedAt).toLocaleTimeString("ko-KR") : "—"}` : error ?? "이전 값은 보관되며 재연결을 시도합니다."}</span></div><StatusBadge state={state}/></div>
      <div className="metric-grid">
        <MetricCard title="CPU 사용률" value={formatPercent(cpu)} detail={system?.cpu.model ?? "데이터 대기 중"} icon="pulse" color="blue" points={history}/>
        <MetricCard title="메모리" value={memory == null ? "—" : formatBytes(system?.memory.usedBytes)} unit={memory == null ? "" : ` · ${formatPercent(memory)}`} detail={system?.memory.totalBytes == null ? "전체 용량을 확인할 수 없음" : `전체 ${formatBytes(system.memory.totalBytes)} · 여유 ${formatBytes(system.memory.availableBytes)}`} icon="server" color="purple" points={[]}/>
        <MetricCard title="CPU 온도" value={temp == null ? "사용할 수 없음" : temp.toFixed(1)} unit={temp == null ? "" : "°C"} detail={temp == null ? "센서 값을 제공하지 않습니다" : "실제 하드웨어 센서"} icon="pulse" color="orange" points={[]}/>
        <MetricCard title="네트워크" value={formatRate(firstNetwork?.receiveBytesPerSecond)} detail={firstNetwork ? `${firstNetwork.name} · 송신 ${formatRate(firstNetwork.sendBytesPerSecond)} · 누적 ${formatBytes(firstNetwork.receivedBytes)} / ${formatBytes(firstNetwork.sentBytes)}` : "인터페이스 데이터를 기다리는 중"} icon="network" color="green" points={[]}/>
      </div>
      <div className="overview-grid"><section className="panel history-panel"><div className="panel-heading"><div><h2>시스템 사용량</h2><p>최근 수집 데이터</p></div><select aria-label="기록 범위" value={historyRange} onChange={(event) => onHistoryRangeChange(event.target.value)}><option value="5m">최근 5분</option><option value="15m">최근 15분</option><option value="1h">최근 1시간</option><option value="6h">최근 6시간</option><option value="24h">최근 24시간</option><option value="7d">최근 7일</option></select></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={history} color="var(--accent)" height={225}/></Suspense>{history.length ? <div className="chart-legend"><span><i className="legend-blue"/>CPU</span></div> : <div className="chart-empty">데이터를 수집하면 그래프가 표시됩니다.</div>}</section>
        <section className="panel system-panel"><div className="panel-heading"><div><h2>시스템 정보</h2><p>호스트 및 운영 환경</p></div><Icon name="server" size={18}/></div><InfoRow label="호스트 이름" value={system?.hostname}/><InfoRow label="운영체제" value={system?.operatingSystem}/><InfoRow label="커널" value={system?.kernelVersion}/><InfoRow label="가동 시간" value={formatUptime(system?.uptimeSeconds)}/><InfoRow label="Load Average" value={system?.loadAverage.oneMinute == null ? null : `${system.loadAverage.oneMinute.toFixed(2)} · ${system.loadAverage.fiveMinutes?.toFixed(2)} · ${system.loadAverage.fifteenMinutes?.toFixed(2)}`}/><InfoRow label="CPU 코어" value={system?.cpu.logicalCores == null ? null : `${system.cpu.logicalCores} 논리 · ${system.cpu.physicalCores ?? "—"} 물리`}/><InfoRow label="CPU 주파수" value={system?.cpu.frequencyMHz == null ? null : `${Math.round(system.cpu.frequencyMHz)} MHz`}/><InfoRow label="Swap 사용량" value={system?.memory.swapUsedBytes == null ? null : `${formatBytes(system.memory.swapUsedBytes)} / ${formatBytes(system.memory.swapTotalBytes)}`}/></section></div>
      <div className="overview-grid lower-grid"><section className="panel storage-panel"><div className="panel-heading"><div><h2>저장 공간</h2><p>마운트된 파일 시스템</p></div><Icon name="drive" size={18}/></div>{system?.disks.length ? system.disks.map((disk) => <div className="disk-row" key={disk.mountpoint}><div className="disk-heading"><span>{disk.mountpoint}</span><strong>{formatPercent(disk.usagePercent)}</strong></div><div className="usage-track"><i style={{ width: `${Math.min(100, disk.usagePercent ?? 0)}%` }}/></div><div className="disk-detail">{disk.device} · {formatBytes(disk.freeBytes)} 여유 / {formatBytes(disk.totalBytes)} · 읽기 {formatRate(disk.readBytesPerSecond)} · 쓰기 {formatRate(disk.writeBytesPerSecond)}</div></div>) : <div className="panel-empty">디스크 데이터를 기다리는 중</div>}</section>
        <section className="panel docker-preview"><div className="panel-heading"><div><h2>Docker</h2><p>컨테이너 리소스 사용량</p></div><button className="text-button" onClick={() => window.dispatchEvent(new CustomEvent("hsm:navigate", { detail: "docker" }))}>모두 보기 <Icon name="arrow" size={14}/></button></div>{snapshot?.docker.available ? <><div className="docker-count"><strong>{snapshot.docker.runningContainers}</strong><span>개 실행 중</span><small>총 {snapshot.docker.totalContainers}개</small></div>{snapshot.docker.containers.slice(0, 3).map((container) => <div className="container-preview-row" key={container.id}><span className={`container-state ${container.state === "running" ? "running" : "stopped"}`}/><span className="container-name">{container.name}</span><span>{formatPercent(container.cpuPercent)}</span><span>{formatBytes(container.memoryBytes)}</span></div>)}</> : <div className="docker-unavailable"><span className="docker-unavailable-icon"><Icon name="docker" size={20}/></span><div><strong>Docker 정보를 가져올 수 없음</strong><p>{snapshot?.docker.error ?? "Docker 연결 상태를 기다리는 중입니다. 다른 시스템 지표는 별도로 수집됩니다."}</p></div></div>}</section></div>
    </>}
  </div>;
}

function InfoRow({ label, value }: { label: string; value: string | number | null | undefined }) { return <div className="info-row"><span>{label}</span><strong>{value ?? "사용할 수 없음"}</strong></div>; }

function DockerPage({ snapshot, state, profile, onRetry }: { snapshot: AgentSnapshot | null; state: ConnectionState; profile: ServerProfile | null; onRetry: () => void }) {
  const [query, setQuery] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [historyRange, setHistoryRange] = useState("1h");
  const [detailHistory, setDetailHistory] = useState<ContainerHistoryResponse["points"]>([]);
  const [detailError, setDetailError] = useState("");
  const containers = snapshot?.docker.containers.filter((item) => `${item.name} ${item.image} ${item.id}`.toLowerCase().includes(query.toLowerCase())) ?? [];
  const selectedContainer = snapshot?.docker.containers.find((item) => item.id === selectedId) ?? null;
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
  return <div className="page-content"><div className="page-title-row"><div><div className="eyebrow">컨테이너 리소스 모니터링</div><h1>Docker</h1><p className="page-subtitle">컨테이너별 CPU, 메모리, 네트워크 및 디스크 사용량</p></div><button className="button-secondary refresh-button" onClick={onRetry}><Icon name="refresh" size={15}/> 새로고침</button></div>
    {state !== "connected" && <div className="connection-banner connection-disconnected"><span className="connection-indicator"><i/></span><div className="connection-copy"><strong>서버에 연결할 수 없습니다</strong><span>에이전트 연결 상태를 확인해 주세요.</span></div><StatusBadge state={state}/></div>}
    {snapshot?.docker.available ? <><div className="docker-summary-grid"><SummaryCard label="전체 컨테이너" value={String(snapshot.docker.totalContainers)} detail="Docker 엔진"/><SummaryCard label="실행 중" value={String(snapshot.docker.runningContainers)} detail="정상 실행" tone="green"/><SummaryCard label="중지됨" value={String(snapshot.docker.stoppedContainers)} detail="현재 중지 상태" tone="muted"/><SummaryCard label="Docker 메모리" value={formatBytes(snapshot.docker.memoryBytes)} detail={`CPU ${formatPercent(snapshot.docker.cpuPercent)}`}/></div>
      {selectedContainer ? <ContainerDetail container={selectedContainer} points={detailHistory} range={historyRange} onRangeChange={setHistoryRange} onBack={() => setSelectedId(null)} error={detailError}/> : <section className="panel docker-table-panel"><div className="table-heading"><div><h2>컨테이너</h2><p>상태는 5초마다, 리소스는 2초마다 갱신합니다.</p></div><label className="search-box"><Icon name="search" size={15}/><input value={query} onChange={(event) => setQuery(event.target.value)} placeholder="컨테이너 검색" aria-label="컨테이너 검색"/></label></div>{containers.length ? <div className="table-scroll"><table><thead><tr><th>이름</th><th>상태</th><th>CPU</th><th>메모리</th><th>네트워크 RX / TX</th><th>블록 읽기 / 쓰기</th></tr></thead><tbody>{containers.map((item) => <tr key={item.id}><td><button className="container-open-button" onClick={() => setSelectedId(item.id)}><strong>{item.name}</strong><small>{item.image}</small></button></td><td><span className={`table-status ${item.state === "running" ? "is-running" : "is-stopped"}`}><i/>{item.status || item.state}</span></td><td>{item.state === "running" ? formatPercent(item.cpuPercent) : "—"}</td><td>{item.state === "running" ? formatBytes(item.memoryBytes) : "—"}<small>{item.memoryLimitBytes ? `/ ${formatBytes(item.memoryLimitBytes)}` : ""}</small></td><td>{formatBytes(item.networkReceivedBytes)} / {formatBytes(item.networkSentBytes)}</td><td>{formatBytes(item.blockReadBytes)} / {formatBytes(item.blockWriteBytes)}</td></tr>)}</tbody></table></div> : <div className="table-empty"><div className="empty-art-server"><Icon name="docker" size={30}/></div><strong>{query ? "조건과 일치하는 컨테이너가 없습니다" : "컨테이너가 없습니다"}</strong><p>{query ? "검색어를 바꾸거나 지워 보세요." : "Docker 엔진에 연결되면 컨테이너가 여기에 표시됩니다."}</p></div>}</section>}</> : <section className="panel docker-error-card"><div className="docker-error-icon"><Icon name="docker" size={24}/></div><div><h2>{snapshot?.docker.error ? "Docker 엔진에 연결할 수 없음" : "Docker 정보를 기다리는 중"}</h2><p>{snapshot?.docker.error ?? "에이전트가 Docker 엔진 정보를 수집하면 이 화면에 표시됩니다."}</p><button className="text-button" onClick={onRetry}>지금 다시 시도 <Icon name="arrow" size={14}/></button></div></section>}
  </div>;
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
  return <div className="container-detail"><div className="container-detail-heading"><button className="button-secondary" onClick={onBack}>← 컨테이너 목록</button><div className="container-detail-title"><span className={`table-status ${container.state === "running" ? "is-running" : "is-stopped"}`}><i/>{container.status || container.state}</span><h2>{container.name}</h2><p>{container.image} · {container.id.slice(0, 12)}</p></div><select aria-label="컨테이너 기록 범위" value={range} onChange={(event) => onRangeChange(event.target.value)}><option value="5m">최근 5분</option><option value="15m">최근 15분</option><option value="1h">최근 1시간</option><option value="6h">최근 6시간</option><option value="24h">최근 24시간</option><option value="7d">최근 7일</option></select></div>
    <div className="container-detail-metrics"><SummaryCard label="CPU" value={formatPercent(container.cpuPercent)} detail="실시간 사용률"/><SummaryCard label="메모리" value={formatBytes(container.memoryBytes)} detail={container.memoryLimitBytes ? `제한 ${formatBytes(container.memoryLimitBytes)}` : "메모리 제한 없음"} tone="purple"/><SummaryCard label="네트워크 RX / TX" value={`${formatBytes(container.networkReceivedBytes)} / ${formatBytes(container.networkSentBytes)}`} detail="누적 전송량" tone="green"/><SummaryCard label="블록 읽기 / 쓰기" value={`${formatBytes(container.blockReadBytes)} / ${formatBytes(container.blockWriteBytes)}`} detail="누적 디스크 I/O" tone="orange"/></div>
    <div className="container-detail-grid"><section className="panel container-chart-panel"><div className="panel-heading"><div><h3>CPU 사용률</h3><p>컨테이너 CPU 기록</p></div></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={chartPoints((point) => point.cpuPercent)} height={200}/></Suspense></section><section className="panel container-chart-panel"><div className="panel-heading"><div><h3>메모리 사용률</h3><p>{container.memoryLimitBytes ? "제한 메모리 대비 비율" : "메모리 제한 정보 없음"}</p></div></div>{container.memoryLimitBytes ? <Suspense fallback={<div className="chart-loading"/>}><MetricChart points={chartPoints(memoryPercent)} color="#9270e2" height={200}/></Suspense> : <div className="chart-empty">Docker가 메모리 제한을 제공하지 않아 비율 그래프를 표시할 수 없습니다.</div>}</section><section className="panel container-chart-panel"><div className="panel-heading"><div><h3>네트워크 활동</h3><p>수신 / 송신 속도</p></div></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={[]} series={networkSeries} unit="rate" height={200}/></Suspense></section><section className="panel container-chart-panel"><div className="panel-heading"><div><h3>블록 I/O</h3><p>읽기 / 쓰기 속도</p></div></div><Suspense fallback={<div className="chart-loading"/>}><MetricChart points={[]} series={diskSeries} unit="rate" height={200}/></Suspense></section></div>
    <section className="panel container-info"><div className="panel-heading"><div><h3>컨테이너 정보</h3><p>Docker Engine에서 읽은 항목</p></div></div><InfoRow label="컨테이너 ID" value={container.id}/><InfoRow label="이미지" value={container.image}/><InfoRow label="상태" value={container.status || container.state}/><InfoRow label="시작 시각" value={container.startedAt ? new Date(container.startedAt).toLocaleString("ko-KR") : null}/>{error && <p className="container-history-error">과거 기록을 불러오지 못했습니다: {error}</p>}{!points.length && !error && <p className="container-history-error">수집된 기록이 없습니다. 에이전트가 10초 간격으로 기록을 저장합니다.</p>}</section>
  </div>;
}

function SummaryCard({ label, value, detail, tone = "blue" }: { label: string; value: string; detail: string; tone?: string }) { return <section className="summary-card"><span className={`summary-accent ${tone}`}/><span className="summary-label">{label}</span><strong>{value}</strong><small>{detail}</small></section>; }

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
  const [showAdd, setShowAdd] = useState(false);
  const [notice, setNotice] = useState("");
  const [retryNonce, setRetryNonce] = useState(0);
  const [historyRange, setHistoryRange] = useState("5m");
  const alertLatch = useRef(new Set<string>());
  const previousConnection = useRef<ConnectionState>("idle");
  const previousContainers = useRef(new Map<string, string>());
  const isStatusWindow = new URLSearchParams(window.location.search).get("window") === "status";
  const activeProfile = useMemo(() => config.servers.find((server) => server.id === config.activeServerId) ?? config.servers[0] ?? null, [config]);
  const monitor = useAgent(activeProfile, config.refreshIntervalSeconds, retryNonce, historyRange);
  useEffect(() => { void loadConfig().then(setConfig).catch(() => setNotice("설정을 불러오지 못했습니다.")); }, []);
  useEffect(() => { const navigate = (event: Event) => setPage((event as CustomEvent<Page>).detail); window.addEventListener("hsm:navigate", navigate); return () => window.removeEventListener("hsm:navigate", navigate); }, []);
  const updateConfig = useCallback((next: AppConfig) => { setConfig(next); void persistConfig(next).catch((error) => setNotice(error instanceof Error ? error.message : "설정을 저장하지 못했습니다.")); }, []);
  const retry = useCallback(() => { if (activeProfile) { setRetryNonce((value) => value + 1); setNotice("연결을 다시 시도합니다."); window.setTimeout(() => setNotice(""), 2200); } else setShowAdd(true); }, [activeProfile]);
  const removeServer = async (id: string) => { await deleteServerCredential(id).catch(() => undefined); updateConfig({ ...config, servers: config.servers.filter((server) => server.id !== id), activeServerId: config.activeServerId === id ? null : config.activeServerId }); };
  const activePageTitle = page === "overview" ? "개요" : page === "docker" ? "Docker" : "설정";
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
  return <div className="app-window">
    <aside className="sidebar"><div className="sidebar-brand"><span className="brand-mark"><Icon name="server" size={18}/></span><span><strong>Home Server Monitor</strong><small>서버 모니터링</small></span></div>
      <div className="sidebar-section-label">서버</div>{config.servers.length ? <div className="server-list">{config.servers.map((server) => <button key={server.id} className={`server-selector ${activeProfile?.id === server.id ? "active" : ""}`} onClick={() => updateConfig({ ...config, activeServerId: server.id })}><span className={`server-status-dot ${activeProfile?.id === server.id ? `dot-${monitor.state}` : "dot-idle"}`}/><span><strong>{server.name}</strong><small>{server.baseUrl.replace(/^https?:\/\//, "")}</small></span><Icon name="chevron" size={13}/></button>)}</div> : <div className="sidebar-no-server"><span className="server-status-dot dot-idle"/><span>등록된 서버 없음</span></div>}
      <button className="sidebar-add" onClick={() => setShowAdd(true)}><Icon name="plus" size={15}/> 서버 추가</button><div className="sidebar-section-label nav-label">모니터링</div>
      <nav className="main-nav" aria-label="주 메뉴"><button className={page === "overview" ? "active" : ""} onClick={() => setPage("overview")}><Icon name="overview"/><span>개요</span></button><button className={page === "docker" ? "active" : ""} onClick={() => setPage("docker")}><Icon name="docker"/><span>Docker</span>{monitor.snapshot?.docker.available && <small>{monitor.snapshot.docker.runningContainers}</small>}</button></nav>
      <div className="sidebar-spacer"/><div className="sidebar-footer"><button className={page === "settings" ? "active" : ""} onClick={() => setPage("settings")}><Icon name="settings"/><span>설정</span></button><div className="app-version"><span className="version-dot"/> Home Server Monitor <span>1.0</span></div></div>
    </aside>
    <main className="main-area"><header className="titlebar"><div className="traffic-lights" aria-hidden="true"><i/><i/><i/></div><div className="titlebar-breadcrumb"><span>{activeProfile?.name ?? "Home Server Monitor"}</span><Icon name="arrow" size={13}/><strong>{activePageTitle}</strong></div><div className="titlebar-actions"><span className="connection-label"><i className={`tiny-dot dot-${monitor.state}`}/>{monitor.state === "connected" ? "실시간" : monitor.state === "connecting" ? "연결 중" : "오프라인"}</span><button className="icon-button" aria-label="서버 추가" onClick={() => setShowAdd(true)}><Icon name="plus" size={16}/></button><button className="avatar-button" title="현재 서버">{activeProfile?.name.slice(0, 1) ?? "H"}</button></div></header>
      <div className="main-scroll">{page === "overview" ? <Overview snapshot={monitor.snapshot} state={monitor.state} error={monitor.error} history={monitor.history} historyRange={historyRange} onHistoryRangeChange={setHistoryRange} onAddServer={() => setShowAdd(true)} onRetry={retry}/> : page === "docker" ? <DockerPage snapshot={monitor.snapshot} state={monitor.state} profile={activeProfile} onRetry={retry}/> : <SettingsPage config={config} snapshot={monitor.snapshot} connectionState={monitor.state} onChange={updateConfig} onRemoveServer={(id) => void removeServer(id)}/>}</div>
      <footer className="statusbar"><span><i className={`tiny-dot dot-${monitor.state}`}/>{activeProfile ? activeProfile.name : "서버를 추가해 모니터링을 시작하세요"}</span><span>{monitor.snapshot?.collectedAt ? `마지막 수신 ${new Date(monitor.snapshot.collectedAt).toLocaleTimeString("ko-KR")}` : "아직 수신된 데이터 없음"}</span></footer>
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
