import { createElement, useCallback, useEffect, useRef, useState } from "react";
import "./cloudflare-dns.js";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import { deleteServerCredential, loadConfig, openCloudflareMonitor, persistConfig } from "../native";
import type { AlertSettings, AppConfig, MenuBarItemId, MenuBarSettings, ServerProfile } from "../types";
import { SERVER_PLATFORMS, DEFAULT_REBOOT_COMMAND, DEFAULT_SHUTDOWN_COMMAND, DEFAULT_TERMINAL_FONT, defaultConfig, MENU_BAR_ITEMS, TERMINAL_APP_NAMES, TERMINAL_PANEL, withMenuBarDefaults, withTerminalDefaults } from "../types";
import type { TerminalSettings } from "../types";
import { parseSshPort, validCommandLine, validPowerCommand, validSshHost, validSshUser } from "../lib/ssh";
import { resolveLinkHost, validLinkHost } from "../lib/links";
import { hostName } from "../lib/format";
import { listTerminalApps, type TerminalApp } from "../lib/terminal";
import { orderedItems } from "../lib/menubar";
import { isDesktop } from "../lib/notify";
import { placeTrafficLights, SETTINGS_LIGHTS } from "../lib/trafficLights";
import { CommitInput, Group, PopupSelect, Row, Switch } from "./Controls";
import { Icon, type IconName } from "./Icons";
import { Segmented } from "./Toolbar";
import "../styles/tokens.css";
import "../styles/forms.css";

type Tab = "general" | "servers" | "alerts" | "menubar" | "terminal" | "cloudflare";

const TABS: Array<{ id: Tab; label: string; icon: IconName }> = [
  { id: "general", label: "일반", icon: "tab-general" },
  { id: "servers", label: "서버", icon: "tab-server" },
  { id: "alerts", label: "알림", icon: "tab-alert" },
  { id: "menubar", label: "메뉴 막대", icon: "tab-menubar" },
  { id: "terminal", label: "터미널", icon: "tab-terminal" },
  { id: "cloudflare", label: "Cloudflare", icon: "cloud" },
];

const FONT_OPTIONS = [DEFAULT_TERMINAL_FONT, "Menlo", "Monaco", "Courier New"].map((name) => ({ value: name, label: name }));
const FONT_SIZES = [11, 12, 13, 14, 16].map((size) => ({ value: size, label: `${size}pt` }));

const REFRESH_OPTIONS = [1, 2, 5, 10].map((seconds) => ({ value: seconds, label: `${seconds}초` }));
const SAMPLE: Record<MenuBarItemId, string> = { cpu: "23%", temp: "54°", memory: "61%", network: "12.4", disk: "86%", docker: "1" };

function sampleLabel(items: MenuBarItemId[], showNames: boolean): string {
  return items.map((id) => {
    const value = SAMPLE[id];
    const short = MENU_BAR_ITEMS.find((item) => item.id === id)!.label;
    if (id === "network") return `${showNames ? "↓ " : "↓"}${value}`;
    if (id === "docker") return `${showNames ? "Docker " : "⚠ "}${value}`;
    return showNames ? `${short} ${value}` : value;
  }).join(" · ");
}

/** 설정 화면에 보여 줄 외부 터미널 선택지. 백엔드 목록이 오기 전에도 Terminal은 항상 고를 수 있습니다. */
function terminalChoices(apps: TerminalApp[]): Array<{ id: string; name: string; installed: boolean; desc: string }> {
  return Object.entries(TERMINAL_APP_NAMES).map(([id, name]) => {
    const installed = apps.length ? apps.find((app) => app.id === id)?.installed ?? false : id === "terminal";
    return { id, name, installed, desc: !installed ? "설치되어 있지 않음" : id === "terminal" ? "기본 맥북 터미널 · 새 창에서 SSH로 접속합니다 (기본값)" : "새 창에서 SSH로 접속합니다 · 확인창 없이 열리고 끝나면 정리됩니다" };
  });
}

