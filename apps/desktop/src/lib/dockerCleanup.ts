import { invoke } from "@tauri-apps/api/core";
import { isDesktop } from "./notify";

/** Docker 정리: 서버에 SSH로 접속해 컨테이너 · 이미지 · 볼륨을 읽고 지웁니다. 접속 대상은 백엔드가 저장된 설정에서 읽습니다. */

export interface CleanupContainer {
  id: string;
  name: string;
  image: string;
  /** running · exited · created · restarting · paused · dead */
  state: string;
  /** `Up 3 hours`, `Exited (0) 2 days ago` 같은 Docker의 상태 문구 */
  status: string;
  running: boolean;
}

export interface CleanupImage {
  id: string;
  shortId: string;
  repository: string;
  tag: string;
  /** 이름이 없는 이미지(`<none>:<none>`) */
  dangling: boolean;
  size: string;
  sizeBytes: number | null;
  created: string;
  /** 이 이미지를 쓰는 컨테이너 이름(중지된 컨테이너 포함) */
  usedBy: string[];
}

export interface CleanupVolume {
  name: string;
  driver: string;
  /** 어떤 컨테이너도 쓰지 않음 */
  unused: boolean;
  /** 이름이 64자리 16진수인 익명 볼륨 */
  anonymous: boolean;
  size: string | null;
  sizeBytes: number | null;
  /** 이 볼륨을 마운트한 컨테이너 이름(중지된 컨테이너 포함) */
  usedBy: string[];
}

export interface CleanupInventory {
  containers: CleanupContainer[];
  images: CleanupImage[];
  volumes: CleanupVolume[];
  /** 볼륨 크기를 읽었는지 */
  sizesKnown: boolean;
}

export type CleanupKind = "container" | "image" | "volume";

export interface RemoveOutcome { id: string; ok: boolean; message: string }

const message = (error: unknown, fallback: string) => typeof error === "string" ? error : error instanceof Error ? error.message : fallback;

export async function fetchCleanupInventory(serverId: string): Promise<CleanupInventory> {
  if (!isDesktop()) throw new Error("Docker 정리는 데스크톱 앱에서만 사용할 수 있습니다.");
  try { return await invoke<CleanupInventory>("docker_cleanup_inventory", { serverId }); }
  catch (error) { throw new Error(message(error, "서버의 Docker 목록을 가져오지 못했습니다.")); }
}

export interface RemoveOptions { force?: boolean; withVolumes?: boolean }

export async function removeCleanupItems(serverId: string, kind: CleanupKind, ids: string[], options: RemoveOptions = {}): Promise<RemoveOutcome[]> {
  if (!isDesktop()) throw new Error("Docker 정리는 데스크톱 앱에서만 사용할 수 있습니다.");
  try { return await invoke<RemoveOutcome[]>("docker_cleanup_remove", { serverId, request: { kind, ids, force: options.force === true, withVolumes: options.withVolumes === true } }); }
  catch (error) { throw new Error(message(error, "지우지 못했습니다.")); }
}

// ── 화면에서 쓰는 계산 ──────────────────────────────────────────────────────

