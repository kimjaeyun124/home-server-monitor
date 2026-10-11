use std::{fs, path::PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, PhysicalPosition, Position, WebviewUrl, WebviewWindowBuilder,
};

const KEYRING_SERVICE: &str = "com.homeservermonitor.desktop";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerProfile {
    id: String,
    name: String,
    base_url: String,
    token_stored: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct AlertSettings {
    cpu_percent: u8,
    memory_percent: u8,
    disk_percent: u8,
    enabled: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct MenuBarSettings {
    enabled: bool,
    notify_on_disconnect: bool,
}

impl Default for MenuBarSettings {
    fn default() -> Self {
        Self { enabled: true, notify_on_disconnect: true }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
#[serde(rename_all = "camelCase")]
struct AppConfig {
    servers: Vec<ServerProfile>,
    active_server_id: Option<String>,
    refresh_interval_seconds: u8,
    alerts: AlertSettings,
    menu_bar: MenuBarSettings,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            active_server_id: None,
            refresh_interval_seconds: 2,
            alerts: AlertSettings { cpu_percent: 90, memory_percent: 90, disk_percent: 90, enabled: true },
            menu_bar: MenuBarSettings::default(),
        }
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let directory = app.path().app_config_dir().map_err(|error| format!("설정 디렉터리에 접근하지 못했습니다: {error}"))?;
    fs::create_dir_all(&directory).map_err(|error| format!("설정 디렉터리를 만들지 못했습니다: {error}"))?;
    Ok(directory.join("config.json"))
}

#[tauri::command]
fn load_app_config(app: AppHandle) -> Result<AppConfig, String> {
    let path = config_path(&app)?;
    if !path.exists() { return Ok(AppConfig::default()); }
    let bytes = fs::read(path).map_err(|error| format!("설정 파일을 읽지 못했습니다: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("설정 파일을 해석하지 못했습니다: {error}"))
}

#[tauri::command]
fn save_app_config(app: AppHandle, mut config: AppConfig) -> Result<(), String> {
    if config.servers.len() > 16 { return Err("등록 가능한 서버는 최대 16대입니다.".to_string()); }
    let mut ids = std::collections::HashSet::new();
    for server in &config.servers {
        if server.id.is_empty() || server.id.len() > 80 || !ids.insert(server.id.clone()) {
            return Err("서버 식별자가 비어 있거나 중복되었습니다.".to_string());
        }
        if server.name.trim().is_empty() || server.name.len() > 120 {
            return Err("서버 이름은 비어 있을 수 없고 120바이트를 넘을 수 없습니다.".to_string());
        }
        if server.base_url.len() > 2048 {
            return Err("서버 주소가 너무 깁니다.".to_string());
        }
        let parsed_url = url::Url::parse(&server.base_url).map_err(|_| "서버 주소 형식이 올바르지 않습니다.".to_string())?;
        if !(parsed_url.scheme() == "http" || parsed_url.scheme() == "https")
            || parsed_url.host_str().is_none()
            || !parsed_url.username().is_empty()
            || parsed_url.password().is_some()
            || parsed_url.query().is_some()
            || parsed_url.fragment().is_some()
        {
            return Err("서버 주소는 사용자 정보가 없는 HTTP 또는 HTTPS URL이어야 합니다.".to_string());
        }
    }
    if config.active_server_id.as_ref().is_some_and(|id| !ids.contains(id)) {
        return Err("선택한 서버가 설정 목록에 없습니다.".to_string());
    }
    config.refresh_interval_seconds = config.refresh_interval_seconds.clamp(1, 10);
    config.alerts.cpu_percent = config.alerts.cpu_percent.clamp(50, 100);
    config.alerts.memory_percent = config.alerts.memory_percent.clamp(50, 100);
    config.alerts.disk_percent = config.alerts.disk_percent.clamp(50, 100);

    let path = config_path(&app)?;
    let temporary = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&config).map_err(|error| format!("설정을 직렬화하지 못했습니다: {error}"))?;
    fs::write(&temporary, bytes).map_err(|error| format!("설정 임시 파일을 쓰지 못했습니다: {error}"))?;
    fs::rename(&temporary, &path).map_err(|error| format!("설정 파일을 저장하지 못했습니다: {error}"))
}

#[tauri::command]
fn store_server_credential(server_id: String, token: String) -> Result<(), String> {
    if server_id.is_empty() || server_id.len() > 80 || token.trim().len() < 32 || token.len() > 512 {
        return Err("서버 ID 또는 접근 토큰 형식이 올바르지 않습니다.".to_string());
    }
    let entry = keyring::Entry::new(KEYRING_SERVICE, &server_id).map_err(|_| "macOS Keychain 항목을 만들지 못했습니다.".to_string())?;
    entry.set_password(token.trim()).map_err(|_| "접근 토큰을 macOS Keychain에 저장하지 못했습니다.".to_string())
}

#[tauri::command]
fn read_server_credential(server_id: String) -> Result<String, String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &server_id).map_err(|_| "macOS Keychain 항목에 접근하지 못했습니다.".to_string())?;
    entry.get_password().map_err(|_| "macOS Keychain에서 접근 토큰을 읽지 못했습니다.".to_string())
}

#[tauri::command]
fn delete_server_credential(server_id: String) -> Result<(), String> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &server_id).map_err(|_| "macOS Keychain 항목에 접근하지 못했습니다.".to_string())?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("macOS Keychain에서 접근 토큰을 삭제하지 못했습니다.".to_string()),
    }
}