function ServerSettings({ server, config, onChange, onRemove, onError }: { server: ServerProfile; config: AppConfig; onChange: (next: ServerProfile) => void; onRemove: () => void; onError: (message: string) => void }) {
  const [confirming, setConfirming] = useState(false);
  const timer = useRef(0);
  useEffect(() => () => window.clearTimeout(timer.current), []);
  const ask = () => {
    if (confirming) { onRemove(); return; }
    setConfirming(true);
    timer.current = window.setTimeout(() => setConfirming(false), 3500);
  };
  const setSsh = (patch: Partial<ServerProfile>) => onChange({ ...server, ...patch });
  const autoLink = resolveLinkHost({ ...server, linkHost: undefined });
  return <>
  <Group title={server.name} note={`${server.baseUrl} · 접근 토큰은 Keychain에 저장됩니다.`}>
    <Row label="이름" htmlFor={`name-${server.id}`} align="field"><CommitInput id={`name-${server.id}`} value={server.name} onCommit={(value) => onChange({ ...server, name: value.trim() || hostName(server.baseUrl) })}/></Row>
    <Row label="OS 유형"><PopupSelect label={`${server.name} OS 유형`} value={server.platform ?? ""} options={SERVER_PLATFORMS} onChange={(value) => onChange({ ...server, platform: value || undefined })}/></Row>
    <Row label="갱신 주기"><PopupSelect label={`${server.name} 갱신 주기`} value={server.refreshIntervalSeconds ?? config.refreshIntervalSeconds} onChange={(value) => onChange({ ...server, refreshIntervalSeconds: Number(value) })} options={REFRESH_OPTIONS}/></Row>
    <Row label="메뉴 막대에 표시"><Switch label={`${server.name} 메뉴 막대에 표시`} checked={server.showsInMenuBar !== false} onChange={(checked) => onChange({ ...server, showsInMenuBar: checked })}/></Row>
    <Row label="서버 삭제"><button type="button" className={`btn btn-sm ${confirming ? "btn-danger" : ""}`} onClick={ask}>{confirming ? "한 번 더 누르면 삭제" : "삭제…"}</button></Row>
  </Group>
  <Group title="SSH" note={server.cloudflareSshHost ? "Cloudflare 터널과 새 터미널에서 서버 계정 비밀번호를 입력합니다." : "터미널과 서버 재시동은 이 설정으로 접속합니다. 키 인증은 ~/.ssh/config와 ssh-agent를 그대로 쓰며 비밀번호는 저장하지 않습니다. 사용자를 비우면 터미널 · 재시동과 아래 Docker 기능이 꺼집니다."}>
    <Row label="사용자" htmlFor={`ssh-user-${server.id}`} align="field"><CommitInput id={`ssh-user-${server.id}`} value={server.sshUser ?? ""} placeholder="예: kim" onCommit={(value) => {
      const user = value.trim();
      if (user && !validSshUser(user)) { onError("SSH 사용자 이름에는 영문, 숫자, ., _, -만 쓸 수 있습니다."); return; }
      setSsh({ sshUser: user || undefined });
    }}/></Row>
    {server.cloudflareSshHost ? <Row label="Cloudflare Tunnel"><button type="button" className="btn btn-sm" title={server.cloudflareSshHost} onClick={() => void openCloudflareMonitor(server).catch(cause => onError(String(cause)))}>터널 열기</button></Row> : <>
    <Row label="SSH 포트" htmlFor={`ssh-port-${server.id}`} align="field"><CommitInput id={`ssh-port-${server.id}`} value={server.sshPort ?? 22} onCommit={(value) => {
      const port = parseSshPort(value);
      if (port === null) { onError("SSH 포트는 1–65535 사이여야 합니다."); return; }
      setSsh({ sshPort: port === 22 ? undefined : port });
    }}/></Row>
    <Row label="SSH 호스트" htmlFor={`ssh-host-${server.id}`} align="field"><CommitInput id={`ssh-host-${server.id}`} value={server.sshHost ?? ""} placeholder="비우면 에이전트 주소의 호스트" onCommit={(value) => {
      const host = value.trim();
      if (host && !validSshHost(host)) { onError("SSH 호스트는 호스트 이름이나 IP 주소여야 합니다."); return; }
      setSsh({ sshHost: host || undefined });
    }}/></Row>
    </>}
  </Group>
  <Group title="Docker" note={server.cloudflareSshHost ? "Docker 목록에서 실행 중인 컨테이너의 터미널을 바로 열 수 있습니다." : "SSH로 서버의 docker 명령을 쓰는 기능입니다. ‘정리’와 ‘명령’은 서버마다 직접 켜야 하며 기본은 꺼짐입니다. 링크 주소는 웹 포트를 누를 때 열 주소이고, 비우면 Tailscale 주소를 씁니다."}>
    <Row label="Docker 명령" htmlFor={`docker-cmd-${server.id}`} align="field"><CommitInput id={`docker-cmd-${server.id}`} value={server.dockerCommand ?? ""} placeholder="docker (예: sudo docker)" onCommit={(value) => {
      const command = value.trim();
      if (command && !validCommandLine(command)) { onError("Docker 명령에는 영문, 숫자와 / . = + - 만 쓸 수 있습니다(예: sudo docker)."); return; }
      setSsh({ dockerCommand: command || undefined });
    }}/></Row>
    {!server.cloudflareSshHost && <><Row label="포트를 SSH로 조회"><Switch label={`${server.name} 포트를 SSH로 조회`} checked={server.sshPorts === true} onChange={(checked) => setSsh({ sshPorts: checked || undefined })}/></Row>
    <Row label="Docker 정리 허용"><Switch label={`${server.name} Docker 정리 허용`} checked={server.dockerCleanup === true} onChange={(checked) => setSsh({ dockerCleanup: checked || undefined })}/></Row>
    <Row label="Docker 명령 허용"><Switch label={`${server.name} Docker 명령 허용`} checked={server.dockerConsole === true} onChange={(checked) => setSsh({ dockerConsole: checked || undefined })}/></Row>
    </>}
    <Row label="링크 주소" htmlFor={`link-host-${server.id}`} align="field"><CommitInput id={`link-host-${server.id}`} value={server.linkHost ?? ""} placeholder={autoLink ? `자동: ${autoLink.host}` : "호스트 이름이나 IP 주소"} onCommit={(value) => {
      const host = value.trim();
      if (host && !validLinkHost(host)) { onError("링크 주소는 호스트 이름이나 IP 주소여야 합니다(http://, 포트, 경로 없이)."); return; }
      setSsh({ linkHost: host || undefined });
    }}/></Row>
  </Group>
  </>;
}

