import type { ReactNode } from "react";
import { Icon } from "./Icons";

export interface RangeOption<T extends string = string> { value: T; label: string }

interface ToolbarProps {
  title: ReactNode;
  subtitle: ReactNode;
  rail: boolean;
  onExpandSidebar: () => void;
  onOpenSettings: () => void;
  onBack?: () => void;
  backLabel?: string;
  search?: { value: string; onChange: (value: string) => void };
  ranges?: { options: RangeOption[]; value: string; onChange: (value: string) => void; dense?: boolean };
  paused: boolean;
  onTogglePause: () => void;
  showPause: boolean;
  /**
   * 터미널 단추(데스크톱 앱에서만). `panel`이면 앱 안의 패널을 보이고 숨기며(sessions는 열려 있는 세션 수),
   * `external`이면 설정에서 고른 외부 터미널 앱(appName)의 새 창으로 서버에 접속합니다.
   */
  terminal?: { mode: "panel" | "external"; appName: string; visible: boolean; sessions: number; onToggle: () => void };
  /** 서버 전원(재시동 · 종료) 메뉴 단추. busy는 재시동 · 종료가 진행 중일 때 */
  power?: { busy: boolean; onOpen: (anchor: DOMRect) => void };
  /** Docker 정리(컨테이너 · 이미지 · 볼륨 삭제) 단추. Docker 화면에서만 */
  cleanup?: { onOpen: () => void };
  onOpenTunnel?: () => void;
}

export function Segmented({ options, value, onChange, label, dense = false, trailing }: { options: RangeOption[]; value: string; onChange: (value: string) => void; label: string; dense?: boolean; trailing?: (option: RangeOption) => ReactNode }) {
  return <div className={`segmented ${dense ? "is-dense" : ""}`} role="group" aria-label={label}>
    {options.map((option) => <button key={option.value} aria-pressed={option.value === value} className={option.value === value ? "is-selected" : ""} onClick={() => onChange(option.value)}>{option.label}{trailing?.(option)}</button>)}
  </div>;
}

export function Toolbar({ title, subtitle, rail, onExpandSidebar, onOpenSettings, onBack, backLabel, search, ranges, paused, onTogglePause, showPause, terminal, power, cleanup, onOpenTunnel }: ToolbarProps) {
  return <header className={`toolbar ${rail ? "has-rail" : ""}`} data-tauri-drag-region>
    {rail && <button className="icon-btn toolbar-expand" aria-label="사이드바 펼치기" title="사이드바 펼치기" onClick={onExpandSidebar}><Icon name="sidebar-expand" size={17}/></button>}
    {onBack && <button className="icon-btn toolbar-back" aria-label={backLabel ?? "뒤로"} onClick={onBack}><Icon name="back" size={12}/></button>}
    <div className="toolbar-title" data-tauri-drag-region>
      <div className="toolbar-name" data-tauri-drag-region>{title}</div>
      <div className="toolbar-sub" data-tauri-drag-region>{subtitle}</div>
    </div>
    <div className="toolbar-spacer" data-tauri-drag-region/>
    {onOpenTunnel && <button className="icon-btn" aria-label="Cloudflare 모니터링 터널 열기" title="Cloudflare 모니터링 터널 열기" onClick={onOpenTunnel}><Icon name="cloud" size={17}/></button>}
    {search && <label className="search-field">
      <Icon name="search" size={13}/>
      <input aria-label="컨테이너 검색" placeholder="컨테이너 검색" value={search.value} onChange={(event) => search.onChange(event.target.value)}/>
    </label>}
    {ranges && <Segmented label="표시 기간" options={ranges.options} value={ranges.value} onChange={ranges.onChange} dense={ranges.dense}/>}
    {terminal && (terminal.mode === "external"
      ? <button className="icon-btn toolbar-terminal" aria-label={`${terminal.appName}에서 서버 터미널 열기 (⌃\`)`} title={`${terminal.appName}에서 서버 터미널 열기 (⌃\`)`} onClick={terminal.onToggle}><Icon name="terminal" size={16}/></button>
      : <button className={`icon-btn toolbar-terminal ${terminal.visible ? "is-selected" : ""}`} aria-label="터미널 패널 보기 (⌃`)" aria-pressed={terminal.visible} title={terminal.visible ? "터미널 패널 숨기기 (⌃`)" : terminal.sessions > 0 ? `터미널 패널 보기 (⌃\`) · 세션 ${terminal.sessions}개 실행 중` : "터미널 패널 보기 (⌃`)"} onClick={terminal.onToggle}>
        <Icon name="terminal" size={16}/>{!terminal.visible && terminal.sessions > 0 && <span className="toolbar-dot" aria-hidden="true"/>}
      </button>)}
    {cleanup && <button className="icon-btn toolbar-cleanup" aria-label="Docker 정리 — 컨테이너 · 이미지 · 볼륨 삭제" title="Docker 정리 — 컨테이너 · 이미지 · 볼륨 삭제" onClick={cleanup.onOpen}><Icon name="trash" size={15}/></button>}
    {power && <button className={`icon-btn toolbar-power ${power.busy ? "is-busy" : ""}`} aria-label="서버 전원 메뉴" aria-haspopup="menu" title="서버 전원 — 재시동 · 종료" onClick={(event) => power.onOpen(event.currentTarget.getBoundingClientRect())}><Icon name="power" size={15}/></button>}
    {showPause && <button className={`icon-btn ${paused ? "is-selected" : ""}`} aria-label={paused ? "실시간 갱신 재개" : "실시간 갱신 일시정지"} aria-pressed={paused} title={paused ? "실시간 갱신 재개" : "실시간 갱신 일시정지"} onClick={onTogglePause}><Icon name={paused ? "play" : "pause"} size={14}/></button>}
    <button className="icon-btn toolbar-settings" aria-label="설정 (⌘,)" title="설정 (⌘,)" onClick={onOpenSettings}><Icon name="gear" size={15}/></button>
  </header>;
}
