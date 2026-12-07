import type { ReactNode } from "react";

interface IconDef { w: number; h?: number; vb?: [number, number]; sw: number; round?: boolean; fill?: boolean; body: ReactNode }

/* Claude Design 캔버스에서 쓰는 아이콘을 그대로 옮겼습니다(좌표·선 굵기 동일). */
const ICONS: Record<string, IconDef> = {
  sidebar: { w: 16, vb: [16, 16], sw: 1.3, body: <><rect x="1.5" y="2.5" width="13" height="11" rx="2.5"/><line x1="6" y1="2.5" x2="6" y2="13.5"/></> },
  "sidebar-expand": { w: 17, vb: [16, 16], sw: 1.3, body: <><rect x="1.5" y="2.5" width="13" height="11" rx="2.5"/><line x1="6" y1="2.5" x2="6" y2="13.5"/><polyline points="8.5,6 10.5,8 8.5,10"/></> },
  "chevron-down": { w: 10, vb: [10, 10], sw: 1.4, body: <polyline points="2,3.5 5,6.5 8,3.5"/> },
  "chevron-right": { w: 10, vb: [10, 10], sw: 1.4, body: <polyline points="3.5,2 6.5,5 3.5,8"/> },
  "chevron-small": { w: 10, vb: [10, 10], sw: 1.4, body: <polyline points="2,3.5 5,6.5 8,3.5"/> },
  gauge: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <><path d="M2.5 12 A5.5 5.5 0 1 1 13.5 12"/><line x1="8" y1="11.5" x2="10.6" y2="6.8"/></> },
  cube: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <><path d="M8 1.8 L14 5 V11 L8 14.2 L2 11 V5 Z"/><polyline points="2,5 8,8.2 14,5"/><line x1="8" y1="8.2" x2="8" y2="14.2"/></> },
  plus: { w: 14, vb: [16, 16], sw: 1.5, body: <><line x1="8" y1="3" x2="8" y2="13"/><line x1="3" y1="8" x2="13" y2="8"/></> },
  gear: { w: 15, vb: [20, 20], sw: 1.4, body: <><circle cx="10" cy="10" r="2.8"/><path d="M10 2.5v2.2M10 15.3v2.2M2.5 10h2.2M15.3 10h2.2M4.7 4.7l1.6 1.6M13.7 13.7l1.6 1.6M4.7 15.3l1.6-1.6M13.7 6.3l1.6-1.6"/></> },
  pause: { w: 14, vb: [16, 16], sw: 1.8, body: <><line x1="5.5" y1="3" x2="5.5" y2="13"/><line x1="10.5" y1="3" x2="10.5" y2="13"/></> },
  play: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <path d="M5 3.2 L13 8 L5 12.8 Z"/> },
  stop: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <rect x="4" y="4" width="8" height="8" rx="1.6"/> },
  restart: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <><path d="M13.2 8 A5.2 5.2 0 1 1 11.6 4.3"/><polyline points="12.2,1.6 12.2,4.7 9.1,4.7"/></> },
  search: { w: 13, vb: [16, 16], sw: 1.6, round: true, body: <><circle cx="7" cy="7" r="4.5"/><line x1="10.5" y1="10.5" x2="14" y2="14"/></> },
  back: { w: 12, vb: [12, 12], sw: 1.6, round: true, body: <polyline points="7.5,2 3.5,6 7.5,10"/> },
  "row-chevron": { w: 8, h: 12, vb: [8, 12], sw: 1.5, body: <polyline points="2,2 6,6 2,10"/> },
  trash: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <><line x1="2.5" y1="4.5" x2="13.5" y2="4.5"/><path d="M6 4.5V3.2A1.2 1.2 0 0 1 7.2 2h1.6A1.2 1.2 0 0 1 10 3.2V4.5"/><path d="M4 4.5l.6 8.4a1.3 1.3 0 0 0 1.3 1.1h4.2a1.3 1.3 0 0 0 1.3-1.1l.6-8.4"/><line x1="6.7" y1="7.2" x2="6.9" y2="11.6"/><line x1="9.3" y1="7.2" x2="9.1" y2="11.6"/></> },
  logs: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <><path d="M4 1.8 H9.8 L13 5 V13.2 A1 1 0 0 1 12 14.2 H4 A1 1 0 0 1 3 13.2 V2.8 A1 1 0 0 1 4 1.8 Z"/><polyline points="9.6,1.8 9.6,5.2 13,5.2"/><line x1="5.5" y1="8.4" x2="10.5" y2="8.4"/><line x1="5.5" y1="11" x2="10.5" y2="11"/></> },
  copy: { w: 12, vb: [16, 16], sw: 1.4, body: <><rect x="5" y="5" width="9" height="9" rx="1.5"/><path d="M11 3.5 V3 A1 1 0 0 0 10 2 H3 A1 1 0 0 0 2 3 V10 A1 1 0 0 0 3 11 H3.5"/></> },
  info: { w: 14, vb: [16, 16], sw: 1.4, body: <><circle cx="8" cy="8" r="6.2"/><line x1="8" y1="7.2" x2="8" y2="11.2"/><line x1="8" y1="4.8" x2="8" y2="5"/></> },
  warning: { w: 16, vb: [16, 16], sw: 1.5, round: true, body: <><path d="M8 1.8 L15 14 H1 Z"/><line x1="8" y1="6.2" x2="8" y2="9.6"/><line x1="8" y1="11.6" x2="8" y2="11.8"/></> },
  spinner: { w: 14, vb: [16, 16], sw: 1.6, round: true, body: <path d="M8 2 A6 6 0 1 1 2.8 5"/> },
  check: { w: 14, vb: [16, 16], sw: 1.8, round: true, body: <polyline points="3,8.5 6.5,12 13,4.5"/> },
  pulse: { w: 16, h: 14, vb: [16, 14], sw: 1.5, round: true, body: <polyline points="1,9 4,9 6,3 9,12 11,6 15,6"/> },
  more: { w: 14, vb: [16, 16], sw: 0, fill: true, body: <><circle cx="3.5" cy="8" r="1.4"/><circle cx="8" cy="8" r="1.4"/><circle cx="12.5" cy="8" r="1.4"/></> },
  close: { w: 8, vb: [8, 8], sw: 1.4, round: true, body: <><line x1="1" y1="1" x2="7" y2="7"/><line x1="7" y1="1" x2="1" y2="7"/></> },
  "tab-general": { w: 20, vb: [20, 20], sw: 1.4, body: <><circle cx="10" cy="10" r="2.8"/><path d="M10 2.5v2.2M10 15.3v2.2M2.5 10h2.2M15.3 10h2.2M4.7 4.7l1.6 1.6M13.7 13.7l1.6 1.6M4.7 15.3l1.6-1.6M13.7 6.3l1.6-1.6"/></> },
  "tab-server": { w: 20, vb: [20, 20], sw: 1.4, body: <><rect x="3" y="3.5" width="14" height="5" rx="1.5"/><rect x="3" y="11.5" width="14" height="5" rx="1.5"/></> },
  "tab-menubar": { w: 20, vb: [20, 20], sw: 1.4, body: <><rect x="2.5" y="3.5" width="15" height="13" rx="2.5"/><line x1="2.5" y1="7" x2="17.5" y2="7"/></> },
  cloud: { w: 20, vb: [24, 24], sw: 1.6, round: true, body: <path d="M5.5 17a4 4 0 0 1 .1-8 6 6 0 0 1 11.5 1.2A3.5 3.5 0 1 1 18 17Z"/> },
  external: { w: 12, vb: [16, 16], sw: 1.5, round: true, body: <><line x1="4.5" y1="11.5" x2="11.5" y2="4.5"/><polyline points="5.5,4.5 11.5,4.5 11.5,10.5"/></> },
  terminal: { w: 16, vb: [16, 16], sw: 1.4, round: true, body: <><rect x="1.5" y="2.5" width="13" height="11" rx="2.5"/><polyline points="4.5,6.5 6.5,8 4.5,9.5"/><line x1="8" y1="10" x2="11" y2="10"/></> },
  detach: { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <><path d="M7 2.5 H3.5 A1.5 1.5 0 0 0 2 4 V12.5 A1.5 1.5 0 0 0 3.5 14 H12 A1.5 1.5 0 0 0 13.5 12.5 V9"/><polyline points="10,2 14,2 14,6"/><line x1="14" y1="2" x2="8.5" y2="7.5"/></> },
  "dock-return": { w: 14, vb: [16, 16], sw: 1.4, round: true, body: <><rect x="2" y="2.5" width="12" height="11" rx="2"/><line x1="2" y1="9.5" x2="14" y2="9.5"/><polyline points="6.5,5 8,6.5 9.5,5"/></> },
  collapse: { w: 12, vb: [12, 12], sw: 1.5, round: true, body: <polyline points="2.5,4.5 6,8 9.5,4.5"/> },
  power: { w: 16, vb: [16, 16], sw: 1.3, round: true, body: <><path d="M10.8 3.6 A5.5 5.5 0 1 1 5.2 3.6"/><line x1="8" y1="1.6" x2="8" y2="7"/></> },
  "tab-terminal": { w: 20, vb: [20, 20], sw: 1.4, round: true, body: <><rect x="2.5" y="3.5" width="15" height="13" rx="2.5"/><polyline points="6,8 8.5,10 6,12"/><line x1="10" y1="12.5" x2="14" y2="12.5"/></> },
  "tab-alert": { w: 20, vb: [20, 20], sw: 1.4, round: true, body: <><path d="M5 14.5 V9 a5 5 0 0 1 10 0 v5.5 l1.3 1.5 H3.7 Z"/><path d="M8.3 17.5 a1.9 1.9 0 0 0 3.4 0"/></> },
};

