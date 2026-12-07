import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ServerProfile } from "../types";
import {
  closeTerminal, detachTerminals, listTerminals, MAX_TERMINALS_PER_SERVER, onTerminalsChanged, onTerminalsReturned, openTerminal, returnTerminals, tabLabels,
  type TerminalSession,
} from "./terminal";
import { isDesktop } from "./notify";

export interface ContainerTarget { id: string; name: string }

interface PanelState { visible: boolean; activeId: number | null }

interface Options {
  profile: ServerProfile | null;
  /** 이 창의 라벨. 패널(`panel`)은 이 창이 받는 세션만, 분리한 창(`window`)은 서버의 모든 세션을 보여 줍니다. */
  windowLabel: string;
  scope: "panel" | "window";
  /** 서버를 처음 선택했을 때 패널을 자동으로 엽니다(설정, 기본 꺼짐). */
  autoOpen?: boolean;
  /** 서버의 호스트 이름(탭 이름 `사용자@호스트`에 씁니다). */
  hostLabel: string;
  /** 처음에 선택해 둘 탭(패널에서 분리한 창이 보던 탭을 이어받을 때) */
  initial?: { serverId: string; activeId: number };
  notify: (message: string, durationMs?: number) => void;
}

const DEFAULT_SIZE = { cols: 100, rows: 24 };
const cleanTitle = (title: string) => title.replace(/[\u0000-\u001f\u007f]/g, "").trim().slice(0, 40);

/**
 * 한 서버의 터미널 탭과 패널 표시 상태를 관리합니다. 세션 자체는 백엔드가 소유하므로 패널을 숨기거나 서버를 바꿔도 계속 살아 있고,
 * 이 훅은 그 목록을 보여 주고 열기 · 닫기 · 다시 연결을 요청합니다.
 */
