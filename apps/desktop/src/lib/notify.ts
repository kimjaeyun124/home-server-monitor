import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";

export const isDesktop = () => "__TAURI_INTERNALS__" in window;

export async function notifyDesktop(title: string, body: string) {
  if (!isDesktop()) return;
  try {
    let granted = await isPermissionGranted();
    if (!granted) granted = (await requestPermission()) === "granted";
    if (granted) sendNotification({ title, body });
  } catch { /* 알림 권한이 없거나 거부된 경우입니다. */ }
}
