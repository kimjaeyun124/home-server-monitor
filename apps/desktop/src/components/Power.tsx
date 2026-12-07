import { useEffect, useState } from "react";
import { ACTION_NAME, powerHint, powerSteps, powerTitle, type PowerAction, type PowerState } from "../lib/power";
import { formatClock } from "../lib/format";
import { eulReul } from "../lib/korean";
import { Banner } from "./Metric";
import { Icon } from "./Icons";

interface PowerDialogProps {
  action: PowerAction;
  serverName: string;
  /** `user@host` */
  login: string;
  command: string;
  /** 실행 중인 컨테이너 수(알 수 없으면 null) · 열린 터미널 세션 수 */
  containers: number | null;
  terminals: number;
  busy: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}

/**
 * 재시동 · 종료 확인 대화상자(디자인의 확인 알림). 기본 버튼은 취소이고(Return), 실행 버튼은 빨간 글자로 직접 눌러야 합니다.
 * 종료는 서버를 다시 켜려면 사람이 전원을 눌러야 하므로 서버 이름을 직접 입력해야 실행됩니다.
 */
export function PowerDialog({ action, serverName, login, command, containers, terminals, busy, onCancel, onConfirm }: PowerDialogProps) {
  const [typed, setTyped] = useState("");
  const shutdown = action === "shutdown";
  const ready = !busy && (!shutdown || typed.trim().toLowerCase() === serverName.trim().toLowerCase());

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); onCancel(); } };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);

  const impact = `실행 중인 컨테이너${containers != null ? ` ${containers}개` : ""}와 열린 터미널 세션${terminals > 0 ? ` ${terminals}개가` : "이"} 모두 중단됩니다.`;
  return <div className="alert-backdrop" role="presentation" onMouseDown={(event) => event.target === event.currentTarget && onCancel()}>
    <div className="alert-dialog" role="alertdialog" aria-modal="true" aria-labelledby="power-title" aria-describedby="power-body">
      <div className="alert-icon" aria-hidden="true"><Icon name="power" size={30}/></div>
      <div id="power-title" className="alert-title">{shutdown ? `${serverName}의 전원을 끌까요?` : `${eulReul(serverName)} 재시동할까요?`}</div>
      <div id="power-body" className="alert-body">
        {impact} {shutdown ? "서버를 다시 켜려면 서버의 전원 버튼을 직접 눌러야 합니다. 이 앱에서는 켤 수 없습니다." : "서버가 다시 켜지면 자동으로 다시 연결합니다."}
      </div>
      {shutdown && <label className="alert-confirm">
        <span>계속하려면 서버 이름을 입력하세요: <strong>{serverName}</strong></span>
        <input value={typed} onChange={(event) => setTyped(event.target.value)} placeholder={serverName} autoComplete="off" spellCheck={false} aria-label="서버 이름 확인"/>
      </label>}
      <div className="alert-command">{login} · {command}</div>
      <div className="alert-actions">
        <button className="alert-btn is-primary" autoFocus onClick={onCancel}>취소</button>
        <button className="alert-btn is-danger" disabled={!ready} onClick={onConfirm}>{busy ? "보내는 중…" : ACTION_NAME[action]}</button>
      </div>
    </div>
  </div>;
}

/** 진행 단계 목록(✓ 완료 · 돌고 있는 표시 · ○ 대기). 메뉴 막대 패널과 같은 모양입니다. */
export function PowerSteps({ state }: { state: PowerState }) {
  return <ol className="power-steps" aria-label="진행 단계">
    {powerSteps(state).map((step) => <li key={step.label} className={`is-${step.status}`}>
      <span className="power-step-mark" aria-hidden="true">
        {step.status === "done" && <Icon name="check" size={12}/>}
        {step.status === "active" && <Icon name="spinner" size={12} className="spin"/>}
        {step.status === "failed" && <Icon name="warning" size={12}/>}
        {step.status === "todo" && <i/>}
      </span>
      <span className="power-step-label">{step.label}</span>
      <span className="power-step-time">{step.at ? formatClock(step.at) : ""}</span>
    </li>)}
  </ol>;
}

/** 재시동 · 종료가 진행 중일 때 연결 끊김 배너 대신 보여 주는 배너. */
export function PowerBanner({ state, onDismiss }: { state: PowerState; onDismiss: () => void }) {
  const failed = state.phase === "failed";
  const done = state.phase === "done" && !state.agentMissing;
  const waiting = !failed && state.phase !== "done" && state.phase !== "off";
  return <div className="content-banner"><Banner tone={failed || state.phase === "overdue" ? "warning" : "neutral"}>
    {waiting ? <Icon name="spinner" size={15} className="spin banner-spin"/> : failed || state.phase === "overdue" || state.agentMissing ? <Icon name="warning" size={16} className="banner-icon"/> : done ? <Icon name="check" size={15} className="banner-ok"/> : <Icon name="power" size={15} className="banner-ok"/>}
    <strong>{powerTitle(state)}</strong>
    <span className="banner-text">{powerHint(state)}</span>
    <span className="grow"/>
    {(failed || state.phase === "off" || state.phase === "overdue" || state.agentMissing) && <button className="btn btn-sm" onClick={onDismiss}>{failed ? "닫기" : "더 이상 지켜보지 않기"}</button>}
  </Banner></div>;
}