export type IconName = keyof typeof ICONS;

export function Icon({ name, size, className }: { name: IconName; size?: number; className?: string }) {
  const def = ICONS[name];
  const [vw, vh] = def.vb ?? [def.w, def.h ?? def.w];
  const width = size ?? def.w;
  const height = size ? size * (vh / vw) : def.h ?? def.w * (vh / vw);
  return <svg className={className} width={width} height={height} viewBox={`0 0 ${vw} ${vh}`} fill={def.fill ? "currentColor" : "none"} stroke={def.fill ? "none" : "currentColor"} strokeWidth={def.sw} strokeLinecap={def.round || name === "close" ? "round" : undefined} strokeLinejoin={def.round ? "round" : undefined} aria-hidden="true">{def.body}</svg>;
}

export function ServerGlyph({ size = 44 }: { size?: number }) {
  return <svg width={size} height={size} viewBox="0 0 44 44" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true"><rect x="7" y="8" width="30" height="11" rx="3"/><rect x="7" y="25" width="30" height="11" rx="3"/><line x1="12" y1="13.5" x2="12.1" y2="13.5" strokeWidth="2.4" strokeLinecap="round"/><line x1="12" y1="30.5" x2="12.1" y2="30.5" strokeWidth="2.4" strokeLinecap="round"/></svg>;
}

export function CubeGlyph({ size = 40, alert = false }: { size?: number; alert?: boolean }) {
  return <svg width={size} height={size} viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1" strokeLinejoin="round" aria-hidden="true">
    <path d="M8 1.8 L14 5 V11 L8 14.2 L2 11 V5 Z"/>
    {alert ? <><line x1="8" y1="5.5" x2="8" y2="8.8"/><line x1="8" y1="10.6" x2="8" y2="10.8" strokeWidth="1.4" strokeLinecap="round"/></> : <><polyline points="2,5 8,8.2 14,5"/><line x1="8" y1="8.2" x2="8" y2="14.2"/></>}
  </svg>;
}
