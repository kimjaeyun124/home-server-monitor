import { invoke } from "@tauri-apps/api/core";
import type { AppConfig, ServerProfile } from "./types";

const isDesktop = () => "__TAURI_INTERNALS__" in window;

export const openCloudflareMonitor = (profile: ServerProfile) => invoke<void>("open_cloudflare_monitor", { profile });

export async function loadConfig(): Promise<AppConfig> {
  if (!isDesktop()) return { servers: [], activeServerId: null, refreshIntervalSeconds: 2, alerts: { cpuPercent: 90, memoryPercent: 90, diskPercent: 90, enabled: true }, menuBar: { enabled: true, notifyOnDisconnect: true } };
  return invoke<AppConfig>("load_app_config");
}

export async function persistConfig(config: AppConfig): Promise<void> {
  if (!isDesktop()) throw new Error("설정 저장은 Home Server Monitor 데스크톱 앱에서 사용할 수 있습니다.");
  await invoke("save_app_config", { config });
}

export async function storeServerCredential(serverId: string, token: string): Promise<void> {
  if (!isDesktop()) throw new Error("접근 토큰을 안전하게 저장하려면 데스크톱 앱을 실행해 주세요.");
  await invoke("store_server_credential", { serverId, token });
}

export async function readServerCredential(serverId: string): Promise<string> {
  if (!isDesktop()) throw new Error("Keychain 접근은 데스크톱 앱에서만 가능합니다.");
  return invoke<string>("read_server_credential", { serverId });
}

export async function deleteServerCredential(serverId: string): Promise<void> {
  if (!isDesktop()) return;
  await invoke("delete_server_credential", { serverId });
}

export async function saveServer(profile: ServerProfile, token: string, config: AppConfig): Promise<void> {
  await storeServerCredential(profile.id, token);
  try {
    await persistConfig({ ...config, servers: [...config.servers.filter((server) => server.id !== profile.id), profile], activeServerId: profile.id });
  } catch (error) {
    await deleteServerCredential(profile.id).catch(() => undefined);
    throw error;
  }
}