export function SettingsWindow() {
  const [config, setConfig] = useState<AppConfig>(defaultConfig);
  const [tab, setTab] = useState<Tab>("general");
  const [error, setError] = useState("");
  const [terminalApps, setTerminalApps] = useState<TerminalApp[]>([]);
  /** 서버 탭에서 지금 보고 있는 서버(여러 대여도 한 대씩 보여 줍니다) */
  const [serverId, setServerId] = useState<string | null>(null);
  const dragging = useRef<MenuBarItemId | null>(null);
  const [dragOver, setDragOver] = useState<MenuBarItemId | null>(null);

  const reload = useCallback(() => { void loadConfig().then(setConfig).catch(() => setError("설정을 불러오지 못했습니다.")); }, []);
  useEffect(() => { reload(); }, [reload]);
  const currentServer = config.servers.find((server) => server.id === serverId) ?? config.servers[0] ?? null;
  // 터미널 탭을 열 때마다 설치된 터미널 앱을 다시 확인합니다(앱을 새로 설치했을 수 있습니다).
  useEffect(() => {
    if (tab !== "terminal") return;
    void listTerminalApps().then(setTerminalApps).catch(() => setTerminalApps(Object.entries(TERMINAL_APP_NAMES).map(([id, name]) => ({ id, name, installed: id === "terminal" }))));
  }, [tab]);
  // 다른 창(메인 창의 "SSH 사용자 설정…" 등)이 특정 탭을 열어 달라고 요청할 수 있습니다.
  useEffect(() => {
    const requested = new URLSearchParams(window.location.search).get("tab");
    if (requested && TABS.some((item) => item.id === requested)) setTab(requested as Tab);
    if (!isDesktop()) return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void listen<string>("settings-tab", (event) => { if (TABS.some((item) => item.id === event.payload)) setTab(event.payload as Tab); }).then((fn) => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; off?.(); };
  }, []);
  useEffect(() => { void placeTrafficLights(SETTINGS_LIGHTS.left, SETTINGS_LIGHTS.centerY); }, []);
  useEffect(() => {
    document.title = "설정";
    if (!isDesktop()) return;
    const unlisten: Array<() => void> = [];
    void listen("config-changed", reload).then((fn) => unlisten.push(fn));
    window.addEventListener("focus", reload);
    return () => { unlisten.forEach((fn) => fn()); window.removeEventListener("focus", reload); };
  }, [reload]);

  const save = useCallback((next: AppConfig) => {
    setConfig(next); setError("");
    // 저장이 거절되면(형식 오류 등) 화면 값을 디스크에 있는 마지막 정상 값으로 되돌립니다.
    void persistConfig(next).catch((cause) => { setError(typeof cause === "string" ? cause : cause instanceof Error ? cause.message : "설정을 저장하지 못했습니다."); reload(); });
  }, [reload]);
  const patchMenuBar = (patch: Partial<MenuBarSettings>) => save({ ...config, menuBar: { ...config.menuBar, ...patch } });
  const patchAlerts = (patch: Partial<AlertSettings>) => save({ ...config, alerts: { ...config.alerts, ...patch } });
  const patchTerminal = (patch: Partial<TerminalSettings>) => save({ ...config, terminal: { ...config.terminal, ...patch } });
  const commitPowerCommand = (key: "rebootCommand" | "shutdownCommand", fallback: string) => (value: string) => {
    const command = value.trim();
    if (command && !validPowerCommand(command)) { setError("전원 명령에는 영문, 숫자와 / . = + - 만 쓸 수 있고, 재시동 · 종료 명령어(reboot, poweroff, shutdown…)가 들어 있어야 합니다."); return; }
    patchMenuBar({ [key]: command || fallback });
  };
  const updateServer = (next: ServerProfile) => save({ ...config, servers: config.servers.map((server) => server.id === next.id ? next : server) });
  const removeServer = async (id: string) => {
    await deleteServerCredential(id).catch(() => undefined);
    const servers = config.servers.filter((server) => server.id !== id);
    save({ ...config, servers, activeServerId: config.activeServerId === id ? servers[0]?.id ?? null : config.activeServerId });
  };
  const addServer = async () => {
    if (!isDesktop()) return;
    await invoke("show_main_window").catch(() => undefined);
    await emit("open-add-server").catch(() => undefined);
  };

  const prefs = withMenuBarDefaults(config.menuBar);
  const terminal = withTerminalDefaults(config.terminal);
  const sudoUser = config.servers.find((server) => server.id === config.activeServerId)?.sshUser?.trim() || config.servers.find((server) => server.sshUser?.trim())?.sshUser?.trim() || "kim";
  const order = orderedItems(config);
  const chosen = order.filter((id) => prefs.labelItems.includes(id));
  const barCount = chosen.length;
  const previewText = sampleLabel(chosen.slice(0, 3), prefs.showNames);
  const showIcon = prefs.showIcon || barCount === 0;

  const toggleLabelItem = (id: MenuBarItemId, on: boolean) => {
    const next = on ? [...prefs.labelItems.filter((item) => item !== id), id] : prefs.labelItems.filter((item) => item !== id);
    patchMenuBar({ labelItems: next });
  };
  const togglePanelItem = (id: MenuBarItemId, on: boolean) => patchMenuBar({ panelHidden: on ? prefs.panelHidden.filter((item) => item !== id) : [...prefs.panelHidden.filter((item) => item !== id), id] });
  const moveItem = (id: MenuBarItemId, target: MenuBarItemId) => {
    if (id === target) return;
    const next = order.filter((item) => item !== id);
    next.splice(next.indexOf(target) + (order.indexOf(id) < order.indexOf(target) ? 1 : 0), 0, id);
    patchMenuBar({ panelOrder: next });
  };
  const nudge = (id: MenuBarItemId, delta: number) => {
    const index = order.indexOf(id), target = order[index + delta];
    if (target) moveItem(id, target);
  };

  const current = TABS.find((item) => item.id === tab)!;
  return <div className="settings-window">
    <header className="settings-bar" data-tauri-drag-region>
      <div className="settings-title" data-tauri-drag-region>{current.label}</div>
      <nav className="settings-tabs" aria-label="설정 탭">
        {TABS.map((item) => <button key={item.id} aria-current={item.id === tab ? "page" : undefined} className={item.id === tab ? "is-selected" : ""} onClick={() => setTab(item.id)}><Icon name={item.icon} size={20}/>{item.label}</button>)}
      </nav>
    </header>

    <div className="settings-body">
      {error && <p className="form-note is-error" role="alert">{error}</p>}
      {tab === "cloudflare" && createElement("cloudflare-dns-demo")}

      {tab === "general" && <>
        <Group title="데이터" note="서버별로 따로 지정하지 않은 서버에 적용됩니다. 서버별 값은 ‘서버’ 탭에서 바꿉니다.">
          <Row label="화면 갱신 주기"><PopupSelect label="화면 갱신 주기" value={config.refreshIntervalSeconds} onChange={(value) => save({ ...config, refreshIntervalSeconds: Number(value) })} options={REFRESH_OPTIONS}/></Row>
        </Group>
        <Group title="메뉴 막대">
          <Row label="메뉴 막대에 상태 표시"><Switch label="메뉴 막대에 상태 표시" checked={prefs.enabled} onChange={(checked) => patchMenuBar({ enabled: checked })}/></Row>
        </Group>
        <Group title="모양">
          <Row label="모양"><span className="form-value">시스템 설정을 따름</span></Row>
        </Group>
      </>}

      {tab === "servers" && <>
        {config.servers.length === 0 && <Group><Row label={<span className="form-value">등록된 서버가 없습니다.</span>}><span/></Row></Group>}
        {config.servers.length > 1 && <Segmented label="서버 선택" options={config.servers.map((server) => ({ value: server.id, label: server.name }))} value={currentServer?.id ?? ""} onChange={setServerId}/>}
        {currentServer && <ServerSettings key={currentServer.id} server={currentServer} config={config} onChange={updateServer} onRemove={() => void removeServer(currentServer.id)} onError={setError}/>}
        <div className="form-actions"><button type="button" className="btn" onClick={() => void addServer()}>서버 추가…</button></div>
      </>}

      {tab === "alerts" && <>
        <Group title="시스템 알림">
          <Row label="임계값 · 컨테이너 중지 알림"><Switch label="시스템 알림" checked={config.alerts.enabled} onChange={(checked) => patchAlerts({ enabled: checked })}/></Row>
          <Row label="서버 연결 끊김 알림"><Switch label="서버 연결 끊김 알림" checked={prefs.notifyOnDisconnect} onChange={(checked) => patchMenuBar({ notifyOnDisconnect: checked })}/></Row>
        </Group>
        <Group title="임계값" note="기준을 넘으면 macOS 알림을 한 번 표시합니다. 기준보다 5%p 아래로 내려가면 다시 알릴 수 있습니다.">
          {([["CPU 사용률", "cpuPercent"], ["메모리 사용률", "memoryPercent"], ["디스크 사용률", "diskPercent"]] as const).map(([label, key]) => <Row key={key} label={label} htmlFor={`th-${key}`}>
            <span className="number-field"><CommitInput id={`th-${key}`} type="number" min={50} max={100} value={config.alerts[key]} onCommit={(value) => patchAlerts({ [key]: Math.min(100, Math.max(50, Math.round(Number(value)) || 50)) })}/><span>%</span></span>
          </Row>)}
        </Group>
      </>}

      {tab === "menubar" && <>
        <Group title="메뉴 막대 항목" note="선택한 값은 함께 표시됩니다. 경고 배지를 켜면 임계값을 넘었을 때 아이콘에 점이 붙습니다. 아무것도 고르지 않으면 아이콘만 표시합니다.">
          <Row label={<span className="form-value">미리보기</span>}>
            <span className="menubar-preview">{showIcon && <Icon name="pulse" size={16}/>}{previewText && <span>{previewText}</span>}</span>
          </Row>
          <div className="form-subhead"><span>표시할 값</span><span>최대 3개 · 패널 항목 순서대로 표시</span></div>
          {order.map((id) => {
            const meta = MENU_BAR_ITEMS.find((item) => item.id === id)!;
            const on = prefs.labelItems.includes(id);
            const blocked = !on && barCount >= 3;
            return <div className="check-row" key={id} style={{ opacity: blocked ? 0.45 : 1 }}>
              <input type="checkbox" id={`bar-${id}`} checked={on} disabled={blocked} onChange={(event) => toggleLabelItem(id, event.target.checked)}/>
              <label htmlFor={`bar-${id}`}>{id === "docker" ? "Docker 이상" : meta.label}<span>{meta.barDesc}</span></label>
              <span className="check-sample">{id === "network" ? `↓${SAMPLE[id]}` : id === "docker" ? `⚠ ${SAMPLE[id]}` : SAMPLE[id]}</span>
            </div>;
          })}
          <Row label="항목 이름 표시 (예: CPU 23%)"><Switch label="항목 이름 표시" checked={prefs.showNames} onChange={(checked) => patchMenuBar({ showNames: checked })}/></Row>
          <Row label="아이콘 표시"><Switch label="아이콘 표시" checked={showIcon} disabled={barCount === 0} onChange={(checked) => patchMenuBar({ showIcon: checked })}/></Row>
          <Row label="임계값을 넘으면 배지 표시"><Switch label="임계값을 넘으면 배지 표시" checked={prefs.showBadge} onChange={(checked) => patchMenuBar({ showBadge: checked })}/></Row>
        </Group>
        <Group title="패널 항목" note="끌어서 순서를 바꿉니다. 손잡이에서 ↑ ↓ 키로도 옮길 수 있습니다.">
          {order.map((id) => {
            const meta = MENU_BAR_ITEMS.find((item) => item.id === id)!;
            return <div className={`check-row ${dragOver === id ? "is-drop" : ""}`} key={id} draggable onDragStart={() => { dragging.current = id; }} onDragOver={(event) => { event.preventDefault(); setDragOver(id); }} onDragLeave={() => setDragOver(null)} onDrop={() => { if (dragging.current) moveItem(dragging.current, id); dragging.current = null; setDragOver(null); }} onDragEnd={() => { dragging.current = null; setDragOver(null); }}>
              <input type="checkbox" id={`panel-${id}`} checked={!prefs.panelHidden.includes(id)} onChange={(event) => togglePanelItem(id, event.target.checked)}/>
              <label htmlFor={`panel-${id}`}>{meta.label}<span>{meta.panelDesc}</span></label>
              <button type="button" className="drag-handle" aria-label={`${meta.label} 순서 이동`} onKeyDown={(event) => { if (event.key === "ArrowUp") { event.preventDefault(); nudge(id, -1); } if (event.key === "ArrowDown") { event.preventDefault(); nudge(id, 1); } }}>
                <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden="true"><line x1="3" y1="5" x2="13" y2="5"/><line x1="3" y1="8" x2="13" y2="8"/><line x1="3" y1="11" x2="13" y2="11"/></svg>
              </button>
            </div>;
          })}
        </Group>
        <Group title="재시동 · 종료" note={<>서버별 SSH 설정으로 실행합니다. 서버에 비밀번호 없는 sudo 규칙이 있어야 합니다 — 예: <code className="inline-code">{sudoUser} ALL=(root) NOPASSWD: /usr/bin/systemctl reboot, /usr/bin/systemctl poweroff</code>. 실행 전 확인 대화상자는 항상 표시되며 끌 수 없습니다.</>}>
          <Row label="패널에 재시동 · 종료 메뉴 표시"><Switch label="패널에 재시동 · 종료 메뉴 표시" checked={prefs.showPower} onChange={(checked) => patchMenuBar({ showPower: checked })}/></Row>
          <Row label="재시동 명령" htmlFor="cmd-reboot"><CommitInput id="cmd-reboot" className="cmd-input" value={prefs.rebootCommand} onCommit={commitPowerCommand("rebootCommand", DEFAULT_REBOOT_COMMAND)}/></Row>
          <Row label="종료 명령" htmlFor="cmd-shutdown"><CommitInput id="cmd-shutdown" className="cmd-input" value={prefs.shutdownCommand} onCommit={commitPowerCommand("shutdownCommand", DEFAULT_SHUTDOWN_COMMAND)}/></Row>
        </Group>
      </>}

      {tab === "terminal" && <>
        <Group title="터미널 프로그램" note={<>Terminal · Ghostty는 선택한 앱의 새 창에서 이 Mac의 ssh로 서버에 접속합니다(~/.ssh/config와 ssh-agent 그대로). 서버 · 컨테이너의 터미널 단추를 누를 때마다 새 창이 열리고, 세션은 그 앱에 남습니다. Ghostty는 세션마다 별도 창(별도 프로세스)으로 열리며 끝나면 자동으로 정리됩니다. ‘이 앱 안의 패널’은 하단 패널에서 열고 숨기며 별도 창으로 분리할 수 있습니다.</>}>
          {[...terminalChoices(terminalApps), { id: TERMINAL_PANEL, name: "이 앱 안의 패널", installed: true, desc: "하단 패널에서 열고 보이기 · 숨기기 · 분리 — 숨겨도 세션이 유지됩니다" }].map((choice) => <label className={`radio-row ${choice.installed ? "" : "is-disabled"}`} key={choice.id}>
            <input type="radio" name="terminal-app" value={choice.id} checked={terminal.app === choice.id} disabled={!choice.installed} onChange={() => patchTerminal({ app: choice.id })}/>
            <span><span className="radio-title">{choice.name}</span><small>{choice.desc}</small></span>
          </label>)}
        </Group>
        {terminal.app === TERMINAL_PANEL && <Group title="패널" note="기본은 꺼짐입니다. 켜면 서버를 처음 선택할 때 그 서버에 SSH 접속이 자동으로 시작됩니다. 끄면 툴바의 터미널 단추(⌃`)나 컨테이너의 터미널 단추를 누를 때만 접속합니다.">
          <Row label="서버를 선택하면 터미널 패널 열기"><Switch label="서버를 선택하면 터미널 패널 열기" checked={terminal.autoOpen} onChange={(checked) => patchTerminal({ autoOpen: checked })}/></Row>
          <Row label="글꼴">
            <span className="form-inline">
              <PopupSelect label="터미널 글꼴" value={terminal.fontFamily} onChange={(value) => patchTerminal({ fontFamily: value })} options={FONT_OPTIONS.some((option) => option.value === terminal.fontFamily) ? FONT_OPTIONS : [{ value: terminal.fontFamily, label: terminal.fontFamily }, ...FONT_OPTIONS]}/>
              <PopupSelect label="터미널 글자 크기" value={terminal.fontSize} onChange={(value) => patchTerminal({ fontSize: Number(value) })} options={FONT_SIZES.some((option) => option.value === terminal.fontSize) ? FONT_SIZES : [{ value: terminal.fontSize, label: `${terminal.fontSize}pt` }, ...FONT_SIZES]}/>
            </span>
          </Row>
        </Group>}
        <Group title="SSH" note="사용자 이름과 SSH 포트는 서버마다 설정합니다(서버 탭). 비밀번호는 앱에 저장하지 않으며, 키에 암호가 걸려 있거나 호스트 키를 처음 확인할 때는 터미널 안에서 직접 입력합니다.">
          <Row label="인증"><span className="form-value">~/.ssh/config · ssh-agent 사용</span></Row>
        </Group>
      </>}
    </div>
  </div>;
}
