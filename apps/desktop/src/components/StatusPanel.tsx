import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { loadConfig, persistConfig } from "../native";
import type { AppConfig, MenuBarItemId } from "../types";
import { defaultConfig, MENU_BAR_ITEMS, withMenuBarDefaults } from "../types";
import { summarizeDocker } from "../lib/docker";
import { containerStatusLabel, formatAgo, formatRate, tickLabel } from "../lib/format";
import { orderedItems, visiblePanelItems } from "../lib/menubar";
import { isDesktop } from "../lib/notify";
import { useNow } from "../lib/ranges";
import { useAgent } from "../lib/useAgent";
import { ACTION_NAME, powerActive, powerHint, powerTitle, usePower, type PowerAction } from "../lib/power";
import { Icon } from "./Icons";
import { PowerSteps } from "./Power";
import { StatusDot } from "./Sidebar";
import "../styles/tokens.css";
import "../styles/forms.css";

const GiB = 1073741824;
const WINDOW = 5 * 60 * 1000;
/** 패널이 보이는 동안 내용이 줄어든 채로 이만큼 있어야 창을 줄입니다(문제 컨테이너 줄이 오갈 때 창이 출렁이지 않게). */
const SHRINK_AFTER_MS = 8000;

function downsample<T>(values: T[], count: number): T[] {
  if (values.length <= count) return values;
  return Array.from({ length: count }, (_, index) => values[Math.round((index / (count - 1)) * (values.length - 1))]);
}

function sparkPath(values: number[], min: number, max: number): string {
  const clean = downsample(values, 60);
  if (clean.length < 2) return "";
  return clean.map((value, index) => `${index ? "L" : "M"}${((index / (clean.length - 1)) * 100).toFixed(1)} ${(21 - Math.min(1, Math.max(0, (value - min) / (max - min || 1))) * 20).toFixed(1)}`).join(" ");
}

function ago(milliseconds: number): string {
  const seconds = Math.max(0, Math.round(milliseconds / 1000));
  return seconds < 60 ? `${seconds}초 전` : formatAgo(milliseconds);
}

function SparkRow({ metric, label, primary, secondary, value }: { metric: MenuBarItemId; label: string; primary: string; secondary?: string; value: string }) {
  return <div className="panel-row" data-metric={metric}>
    <span className="panel-label">{label}</span>
    <svg viewBox="0 0 100 22" preserveAspectRatio="none" aria-hidden="true">
      {secondary && <path className="spark-secondary" d={secondary} fill="none" vectorEffect="non-scaling-stroke"/>}
      <path className="spark-primary" d={primary} fill="none" vectorEffect="non-scaling-stroke"/>
    </svg>
    <span className="panel-value">{value}</span>
  </div>;
}

