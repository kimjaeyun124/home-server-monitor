import type { AgentSnapshot, AppConfig, ConnectionState, MenuBarItemId } from "../types";
import { MENU_BAR_ITEMS, withMenuBarDefaults } from "../types";
import { summarizeDocker } from "./docker";

const MiB = 1048576;

export interface MenuBarLabel {
  /** 메뉴 막대에 붙일 텍스트(비면 아이콘만) */
  title: string;
  /** 임계값을 넘은 값이 있는지(점 배지) */
  alert: boolean;
  /** 툴팁 */
  tooltip: string;
}

interface ItemReading { id: MenuBarItemId; text: string; named: string; over: boolean }

/** 저장된 순서를 기준으로 전체 항목을 반환합니다. 저장된 적 없는 항목은 뒤에 붙입니다. */
export function orderedItems(config: AppConfig): MenuBarItemId[] {
  const saved = withMenuBarDefaults(config.menuBar).panelOrder.filter((id, index, all) => MENU_BAR_ITEMS.some((item) => item.id === id) && all.indexOf(id) === index);
  return [...saved, ...MENU_BAR_ITEMS.map((item) => item.id).filter((id) => !saved.includes(id))];
}

export function visiblePanelItems(config: AppConfig): MenuBarItemId[] {
  const hidden = withMenuBarDefaults(config.menuBar).panelHidden;
  return orderedItems(config).filter((id) => !hidden.includes(id));
}

function readItem(id: MenuBarItemId, snapshot: AgentSnapshot, config: AppConfig): ItemReading | null {
  const system = snapshot.system;
  switch (id) {
    case "cpu": {
      const value = system.cpu.usagePercent;
      return value == null ? null : { id, text: `${Math.round(value)}%`, named: `CPU ${Math.round(value)}%`, over: value >= config.alerts.cpuPercent };
    }
    case "temp": {
      const value = system.cpu.temperatureCelsius;
      return value == null ? null : { id, text: `${Math.round(value)}°`, named: `온도 ${Math.round(value)}°`, over: value >= 80 };
    }
    case "memory": {
      const value = system.memory.usagePercent;
      return value == null ? null : { id, text: `${Math.round(value)}%`, named: `메모리 ${Math.round(value)}%`, over: value >= config.alerts.memoryPercent };
    }
    case "network": {
      const rates = system.networks.map((item) => item.receiveBytesPerSecond).filter((value): value is number => value != null);
      if (!rates.length) return null;
      const mb = rates.reduce((sum, value) => sum + value, 0) / MiB;
      return { id, text: `↓${mb.toFixed(1)}`, named: `↓ ${mb.toFixed(1)}`, over: false };
    }
    case "disk": {
      const values = system.disks.map((item) => item.usagePercent).filter((value): value is number => value != null);
      if (!values.length) return null;
      const value = Math.max(...values);
      return { id, text: `${Math.round(value)}%`, named: `디스크 ${Math.round(value)}%`, over: value >= config.alerts.diskPercent };
    }
    case "docker": {
      if (!snapshot.docker.available) return null;
      const problem = summarizeDocker(snapshot).problem;
      return problem ? { id, text: `⚠ ${problem}`, named: `Docker ${problem}`, over: true } : null;
    }
  }
}

/** 설정(항목·이름·배지)에 따라 메뉴 막대 라벨을 만듭니다. 연결이 끊기면 오래된 값을 숨깁니다. */
export function buildMenuBarLabel(config: AppConfig, snapshot: AgentSnapshot | null, state: ConnectionState, serverName: string): MenuBarLabel {
  const prefs = withMenuBarDefaults(config.menuBar);
  if (state === "disconnected") return { title: "", alert: false, tooltip: `${serverName} · 연결 끊김` };
  if (!snapshot) return { title: "", alert: false, tooltip: `${serverName} · 연결 중` };
  const chosen = orderedItems(config).filter((id) => prefs.labelItems.includes(id)).slice(0, 3);
  const readings = chosen.map((id) => readItem(id, snapshot, config)).filter((reading): reading is ItemReading => reading != null);
  const over = readings.filter((reading) => reading.over);
  const shown = prefs.showBadge && over.length ? over : readings;
  const title = shown.map((reading) => prefs.showNames ? reading.named : reading.text).join(" · ");
  const summary = (["cpu", "memory"] as MenuBarItemId[]).map((id) => readItem(id, snapshot, config)).filter(Boolean).map((reading) => reading!.named).join(" · ");
  return { title, alert: prefs.showBadge && over.length > 0, tooltip: `${serverName}${summary ? ` · ${summary}` : ""}` };
}
