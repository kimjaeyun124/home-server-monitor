use std::{fs, path::PathBuf};

mod chrome;
mod diagnostics;
mod docker_cleanup;
mod docker_console;
mod docker_ports;
mod external;
mod links;
mod power;
mod ssh;
mod terminal;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tauri::{
    image::Image,
    menu::{Menu, MenuItem, MenuItemKind, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Position, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

const KEYRING_SERVICE: &str = "com.homeservermonitor.desktop";
const TRAY_ID: &str = "home-server-monitor";
const STATUS_WIDTH: f64 = 320.0;

// 신호등 첫 배치(창 라벨, 첫 단추 왼쪽 가장자리, 세로 중심 · pt). 프런트엔드 `src/lib/trafficLights.ts`의 펼친 사이드바 · 설정 창 값과 같게 유지합니다.
const INITIAL_TRAFFIC_LIGHTS: [(&str, f64, f64); 2] = [("main", 20.0, 26.5), ("settings", 13.0, 20.0)];

// 메뉴 막대 아이콘(템플릿 이미지): 디자인의 파형 글리프. 64×72 RGBA, 시스템이 밝기에 맞춰 색을 입힙니다.
const TRAY_WIDTH: u32 = 64;
const TRAY_HEIGHT: u32 = 72;
const TRAY_PULSE: &[u8] = include_bytes!("../icons/tray/pulse.rgba");
const TRAY_ALERT: &[u8] = include_bytes!("../icons/tray/pulse-alert.rgba");
const TRAY_OFFLINE: &[u8] = include_bytes!("../icons/tray/pulse-offline.rgba");

/// 프런트엔드가 추가한 필드(서버별 갱신 주기, 메뉴 막대 항목 등)는 `extra`로 받아 그대로 다시 저장합니다.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerProfile {
    id: String,
    name: String,
    base_url: String,
    token_stored: bool,
    #[serde(flatten)]
    extra: Map<String, Value>,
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Default for MenuBarSettings {
    fn default() -> Self {
        Self { enabled: true, notify_on_disconnect: true, extra: Map::new() }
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
    #[serde(flatten)]
    extra: Map<String, Value>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            active_server_id: None,
            refresh_interval_seconds: 2,
            alerts: AlertSettings { cpu_percent: 90, memory_percent: 90, disk_percent: 90, enabled: true },
            menu_bar: MenuBarSettings::default(),
            extra: Map::new(),
        }
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    let directory = app.path().app_config_dir().map_err(|error| format!("설정 디렉터리에 접근하지 못했습니다: {error}"))?;
    fs::create_dir_all(&directory).map_err(|error| format!("설정 디렉터리를 만들지 못했습니다: {error}"))?;
    Ok(directory.join("config.json"))
}

/// 저장된 설정을 읽습니다. 터미널 · 전원 제어는 접속 대상과 명령을 프런트엔드가 아니라 여기서 읽습니다.
fn read_config(app: &AppHandle) -> Result<AppConfig, String> {
    let path = config_path(app)?;
    if !path.exists() { return Ok(AppConfig::default()); }
    let bytes = fs::read(path).map_err(|error| format!("설정 파일을 읽지 못했습니다: {error}"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("설정 파일을 해석하지 못했습니다: {error}"))
}

#[tauri::command]
fn load_app_config(app: AppHandle) -> Result<AppConfig, String> { read_config(&app) }

#[tauri::command]
fn save_app_config(app: AppHandle, mut config: AppConfig) -> Result<(), String> {
    if config.servers.len() > 16 { return Err("등록 가능한 서버는 최대 16대입니다.".to_string()); }
    let mut ids = std::collections::HashSet::new();
    let mut local_tunnel_ports = std::collections::HashSet::new();
    for server in &mut config.servers {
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
        ssh::validate_profile_fields(server)?;
        if let Some(port) = ssh::tunnel_local_port(server)? && !local_tunnel_ports.insert(port) {
            return Err("Cloudflare Tunnel의 Mac 로컬 포트는 서버마다 달라야 합니다.".into());
        }
        links::validate_profile_fields(server)?;
        // 서버별 갱신 주기도 앱 기본값과 같은 범위(1–10초)로 제한합니다.
        if let Some(seconds) = server.extra.get("refreshIntervalSeconds").and_then(Value::as_f64) {
            server.extra.insert("refreshIntervalSeconds".to_string(), Value::from(seconds.round().clamp(1.0, 10.0) as u64));
        }
    }
    if config.active_server_id.as_ref().is_some_and(|id| !ids.contains(id)) {
        return Err("선택한 서버가 설정 목록에 없습니다.".to_string());
    }
    if let Some(choice) = config.extra.get("terminal").and_then(|terminal| terminal.get("app")).and_then(Value::as_str) && !external::is_valid_choice(choice) {
        return Err("터미널 프로그램은 앱 안의 패널, Terminal, Ghostty 중에서 골라야 합니다.".to_string());
    }
    for key in ["rebootCommand", "shutdownCommand"] {
        if let Some(command) = config.menu_bar.extra.get(key).and_then(Value::as_str).map(str::trim).filter(|command| !command.is_empty()) && !ssh::valid_power_command(command) {
            return Err("전원 명령에는 영문, 숫자와 / . = + - 만 쓸 수 있고, 재시동 · 종료 명령어(reboot, poweroff, shutdown…)가 들어 있어야 합니다.".to_string());
        }
    }
    config.refresh_interval_seconds = config.refresh_interval_seconds.clamp(1, 10);
    config.alerts.cpu_percent = config.alerts.cpu_percent.clamp(50, 100);
    config.alerts.memory_percent = config.alerts.memory_percent.clamp(50, 100);
    config.alerts.disk_percent = config.alerts.disk_percent.clamp(50, 100);

    let path = config_path(&app)?;
    let temporary = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(&config).map_err(|error| format!("설정을 직렬화하지 못했습니다: {error}"))?;
    fs::write(&temporary, bytes).map_err(|error| format!("설정 임시 파일을 쓰지 못했습니다: {error}"))?;
    fs::rename(&temporary, &path).map_err(|error| format!("설정 파일을 저장하지 못했습니다: {error}"))?;
    // 삭제된 서버의 터미널 세션은 함께 끝냅니다.
    app.state::<terminal::Terminals>().close_missing_servers(&app, &ids.into_iter().collect::<Vec<_>>());
    // 메인 창 · 설정 창 · 메뉴 막대 패널이 같은 설정을 보도록 알립니다.
    let _ = app.emit("config-changed", ());
    Ok(())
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

/// 메뉴 막대 라벨(텍스트)과 아이콘 상태를 갱신합니다.
/// - `title`: 고른 값을 이어 붙인 텍스트. 비어 있으면 아이콘만 표시합니다.
/// - `alert`: 임계값을 넘었을 때 점 배지가 붙은 아이콘을 씁니다.
/// - `offline`: 연결이 끊기면 사선 아이콘으로 바꾸고 값을 숨깁니다.
/// - `show_icon`: 값이 있을 때 아이콘을 함께 보일지 여부.
#[tauri::command]
fn set_tray_status(app: AppHandle, title: String, alert: bool, offline: bool, tooltip: String, enabled: bool, show_icon: bool) -> Result<(), String> {
    let tray = app.tray_by_id(TRAY_ID).ok_or_else(|| "메뉴 막대 아이콘을 찾지 못했습니다.".to_string())?;
    tray.set_tooltip(Some(tooltip.as_str())).map_err(|error| error.to_string())?;
    let label = if enabled && !offline && !title.trim().is_empty() { Some(title.trim().to_string()) } else { None };
    tray.set_title(label.as_deref()).map_err(|error| error.to_string())?;
    let bytes = if offline { TRAY_OFFLINE } else if alert && enabled { TRAY_ALERT } else { TRAY_PULSE };
    let icon = if label.is_some() && !show_icon { None } else { Some(Image::new(bytes, TRAY_WIDTH, TRAY_HEIGHT)) };
    tray.set_icon_with_as_template(icon, true).map_err(|error| error.to_string())
}

fn show_main(app: &AppHandle) -> Result<(), String> {
    if let Some(popover) = app.get_webview_window("status") { let _ = popover.hide(); }
    let window = app.get_webview_window("main").ok_or_else(|| "메인 창을 찾지 못했습니다.".to_string())?;
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())
}

fn show_settings(app: &AppHandle) -> Result<(), String> {
    if let Some(popover) = app.get_webview_window("status") { let _ = popover.hide(); }
    let window = app.get_webview_window("settings").ok_or_else(|| "설정 창을 찾지 못했습니다.".to_string())?;
    window.show().map_err(|error| error.to_string())?;
    window.set_focus().map_err(|error| error.to_string())
}

#[tauri::command]
fn show_main_window(app: AppHandle) -> Result<(), String> { show_main(&app) }

#[tauri::command]
fn show_settings_window(app: AppHandle) -> Result<(), String> { show_settings(&app) }

#[tauri::command]
fn quit_app(app: AppHandle) { app.exit(0); }

/// 호출한 창을 닫습니다(메인 · 설정 창은 닫는 대신 숨기고, 분리한 터미널 창은 세션을 패널로 돌려보내고 사라집니다).
#[tauri::command]
fn close_window(window: tauri::Window) { let _ = window.close(); }

/// ⌘W: 메인 창과 분리한 터미널 창은 화면이 먼저 판단합니다(터미널 탭이 있으면 그 탭을 닫음). 그 밖의 창은 바로 닫습니다.
fn close_focused_window(app: &AppHandle) {
    let Some(window) = app.webview_windows().into_values().find(|window| window.is_focused().unwrap_or(false)) else { return };
    let label = window.label().to_string();
    if label == "main" || label.starts_with("term-") { let _ = app.emit_to(label, "close-request", ()); }
    else { let _ = window.close(); }
}

/// 신호등(닫기·최소화·확대 단추)을 첫 단추의 왼쪽 가장자리 `left`, 세로 중심 `center_y`(pt, 창 왼쪽 위 기준)로 옮기고
/// 단추가 차지하는 영역을 돌려줍니다. 프런트엔드는 이 값으로 접힌 레일 폭을 맞춥니다.
#[tauri::command]
fn place_traffic_lights(window: tauri::Window, left: f64, center_y: f64) -> Result<chrome::Lights, String> {
    chrome::place(native_window(&window)?, left, center_y)
}

#[cfg(target_os = "macos")]
fn native_window(window: &tauri::Window) -> Result<*mut std::ffi::c_void, String> {
    window.ns_window().map_err(|error| error.to_string())
}

#[cfg(not(target_os = "macos"))]
fn native_window(_window: &tauri::Window) -> Result<*mut std::ffi::c_void, String> {
    Ok(std::ptr::null_mut())
}

fn place_initial_traffic_lights(window: &tauri::WebviewWindow, left: f64, center_y: f64) {
    #[cfg(target_os = "macos")]
    if let Ok(native) = window.ns_window() { let _ = chrome::place(native, left, center_y); }
    #[cfg(not(target_os = "macos"))]
    let _ = (window, left, center_y);
}

/// 메뉴 막대 패널은 내용 높이에 맞춰 창 크기를 조절합니다.
#[tauri::command]
fn resize_status_window(app: AppHandle, height: f64) -> Result<(), String> {
    let window = app.get_webview_window("status").ok_or_else(|| "메뉴 막대 패널을 찾지 못했습니다.".to_string())?;
    window.set_size(LogicalSize::new(STATUS_WIDTH, height.clamp(120.0, 720.0))).map_err(|error| error.to_string())
}

fn create_status_window(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let status = WebviewWindowBuilder::new(
        app,
        "status",
        WebviewUrl::App("index.html?window=status".into()),
    )
    .title("Home Server Monitor")
    .inner_size(STATUS_WIDTH, 420.0)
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
        if let WindowEvent::Focused(false) = event { let _ = status_for_events.hide(); }
    });
    Ok(())
}

/// 설정은 디자인의 macOS 설정 창처럼 별도 창으로 엽니다(⌘, · 메뉴 막대 패널 · 앱 메뉴).
fn create_settings_window(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let builder = WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html?window=settings".into()))
        .title("설정")
        .inner_size(600.0, 640.0)
        .min_inner_size(600.0, 360.0)
        .max_inner_size(600.0, 1400.0)
        .minimizable(false)
        .maximizable(false)
        .visible(false)
        .center();
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);
    let settings = builder.build()?;

