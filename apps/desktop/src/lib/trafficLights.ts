import { invoke } from "@tauri-apps/api/core";
import { isDesktop } from "./notify";

/** 네이티브 신호등(닫기·최소화·확대 단추)이 차지하는 영역. 창 왼쪽 위 기준 pt입니다. */
export interface TrafficLights { left: number; right: number; centerY: number }

/** 디자인에서 빨간 단추 중심이 놓인 자리를 14pt 단추의 왼쪽 가장자리로 환산한 값(펼침: 중심 27, 접힘: 중심 13). */
export const LIGHTS_LEFT = { expanded: 20, rail: 6 } as const;
/** 툴바(52pt) 세로 중심. 메인 창 신호등과 툴바 컨트롤이 같은 줄에 놓입니다. */
export const LIGHTS_CENTER_Y = 26.5;
/** 설정 창(디자인: 빨간 단추 중심 x=20, y=20). */
export const SETTINGS_LIGHTS = { left: 13, centerY: 20 } as const;

const RAIL_MIN_WIDTH = 65;
const RAIL_LIGHTS_GAP = 6;
const RAIL_WIDTH_KEY = "hsm.railWidth";

/** 신호등을 `left`(첫 단추의 왼쪽 가장자리), `centerY`로 옮기고 실제 영역을 돌려줍니다. 데스크톱 앱이 아니면 null. */
export async function placeTrafficLights(left: number, centerY: number): Promise<TrafficLights | null> {
  if (!isDesktop()) return null;
  try { return await invoke<TrafficLights>("place_traffic_lights", { left, centerY }); }
  catch { return null; }
}

/** 접힌 레일이 신호등을 담도록 폭을 정합니다. 디자인(12pt 단추)은 65pt, macOS 26의 14pt 단추는 그보다 넓어야 합니다. */
export function railWidthFor(lights: TrafficLights): number {
  return Math.max(RAIL_MIN_WIDTH, Math.ceil(LIGHTS_LEFT.rail + (lights.right - lights.left) + RAIL_LIGHTS_GAP));
}

export function applyRailWidth(width: number) {
  document.documentElement.style.setProperty("--rail-width", `${width}px`);
  try { window.localStorage.setItem(RAIL_WIDTH_KEY, String(width)); } catch { /* 저장소를 못 써도 다음 실행에서 다시 측정합니다 */ }
}

/** 지난 실행에서 잰 레일 폭을 첫 화면부터 적용해, 측정 결과가 오기 전에 레일이 한 번 늘어나 보이는 일을 막습니다. */
export function restoreRailWidth() {
  try {
    const cached = Number(window.localStorage.getItem(RAIL_WIDTH_KEY));
    if (Number.isFinite(cached) && cached >= RAIL_MIN_WIDTH && cached <= 120) document.documentElement.style.setProperty("--rail-width", `${cached}px`);
  } catch { /* 첫 실행과 같게 기본값을 씁니다 */ }
}