export function useTerminals({ profile, windowLabel, scope, autoOpen = false, hostLabel, initial, notify }: Options) {
  const serverId = profile?.id ?? null;
  const canOpen = !!profile?.sshUser?.trim() && isDesktop();
  const [all, setAll] = useState<TerminalSession[]>([]);
  const [loadedFor, setLoadedFor] = useState<string | null>(null);
  const [panels, setPanels] = useState<Record<string, PanelState>>(() => initial ? { [initial.serverId]: { visible: false, activeId: initial.activeId } } : {});
  const [titles, setTitles] = useState<Record<number, string>>({});
  const [opening, setOpening] = useState(false);
  const visited = useRef(new Set<string>());
  const openingRef = useRef(false);

  const panel = serverId ? panels[serverId] : undefined;
  const patch = useCallback((id: string, next: Partial<PanelState>) => setPanels((current) => ({ ...current, [id]: { ...(current[id] ?? { visible: false, activeId: null }), ...next } })), []);

  const refresh = useCallback(async () => {
    if (!serverId || !isDesktop()) { setAll([]); setLoadedFor(serverId); return; }
    try { setAll(await listTerminals(serverId)); setLoadedFor(serverId); } catch { /* 목록은 다음 변경 알림에서 다시 받습니다. */ }
  }, [serverId]);

  useEffect(() => { setAll([]); setLoadedFor(null); void refresh(); }, [refresh]);
  useEffect(() => {
    let off: (() => void) | undefined;
    let cancelled = false;
    void onTerminalsChanged((changed) => { if (changed === serverId) void refresh(); }).then((fn) => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; off?.(); };
  }, [serverId, refresh]);

  const sessions = useMemo(() => scope === "window" ? all : all.filter((session) => session.owner === windowLabel), [all, scope, windowLabel]);
  const elsewhere = useMemo(() => scope === "panel" ? all.filter((session) => session.owner !== windowLabel && session.exitCode == null).length : 0, [all, scope, windowLabel]);
  const running = useMemo(() => all.filter((session) => session.exitCode == null).length, [all]);

  const activeId = sessions.some((session) => session.id === panel?.activeId) ? panel!.activeId : sessions[sessions.length - 1]?.id ?? null;
  const visible = scope === "window" ? true : panel?.visible ?? false;
  const labels = useMemo(() => {
    const base = tabLabels(sessions, hostLabel);
    for (const session of sessions) if (!session.containerName && titles[session.id]) base.set(session.id, titles[session.id]);
    return base;
  }, [sessions, hostLabel, titles]);

  const start = useCallback(async (container?: ContainerTarget) => {
    if (!profile || openingRef.current) return null;
    if (!profile.sshUser?.trim()) { notify("이 서버의 SSH 사용자를 먼저 설정해 주세요. 설정 → 서버에서 입력합니다.", 4500); return null; }
    if (all.filter((session) => session.exitCode == null).length >= MAX_TERMINALS_PER_SERVER) { notify(`터미널은 서버마다 ${MAX_TERMINALS_PER_SERVER}개까지 열 수 있습니다.`, 3500); return null; }
    openingRef.current = true; setOpening(true);
    try {
      const session = await openTerminal({ serverId: profile.id, containerId: container?.id, containerName: container?.name, ...DEFAULT_SIZE });
      setAll((current) => [...current.filter((item) => item.id !== session.id), session]);
      patch(profile.id, { activeId: session.id, visible: true });
      return session;
    } catch (error) {
      notify(error instanceof Error ? error.message : "터미널을 열지 못했습니다.", 5000);
      return null;
    } finally { openingRef.current = false; setOpening(false); }
  }, [profile, all, notify, patch]);

  const detach = useCallback(async () => {
    if (!serverId) return;
    try {
      await detachTerminals(serverId, activeId);
      // 세션이 분리한 창으로 옮겨 가는 동안 패널은 바로 접어 둡니다(되돌리면 다시 열립니다).
      if (scope === "panel") patch(serverId, { visible: false });
    } catch (error) { notify(error instanceof Error ? error.message : "터미널을 분리하지 못했습니다.", 4000); }
  }, [serverId, activeId, scope, patch, notify]);

  const show = useCallback(async () => {
    if (!serverId) return;
    // 터미널이 모두 분리한 창에 있으면 새로 만들지 않고 그 창을 앞으로 가져옵니다.
    if (sessions.length === 0 && elsewhere > 0) { await detach(); return; }
    patch(serverId, { visible: true });
    if (canOpen && sessions.length === 0 && loadedFor === serverId) await start();
  }, [serverId, canOpen, sessions.length, elsewhere, loadedFor, start, detach, patch]);
  const hide = useCallback(() => { if (serverId) patch(serverId, { visible: false }); }, [serverId, patch]);
  const toggle = useCallback(() => { if (visible) hide(); else void show(); }, [visible, hide, show]);

  // 서버를 처음 선택했을 때 패널을 자동으로 엽니다(설정을 켠 경우만).
  useEffect(() => {
    if (scope !== "panel" || !autoOpen || !serverId || loadedFor !== serverId || visited.current.has(serverId)) return;
    visited.current.add(serverId);
    if (canOpen) void show();
  }, [scope, autoOpen, serverId, loadedFor, canOpen, show]);

  // 분리한 창에서 패널로 되돌리면 패널을 다시 엽니다.
  useEffect(() => {
    if (scope !== "panel") return;
    let off: (() => void) | undefined;
    let cancelled = false;
    void onTerminalsReturned((returned) => {
      // 목록을 먼저 새로 받아 세션이 돌아온 것을 확인한 뒤에 패널을 엽니다.
      if (returned === serverId) void refresh().then(() => patch(returned, { visible: true }));
      else patch(returned, { visible: true });
    }).then((fn) => { if (cancelled) fn(); else off = fn; });
    return () => { cancelled = true; off?.(); };
  }, [scope, serverId, refresh, patch]);

  const select = useCallback((id: number) => { if (serverId) patch(serverId, { activeId: id }); }, [serverId, patch]);

  const close = useCallback(async (id: number) => {
    if (!serverId) return;
    const index = sessions.findIndex((session) => session.id === id);
    const remaining = sessions.filter((session) => session.id !== id);
    try { await closeTerminal(id); } catch { /* 이미 정리된 세션입니다. */ }
    setAll((current) => current.filter((session) => session.id !== id));
    if (remaining.length === 0) { if (scope === "panel") patch(serverId, { visible: false }); }
    else if (id === activeId) patch(serverId, { activeId: remaining[Math.min(index, remaining.length - 1)].id });
  }, [serverId, sessions, scope, activeId, patch]);

  /** 끝난 세션과 같은 곳(서버 또는 같은 컨테이너)에 새로 접속합니다. */
  const reconnect = useCallback(async (session: TerminalSession) => {
    const next = await start(session.containerId ? { id: session.containerId, name: session.containerName ?? "" } : undefined);
    if (next) { try { await closeTerminal(session.id); } catch { /* 이미 정리됨 */ } setAll((current) => current.filter((item) => item.id !== session.id)); }
  }, [start]);

  const cycle = useCallback((delta: number) => {
    if (!serverId || sessions.length < 2) return;
    const index = sessions.findIndex((session) => session.id === activeId);
    patch(serverId, { activeId: sessions[(index + delta + sessions.length) % sessions.length].id });
  }, [serverId, sessions, activeId, patch]);

  const giveBack = useCallback(async () => {
    if (!serverId) return;
    try { await returnTerminals(serverId); } catch (error) { notify(error instanceof Error ? error.message : "패널로 되돌리지 못했습니다.", 4000); }
  }, [serverId, notify]);

  const setTitle = useCallback((id: number, title: string) => setTitles((current) => {
    const clean = cleanTitle(title);
    return clean && current[id] !== clean ? { ...current, [id]: clean } : current;
  }), []);

  return { sessions, all, activeId, visible, canOpen, opening, labels, elsewhere, running, show, hide, toggle, start, select, close, reconnect, cycle, detach, giveBack, setTitle, loaded: loadedFor === serverId };
}

export type TerminalsApi = ReturnType<typeof useTerminals>;
