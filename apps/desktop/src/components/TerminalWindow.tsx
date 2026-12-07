import { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { loadConfig } from "../native";
import type { AppConfig } from "../types";
import { defaultConfig, withTerminalDefaults } from "../types";
import { hostLabelFor } from "../lib/terminal";
import { isDesktop } from "../lib/notify";
import { placeTrafficLights } from "../lib/trafficLights";
import { useTerminals } from "../lib/useTerminals";
import { Icon } from "./Icons";
import { TerminalBody, TerminalTabs } from "./TerminalPanel";

/** 타이틀 막대(38pt)의 세로 중심에 신호등을 둡니다. */
const BAR_LIGHTS = { left: 13, centerY: 19 } as const;

/** 패널에서 분리한 터미널 창. 같은 세션을 이어서 보여 주고, "패널로 되돌리기"나 마지막 탭을 닫으면 사라집니다. */
export function TerminalWindow() {
  const query = new URLSearchParams(window.location.search);
  const serverId = query.get("server");
  const requestedTab = Number(query.get("active"));
  const [config, setConfig] = useState<AppConfig>(defaultConfig);
  const [toast, setToast] = useState("");
  const label = isDesktop() ? getCurrentWebviewWindow().label : "term-preview";
  const profile = useMemo(() => config.servers.find((server) => server.id === serverId) ?? null, [config, serverId]);
  const fonts = withTerminalDefaults(config.terminal);

  const notify = useCallback((message: string, durationMs = 3500) => { setToast(message); window.setTimeout(() => setToast(""), durationMs); }, []);
  const api = useTerminals({ profile, windowLabel: label, scope: "window", hostLabel: hostLabelFor(profile?.name ?? ""), notify, initial: serverId && Number.isInteger(requestedTab) && requestedTab > 0 ? { serverId, activeId: requestedTab } : undefined });

  const reload = useCallback(() => { void loadConfig().then(setConfig).catch(() => undefined); }, []);
  useEffect(() => { reload(); }, [reload]);
  useEffect(() => { void placeTrafficLights(BAR_LIGHTS.left, BAR_LIGHTS.centerY); }, []);
  useEffect(() => {
    if (!isDesktop()) return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void listen("config-changed", reload).then((fn) => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; off?.(); };
  }, [reload]);

  // 마지막 탭을 닫으면 창도 닫습니다(돌려보낼 세션이 없으므로 메인 창 패널은 열리지 않습니다).
  const { loaded, sessions, giveBack } = api;
  useEffect(() => { if (loaded && sessions.length === 0) void giveBack(); }, [loaded, sessions.length, giveBack]);

  // ⌘W: 선택한 탭을 닫습니다(마지막 탭이면 창도 닫힙니다). 탭이 없으면 창을 닫습니다.
  useEffect(() => {
    if (!isDesktop()) return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void listen("close-request", () => { if (api.activeId != null) void api.close(api.activeId); else void invoke("close_window").catch(() => undefined); }).then((fn) => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; off?.(); };
  }, [api]);

  // 탭 단축키: ⌘T 새 탭 · ⌃Tab / ⌃⇧Tab 전환
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.metaKey && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "t") { event.preventDefault(); void api.start(); }
      if (event.ctrlKey && event.key === "Tab") { event.preventDefault(); api.cycle(event.shiftKey ? -1 : 1); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [api]);

  const active = sessions.find((session) => session.id === api.activeId) ?? sessions[0];
  const title = active ? api.labels.get(active.id) ?? active.login : "터미널";
  useEffect(() => { document.title = profile ? `${title} — ${profile.name}` : "터미널"; }, [title, profile]);

  if (!profile) return <div className="terminal-window"><div className="terminal-empty"><p>서버를 찾을 수 없습니다.</p></div></div>;

  return <div className="terminal-window">
    <header className="terminal-window-bar" data-tauri-drag-region>
      <div className="terminal-window-title" data-tauri-drag-region>
        <span className="dot dot-green" aria-hidden="true"/>
        <strong data-tauri-drag-region>{title}</strong>
        <span className="terminal-window-sub" data-tauri-drag-region>{profile.name}{active ? ` · SSH ${active.host}:${active.port}` : ""}</span>
      </div>
      <button className="terminal-return" aria-label="메인 창 패널로 되돌리기" onClick={() => void giveBack()}><Icon name="dock-return" size={14}/>패널로 되돌리기</button>
    </header>
    <TerminalTabs api={api} variant="window"/>
    <TerminalBody api={api} profile={profile} fonts={fonts} onOpenSettings={() => undefined}/>
    {toast && <div className="toast" role="status">{toast}</div>}
  </div>;
}
