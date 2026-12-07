import type { ConnectionState, ServerProfile } from "../types";
import type { ServerPulse } from "../lib/useServerPulse";
import { hostName } from "../lib/format";
import { Icon } from "./Icons";

export type Page = "overview" | "docker" | "proxmox-demo";
export type SidebarMode = "expanded" | "rail";

interface SidebarProps {
  mode: SidebarMode;
  servers: ServerProfile[];
  activeId: string | null;
  state: ConnectionState;
  hasSnapshot: boolean;
  activeCpu: number | null;
  pulses: Record<string, ServerPulse>;
  page: Page;
  dockerMeta: string;
  dockerIssue: boolean;
  collapsedServers: Record<string, boolean>;
  /** 재시동 · 종료가 진행 중인 서버의 상태 문구(서버 id별) */
  powerLabels: Record<string, string>;
  /** 서버를 오른쪽 클릭(또는 Control+클릭)했을 때 */
  onServerMenu: (id: string, x: number, y: number) => void;
  onSelectServer: (id: string) => void;
  onToggleServer: (id: string) => void;
  onNavigate: (page: Page) => void;
  onAddServer: () => void;
  onToggleSidebar: () => void;
}

type Dot = "green" | "orange" | "hollow";

function activeAppearance(state: ConnectionState, hasSnapshot: boolean, host: string): { dot: Dot; sub: string } {
  if (state === "connecting" || state === "idle") return hasSnapshot ? { dot: "green", sub: host } : { dot: "hollow", sub: "연결 중…" };
  if (state === "disconnected") return { dot: "orange", sub: "재연결 중…" };
  return { dot: "green", sub: host };
}

function pulseAppearance(pulse: ServerPulse | undefined, host: string): { dot: Dot; sub: string; cpu: number | null } {
  if (!pulse || pulse.status === "checking") return { dot: "hollow", sub: "확인 중…", cpu: null };
  if (pulse.status === "offline") return { dot: "hollow", sub: "오프라인", cpu: null };
  return { dot: "green", sub: host, cpu: pulse.cpuPercent };
}

export function StatusDot({ kind }: { kind: Dot | "red" }) {
  return <span className={`dot dot-${kind}`} aria-hidden="true"/>;
}