    let settings_for_events = settings.clone();
    settings.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = settings_for_events.hide();
        }
    });
    Ok(())
}

fn create_tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let open = MenuItem::with_id(app, "open", "대시보드 열기", true, None::<&str>)?;
    let settings = MenuItem::with_id(app, "tray-settings", "설정…", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Home Server Monitor 종료", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &settings, &quit])?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::new(TRAY_PULSE, TRAY_WIDTH, TRAY_HEIGHT))
        .icon_as_template(true)
        .tooltip("Home Server Monitor")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => { let _ = show_main(app); }
            "tray-settings" => { let _ = show_settings(app); }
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
                        let x = (left + width / 2.0 - STATUS_WIDTH * scale / 2.0).max(0.0) as i32;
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

/// 앱 메뉴(Home Server Monitor)에 "설정… ⌘," 항목을 추가합니다.
fn create_app_menu(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle();
    let menu = Menu::default(handle)?;
    // 기본 "Close Window"(⌘W)를 같은 단축키의 사용자 항목으로 바꿔, 터미널 탭이 열려 있으면 탭부터 닫습니다.
    let close = MenuItem::with_id(handle, "close-window", "탭 · 창 닫기", true, Some("CmdOrCtrl+W"))?;
    for item in menu.items()? {
        let MenuItemKind::Submenu(submenu) = item else { continue };
        let title = submenu.text()?;
        for entry in submenu.items()? {
            if matches!(&entry, MenuItemKind::Predefined(predefined) if predefined.text().is_ok_and(|text| text == "Close Window")) {
                submenu.remove(&entry)?;
                if title == "File" { submenu.insert(&close, 0)?; }
            }
        }
    }
    let settings = MenuItem::with_id(handle, "app-settings", "설정…", true, Some("CmdOrCtrl+,"))?;
    let separator = PredefinedMenuItem::separator(handle)?;
    if let Some(MenuItemKind::Submenu(app_menu)) = menu.items()?.into_iter().next() {
        // 정보 · 구분선 다음에 설정…을 두고 그 뒤에 구분선을 넣어 macOS 관례를 따릅니다.
        app_menu.insert(&settings, 2)?;
        app_menu.insert(&separator, 3)?;
    }
    app.set_menu(menu)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .manage(terminal::Terminals::default())
        .manage(power::PowerOps::default())
        .manage(docker_console::Consoles::default())
        .invoke_handler(tauri::generate_handler![
            load_app_config,
            save_app_config,
            store_server_credential,
            read_server_credential,
            delete_server_credential,
            show_main_window,
            show_settings_window,
            quit_app,
            close_window,
            place_traffic_lights,
            resize_status_window,
            set_tray_status,
            docker_ports::docker_ports_via_ssh,
            diagnostics::append_diagnostics,
            docker_cleanup::docker_cleanup_inventory,
            docker_cleanup::docker_cleanup_remove,
            docker_console::docker_console_check,
            docker_console::docker_console_run,
            docker_console::docker_console_cancel,
            links::open_container_link,
            external::terminal_apps,
            external::open_terminal_app,
            external::open_cloudflare_monitor,
            terminal::terminal_open,
            terminal::terminal_write,
            terminal::terminal_resize,
            terminal::terminal_close,
            terminal::terminal_list,
            terminal::terminal_attach,
            terminal::terminal_detach,
            terminal::terminal_return,
            power::power_start,
            power::power_status,
            power::power_dismiss,
        ])
        .on_menu_event(|app, event| match event.id().as_ref() {
            "app-settings" => { let _ = show_settings(app); }
            "close-window" => close_focused_window(app),
            _ => {}
        })
        .setup(|app| {
            create_status_window(app.handle())?;
            create_settings_window(app.handle())?;
            create_tray(app)?;
            create_app_menu(app)?;
            // 프런트엔드가 로드되기 전에도 신호등이 디자인 위치에 있도록 먼저 놓아 둡니다.
            for (label, left, center_y) in INITIAL_TRAFFIC_LIGHTS {
                if let Some(window) = app.get_webview_window(label) { place_initial_traffic_lights(&window, left, center_y); }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("Home Server Monitor 초기화에 실패했습니다")
        .run(|app, event| {
            // 앱을 끝낼 때 열려 있는 ssh 프로세스를 정리합니다.
            if let tauri::RunEvent::Exit = event {
                app.state::<docker_console::Consoles>().shutdown();
                app.state::<terminal::Terminals>().shutdown();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_keeps_frontend_only_fields() {
        let input = serde_json::json!({
            "servers": [{
                "id": "g10", "name": "G10", "baseUrl": "http://192.168.0.10:8787", "tokenStored": true,
                "refreshIntervalSeconds": 5, "showsInMenuBar": false
            }],
            "activeServerId": "g10",
            "refreshIntervalSeconds": 2,
            "alerts": { "cpuPercent": 90, "memoryPercent": 90, "diskPercent": 90, "enabled": true },
            "menuBar": {
                "enabled": true, "notifyOnDisconnect": true,
                "labelItems": ["cpu", "temp"], "showNames": false, "showIcon": true, "showBadge": true,
                "panelOrder": ["cpu", "temp", "memory", "network", "disk", "docker"], "panelHidden": []
            }
        });
        let config: AppConfig = serde_json::from_value(input.clone()).expect("새 설정을 읽어야 합니다");
        assert_eq!(serde_json::to_value(&config).unwrap(), input);
    }

    #[test]
    fn legacy_config_without_new_fields_still_loads() {
        let legacy = serde_json::json!({
            "servers": [{ "id": "g10", "name": "G10", "baseUrl": "http://192.168.0.10:8787", "tokenStored": true }],
            "activeServerId": "g10",
            "refreshIntervalSeconds": 2,
            "alerts": { "cpuPercent": 90, "memoryPercent": 90, "diskPercent": 90, "enabled": true },
            "menuBar": { "enabled": true, "notifyOnDisconnect": true }
        });
        let config: AppConfig = serde_json::from_value(legacy).expect("이전 설정도 읽어야 합니다");
        assert_eq!(config.servers.len(), 1);
        assert!(config.servers[0].extra.is_empty());
        assert!(config.menu_bar.extra.is_empty());
    }

    #[test]
    fn empty_config_uses_defaults() {
        let config: AppConfig = serde_json::from_value(serde_json::json!({})).expect("빈 설정은 기본값이어야 합니다");
        assert_eq!(config.refresh_interval_seconds, 2);
        assert!(config.servers.is_empty());
    }

    #[test]
    fn tray_icons_have_expected_size() {
        let expected = (TRAY_WIDTH * TRAY_HEIGHT * 4) as usize;
        assert_eq!(TRAY_PULSE.len(), expected);
        assert_eq!(TRAY_ALERT.len(), expected);
        assert_eq!(TRAY_OFFLINE.len(), expected);
    }
}
