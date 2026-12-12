import { useCallback, useEffect, useRef, useState, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from "react";
import { MAX_TERMINALS_PER_SERVER, type TerminalSession } from "../lib/terminal";
import type { TerminalsApi } from "../lib/useTerminals";
import type { ServerProfile } from "../types";
import { Icon } from "./Icons";
import { TerminalView } from "./TerminalView";

interface FontProps { fontFamily: string; fontSize: number }

/** 탭 막대: 세션마다 `● 이름 ×`, 끝에 새 탭 `+`. 서버 셸과 컨테이너 셸이 같은 막대에 섞여 나타납니다. */
export function TerminalTabs({ api, variant }: { api: TerminalsApi; variant: "dock" | "window" }) {
  const full = api.sessions.length >= MAX_TERMINALS_PER_SERVER;
  return <div className={`term-tabs is-${variant}`} role="tablist" aria-label="터미널 세션">
    {api.sessions.map((session) => {
      const selected = session.id === api.activeId;
      const label = api.labels.get(session.id) ?? session.login;
      const ended = session.exitCode != null;
      return <div className={`term-tab ${selected ? "is-selected" : ""}`} key={session.id}>
        <button role="tab" aria-selected={selected} className="term-tab-label" title={label} onClick={() => api.select(session.id)}>
          <span className={`term-dot ${ended ? "is-ended" : ""}`} aria-hidden="true"/>
          <span className="term-tab-text">{label}</span>
          {ended && <span className="term-tab-note">종료됨</span>}
        </button>
        <button className="term-tab-close" aria-label={`${label} 탭 닫기 (⌘W)`} title="탭 닫기" onClick={() => void api.close(session.id)}><Icon name="close" size={8}/></button>
      </div>;
    })}
    <button className="term-tab-add" aria-label="새 터미널 탭 (⌘T)" title={full ? `터미널은 서버마다 ${MAX_TERMINALS_PER_SERVER}개까지 열 수 있습니다` : "새 터미널 탭 (⌘T)"} disabled={!api.canOpen || api.opening || full} onClick={() => void api.start()}><Icon name="plus" size={12}/></button>
  </div>;
}

/** 탭마다 xterm 화면을 두고 선택된 것만 보입니다. 세션이 없을 때는 이유와 다음 행동을 안내합니다. */
export function TerminalBody({ api, profile, fonts, onOpenSettings }: { api: TerminalsApi; profile: ServerProfile; fonts: FontProps; onOpenSettings: () => void }) {
  const onTitle = api.setTitle;
  const onReconnect = useCallback((session: TerminalSession) => { void api.reconnect(session); }, [api.reconnect]);
  return <div className="terminal-body">
    {api.sessions.map((session) => <TerminalView key={session.id} session={session} active={api.visible && session.id === api.activeId} fontFamily={fonts.fontFamily} fontSize={fonts.fontSize} onReconnect={onReconnect} onTitle={onTitle}/>)}
    {api.sessions.length === 0 && <div className="terminal-empty" role="status">
      {!api.canOpen
        ? <><p>이 서버({profile.name})의 SSH 사용자를 설정하면 터미널을 쓸 수 있습니다.</p><p className="terminal-empty-sub">키 인증은 ~/.ssh/config와 ssh-agent를 그대로 사용하며, 비밀번호는 앱에 저장하지 않습니다.</p><button className="btn btn-sm" onClick={onOpenSettings}>설정 열기…</button></>
        : api.elsewhere > 0
          ? <><p>터미널이 별도 창에 열려 있습니다.</p><button className="btn btn-sm" onClick={() => void api.detach()}>창 보기</button></>
          : api.opening ? <p>서버에 연결하는 중…</p> : <><p>열려 있는 터미널이 없습니다.</p><button className="btn btn-sm" onClick={() => void api.start()}>새 터미널</button></>}
    </div>}
  </div>;
}

const HEIGHT_KEY = "hsm.terminalHeight";
const MIN_HEIGHT = 120;
const maxHeight = () => Math.max(MIN_HEIGHT + 40, Math.round(window.innerHeight * 0.6));

function storedHeight(fallback: number): number {
  try { const value = Number(window.localStorage.getItem(HEIGHT_KEY)); if (Number.isFinite(value) && value >= MIN_HEIGHT) return value; } catch { /* 저장소를 못 쓰면 기본 높이 */ }
  return fallback;
}

interface TerminalPanelProps extends FontProps {
  api: TerminalsApi;
  profile: ServerProfile;
  compact: boolean;
  onOpenSettings: () => void;
}

/** 상세 화면 아래에 붙는 터미널 패널(디자인: 높이 250 · 좁은 창 220, 위쪽 손잡이로 높이 조절). 숨겨도 세션은 계속 살아 있습니다. */
export function TerminalPanel({ api, profile, compact, fontFamily, fontSize, onOpenSettings }: TerminalPanelProps) {
  const [height, setHeight] = useState(() => storedHeight(compact ? 220 : 250));
  const dragging = useRef<{ startY: number; startHeight: number } | null>(null);
  const active = api.sessions.find((session) => session.id === api.activeId) ?? api.sessions[0];
  const clamped = Math.min(height, maxHeight());

  const commit = useCallback((next: number) => {
    const value = Math.round(Math.min(maxHeight(), Math.max(MIN_HEIGHT, next)));
    setHeight(value);
    try { window.localStorage.setItem(HEIGHT_KEY, String(value)); } catch { /* 저장하지 못해도 이번 실행에서는 적용됩니다. */ }
  }, []);
  const onGripDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    dragging.current = { startY: event.clientY, startHeight: clamped };
  };
  const onGripMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragging.current;
    if (drag) setHeight(Math.round(Math.min(maxHeight(), Math.max(MIN_HEIGHT, drag.startHeight + drag.startY - event.clientY))));
  };
  const onGripUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragging.current) return;
    event.currentTarget.releasePointerCapture(event.pointerId);
    commit(Math.min(maxHeight(), Math.max(MIN_HEIGHT, dragging.current.startHeight + dragging.current.startY - event.clientY)));
    dragging.current = null;
  };
  const onGripKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key === "ArrowUp") { event.preventDefault(); commit(clamped + 16); }
    if (event.key === "ArrowDown") { event.preventDefault(); commit(clamped - 16); }
  };

  // 창이 줄어들어 저장된 높이가 넘치면 화면 안에 맞춥니다.
  useEffect(() => {
    const onResize = () => setHeight((current) => Math.min(current, maxHeight()));
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, []);

  return <section className="terminal-panel" aria-label="터미널" style={{ height: clamped }} hidden={!api.visible}>
    <div className="terminal-grip" role="separator" aria-orientation="horizontal" aria-label="터미널 높이 조절 (↑ ↓ 키)" tabIndex={0} onPointerDown={onGripDown} onPointerMove={onGripMove} onPointerUp={onGripUp} onPointerCancel={onGripUp} onKeyDown={onGripKey}><span/></div>
    <div className="terminal-head">
      <TerminalTabs api={api} variant="dock"/>
      <span className="terminal-grow"/>
      {active && <span className="terminal-endpoint" title={profile.cloudflareSshHost ? "SSH가 요청하면 서버 비밀번호를 입력하고 Enter를 누르세요. 입력 문자는 표시되지 않습니다." : undefined}>{profile.cloudflareSshHost ? "Cloudflare SSH" : "SSH"} · {active.host}:{active.port}</span>}
      <button className="terminal-action" aria-label="터미널 분리 — 별도 창으로 열기" title="터미널을 별도 창으로 분리" disabled={api.sessions.length === 0} onClick={() => void api.detach()}><Icon name="detach" size={14}/>분리</button>
      <button className="terminal-collapse" aria-label="터미널 패널 숨기기" title="패널 숨기기 (⌃`) — 세션은 계속 유지됩니다" onClick={api.hide}><Icon name="collapse" size={12}/></button>
    </div>
    <TerminalBody api={api} profile={profile} fonts={{ fontFamily, fontSize }} onOpenSettings={onOpenSettings}/>
  </section>;
}