export function Sidebar(props: SidebarProps) {
  const { mode, servers, activeId, state, hasSnapshot, activeCpu, pulses, page, dockerMeta, dockerIssue, collapsedServers, powerLabels } = props;
  const menuOf = (id: string) => (event: React.MouseEvent) => { event.preventDefault(); props.onServerMenu(id, event.clientX, event.clientY); };
  const active = servers.find((server) => server.id === activeId) ?? null;

  const demoSelected = page === "proxmox-demo";
  const demoButton = <button className={`${mode === "rail" ? "rail-item" : "nav-item pve-nav"} ${demoSelected ? "is-selected" : ""}`}
    aria-label="Proxmox 데모" aria-current={demoSelected ? "page" : undefined} title="Proxmox 데모" onClick={() => props.onNavigate("proxmox-demo")}>
    <Icon name="tab-server" size={16}/>{mode === "rail" ? "데모" : "Proxmox 데모"}
  </button>;
  if (mode === "rail") {
    const others = servers.filter((server) => server.id !== active?.id);
    const activeLook = active ? activeAppearance(state, hasSnapshot, hostName(active.baseUrl)) : null;
    return <aside className="sidebar rail" aria-label="서버 (접힘)">
      <div className="rail-top" data-tauri-drag-region/>
      <nav className="rail-nav" aria-label="서버 목록">
        {active && activeLook && <div className="rail-active">
          <span className="rail-indicator" aria-hidden="true"/>
          <button className="rail-server is-selected" aria-current="true" aria-label={`${active.name}, ${powerLabels[active.id] ?? (activeLook.dot === "orange" ? "연결 끊김" : activeLook.dot === "hollow" ? "연결 중" : "연결됨")}`} data-tip={powerLabels[active.id] ? `${active.name} · ${powerLabels[active.id]}` : active.name} onClick={() => props.onSelectServer(active.id)} onContextMenu={menuOf(active.id)}>
            <StatusDot kind={powerLabels[active.id] ? "orange" : activeLook.dot}/><span>{active.name}</span>
          </button>
          <button className={`rail-item ${page === "overview" ? "is-selected" : ""}`} aria-current={page === "overview" ? "page" : undefined} aria-label="개요" data-tip="개요" onClick={() => props.onNavigate("overview")}>
            <Icon name="gauge" size={17}/>개요
          </button>
          <button className={`rail-item ${page === "docker" ? "is-selected" : ""}`} aria-current={page === "docker" ? "page" : undefined} aria-label={`Docker${dockerMeta ? `, ${dockerMeta}` : ""}`} data-tip={`Docker${dockerMeta ? ` · ${dockerMeta}` : ""}`} onClick={() => props.onNavigate("docker")}>
            <Icon name="cube" size={17}/>Docker
            {dockerIssue && <span className="rail-badge" aria-hidden="true"><i/></span>}
          </button>
        </div>}
        {others.length > 0 && <>
          {active && <div className="rail-separator" aria-hidden="true"/>}
          {others.map((server) => {
            const look = pulseAppearance(pulses[server.id], hostName(server.baseUrl));
            const sub = powerLabels[server.id] ?? look.sub;
            return <button key={server.id} className="rail-server" aria-label={`${server.name}, ${sub}`} data-tip={`${server.name} · ${sub}`} onClick={() => props.onSelectServer(server.id)} onContextMenu={menuOf(server.id)}>
              <StatusDot kind={powerLabels[server.id] ? "orange" : look.dot}/><span>{server.name}</span>
            </button>;
          })}
        </>}
      </nav>
      {demoButton}
      <div className="rail-spacer"/>
      <div className="rail-footer">
        <button className="rail-add" aria-label="서버 추가 (⌘N)" data-tip="서버 추가 (⌘N)" onClick={props.onAddServer}><Icon name="plus" size={15}/></button>
      </div>
    </aside>;
  }

  return <aside className="sidebar">
    <div className="sidebar-top" data-tauri-drag-region>
      <button className="icon-btn" aria-label="사이드바 숨기기" onClick={props.onToggleSidebar}><Icon name="sidebar" size={16}/></button>
    </div>
    <div className="sidebar-label" data-tauri-drag-region>서버</div>
    <nav className="server-nav" aria-label="서버 목록">
      {servers.length === 0 && <div className="sidebar-empty">등록된 서버 없음</div>}
      {servers.map((server) => {
        const isActive = server.id === active?.id;
        const host = hostName(server.baseUrl);
        const look = isActive ? { ...activeAppearance(state, hasSnapshot, host), cpu: state === "connected" || state === "stale" ? activeCpu : null } : pulseAppearance(pulses[server.id], host);
        const expanded = isActive && !collapsedServers[server.id];
        return <div key={server.id} className="server-group">
          <button className="server-row" aria-expanded={expanded} onClick={() => isActive && !demoSelected ? props.onToggleServer(server.id) : props.onSelectServer(server.id)} onContextMenu={menuOf(server.id)}>
            <Icon name={expanded ? "chevron-down" : "chevron-right"} size={10}/>
            <StatusDot kind={powerLabels[server.id] ? "orange" : look.dot}/>
            <span className="server-text"><span className="server-name">{server.name}</span><span className={`server-sub ${powerLabels[server.id] ? "is-power" : ""}`}>{powerLabels[server.id] ?? look.sub}</span></span>
            {look.cpu != null && !powerLabels[server.id] && <span className="server-meta">{Math.round(look.cpu)}%</span>}
          </button>
          {expanded && <>
            <button className={`nav-item ${page === "overview" ? "is-selected" : ""}`} aria-current={page === "overview" ? "page" : undefined} onClick={() => props.onNavigate("overview")}>
              <Icon name="gauge" size={14}/>개요
            </button>
            <button className={`nav-item ${page === "docker" ? "is-selected" : ""}`} aria-current={page === "docker" ? "page" : undefined} onClick={() => props.onNavigate("docker")}>
              <Icon name="cube" size={14}/><span className="nav-grow">Docker</span><span className="server-meta">{dockerMeta}</span>
            </button>
          </>}
        </div>;
      })}
    </nav>
    {demoButton}
    <div className="sidebar-spacer"/>
    <div className="sidebar-footer">
      <button className="add-server" onClick={props.onAddServer}><Icon name="plus" size={14}/>서버 추가</button>
    </div>
  </aside>;
}