export function StatusPanel() {
  const [config, setConfig] = useState<AppConfig>(defaultConfig);
  const [chooser, setChooser] = useState<"none" | "servers" | "items">("none");
  const rootRef = useRef<HTMLDivElement>(null);
  // 네이티브 패널은 포커스를 잃을 때 숨겨집니다. 연결과 별개로 화면 계산만 멈춥니다.
  const [visible, setVisible] = useState(() => !isDesktop() || document.hasFocus());

  const reload = useCallback(() => { void loadConfig().then(setConfig).catch(() => undefined); }, []);
  useEffect(() => { reload(); }, [reload]);
  useEffect(() => {
    if (!isDesktop()) return;
    const unlisten: Array<() => void> = [];
    void listen("config-changed", reload).then((fn) => unlisten.push(fn));
    const show = () => { setVisible(true); reload(); };
    const hide = () => setVisible(false);
    window.addEventListener("focus", show);
    window.addEventListener("blur", hide);
    setVisible(document.hasFocus());
    return () => {
      unlisten.forEach((fn) => fn());
      window.removeEventListener("focus", show);
      window.removeEventListener("blur", hide);
    };
  }, [reload]);

  const profile = useMemo(() => config.servers.find((server) => server.id === config.activeServerId) ?? config.servers[0] ?? null, [config]);
  const refresh = profile?.refreshIntervalSeconds ?? config.refreshIntervalSeconds;
  const monitor = useAgent(profile, refresh, 0, "5m", false);
  const snapshot = monitor.snapshot;
  const now = useNow(1000, visible && !!snapshot);
  const disconnected = monitor.state === "disconnected";
  const items = useMemo(() => visiblePanelItems(config), [config]);

  // 내용 높이에 맞춰 네이티브 창 크기를 조절합니다.
  // - 커질 때는 바로(내용이 잘리지 않게), 보이는 동안 작아질 때는 SHRINK_AFTER_MS 동안 줄어든 채로 있을 때만 줄입니다. 값이 갱신될 때마다
  //   줄이 잠깐 생겼다 사라지는 경우(문제 컨테이너 줄 등)에 창 아래쪽이 위아래로 출렁이지 않게 합니다. 보이지 않는 동안에는 바로 맞춥니다.
  // - 1px 안팎의 차이는 무시합니다.
  useEffect(() => {
    if (!isDesktop() || !rootRef.current) return;
    const element = rootRef.current;
    let applied = 0;
    let timer = 0;
    const measure = () => Math.ceil(element.getBoundingClientRect().height);
    const apply = (height: number) => { applied = height; void invoke("resize_status_window", { height }).catch(() => undefined); };
    const fit = () => {
      const height = measure();
      window.clearTimeout(timer);
      if (applied === 0 || height > applied) { apply(height); return; }
      if (applied - height <= 1) return;
      if (!document.hasFocus()) { apply(height); return; }
      timer = window.setTimeout(() => { const settled = measure(); if (Math.abs(settled - applied) > 1) apply(settled); }, SHRINK_AFTER_MS);
    };
    // 패널이 열릴 때(포커스를 받을 때) 정확한 높이로 맞춥니다.
    const onFocus = () => { window.clearTimeout(timer); const height = measure(); if (Math.abs(height - applied) > 1) apply(height); };
    const observer = new ResizeObserver(fit);
    observer.observe(element);
    window.addEventListener("focus", onFocus);
    fit();
    return () => { observer.disconnect(); window.removeEventListener("focus", onFocus); window.clearTimeout(timer); };
  }, []);

  // 이 창은 스크롤하지 않습니다. 창 크기가 내용보다 잠깐 작을 때 WebKit이 포커스 · 선택 때문에 문서를 밀어 올려도 맨 위로 되돌립니다.
  useEffect(() => {
    const reset = () => {
      const root = document.scrollingElement;
      if (root && (root.scrollTop !== 0 || root.scrollLeft !== 0)) { root.scrollTop = 0; root.scrollLeft = 0; }
      const panel = rootRef.current;
      if (panel && (panel.scrollTop !== 0 || panel.scrollLeft !== 0)) { panel.scrollTop = 0; panel.scrollLeft = 0; }
    };
    window.addEventListener("scroll", reset, true);
    return () => window.removeEventListener("scroll", reset, true);
  }, []);

  const select = (id: string) => { setChooser("none"); void persistConfig({ ...config, activeServerId: id }).then(reload).catch(() => undefined); };
  const toggleItem = (id: MenuBarItemId, on: boolean) => {
    const prefs = withMenuBarDefaults(config.menuBar);
    const hidden = on ? prefs.panelHidden.filter((item) => item !== id) : [...prefs.panelHidden.filter((item) => item !== id), id];
    const next = { ...config, menuBar: { ...config.menuBar, panelHidden: hidden } };
    setConfig(next);
    void persistConfig(next).catch(() => undefined);
  };
  const act = (command: "show_main_window" | "show_settings_window" | "quit_app") => { void invoke(command).catch(() => undefined); };

  // 재시동 · 종료: 확인 대화상자는 메인 창에서 띄웁니다(패널은 포커스를 잃으면 사라지므로).
  const power = usePower();
  const powerState = profile ? power.states[profile.id] ?? null : null;
  const prefs = withMenuBarDefaults(config.menuBar);
  const sshReady = !!profile?.sshUser?.trim();
  const requestPower = (action: PowerAction) => {
    if (!profile) return;
    void invoke("show_main_window").then(() => emit("power-request", { serverId: profile.id, action })).catch(() => undefined);
  };

  const system = snapshot?.system;
  const showingMetrics = visible && chooser === "none" && !powerState;
  const paths = useMemo(() => {
    if (!showingMetrics || !snapshot) return null;
    const cpu: number[] | null = items.includes("cpu") ? [] : null;
    const temp: number[] | null = items.includes("temp") ? [] : null;
    const memory: number[] | null = items.includes("memory") ? [] : null;
    const network = items.includes("network");
    if (!cpu && !temp && !memory && !network) return null;
    const rx: number[] = [], tx: number[] = [];
    let peak = 1;
    const cutoff = Date.parse(snapshot.collectedAt) - WINDOW;
    for (const point of monitor.points) {
      const time = Date.parse(point.timestamp);
      if (!Number.isFinite(time) || time < cutoff) continue;
      if (point.cpuPercent != null) cpu?.push(point.cpuPercent);
      if (point.temperatureCelsius != null) temp?.push(point.temperatureCelsius);
      if (point.memoryPercent != null) memory?.push(point.memoryPercent);
      if (network) {
        const down = point.networkReceiveBytesPerSecond, up = point.networkSendBytesPerSecond;
        if (down != null) rx.push(down);
        if (up != null) tx.push(up);
        peak = Math.max(peak, down ?? 0, up ?? 0);
      }
    }
    return {
      cpu: cpu ? sparkPath(cpu, 0, 100) : "",
      temp: temp ? sparkPath(temp, 30, 100) : "",
      memory: memory ? sparkPath(memory, 0, 100) : "",
      rx: network ? sparkPath(rx, 0, peak) : "",
      tx: network ? sparkPath(tx, 0, peak) : "",
    };
  }, [showingMetrics, items, monitor.points, snapshot]);
  const dockerSummary = useMemo(() => {
    if (!showingMetrics || !items.includes("docker") || !snapshot?.docker.available) return null;
    const { total, running } = summarizeDocker(snapshot);
    const problem = snapshot.docker.containers.find((container) => container.state === "restarting" || container.state === "dead" || container.health === "unhealthy");
    return { total, running, problem };
  }, [showingMetrics, items, snapshot]);
  const problem = dockerSummary?.problem;
  const powering = powerActive(powerState);
  const statusText = !profile ? "" : powerState ? (powering ? (powerState.action === "reboot" ? "재시동 중" : powerState.phase === "off" ? "꺼짐" : "종료 중") : powerState.phase === "failed" ? "전원 작업 실패" : "다시 연결됨") : disconnected ? "연결 끊김" : snapshot && monitor.lastReceivedAt ? `연결됨 · ${ago(now - monitor.lastReceivedAt)}` : "연결 중…";
  const dot = powerState ? "orange" : disconnected ? "orange" : snapshot ? "green" : "hollow";

  const rows = (): Array<{ id: MenuBarItemId; node: React.ReactNode }> => items.map((id) => {
    if (!snapshot || !system) return { id, node: null };
    switch (id) {
      case "cpu": return { id, node: <SparkRow key={id} metric={id} label="CPU" primary={paths?.cpu ?? ""} value={system.cpu.usagePercent == null ? "—" : `${Math.round(system.cpu.usagePercent)}%`}/> };
      case "temp": return { id, node: <SparkRow key={id} metric={id} label="온도" primary={paths?.temp ?? ""} value={system.cpu.temperatureCelsius == null ? "—" : `${Math.round(system.cpu.temperatureCelsius)}°C`}/> };
      case "memory": {
        const total = system.memory.totalBytes;
        return { id, node: <SparkRow key={id} metric={id} label="메모리" primary={paths?.memory ?? ""} value={total == null || system.memory.usedBytes == null ? "—" : `${(system.memory.usedBytes / GiB).toFixed(1)} / ${tickLabel(total / GiB)} GB`}/> };
      }
      case "network": {
        const rxNow = system.networks.reduce((sum, item) => sum + (item.receiveBytesPerSecond ?? 0), 0), txNow = system.networks.reduce((sum, item) => sum + (item.sendBytesPerSecond ?? 0), 0);
        const down = formatRate(rxNow), up = formatRate(txNow);
        return { id, node: <SparkRow key={id} metric={id} label="네트워크" primary={paths?.rx ?? ""} secondary={paths?.tx} value={down.unit === up.unit ? `↓${down.amount} ↑${up.amount} ${up.unit}` : `↓${down.amount} ${down.unit} ↑${up.amount} ${up.unit}`}/> };
      }
      case "disk": {
        const disks = system.disks.slice(0, 4);
        return { id, node: <div className="panel-row is-disk" key={id}>
          <span className="panel-label">디스크</span>
          <div className="panel-bars">{disks.map((disk) => <div className="panel-bar" key={disk.mountpoint}><div className={(disk.usagePercent ?? 0) >= 85 ? "is-warning" : ""} style={{ width: `${Math.min(100, disk.usagePercent ?? 0)}%` }}/></div>)}</div>
          <span className="panel-value">{disks.map((disk) => disk.usagePercent == null ? "—" : `${Math.round(disk.usagePercent)}%`).join(" · ")}</span>
        </div> };
      }
      case "docker": return { id, node: <div className="panel-row is-docker" key={id}>
        <span className="panel-label">Docker</span>
        <div className="panel-docker">
          <span>{dockerSummary ? `${dockerSummary.total}개 중 ${dockerSummary.running}개 실행 중` : snapshot.docker.available ? "—" : "연결 안 됨"}</span>
          {problem && <span className="panel-problem"><StatusDot kind="orange"/><span className="panel-name" title={problem.name}>{problem.name}</span><span>{containerStatusLabel(problem)}</span></span>}
        </div>
      </div> };
    }
  });

  return <div className="panel" ref={rootRef}>
    <div className="panel-head">
      <button className="panel-server" aria-label={profile ? `서버 선택, ${profile.name}` : "서버 선택"} aria-expanded={chooser === "servers"} disabled={config.servers.length < 2} onClick={() => setChooser(chooser === "servers" ? "none" : "servers")}>
        <StatusDot kind={dot}/><span className="panel-name" title={profile?.name}>{profile?.name ?? "Home Server Monitor"}</span>
        {config.servers.length > 1 && <Icon name="chevron-small" size={10}/>}
      </button>
      <span className="grow"/>
      <span className="panel-status">{statusText}</span>
      <button className={`panel-more ${chooser === "items" ? "is-selected" : ""}`} aria-label="표시 항목" aria-expanded={chooser === "items"} onClick={() => setChooser(chooser === "items" ? "none" : "items")}><Icon name="more" size={14}/></button>
    </div>

    {chooser === "servers" && <div className="panel-menu" role="menu" aria-label="서버 선택">{config.servers.map((server) => <button role="menuitemradio" aria-checked={server.id === profile?.id} key={server.id} onClick={() => select(server.id)}><span className="panel-check">{server.id === profile?.id ? "✓" : ""}</span><span className="panel-name" title={server.name}>{server.name}</span></button>)}</div>}

    {chooser === "items" && <div className="panel-menu" role="menu" aria-label="표시 항목">
      <div className="panel-menu-title">패널에 표시</div>
      {orderedItems(config).map((id) => <button role="menuitemcheckbox" aria-checked={items.includes(id)} key={id} onClick={() => toggleItem(id, !items.includes(id))}><span className="panel-check">{items.includes(id) ? "✓" : ""}</span>{MENU_BAR_ITEMS.find((item) => item.id === id)!.label}</button>)}
      <div className="panel-menu-sep"/>
      <button role="menuitem" onClick={() => act("show_settings_window")}><span className="panel-check"/>메뉴 막대 항목 설정…</button>
    </div>}

    {chooser === "none" && powerState && <div className="panel-power" role="status" aria-live="polite">
      <div className="panel-power-title">{powerTitle(powerState)}</div>
      <PowerSteps state={powerState}/>
      <div className={`panel-power-hint ${powerState.phase === "failed" ? "is-error" : ""}`}>{powerHint(powerState)}</div>
      {!powering && <div className="panel-power-actions"><button className="btn btn-sm" onClick={() => power.dismiss(powerState.serverId)}>닫기</button></div>}
    </div>}

    {chooser === "none" && !powerState && (profile ? <div className={`panel-rows ${disconnected ? "is-stale" : ""}`}>
      {snapshot ? rows().map((row) => row.node) : <div className="panel-empty">{monitor.state === "connecting" ? "서버에 연결하는 중…" : "연결을 기다리는 중…"}</div>}
      {snapshot && items.length === 0 && <div className="panel-empty">표시할 항목이 없습니다. ⋯ 메뉴에서 선택하세요.</div>}
      {monitor.error && !snapshot && <div className="panel-empty is-error">{monitor.error}</div>}
    </div> : <div className="panel-rows"><div className="panel-empty">서버를 추가하면 CPU, 메모리, 네트워크 상태가 표시됩니다.</div></div>)}

    <div className="panel-actions" role="menu">
      <button role="menuitem" onClick={() => act("show_main_window")}>대시보드 열기</button>
      {profile && !profile.cloudflareSshHost && prefs.showPower && isDesktop() && <>
        <div className="panel-menu-sep"/>
        <button role="menuitem" disabled={!sshReady || powering} title={!sshReady ? "SSH 사용자를 설정하면 쓸 수 있습니다(설정 → 서버)" : powering ? "이미 진행 중입니다" : undefined} onClick={() => requestPower("reboot")}><span className="panel-power-label"><span className="panel-name" title={profile.name}>{profile.name}</span> {ACTION_NAME.reboot}…</span>{!sshReady && <span className="panel-item-note">SSH 사용자 필요</span>}</button>
        <button role="menuitem" disabled={!sshReady || powering} title={!sshReady ? "SSH 사용자를 설정하면 쓸 수 있습니다(설정 → 서버)" : powering ? "이미 진행 중입니다" : undefined} onClick={() => requestPower("shutdown")}><span className="panel-power-label"><span className="panel-name" title={profile.name}>{profile.name}</span> {ACTION_NAME.shutdown}…</span></button>
      </>}
      <div className="panel-menu-sep"/>
      <button role="menuitem" onClick={() => act("show_settings_window")}><span>설정…</span><span className="panel-key">⌘,</span></button>
      <button role="menuitem" onClick={() => act("quit_app")}><span>Home Server Monitor 종료</span><span className="panel-key">⌘Q</span></button>
    </div>
  </div>;
}
