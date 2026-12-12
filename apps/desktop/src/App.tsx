import { useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { loadConfig, openCloudflareMonitor, persistConfig } from "./native";
import type { AppConfig, ConnectionState, ContainerMetrics } from "./types";
import { defaultConfig, TERMINAL_APP_NAMES, TERMINAL_PANEL, withMenuBarDefaults, withTerminalDefaults } from "./types";
import { buildMenuBarLabel } from "./lib/menubar";
import { dockerMetaText, summarizeDocker } from "./lib/docker";
import { containerStatusLabel, formatAgo, formatPercentValue, hostName } from "./lib/format";
import { isDesktop, notifyDesktop } from "./lib/notify";
import { DETAIL_RANGES, OVERVIEW_RANGES, useNow } from "./lib/ranges";
import { useAgent } from "./lib/useAgent";
import { useContainerActions } from "./lib/useContainerActions";
import { useContainerLive } from "./lib/useContainerLive";
import { PowerContext, powerActive, powerBarText, powerTitle, startPower, usePower, type PowerAction } from "./lib/power";
import { iGa } from "./lib/korean";
import { hostLabelFor, openExternalTerminal } from "./lib/terminal";
import { useTerminals } from "./lib/useTerminals";
import { useServerPulse } from "./lib/useServerPulse";
import { useSshPorts, withSshPorts } from "./lib/sshPorts";
import { useStableDocker } from "./lib/useStableDocker";
import { pruneLastKnown, staleDocker, useLastKnownDocker } from "./lib/lastKnown";
import { useScrollGuard } from "./lib/useScrollGuard";
import { useContentWidth } from "./lib/contentWidth";
import { openContainerLink, resolveLinkHost, type LinkContext, type PortLink } from "./lib/links";
import { applyRailWidth, LIGHTS_CENTER_Y, LIGHTS_LEFT, placeTrafficLights, railWidthFor, restoreRailWidth } from "./lib/trafficLights";
import type { CleanupKind } from "./lib/dockerCleanup";
import { AddServerDialog } from "./components/AddServerDialog";
import { ContainerDetail } from "./components/ContainerDetail";
import { ContextMenu, type MenuEntry } from "./components/ContextMenu";
import { CleanupIntro, DockerCleanup, type RemovedItem } from "./components/DockerCleanup";
import { ConsoleIntro, DockerConsole, type ConsoleRequest } from "./components/DockerConsole";
import { logsCommand } from "./lib/dockerConsole";
import { DockerPage } from "./components/DockerPage";
import { Icon, ServerGlyph } from "./components/Icons";
import { Overview } from "./components/Overview";
import { PowerDialog } from "./components/Power";
import { ScrollAnchor } from "./components/ScrollAnchor";
import { SettingsWindow } from "./components/SettingsWindow";
import { ProxmoxDemo } from "./components/ProxmoxDemo";
import { Sidebar, type Page, type SidebarMode } from "./components/Sidebar";
import { StatusPanel } from "./components/StatusPanel";
import { TerminalPanel } from "./components/TerminalPanel";
import { TerminalWindow } from "./components/TerminalWindow";
import { Toolbar } from "./components/Toolbar";
import "./styles/tokens.css";
import "./styles/app.css";
import "./styles/forms.css";
import "./styles/terminal.css";
import "./styles/power.css";
import "./styles/cleanup.css";
import "./styles/console.css";

const COMPACT_BREAKPOINT = 900;

/** Docker 정리 화면을 여는 요청. select가 있으면 그 컨테이너를 고른 채로 엽니다. */
interface CleanupRequest { serverId: string; select?: { kind: CleanupKind; id: string; name?: string } }
/** 스냅샷이 아직 없을 때 입력줄 자동 완성에 넘기는 빈 목록(렌더링마다 새 배열을 만들지 않으려고 하나만 둡니다). */
const NO_CONTAINERS: ContainerMetrics[] = [];

restoreRailWidth();

function useCompactWindow(): boolean {
  const [compact, setCompact] = useState(() => window.innerWidth < COMPACT_BREAKPOINT);
  useEffect(() => {
    const query = window.matchMedia(`(max-width: ${COMPACT_BREAKPOINT - 1}px)`);
    const update = () => setCompact(query.matches);
    update();
    query.addEventListener("change", update);
    return () => query.removeEventListener("change", update);
  }, []);
  return compact;
}

/** 설정 창을 엽니다. `tab`을 주면 그 탭(servers · menubar · terminal …)으로 바로 이동합니다. */
export function openSettingsWindow(tab?: string) {
  if (isDesktop()) void invoke("show_settings_window").then(() => tab ? emit("settings-tab", tab) : undefined).catch(() => undefined);
  else window.open(`${window.location.pathname}?window=settings${tab ? `&tab=${tab}` : ""}`, "_blank", "width=600,height=640");
}

function statusLine(state: ConnectionState, hasSnapshot: boolean, intervalSeconds: number, paused: boolean, lastReceivedAt: number | null, now: number): string {
  if (state === "connecting" && !hasSnapshot) return "연결 중…";
  if (state === "disconnected") return `연결 끊김${lastReceivedAt ? ` · ${formatAgo(now - lastReceivedAt)} 마지막 수신` : ""}`;
  if (state === "stale") return `응답 지연${lastReceivedAt ? ` · ${formatAgo(now - lastReceivedAt)}` : ""}`;
  if (paused) return "일시정지됨";
  return `연결됨 · ${intervalSeconds}초마다 갱신`;
}

function MainWindow() {
  const [config, setConfig] = useState<AppConfig>(defaultConfig);
  const [page, setPage] = useState<Page>("overview");
  const [sidebarOverride, setSidebarOverride] = useState<{ mode: SidebarMode; compact: boolean } | null>(null);
  const [collapsedServers, setCollapsedServers] = useState<Record<string, boolean>>({});
  const [paused, setPaused] = useState(false);
  const [dockerQuery, setDockerQuery] = useState("");
  const [selectedContainerId, setSelectedContainerId] = useState<string | null>(null);
  const [showAdd, setShowAdd] = useState(false);
  const [notice, setNotice] = useState("");
  const [retryNonce, setRetryNonce] = useState(0);
  const [overviewRange, setOverviewRange] = useState("5m");
  const [detailRange, setDetailRange] = useState("5m");
  const alertLatch = useRef(new Set<string>());
  const previousConnection = useRef<ConnectionState>("idle");
  const previousContainers = useRef(new Map<string, string>());

  const compact = useCompactWindow();
  const sidebarMode: SidebarMode = sidebarOverride && sidebarOverride.compact === compact ? sidebarOverride.mode : compact ? "rail" : "expanded";
  const rail = sidebarMode === "rail";

  // 네이티브 신호등을 디자인 위치로 옮기고, 접힌 레일 폭을 단추 크기에 맞춥니다.
  useEffect(() => {
    let cancelled = false;
    void placeTrafficLights(rail ? LIGHTS_LEFT.rail : LIGHTS_LEFT.expanded, LIGHTS_CENTER_Y).then((lights) => { if (lights && !cancelled) applyRailWidth(railWidthFor(lights)); });
    return () => { cancelled = true; };
  }, [rail]);

  const activeProfile = useMemo(() => config.servers.find((server) => server.id === config.activeServerId) ?? config.servers[0] ?? null, [config]);
  const tunnelProfile = activeProfile?.cloudflareSshHost ? activeProfile : null;
  const refreshSeconds = activeProfile?.refreshIntervalSeconds ?? config.refreshIntervalSeconds;
  const monitor = useAgent(activeProfile, refreshSeconds, retryNonce, overviewRange, paused);
  const pulses = useServerPulse(config.servers, activeProfile?.id ?? null);
  const [hidden, setHidden] = useState(() => document.hidden);
  useEffect(() => {
    const update = () => setHidden(document.hidden);
    document.addEventListener("visibilitychange", update);
    update();
    return () => document.removeEventListener("visibilitychange", update);
  }, []);
  const live = useContainerLive(monitor.snapshot, activeProfile?.id ?? null, !hidden);
  // 연결 중단 시에는 매초 재시도 시간을 표시하고 정상일 때는 측정 간격에 맞춥니다.
  const clockMs = monitor.state === "connected" ? Math.min(5, Math.max(1, refreshSeconds)) * 1000 : 1000;
  const tick = useNow(clockMs, !!activeProfile && !paused && page !== "proxmox-demo");
  const frozen = useRef(tick);
  if (!paused) frozen.current = Math.max(tick, monitor.lastReceivedAt ?? 0);
  const now = frozen.current;

  const noticeTimer = useRef(0);
  const flash = useCallback((message: string, durationMs = 2400) => {
    setNotice(message);
    window.clearTimeout(noticeTimer.current);
    noticeTimer.current = window.setTimeout(() => setNotice(""), durationMs);
  }, []);
  const reloadConfig = useCallback(() => { void loadConfig().then(setConfig).catch(() => flash("설정을 불러오지 못했습니다.")); }, [flash]);
  useEffect(() => { reloadConfig(); }, [reloadConfig]);

  useEffect(() => {
    if (!isDesktop()) return;
    const unlisten: Array<() => void> = [];
    void listen("config-changed", () => reloadConfig()).then((fn) => unlisten.push(fn));
    void listen("open-add-server", () => setShowAdd(true)).then((fn) => unlisten.push(fn));
    return () => unlisten.forEach((fn) => fn());
  }, [reloadConfig]);

  const terminalSettings = withTerminalDefaults(config.terminal);
  // 별도 설정이 없으면 터널의 SSH 비밀번호는 앱 안에서 OpenSSH 프롬프트에 입력합니다.
  const prefersPanel = (tunneled: boolean) => terminalSettings.app === TERMINAL_PANEL || (tunneled && !config.terminal?.app);
  const panelDefault = prefersPanel(!!tunnelProfile);
  const terminalAppName = TERMINAL_APP_NAMES[terminalSettings.app] ?? terminalSettings.app;
  const terminals = useTerminals({ profile: activeProfile, windowLabel: "main", scope: "panel", autoOpen: panelDefault && terminalSettings.autoOpen, hostLabel: hostLabelFor(activeProfile?.name ?? ""), notify: flash });
  const panelMode = panelDefault || terminals.visible;
  const power = usePower();
  const activePower = activeProfile ? power.states[activeProfile.id] ?? null : null;
  const powerValue = useMemo(() => ({ state: activePower, dismiss: () => { if (activeProfile) power.dismiss(activeProfile.id); } }), [activePower, activeProfile, power.dismiss]);
  const powerLabels = useMemo(() => Object.fromEntries(Object.values(power.states).map((state) => [state.serverId, state.phase === "failed" ? "전원 작업 실패" : state.phase === "done" ? (state.action === "reboot" ? "재시동 완료" : "켜짐") : state.action === "reboot" ? "재시동 중…" : state.phase === "off" || state.phase === "reconnecting" ? "꺼짐" : "종료 중…"])), [power.states]);

  const [powerRequest, setPowerRequest] = useState<{ serverId: string; action: PowerAction } | null>(null);
  const [powerBusy, setPowerBusy] = useState(false);
  const [menu, setMenu] = useState<{ x: number; y: number; kind: "server" | "power"; serverId: string } | null>(null);
  const [terminalIntent, setTerminalIntent] = useState<string | null>(null);

  const requestPower = useCallback((serverId: string, action: PowerAction) => {
    const server = config.servers.find((item) => item.id === serverId);
    if (!server || server.cloudflareSshHost) return;
    if (!server.sshUser?.trim()) { flash("이 서버의 SSH 사용자를 먼저 설정해 주세요. 설정 → 서버에서 입력합니다.", 4500); openSettingsWindow("servers"); return; }
    if (powerActive(power.states[serverId])) { flash("이 서버는 이미 재시동 또는 종료가 진행 중입니다.", 3500); return; }
    setPowerRequest({ serverId, action });
  }, [config.servers, power.states, flash]);
  const confirmPower = useCallback(async () => {
    if (!powerRequest) return;
    setPowerBusy(true);
    try { await startPower(powerRequest.serverId, powerRequest.action); }
    catch (error) { flash(error instanceof Error ? error.message : "전원 작업을 시작하지 못했습니다.", 5000); }
    finally { setPowerBusy(false); setPowerRequest(null); }
  }, [powerRequest, flash]);

  /** 설정에서 고른 외부 터미널 앱의 새 창에서 서버(또는 컨테이너) 셸을 엽니다. */
  const openExternal = useCallback(async (serverId: string, container?: { id: string; name: string }) => {
    const server = config.servers.find((item) => item.id === serverId);
    if (!server) return;
    if (!server.sshUser?.trim()) { flash("이 서버의 SSH 사용자를 먼저 설정해 주세요. 설정 → 서버에서 입력합니다.", 4500); openSettingsWindow("servers"); return; }
    try {
      const name = await openExternalTerminal(serverId, container);
      // 터미널 앱이 한동안 쉬고 있었다면 창이 뜨기까지 몇 초 걸릴 수 있어 먼저 알려 줍니다.
      flash(`${name}에서 ${container ? `${container.name} 컨테이너` : server.name} 터미널을 여는 중…`, 2600);
    } catch (error) { flash(error instanceof Error ? error.message : "터미널을 열지 못했습니다.", 5000); }
  }, [config.servers, flash]);

  // 메뉴 막대 패널에서 보낸 재시동 · 종료 요청(확인 대화상자는 이 창에서 띄웁니다)
  useEffect(() => {
    if (!isDesktop()) return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void listen<{ serverId: string; action: PowerAction }>("power-request", (event) => requestPower(event.payload.serverId, event.payload.action)).then((fn) => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; off?.(); };
  }, [requestPower]);

  // 서버를 고른 뒤 그 서버의 터미널을 여는 요청(사이드바 메뉴)
  useEffect(() => {
    if (terminalIntent && activeProfile?.id === terminalIntent && terminals.loaded) { setTerminalIntent(null); void terminals.show(); }
  }, [terminalIntent, activeProfile?.id, terminals]);

  // ⌘W: 터미널에 입력 포커스가 있고 탭이 있으면 그 탭을 닫고, 아니면 창을 닫습니다(메인 창은 숨김).
  const onCloseRequest = useEffectEvent(() => {
    if (terminals.visible && terminals.activeId != null && document.activeElement?.closest(".terminal-panel")) void terminals.close(terminals.activeId);
    else void invoke("close_window").catch(() => undefined);
  });
  useEffect(() => {
    if (!isDesktop()) return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void listen("close-request", () => { if (!cancelled) onCloseRequest(); }).then((fn) => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; off?.(); };
  }, []);

  const onShortcut = useEffectEvent((event: KeyboardEvent) => {
    if (page === "proxmox-demo" && (event.ctrlKey || (event.metaKey && event.key.toLowerCase() === "t"))) return;
    if (event.ctrlKey && !event.metaKey && !event.altKey && event.key === "`") { event.preventDefault(); if (activeProfile) { if (panelMode) terminals.toggle(); else void openExternal(activeProfile.id); } return; }
    if (panelMode && event.ctrlKey && !event.metaKey && event.key === "Tab" && terminals.visible) { event.preventDefault(); terminals.cycle(event.shiftKey ? -1 : 1); return; }
    if (!event.metaKey || event.altKey) return;
    if (!event.shiftKey && event.key === "n") { event.preventDefault(); setShowAdd(true); }
    if (!event.shiftKey && event.key === ",") { event.preventDefault(); openSettingsWindow(); }
    if (panelMode && !event.shiftKey && event.key.toLowerCase() === "t" && activeProfile) { event.preventDefault(); void terminals.start(); }
  });
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => onShortcut(event);
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const updateConfig = useCallback((next: AppConfig) => { setConfig(next); void persistConfig(next).catch((error) => flash(error instanceof Error ? error.message : "설정을 저장하지 못했습니다.")); }, [flash]);
  const navigate = useCallback((next: Page) => { setPage(next); setSelectedContainerId(null); }, []);
  const openContainer = useCallback((id: string) => { setPage("docker"); setSelectedContainerId(id); }, []);
  const retry = useCallback(() => setRetryNonce((value) => value + 1), []);
  const selectServer = useCallback((id: string) => { setPage(previous => previous === "proxmox-demo" ? "overview" : previous); setCollapsedServers((current) => ({ ...current, [id]: false })); setSelectedContainerId(null); updateConfig({ ...config, activeServerId: id }); }, [config, updateConfig]);

  // 에이전트가 포트를 보내지 않는 구버전이면, 사용자가 켠 경우에 한해 Docker 화면에서 SSH로 포트를 읽어 채웁니다.
  const enableSshPorts = useCallback(() => {
    if (!activeProfile) return;
    updateConfig({ ...config, servers: config.servers.map((server) => server.id === activeProfile.id ? { ...server, sshPorts: true } : server) });
  }, [activeProfile, config, updateConfig]);
  // Docker 정리(컨테이너 · 이미지 · 볼륨 삭제): 서버마다 설정에서 켠 경우에만 동작하고, 처음에는 켤지 먼저 묻습니다.
  const [cleanupIntro, setCleanupIntro] = useState<CleanupRequest | null>(null);
  const [cleanup, setCleanup] = useState<CleanupRequest | null>(null);
  const openCleanup = useCallback((select?: CleanupRequest["select"]) => {
    if (!activeProfile) return;
    if (!activeProfile.sshUser?.trim()) { flash("이 서버의 SSH 사용자를 먼저 설정해 주세요. 설정 → 서버에서 입력합니다.", 4500); openSettingsWindow("servers"); return; }
    const requested = { serverId: activeProfile.id, select };
    if (activeProfile.dockerCleanup === true) setCleanup(requested); else setCleanupIntro(requested);
  }, [activeProfile, flash]);
  const enableCleanup = useCallback(async () => {
    const requested = cleanupIntro;
    if (!requested) return;
    const next = { ...config, servers: config.servers.map((server) => server.id === requested.serverId ? { ...server, dockerCleanup: true } : server) };
    setConfig(next);
    try { await persistConfig(next); setCleanup(requested); } // 백엔드는 저장된 설정을 읽으므로 저장이 끝난 뒤에 엽니다.
    catch (error) { reloadConfig(); flash(error instanceof Error ? error.message : "설정을 저장하지 못했습니다.", 4500); }
    finally { setCleanupIntro(null); }
  }, [cleanupIntro, config, flash, reloadConfig]);
  // Docker 명령 입력줄: 서버마다 설정에서 켠 경우에만 동작하고, 처음에는 켤지 먼저 묻습니다(컨테이너 행의 "로그" 단추 · ⌘K도 같은 길을 지납니다).
  const [consoleIntro, setConsoleIntro] = useState<{ serverId: string; request: Omit<ConsoleRequest, "nonce"> } | null>(null);
  const [consoleRequest, setConsoleRequest] = useState<ConsoleRequest | null>(null);
  const consoleNonce = useRef(0);
  const sendToConsole = useCallback((request: Omit<ConsoleRequest, "nonce">) => { consoleNonce.current += 1; setConsoleRequest({ ...request, nonce: consoleNonce.current }); }, []);
  const activateConsole = useCallback((request: Omit<ConsoleRequest, "nonce"> = { focus: true }) => {
    if (!activeProfile) return;
    if (!activeProfile.sshUser?.trim()) { flash("이 서버의 SSH 사용자를 먼저 설정해 주세요. 설정 → 서버에서 입력합니다.", 4500); openSettingsWindow("servers"); return; }
    if (activeProfile.dockerConsole === true) sendToConsole(request); else setConsoleIntro({ serverId: activeProfile.id, request });
  }, [activeProfile, flash, sendToConsole]);
  const enableConsole = useCallback(async () => {
    const intro = consoleIntro;
    if (!intro) return;
    const next = { ...config, servers: config.servers.map((server) => server.id === intro.serverId ? { ...server, dockerConsole: true } : server) };
    setConfig(next);
    try { await persistConfig(next); sendToConsole(intro.request); } // 백엔드는 저장된 설정을 읽으므로 저장이 끝난 뒤에 요청을 보냅니다.
    catch (error) { reloadConfig(); flash(error instanceof Error ? error.message : "설정을 저장하지 못했습니다.", 4500); }
    finally { setConsoleIntro(null); }
  }, [consoleIntro, config, flash, reloadConfig, sendToConsole]);
  const openContainerLogs = useCallback((container: { name: string }) => activateConsole({ command: logsCommand(container.name), run: true }), [activateConsole]);
  useEffect(() => {
    if (!isDesktop() || page !== "docker") return;
    const onKey = (event: KeyboardEvent) => { if (event.metaKey && !event.altKey && !event.shiftKey && !event.ctrlKey && event.key.toLowerCase() === "k") { event.preventDefault(); activateConsole({ focus: true }); } };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [page, activateConsole]);
  // 에이전트가 Docker 정보를 한 번 못 읽는 일이 있어도 화면이 비워지지 않게, 잠깐의 비정상 값은 마지막 정상 목록으로 대신합니다.
  const stableSnapshot = useStableDocker(monitor.snapshot, activeProfile?.id ?? null);
  const sshPorts = useSshPorts({ profile: activeProfile, snapshot: stableSnapshot, active: page === "docker" && !tunnelProfile, onEnable: enableSshPorts });
  const snapshot = useMemo(() => withSshPorts(stableSnapshot, sshPorts.rows), [stableSnapshot, sshPorts.rows]);
  // 컨테이너의 웹 포트 링크: Tailscale 주소가 기본(설정 → 서버의 ‘링크 주소’로 바꿀 수 있음)
  const openLink = useCallback((_container: ContainerMetrics, link: PortLink) => {
    if (!activeProfile) return;
    void openContainerLink(activeProfile.id, link).catch((error: unknown) => flash(error instanceof Error ? error.message : "브라우저를 열지 못했습니다.", 4500));
  }, [activeProfile, flash]);
  const links = useMemo<LinkContext>(() => ({ host: activeProfile ? resolveLinkHost(activeProfile) : null, onOpen: openLink }), [activeProfile, openLink]);
  const containerActions = useContainerActions(activeProfile, snapshot, flash);
  const controlEnabled = snapshot?.docker.controlEnabled === true;
  const summary = useMemo(() => summarizeDocker(snapshot), [snapshot]);
  const dockerMeta = dockerMetaText(snapshot, summary);
  // 서버를 재시동하는 동안(엔진 응답 없음)이나 앱을 켰는데 서버에 아직 못 닿을 때는, 목록을 비우지 않고 마지막으로 본 목록을 흐리게 보여 줍니다.
  const lastKnown = useLastKnownDocker(activeProfile?.id ?? null, snapshot);
  const connectingNow = monitor.state === "connecting" || monitor.state === "idle";
  const stale = useMemo(() => staleDocker(snapshot, lastKnown, connectingNow), [snapshot, lastKnown, connectingNow]);
  const dockerSnapshot = stale && lastKnown ? lastKnown.snapshot : snapshot;
  useEffect(() => { if (config.servers.length) pruneLastKnown(config.servers.map((server) => server.id)); }, [config.servers]);
  const selected = dockerSnapshot?.docker.containers.find((item) => item.id === selectedContainerId) ?? null;

  // 메뉴 막대 라벨 · 툴팁
  useEffect(() => {
    if (!isDesktop()) return;
    const visible = activeProfile?.showsInMenuBar !== false && config.menuBar.enabled;
    const label = buildMenuBarLabel(config, snapshot, monitor.state, activeProfile?.name ?? "Home Server Monitor");
    // 재시동 · 종료 중에는 숫자 대신 진행 상태 텍스트를 보여 주고, 연결 끊김(사선 아이콘)으로 표시하지 않습니다.
    const powering = powerActive(activePower) ? activePower : null;
    const off = powering?.phase === "off";
    void invoke("set_tray_status", {
      title: powering && !off ? powerBarText(powering) : label.title, alert: powering ? false : label.alert, offline: off || (monitor.state === "disconnected" && !powering),
      tooltip: powering ? powerTitle(powering) : label.tooltip, enabled: visible, showIcon: withMenuBarDefaults(config.menuBar).showIcon,
    }).catch(() => undefined);
  }, [snapshot, monitor.state, config, activeProfile?.name, activeProfile?.showsInMenuBar, activePower]);

  // 연결 끊김 · 임계값 · 컨테이너 중지 알림
  useEffect(() => {
    const wasConnected = previousConnection.current === "connected";
    // 재시동 · 종료로 연결이 끊긴 것은 예상된 일이므로 끊김 알림을 보내지 않습니다.
    if (wasConnected && monitor.state === "disconnected" && config.menuBar.notifyOnDisconnect && !powerActive(activePower)) void notifyDesktop("서버 연결 끊김", `${activeProfile?.name ?? "서버"}에 연결할 수 없습니다.`);
    previousConnection.current = monitor.state;
    if (!snapshot) return;
    const sendOnce = (key: string, title: string, body: string, value: number | null, threshold: number) => {
      const latched = alertLatch.current.has(key);
      if (value != null && value >= threshold && !latched) { alertLatch.current.add(key); void notifyDesktop(title, body); }
      if (value == null || value < threshold - 5) alertLatch.current.delete(key);
    };
    if (config.alerts.enabled) {
      const cpu = snapshot.system.cpu.usagePercent;
      const memory = snapshot.system.memory.usagePercent;
      sendOnce("cpu", "CPU 사용량 높음", `CPU 사용률이 ${formatPercentValue(cpu, 1)}입니다.`, cpu, config.alerts.cpuPercent);
      sendOnce("memory", "메모리 사용량 높음", `메모리 사용률이 ${formatPercentValue(memory, 1)}입니다.`, memory, config.alerts.memoryPercent);
      for (const disk of snapshot.system.disks) sendOnce(`disk:${disk.mountpoint}`, "디스크 공간 부족", `${disk.mountpoint} 사용률이 ${formatPercentValue(disk.usagePercent, 1)}입니다.`, disk.usagePercent, config.alerts.diskPercent);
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
  }, [monitor.state, snapshot, config.alerts, config.menuBar.notifyOnDisconnect, activeProfile?.name, activePower]);

  // 재시동이 5분이 지나도록 끝나지 않으면 알림으로 알려 줍니다.
  const overdueNotified = useRef(new Set<string>());
  useEffect(() => {
    for (const state of Object.values(power.states)) {
      if (state.phase === "overdue" && !overdueNotified.current.has(state.serverId)) { overdueNotified.current.add(state.serverId); void notifyDesktop("재시동이 오래 걸리고 있습니다", `${iGa(state.serverName)} 5분이 지나도록 다시 연결되지 않았습니다. 서버 상태를 확인해 주세요.`); }
      if (!power.states[state.serverId] || state.phase === "done" || state.phase === "failed") overdueNotified.current.delete(state.serverId);
    }
  }, [power.states]);

  const hasServer = !!activeProfile;
  const showDockerDetail = page === "docker" && selectedContainerId != null;
  // 갱신 중에도 스크롤 위치를 지키고, 화면(서버 · 페이지 · 컨테이너)마다 마지막으로 보던 위치를 기억합니다.
  const scrollRef = useRef<HTMLDivElement>(null);
  const stackedDocker = useContentWidth(scrollRef);
  const viewKey = `${activeProfile?.id ?? ""}|${page}|${showDockerDetail ? selectedContainerId : ""}`;
  const anchorApi = useScrollGuard(scrollRef, viewKey);

  let title: string = activeProfile?.name ?? "";
  let subtitle = activePower ? powerTitle(activePower) : statusLine(monitor.state, !!snapshot, refreshSeconds, paused, monitor.lastReceivedAt, now);
  if (page === "docker") {
    const dockerState = stale ? (stale.reason === "engine" ? "Docker 엔진 응답 없음 · 마지막 목록" : "연결 중 · 마지막 목록") : !snapshot ? (monitor.state === "disconnected" ? "Docker 정보 없음" : "불러오는 중…") : !snapshot.docker.available ? "Docker 엔진 연결 실패" : `Docker 엔진 연결됨${paused ? " · 일시정지됨" : ` · ${refreshSeconds}초마다 갱신`}`;
    if (showDockerDetail) { title = selected?.name ?? "컨테이너"; subtitle = `${activeProfile?.name ?? ""} › Docker${selected ? ` · ${containerStatusLabel(selected)}` : ""}`; }
    else { title = "Docker"; subtitle = `${activeProfile?.name ?? ""} · ${dockerState}`; }
  }

  const sshTargetOf = (serverId: string) => {
    const server = config.servers.find((item) => item.id === serverId);
    const user = server?.sshUser?.trim();
    return server && user ? { server, login: `${user}@${server.cloudflareSshHost || server.sshHost?.trim() || hostName(server.baseUrl)}` } : null;
  };
  const prefs = withMenuBarDefaults(config.menuBar);
  const openServerTerminal = (serverId: string, inside: boolean) => {
    const server = config.servers.find((item) => item.id === serverId);
    if (!server) return;
    if (!server.sshUser?.trim()) { flash("이 서버의 SSH 사용자를 먼저 설정해 주세요. 설정 → 서버에서 입력합니다.", 4500); openSettingsWindow("servers"); return; }
    if (!inside) { void openExternal(serverId); return; }
    if (serverId === activeProfile?.id) {
      if (page === "proxmox-demo") setPage("overview");
      void terminals.show();
    }
    else { setTerminalIntent(serverId); selectServer(serverId); }
  };
  const openContainerTerminal = useCallback((container: { id: string; name: string }) => {
    if (!panelMode) { if (activeProfile) void openExternal(activeProfile.id, container); return; }
    if (!terminals.canOpen) { flash("이 서버의 SSH 사용자를 먼저 설정해 주세요. 설정 → 서버에서 입력합니다.", 4500); openSettingsWindow("servers"); return; }
    void terminals.start({ id: container.id, name: container.name });
  }, [panelMode, activeProfile, openExternal, terminals, flash]);

  const powerEntries = (serverId: string, withTerminal: boolean): MenuEntry[] => {
    const server = config.servers.find((item) => item.id === serverId);
    if (!server) return [];
    const ready = !!server.sshUser?.trim();
    const busy = powerActive(power.states[serverId]);
    const hint = !ready ? "SSH 사용자 필요" : busy ? "진행 중" : undefined;
    return [
      ...(withTerminal ? [
        { label: "앱 안에서 SSH 열기", onSelect: () => openServerTerminal(serverId, true), hint: ready ? undefined : "SSH 사용자 필요" },
        ...(!prefersPanel(!!server.cloudflareSshHost) ? [{ label: `${terminalAppName}에서 SSH 열기`, onSelect: () => openServerTerminal(serverId, false), disabled: !ready }] : []),
        { type: "sep" },
      ] satisfies MenuEntry[] : []),
      ...(!server.cloudflareSshHost ? [{ label: `${server.name} 재시동…`, disabled: !ready || busy, hint, onSelect: () => requestPower(serverId, "reboot") },
      { label: `${server.name} 전원 끄기…`, danger: true, disabled: !ready || busy, hint, onSelect: () => requestPower(serverId, "shutdown") }, { type: "sep" }] satisfies MenuEntry[] : []),
      { label: ready ? "서버 설정…" : "SSH 사용자 설정…", onSelect: () => openSettingsWindow("servers") },
    ];
  };

  const request = powerRequest ? sshTargetOf(powerRequest.serverId) : null;
  const introTarget = cleanupIntro ? sshTargetOf(cleanupIntro.serverId) : null;
  const cleanupTarget = cleanup ? sshTargetOf(cleanup.serverId) : null;
  const consoleTarget = consoleIntro ? sshTargetOf(consoleIntro.serverId) : null;
  // 상세 화면에서 보던 컨테이너를 지웠다면 목록으로 돌아갑니다(컨테이너 ID는 짧은 형태와 전체 형태가 섞여 있어 앞부분으로 견줍니다).
  const cleanupChanged = (removed: RemovedItem[]) => {
    if (selectedContainerId && removed.some((item) => item.kind === "container" && (item.id.startsWith(selectedContainerId) || selectedContainerId.startsWith(item.id)))) setSelectedContainerId(null);
  };

  return <PowerContext.Provider value={powerValue}><div className={`app-window ${compact ? "is-compact" : ""}`} data-sidebar={sidebarMode}>
    <Sidebar
      mode={sidebarMode} servers={config.servers} activeId={activeProfile?.id ?? null} state={monitor.state} hasSnapshot={!!snapshot}
      activeCpu={snapshot?.system.cpu.usagePercent ?? null} pulses={pulses} page={page} dockerMeta={dockerMeta} dockerIssue={summary.problem > 0 && !!snapshot?.docker.available}
      collapsedServers={collapsedServers} powerLabels={powerLabels} onServerMenu={(serverId, x, y) => setMenu({ x, y, kind: "server", serverId })}
      onSelectServer={selectServer} onToggleServer={(id) => setCollapsedServers((current) => ({ ...current, [id]: !current[id] }))}
      onNavigate={navigate} onAddServer={() => setShowAdd(true)} onToggleSidebar={() => setSidebarOverride({ mode: rail ? "expanded" : "rail", compact })}
    />
    <main className="main-area">
      {hasServer && page !== "proxmox-demo" ? <Toolbar
        title={title} subtitle={subtitle} rail={rail} paused={paused} showPause onTogglePause={() => setPaused((value) => !value)}
        onExpandSidebar={() => setSidebarOverride({ mode: "expanded", compact })} onOpenSettings={() => openSettingsWindow()}
        onBack={showDockerDetail ? () => setSelectedContainerId(null) : undefined} backLabel="Docker 목록으로 돌아가기"
        search={page === "docker" && !showDockerDetail ? { value: dockerQuery, onChange: setDockerQuery } : undefined}
        ranges={page === "overview" ? { options: OVERVIEW_RANGES, value: overviewRange, onChange: setOverviewRange } : showDockerDetail ? { options: DETAIL_RANGES, value: detailRange, onChange: setDetailRange, dense: true } : undefined}
        terminal={isDesktop() ? (panelMode ? { mode: "panel", appName: "", visible: terminals.visible, sessions: terminals.running, onToggle: terminals.toggle } : { mode: "external", appName: terminalAppName, visible: false, sessions: 0, onToggle: () => void openExternal(activeProfile!.id) }) : undefined}
        onOpenTunnel={isDesktop() && tunnelProfile ? () => { void openCloudflareMonitor(tunnelProfile).then(() => flash("터미널에서 서버 계정 비밀번호를 입력하세요.", 5000)).catch(cause => flash(String(cause), 5500)); } : undefined}
        power={isDesktop() && !tunnelProfile ? { busy: powerActive(activePower), onOpen: (anchor) => setMenu({ x: anchor.right - 8, y: anchor.bottom + 6, kind: "power", serverId: activeProfile!.id }) } : undefined}
        cleanup={isDesktop() && !tunnelProfile && page === "docker" ? { onOpen: () => openCleanup() } : undefined}
      /> : <header className={`toolbar ${rail ? "has-rail" : ""}`} data-tauri-drag-region>
        {rail && <button className="icon-btn toolbar-expand" aria-label="사이드바 펼치기" title="사이드바 펼치기" onClick={() => setSidebarOverride({ mode: "expanded", compact })}><Icon name="sidebar-expand" size={17}/></button>}
        <div className="toolbar-spacer" data-tauri-drag-region/>
        <button className="icon-btn toolbar-settings" aria-label="설정 (⌘,)" title="설정 (⌘,)" onClick={() => openSettingsWindow()}><Icon name="gear" size={15}/></button>
      </header>}
      <div className="main-scroll" ref={scrollRef}>
        <ScrollAnchor api={anchorApi} hidden={hidden} viewKey={viewKey}>
        {page === "proxmox-demo" && <ProxmoxDemo/>}
        {!hasServer && page !== "proxmox-demo" && <div className="empty-state">
          <ServerGlyph/>
          <div className="state-title">서버 없음</div>
          <div className="state-body">호스트 주소와 에이전트 토큰을 입력해 첫 번째 서버를 연결하세요.</div>
          <button className="btn btn-primary btn-large" onClick={() => setShowAdd(true)}>서버 추가…</button>
        </div>}
        {hasServer && page === "overview" && <Overview key={activeProfile?.id} platform={activeProfile?.platform} state={monitor.state} snapshot={snapshot} points={monitor.points} range={overviewRange} now={now} lastReceivedAt={monitor.lastReceivedAt} retryAt={monitor.retryAt} compact={compact} onRetry={retry} onOpenDocker={() => navigate("docker")} onOpenContainer={openContainer}/>}
        {hasServer && page === "docker" && !showDockerDetail && <DockerPage state={monitor.state} snapshot={dockerSnapshot} stale={stale} live={live} query={dockerQuery} onClearQuery={() => setDockerQuery("")} stacked={stackedDocker} now={now} lastReceivedAt={monitor.lastReceivedAt} retryAt={monitor.retryAt} onSelect={setSelectedContainerId} onRetry={retry} onGoOverview={() => navigate("overview")} serverName={activeProfile!.name} controlEnabled={controlEnabled && !stale} pending={containerActions.pending} onAction={containerActions.run} onTerminal={isDesktop() ? openContainerTerminal : undefined} onLogs={isDesktop() && !tunnelProfile ? openContainerLogs : undefined} portSource={sshPorts.source} links={links} onOpenSettings={() => openSettingsWindow("servers")}/>}
        {hasServer && page === "docker" && showDockerDetail && <ContainerDetail key={selected?.id} container={selected} profile={activeProfile!} snapshot={dockerSnapshot} stale={stale} state={monitor.state} live={selected ? live[selected.id] : undefined} range={detailRange} now={now} lastReceivedAt={monitor.lastReceivedAt} retryAt={monitor.retryAt} compact={compact} onRetry={retry} controlEnabled={controlEnabled && !stale} pending={selected ? containerActions.pending[selected.id] : undefined} onAction={containerActions.run} onTerminal={isDesktop() ? openContainerTerminal : undefined} onDelete={isDesktop() && !tunnelProfile ? (container) => openCleanup({ kind: "container", id: container.id, name: container.name }) : undefined} onLogs={isDesktop() && !tunnelProfile ? openContainerLogs : undefined} portSource={sshPorts.source} links={links} onOpenSettings={() => openSettingsWindow("servers")}/>}
        </ScrollAnchor>
      </div>
      {hasServer && page === "docker" && isDesktop() && activeProfile && !tunnelProfile && <DockerConsole serverId={activeProfile.id} serverName={activeProfile.name} login={sshTargetOf(activeProfile.id)?.login ?? null} enabled={activeProfile.dockerConsole === true} containers={snapshot?.docker.containers ?? NO_CONTAINERS} request={consoleRequest} onActivate={() => activateConsole({ focus: true })}/>}
      {hasServer && page !== "proxmox-demo" && isDesktop() && panelMode && <TerminalPanel api={terminals} profile={activeProfile!} compact={compact} fontFamily={terminalSettings.fontFamily} fontSize={terminalSettings.fontSize} onOpenSettings={() => openSettingsWindow("servers")}/>}
    </main>
    {showAdd && <AddServerDialog config={config} onClose={() => setShowAdd(false)} onSaved={(next) => { setConfig(next); void persistConfig(next).catch(() => flash("설정 파일을 저장하지 못했습니다.")); flash("서버를 추가했습니다."); }}/>}
    {menu && <ContextMenu x={menu.x} y={menu.y} label={menu.kind === "power" ? "서버 전원" : "서버"} entries={powerEntries(menu.serverId, menu.kind === "server")} onClose={() => setMenu(null)}/>}
    {powerRequest && request && <PowerDialog
      action={powerRequest.action} serverName={request.server.name} login={request.login} command={powerRequest.action === "reboot" ? prefs.rebootCommand : prefs.shutdownCommand}
      containers={powerRequest.serverId === activeProfile?.id && snapshot?.docker.available ? summary.running : null} terminals={panelMode && powerRequest.serverId === activeProfile?.id ? terminals.running : 0}
      busy={powerBusy} onCancel={() => setPowerRequest(null)} onConfirm={() => void confirmPower()}/>}
    {cleanupIntro && introTarget && <CleanupIntro serverName={introTarget.server.name} login={introTarget.login} onEnable={() => void enableCleanup()} onCancel={() => setCleanupIntro(null)}/>}
    {consoleIntro && consoleTarget && <ConsoleIntro serverName={consoleTarget.server.name} login={consoleTarget.login} onEnable={() => void enableConsole()} onCancel={() => setConsoleIntro(null)}/>}
    {cleanup && cleanupTarget && <DockerCleanup serverId={cleanup.serverId} serverName={cleanupTarget.server.name} login={cleanupTarget.login} initialSelect={cleanup.select} onClose={() => setCleanup(null)} onChanged={cleanupChanged}/>}
    {notice &&<div className="toast" role="status">{notice}</div>}
  </div></PowerContext.Provider>;
}

function App() {
  const kind = new URLSearchParams(window.location.search).get("window");
  if (kind === "status") return <StatusPanel/>;
  if (kind === "settings") return <SettingsWindow/>;
  if (kind === "terminal") return <TerminalWindow/>;
  return <MainWindow/>;
}

export default App;
