import { useEffect, useRef, useState } from "react";
import type { ContainerAction, ContainerMetrics } from "../types";
import { ACTION_LABEL, ACTION_PROGRESS, availableActions } from "../lib/docker";
import type { PendingAction } from "../lib/useContainerActions";
import { Icon, type IconName } from "./Icons";

interface ContainerActionsProps {
  container: ContainerMetrics;
  /** 에이전트가 컨테이너 제어를 켠 경우에만 true */
  enabled: boolean;
  pending?: PendingAction;
  onRun: (container: ContainerMetrics, action: ContainerAction) => void;
  /** 있으면 실행 중인 컨테이너에 "터미널" 단추를 함께 보여 줍니다(컨테이너 제어 설정과는 별개). */
  onTerminal?: (container: ContainerMetrics) => void;
  /** 있으면 "삭제…" 단추를 함께 보여 줍니다(Docker 정리 화면이 이 컨테이너를 고른 채로 열립니다). 컨테이너 제어 설정과는 별개 */
  onDelete?: (container: ContainerMetrics) => void;
  /** 있으면 "로그" 단추를 함께 보여 줍니다(Docker 명령 입력줄에서 `logs`를 실행합니다). 컨테이너 제어 설정과는 별개 */
  onLogs?: (container: ContainerMetrics) => void;
  /** row: 표 안의 작은 아이콘 버튼 · detail: 상세 화면 위쪽의 글자 버튼 */
  variant: "row" | "detail";
}

const ICON: Record<ContainerAction, IconName> = { start: "play", stop: "stop", restart: "restart" };
const CONFIRM_TEXT: Record<ContainerAction, string> = {
  start: "",
  stop: "종료하면 이 컨테이너가 제공하는 서비스가 멈춥니다.",
  restart: "재시작하는 동안 이 컨테이너가 잠시 멈춥니다.",
};

/** 시작은 바로, 종료·재시작은 한 번 더 확인한 뒤 실행합니다. 확인은 4초 뒤 저절로 닫힙니다. */
export function ContainerActions({ container, enabled, pending, onRun, onTerminal, onDelete, onLogs, variant }: ContainerActionsProps) {
  const [confirming, setConfirming] = useState<ContainerAction | null>(null);
  const timer = useRef(0);
  const actions = availableActions(container);

  useEffect(() => () => window.clearTimeout(timer.current), []);
  useEffect(() => { setConfirming(null); }, [container.state, pending]);

  const stop = (event: { stopPropagation: () => void }) => event.stopPropagation();
  const ask = (action: ContainerAction) => {
    if (action === "start") { onRun(container, action); return; }
    window.clearTimeout(timer.current);
    setConfirming(action);
    timer.current = window.setTimeout(() => setConfirming(null), 4000);
  };
  const cancel = () => { window.clearTimeout(timer.current); setConfirming(null); };
  const confirm = (action: ContainerAction) => { window.clearTimeout(timer.current); setConfirming(null); onRun(container, action); };
  const onKeyDown = (event: React.KeyboardEvent) => { event.stopPropagation(); if (event.key === "Escape") cancel(); };

  const logsButton = onLogs
    ? <button className="act-btn is-icon is-logs" aria-label={`${container.name} 로그 보기`} title="로그 보기 — 명령 입력줄에서 logs를 실행합니다" onClick={() => onLogs(container)}><Icon name="logs" size={14}/>{variant === "detail" && <span>로그</span>}</button>
    : null;
  const terminalButton = onTerminal && container.state === "running"
    ? <button className="act-btn is-icon is-terminal" aria-label={`${container.name} 터미널 열기`} title="이 컨테이너 안에서 셸 열기" onClick={() => onTerminal(container)}><Icon name="terminal" size={14}/>{variant === "detail" && <span>터미널</span>}</button>
    : null;
  const deleteButton = onDelete
    ? <button className="act-btn is-icon is-delete" aria-label={`${container.name} 삭제…`} title="이 컨테이너 삭제…" onClick={() => onDelete(container)}><Icon name="trash" size={variant === "detail" ? 13 : 14}/>{variant === "detail" && <span>삭제…</span>}</button>
    : null;
  if (!enabled) return logsButton || terminalButton || deleteButton ? <span className={`act-group is-${variant}`} role="group" aria-label={`${container.name} 작업`} onClick={stop} onKeyDown={onKeyDown}>{logsButton}{terminalButton}{deleteButton}</span> : null;

  if (pending) {
    return <span className={`act-pending is-${variant}`} role="status" aria-live="polite" onClick={stop}>
      <Icon name="spinner" size={13} className="spin"/>{ACTION_PROGRESS[pending.action]}
    </span>;
  }
  if (!actions.length && !logsButton && !terminalButton && !deleteButton) return null;

  if (confirming) {
    const label = ACTION_LABEL[confirming];
    return <span className={`act-group is-confirm is-${variant}`} role="group" aria-label={`${container.name} ${label} 확인`} onClick={stop} onKeyDown={onKeyDown}>
      {variant === "detail" && <span className="act-confirm-text">{CONFIRM_TEXT[confirming]}</span>}
      <button className="act-btn" onClick={cancel}>취소</button>
      <button className="act-btn is-danger" autoFocus onClick={() => confirm(confirming)}>{label}</button>
    </span>;
  }

  return <span className={`act-group is-${variant}`} role="group" aria-label={`${container.name} 작업`} onClick={stop} onKeyDown={onKeyDown}>
    {logsButton}
    {terminalButton}
    {actions.map((action) => <button
      key={action}
      className={`act-btn is-icon ${action === "stop" ? "is-stop" : ""}`}
      aria-label={`${container.name} ${ACTION_LABEL[action]}`}
      title={ACTION_LABEL[action]}
      onClick={() => ask(action)}
    >
      <Icon name={ICON[action]} size={variant === "detail" ? 13 : 14}/>{variant === "detail" && <span>{ACTION_LABEL[action]}</span>}
    </button>)}
    {deleteButton}
  </span>;
}