/** Docker가 쓰는 10진 단위(kB · MB · GB)로 크기를 보여 줍니다. */
export function formatBytes(bytes: number | null | undefined): string {
  if (bytes == null || !Number.isFinite(bytes)) return "—";
  if (bytes < 1000) return `${Math.round(bytes)} B`;
  const units = ["kB", "MB", "GB", "TB"];
  let value = bytes / 1000;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) { value /= 1000; unit += 1; }
  return `${value >= 100 || Number.isInteger(value) ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

export const imageName = (image: CleanupImage): string => image.dangling ? "이름 없는 이미지" : image.tag === "<none>" ? image.repository : `${image.repository}:${image.tag}`;

export interface CleanupSelection { container: Set<string>; image: Set<string>; volume: Set<string> }
export const emptySelection = (): CleanupSelection => ({ container: new Set(), image: new Set(), volume: new Set() });
export const selectionCount = (selection: CleanupSelection): number => selection.container.size + selection.image.size + selection.volume.size;

/** 지우려고 고른 컨테이너의 이름 */
export const removingNames = (inventory: CleanupInventory, selection: CleanupSelection): Set<string> =>
  new Set(inventory.containers.filter((item) => selection.container.has(item.id)).map((item) => item.name));

/**
 * 이미지를 지우지 못하게 막는 컨테이너. 고른 컨테이너는 이미지보다 먼저 지워지므로 빼고,
 * 남는 컨테이너(실행 중이든 중지됐든)가 있으면 Docker가 거절합니다. 비어 있으면 지울 수 있습니다.
 */
export const imageBlockers = (image: CleanupImage, removing: ReadonlySet<string>): string[] => image.usedBy.filter((name) => !removing.has(name));

/** 볼륨을 지우지 못하게 막는 컨테이너. 쓰는 컨테이너를 알 수 없는데 사용 중이면(`unused`가 아니면) 알 수 없다고 봅니다. */
export const volumeBlockers = (volume: CleanupVolume, removing: ReadonlySet<string>): string[] => {
  if (volume.unused) return [];
  return volume.usedBy.length === 0 ? ["알 수 없는 컨테이너"] : volume.usedBy.filter((name) => !removing.has(name));
};

/** 지금 고른 컨테이너 기준으로 지울 수 있는 이미지 · 볼륨만 남깁니다(컨테이너 선택을 바꾸거나 목록이 바뀐 뒤에 부릅니다). */
export function pruneSelection(inventory: CleanupInventory, selection: CleanupSelection): CleanupSelection {
  const containers = new Set(inventory.containers.filter((item) => selection.container.has(item.id)).map((item) => item.id));
  const removing = removingNames(inventory, { ...selection, container: containers });
  return {
    container: containers,
    image: new Set(inventory.images.filter((item) => selection.image.has(item.id) && imageBlockers(item, removing).length === 0).map((item) => item.id)),
    volume: new Set(inventory.volumes.filter((item) => selection.volume.has(item.name) && volumeBlockers(item, removing).length === 0).map((item) => item.name)),
  };
}

/**
 * 선택하기 쉬운 "정리 후보": 중지된 컨테이너 · 지울 수 있는 이미지 · 지울 수 있는 볼륨.
 * 이미지와 볼륨은 이미 고른 컨테이너를 지운 뒤에 남는 쓰는 곳이 없으면 후보가 됩니다(한 번에 컨테이너와 그 이미지까지 정리할 수 있게).
 */
export function suggestedIds(inventory: CleanupInventory, kind: CleanupKind, selection: CleanupSelection = emptySelection()): string[] {
  const removing = removingNames(inventory, selection);
  switch (kind) {
    case "container": return inventory.containers.filter((item) => !item.running).map((item) => item.id);
    case "image": return inventory.images.filter((item) => imageBlockers(item, removing).length === 0).map((item) => item.id);
    case "volume": return inventory.volumes.filter((item) => volumeBlockers(item, removing).length === 0).map((item) => item.name);
  }
}

/** 지우기 전에 사용자에게 보여 주는 요약과, 어떤 확인이 필요한지 */
export interface CleanupPlan {
  containers: CleanupContainer[];
  runningContainers: CleanupContainer[];
  images: CleanupImage[];
  volumes: CleanupVolume[];
  /** 지우면 확보되는 대략적인 공간(이미지와 볼륨 크기의 합 — 겹치는 이미지 층은 중복 계산될 수 있어 "최대 약"으로 보여 줍니다) */
  reclaimBytes: number;
  /** 실행 중인 컨테이너를 강제로 지우거나 볼륨(데이터)을 지우면 이름을 직접 입력해야 합니다. */
  needsTyping: boolean;
}

export function buildPlan(inventory: CleanupInventory, selection: CleanupSelection): CleanupPlan {
  const safe = pruneSelection(inventory, selection);
  const containers = inventory.containers.filter((item) => safe.container.has(item.id));
  const images = inventory.images.filter((item) => safe.image.has(item.id));
  const volumes = inventory.volumes.filter((item) => safe.volume.has(item.name));
  const runningContainers = containers.filter((item) => item.running);
  const reclaimBytes = images.reduce((sum, item) => sum + (item.sizeBytes ?? 0), 0) + volumes.reduce((sum, item) => sum + (item.sizeBytes ?? 0), 0);
  return { containers, runningContainers, images, volumes, reclaimBytes, needsTyping: runningContainers.length > 0 || volumes.length > 0 };
}

/** 사용자가 직접 입력해야 하는 확인 문구 */
export const CONFIRM_WORD = "삭제";
export const confirmReady = (typed: string): boolean => typed.trim() === CONFIRM_WORD;