#[tauri::command]
fn set_tray_status(app: AppHandle, cpu_percent: Option<f64>, memory_percent: Option<f64>, connected: bool, enabled: bool) -> Result<(), String> {
    let tray = app.tray_by_id("home-server-monitor").ok_or_else(|| "메뉴 막대 아이콘을 찾지 못했습니다.".to_string())?;
    if !enabled {
        tray.set_title(None::<&str>).map_err(|error| error.to_string())?;
        return Ok(());
    }
    let percentage = |value: Option<f64>| value.filter(|number| number.is_finite()).map(|number| format!("{:.0}%", number.clamp(0.0, 100.0))).unwrap_or_else(|| "—".to_string());
    let connection = if connected { "●" } else { "○" };
    let title = format!("{connection} CPU {} RAM {}", percentage(cpu_percent), percentage(memory_percent));
    tray.set_title(Some(title)).map_err(|error| error.to_string())
}

#[tauri::command]
fn show_main_window(app: AppHandle) -> Result<(), String> {
    if let Some(popover) = app.get_webview_window("status") { let _ = popover.hide(); }
    let window = app.get_webview_window("main").ok_or_else(|| "메인 창을 찾지 못했습니다.".to_string())?;
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())
}

fn create_status_window(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let status = WebviewWindowBuilder::new(
        app,
        "status",
        WebviewUrl::App("index.html?window=status".into()),
    )
    .title("Home Server Monitor")
    .inner_size(360.0, 420.0)
    .resizable(false)
    .decorations(false)
    .transparent(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .shadow(true)
    .build()?;

    let status_for_events = status.clone();
    status.on_window_event(move |event| {
        if let tauri::WindowEvent::Focused(false) = event { let _ = status_for_events.hide(); }
    });
    Ok(())
}

fn create_tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let open = MenuItem::with_id(app, "open", "대시보드 열기", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Home Server Monitor 종료", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let icon = app.default_window_icon().ok_or("기본 앱 아이콘을 찾지 못했습니다")?.clone();

    TrayIconBuilder::with_id("home-server-monitor")
        .icon(icon)
        .tooltip("Home Server Monitor")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => { let _ = show_main_window(app.clone()); }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } = event {
                if let Some(window) = tray.app_handle().get_webview_window("status") {
                    if window.is_visible().unwrap_or(false) { let _ = window.hide(); }
                    else {
                        let scale = window.scale_factor().unwrap_or(1.0);
                        let (left, top) = match rect.position {
                            Position::Physical(point) => (point.x as f64, point.y as f64),
                            Position::Logical(point) => (point.x * scale, point.y * scale),
                        };
                        let (width, height) = match rect.size {
                            tauri::Size::Physical(size) => (size.width as f64, size.height as f64),
                            tauri::Size::Logical(size) => (size.width * scale, size.height * scale),
                        };
                        let x = (left + width / 2.0 - 180.0).max(0.0) as i32;
                        let y = (top + height) as i32;
                        let _ = window.set_position(Position::Physical(PhysicalPosition::new(x, y)));
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![
            load_app_config,
            save_app_config,
            store_server_credential,
            read_server_credential,
            delete_server_credential,
            show_main_window,
            set_tray_status,
        ])
        .setup(|app| {
            create_status_window(app.handle())?;
            create_tray(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .run(tauri::generate_context!())
        .expect("Home Server Monitor 초기화에 실패했습니다");
}
