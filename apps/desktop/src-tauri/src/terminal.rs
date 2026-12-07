//! SSH 터미널 세션. 이 Mac의 `ssh`를 PTY에 붙여 두고 입력 · 출력 · 크기 변경을 프런트엔드(xterm.js)와 주고받습니다.
//!
//! - 서버에 셸을 열어 주는 기능은 에이전트나 Docker 프록시에 없습니다. 접속은 항상 이 Mac에서 `ssh`로 나가며
//!   인증은 `~/.ssh/config`와 ssh-agent를 그대로 씁니다. 비밀번호는 앱이 저장하거나 다루지 않습니다.
//! - 접속 대상(호스트 · 사용자 · 포트)은 프런트엔드가 보낸 값이 아니라 저장된 서버 프로필에서 읽습니다.
//! - 세션은 이 모듈이 소유합니다. 출력은 `owner` 창으로만 보내고, 창이 바뀌어도(분리 · 되돌리기 · 새로고침)
//!   최근 출력을 다시 받아 이어서 볼 수 있도록 일부를 보관합니다.

use std::{
    collections::HashMap,
    io::{Read, Write},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use portable_pty::{native_pty_system, Child, ChildKiller, CommandBuilder, MasterPty, PtySize};
use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, Runtime, State, WebviewUrl, WebviewWindowBuilder, Window, WindowEvent,
};

use crate::{read_config, ssh};

/// 서버 하나에 열 수 있는 세션 수(디자인 명세)와 앱 전체 상한
const MAX_PER_SERVER: usize = 8;
const MAX_TOTAL: usize = 24;
/// 창을 옮기거나 새로고침한 뒤 이어서 보여 주기 위해 세션마다 보관하는 최근 출력
const REPLAY_LIMIT: usize = 256 * 1024;
/// 한 번에 보내는 입력(붙여넣기 포함)의 상한
const MAX_WRITE: usize = 1 << 20;
/// 짧은 간격으로 쏟아지는 출력은 이 시간 동안 모아서 한 번에 보냅니다.
const BATCH_WINDOW: Duration = Duration::from_millis(4);
const BATCH_LIMIT: usize = 64 * 1024;

pub const MAIN_LABEL: &str = "main";

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Default)]
pub struct Terminals {
    next: AtomicU32,
    sessions: Mutex<HashMap<u32, Arc<Session>>>,
}

/// 출력을 받을 창과 최근 출력. 둘을 한 자물쇠로 묶어, 창을 바꾸는 순간에 출력이 빠지거나 겹치지 않게 합니다.
struct Stream {
    owner: String,
    replay: Vec<u8>,
}

struct Session {
    id: u32,
    server_id: String,
    container_id: Option<String>,
    container_name: Option<String>,
    login: String,
    host: String,
    port: u16,
    stream: Mutex<Stream>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    closed: AtomicBool,
    exit_code: Mutex<Option<i32>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    id: u32,
    server_id: String,
    container_id: Option<String>,
    container_name: Option<String>,
    login: String,
    host: String,
    port: u16,
    owner: String,
    exit_code: Option<i32>,
}

impl Session {
    fn view(&self) -> SessionView {
        SessionView {
            id: self.id,
            server_id: self.server_id.clone(),
            container_id: self.container_id.clone(),
            container_name: self.container_name.clone(),
            login: self.login.clone(),
            host: self.host.clone(),
            port: self.port,
            owner: lock(&self.stream).owner.clone(),
            exit_code: *lock(&self.exit_code),
        }
    }
}

#[derive(Clone, Serialize)]
struct OutputEvent {
    id: u32,
    /// 원시 바이트(base64). 멀티바이트 문자가 청크 경계에서 잘릴 수 있어 문자열로 보내지 않습니다.
    data: String,
}

#[derive(Clone, Serialize)]
struct ExitEvent {
    id: u32,
    code: i32,
}

impl Terminals {
    fn get(&self, id: u32) -> Result<Arc<Session>, String> {
        lock(&self.sessions).get(&id).cloned().ok_or_else(|| "터미널 세션을 찾지 못했습니다.".to_string())
    }

    fn views(&self, server_id: Option<&str>) -> Vec<SessionView> {
        let mut views: Vec<SessionView> = lock(&self.sessions).values().filter(|session| server_id.is_none_or(|id| session.server_id == id)).map(|session| session.view()).collect();
        views.sort_by_key(|view| view.id);
        views
    }

    /// 서버가 삭제되면 그 서버의 세션을 모두 끝냅니다.
    pub fn close_missing_servers<R: Runtime>(&self, app: &AppHandle<R>, existing: &[String]) {
        let doomed: Vec<Arc<Session>> = lock(&self.sessions).values().filter(|session| !existing.contains(&session.server_id)).cloned().collect();
        for session in doomed { self.remove(app, &session); }
    }

    /// 앱을 끝낼 때 모든 ssh 프로세스를 정리합니다.
    pub fn shutdown(&self) {
        let all: Vec<Arc<Session>> = lock(&self.sessions).drain().map(|(_, session)| session).collect();
        for session in all { terminate(&session); }
    }

    fn remove<R: Runtime>(&self, app: &AppHandle<R>, session: &Arc<Session>) {
        lock(&self.sessions).remove(&session.id);
        terminate(session);
        notify_changed(app, &session.server_id);
    }

    /// 한 서버의 세션 출력을 모두 `owner` 창으로 돌립니다. 창이 사라졌을 때 패널로 되돌리는 데 씁니다.
    fn reassign<R: Runtime>(&self, app: &AppHandle<R>, server_id: &str, owner: &str) -> usize {
        let sessions: Vec<Arc<Session>> = lock(&self.sessions).values().filter(|session| session.server_id == server_id).cloned().collect();
        for session in &sessions { lock(&session.stream).owner = owner.to_string(); }
        if !sessions.is_empty() { notify_changed(app, server_id); }
        sessions.len()
    }
}

fn terminate(session: &Session) {
    session.closed.store(true, Ordering::SeqCst);
    let _ = lock(&session.killer).kill();
}

fn notify_changed<R: Runtime>(app: &AppHandle<R>, server_id: &str) {
    let _ = app.emit("terminal-changed", server_id.to_string());
}

/// 최근 출력에 새 출력을 붙이고, 지금 출력을 받는 창으로 보냅니다.
fn deliver<R: Runtime>(app: &AppHandle<R>, session: &Session, bytes: &[u8]) {
    if bytes.is_empty() { return; }
    let mut stream = lock(&session.stream);
    stream.replay.extend_from_slice(bytes);
    if stream.replay.len() > REPLAY_LIMIT {
        let mut cut = stream.replay.len() - REPLAY_LIMIT;
        // 줄 중간에서 시작하지 않도록 다음 줄바꿈까지 더 잘라 냅니다.
        if let Some(newline) = stream.replay[cut..].iter().position(|byte| *byte == b'\n') { cut += newline + 1; }
        stream.replay.drain(..cut);
    }
    let owner = stream.owner.clone();
    let _ = app.emit_to(owner, "terminal-output", OutputEvent { id: session.id, data: STANDARD.encode(bytes) });
}

fn spawn_output_threads<R: Runtime>(app: AppHandle<R>, session: Arc<Session>, mut reader: Box<dyn Read + Send>, mut child: Box<dyn Child + Send + Sync>) {
    let (sender, receiver) = mpsc::channel::<Vec<u8>>();
    let _ = thread::Builder::new().name(format!("terminal-read-{}", session.id)).spawn(move || {
        let mut buffer = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => { if sender.send(buffer[..count].to_vec()).is_err() { break; } }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
    let _ = thread::Builder::new().name(format!("terminal-pump-{}", session.id)).spawn(move || {
        let mut batch: Vec<u8> = Vec::new();
        'pump: while let Ok(first) = receiver.recv() {
            batch.clear();
            batch.extend_from_slice(&first);
            let deadline = Instant::now() + BATCH_WINDOW;
            while batch.len() < BATCH_LIMIT {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() { break; }
                match receiver.recv_timeout(left) {
                    Ok(more) => batch.extend_from_slice(&more),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(mpsc::RecvTimeoutError::Disconnected) => { deliver(&app, &session, &batch); break 'pump; }
                }
            }
            deliver(&app, &session, &batch);
        }
        // 출력이 끝났으면 프로세스도 곧 끝납니다. 종료 코드를 확인해 알립니다.
        if session.closed.load(Ordering::SeqCst) { let _ = child.kill(); }
        let code = child.wait().map(|status| status.exit_code() as i32).unwrap_or(-1);
        *lock(&session.exit_code) = Some(code);
        if !session.closed.load(Ordering::SeqCst) {
            let owner = lock(&session.stream).owner.clone();
            let _ = app.emit_to(owner, "terminal-exit", ExitEvent { id: session.id, code });
            notify_changed(&app, &session.server_id);
        }
    });
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenRequest {
    server_id: String,
    /// 있으면 그 컨테이너 안의 셸, 없으면 서버(호스트) 셸
    container_id: Option<String>,
    container_name: Option<String>,
    cols: u16,
    rows: u16,
}

/// 세션 목록에 보여 줄 정보(접속 대상 · 컨테이너)
struct SessionSpec {
    server_id: String,
    container_id: Option<String>,
    container_name: Option<String>,
    login: String,
    host: String,
    port: u16,
}

/// `program`을 PTY에 붙여 새 세션으로 시작합니다. 실제로는 항상 ssh이고, 시험에서는 가짜 프로그램을 씁니다.
fn start_session<R: Runtime>(app: &AppHandle<R>, terminals: &Terminals, owner: &str, spec: SessionSpec, program: &str, args: Vec<String>, (cols, rows): (u16, u16)) -> Result<Arc<Session>, String> {
    {
        let sessions = lock(&terminals.sessions);
        if sessions.len() >= MAX_TOTAL { return Err(format!("터미널은 모두 합쳐 {MAX_TOTAL}개까지 열 수 있습니다.")); }
        if sessions.values().filter(|session| session.server_id == spec.server_id && lock(&session.exit_code).is_none()).count() >= MAX_PER_SERVER {
            return Err(format!("한 서버에는 터미널을 {MAX_PER_SERVER}개까지 열 수 있습니다."));
        }
    }
    let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).map_err(|error| format!("터미널을 만들지 못했습니다: {error}"))?;
    let mut command = CommandBuilder::new(program);
    command.args(args);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    if std::env::var_os("LANG").is_none() { command.env("LANG", "en_US.UTF-8"); }
    if let Some(home) = std::env::var_os("HOME") { command.cwd(home); }
    let child = pair.slave.spawn_command(command).map_err(|error| format!("ssh를 실행하지 못했습니다: {error}"))?;
    // 슬레이브 쪽 핸들을 닫아야 프로그램이 끝날 때 읽기 쪽에 EOF가 전달됩니다.
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().map_err(|error| format!("터미널 출력을 읽지 못했습니다: {error}"))?;
    let writer = pair.master.take_writer().map_err(|error| format!("터미널 입력을 열지 못했습니다: {error}"))?;
    let killer = child.clone_killer();

    let session = Arc::new(Session {
        id: terminals.next.fetch_add(1, Ordering::SeqCst) + 1,
        server_id: spec.server_id.clone(),
        container_id: spec.container_id,
        container_name: spec.container_name,
        login: spec.login,
        host: spec.host,
        port: spec.port,
        stream: Mutex::new(Stream { owner: owner.to_string(), replay: Vec::new() }),
        master: Mutex::new(pair.master),
        writer: Mutex::new(writer),
        killer: Mutex::new(killer),
        closed: AtomicBool::new(false),
        exit_code: Mutex::new(None),
    });
    lock(&terminals.sessions).insert(session.id, session.clone());
    spawn_output_threads(app.clone(), session.clone(), reader, child);
    notify_changed(app, &spec.server_id);
    Ok(session)
}

#[tauri::command(async)]
pub fn terminal_open(app: AppHandle, window: Window, state: State<'_, Terminals>, request: OpenRequest) -> Result<SessionView, String> {
    let config = read_config(&app)?;
    let profile = config.servers.iter().find(|server| server.id == request.server_id).ok_or_else(|| "서버를 찾지 못했습니다.".to_string())?;
    let target = ssh::target_for(profile)?;
    let (args, container_id) = match request.container_id.as_deref() {
        Some(id) => (ssh::container_shell_args(&target, id)?, Some(id.to_string())),
        None => (ssh::host_shell_args(&target), None),
    };
    let spec = SessionSpec {
        server_id: request.server_id,
        container_id,
        container_name: request.container_name.filter(|name| ssh::valid_container_name(name)),
        login: target.login(),
        host: target.host.clone(),
        port: target.port,
    };
    start_session(&app, &state, window.label(), spec, ssh::SSH_PROGRAM, args, (request.cols.clamp(20, 500), request.rows.clamp(4, 200))).map(|session| session.view())
}

#[tauri::command(async)]
pub fn terminal_write(state: State<'_, Terminals>, id: u32, data: String) -> Result<(), String> {
    if data.len() > MAX_WRITE { return Err("한 번에 보낼 수 있는 입력이 너무 큽니다.".to_string()); }
    let session = state.get(id)?;
    if lock(&session.exit_code).is_some() { return Err("세션이 이미 종료되었습니다.".to_string()); }
    let mut writer = lock(&session.writer);
    writer.write_all(data.as_bytes()).and_then(|_| writer.flush()).map_err(|error| format!("터미널에 입력을 보내지 못했습니다: {error}"))
}

#[tauri::command(async)]
pub fn terminal_resize(state: State<'_, Terminals>, id: u32, cols: u16, rows: u16) -> Result<(), String> {
    let session = state.get(id)?;
    let size = PtySize { rows: rows.clamp(2, 500), cols: cols.clamp(2, 1000), pixel_width: 0, pixel_height: 0 };
    lock(&session.master).resize(size).map_err(|error| format!("터미널 크기를 바꾸지 못했습니다: {error}"))
}

#[tauri::command(async)]
pub fn terminal_close(app: AppHandle, state: State<'_, Terminals>, id: u32) -> Result<(), String> {
    let session = state.get(id)?;
    state.remove(&app, &session);
    Ok(())
}

#[tauri::command(async)]
pub fn terminal_list(state: State<'_, Terminals>, server_id: Option<String>) -> Vec<SessionView> {
    state.views(server_id.as_deref())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attached {
    /// 지금까지의 최근 출력(base64)
    replay: String,
    exit_code: Option<i32>,
}

/// 이 창을 세션의 출력 수신 창으로 삼고, 지금까지의 최근 출력을 돌려줍니다.
/// 창을 바꾸는 순간과 출력 전달이 같은 자물쇠 안에서 일어나므로, 돌려받은 출력 다음부터 새 출력이 빠짐없이 이어집니다.
#[tauri::command(async)]
pub fn terminal_attach(app: AppHandle, window: Window, state: State<'_, Terminals>, id: u32) -> Result<Attached, String> {
    let session = state.get(id)?;
    let replay = {
        let mut stream = lock(&session.stream);
        let changed = stream.owner != window.label();
        stream.owner = window.label().to_string();
        let replay = STANDARD.encode(&stream.replay);
        drop(stream);
        if changed { notify_changed(&app, &session.server_id); }
        replay
    };
    let exit_code = *lock(&session.exit_code);
    Ok(Attached { replay, exit_code })
}

fn detached_label(server_id: &str) -> String {
    let safe: String = server_id.chars().map(|character| if character.is_ascii_alphanumeric() || character == '-' || character == '_' { character } else { '_' }).take(60).collect();
    format!("term-{safe}")
}

/// 터미널 탭들을 별도 창으로 옮깁니다. 세션은 그대로 유지되고 창이 열린 뒤 그 창이 출력을 이어받습니다.
#[tauri::command(async)]
pub fn terminal_detach(app: AppHandle, state: State<'_, Terminals>, server_id: String, active_id: Option<u32>) -> Result<(), String> {
    if state.views(Some(&server_id)).is_empty() { return Err("분리할 터미널이 없습니다.".to_string()); }
    let label = detached_label(&server_id);
    if let Some(existing) = app.get_webview_window(&label) {
        existing.show().map_err(|error| error.to_string())?;
        return existing.set_focus().map_err(|error| error.to_string());
    }
    // 패널에서 보던 탭을 분리한 창에서도 먼저 보이게 합니다.
    let mut query = url::form_urlencoded::Serializer::new(String::from("window=terminal&"));
    query.append_pair("server", &server_id);
    if let Some(active) = active_id { query.append_pair("active", &active.to_string()); }
    let builder = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App(format!("index.html?{}", query.finish()).into()))
        .title("터미널")
        .inner_size(800.0, 520.0)
        .min_inner_size(420.0, 240.0)
        .center();
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    let window = builder.build().map_err(|error| format!("터미널 창을 열지 못했습니다: {error}"))?;

    let handle = app.clone();
    let for_events = server_id.clone();
    window.on_window_event(move |event| {
        // 창이 닫히면 세션은 끝내지 않고 메인 창의 패널로 돌려보내고 패널을 다시 엽니다.
        if let WindowEvent::Destroyed = event {
            let moved = handle.state::<Terminals>().reassign(&handle, &for_events, MAIN_LABEL);
            if moved > 0 { let _ = handle.emit_to(MAIN_LABEL, "terminal-returned", for_events.clone()); }
        }
    });
    Ok(())
}

/// 분리한 창의 세션을 메인 창 패널로 되돌리고 분리 창을 닫습니다.
#[tauri::command(async)]
pub fn terminal_return(app: AppHandle, state: State<'_, Terminals>, server_id: String) -> Result<(), String> {
    let moved = state.reassign(&app, &server_id, MAIN_LABEL);
    if let Some(window) = app.get_webview_window(&detached_label(&server_id)) { let _ = window.destroy(); }
    // 돌려보낼 세션이 없으면(마지막 탭을 닫아 창만 닫는 경우) 패널을 다시 열 필요가 없습니다.
    if moved > 0 { let _ = app.emit_to(MAIN_LABEL, "terminal-returned", server_id); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::{
        test::{mock_builder, mock_context, noop_assets, MockRuntime},
        Listener, WebviewWindow,
    };

    /// 창이 받은 터미널 출력과 종료 코드를 모아 둡니다.
    #[derive(Clone, Default)]
    struct Capture {
        output: Arc<Mutex<Vec<u8>>>,
        exit: Arc<Mutex<Option<i32>>>,
    }

    impl Capture {
        fn text(&self) -> String { String::from_utf8_lossy(&lock(&self.output)).to_string() }
        fn exit(&self) -> Option<i32> { *lock(&self.exit) }
    }

    fn watch(window: &WebviewWindow<MockRuntime>) -> Capture {
        let capture = Capture::default();
        let output = capture.output.clone();
        window.listen("terminal-output", move |event| {
            let value: serde_json::Value = serde_json::from_str(event.payload()).unwrap();
            lock(&output).extend(STANDARD.decode(value["data"].as_str().unwrap()).unwrap());
        });
        let exit = capture.exit.clone();
        window.listen("terminal-exit", move |event| {
            let value: serde_json::Value = serde_json::from_str(event.payload()).unwrap();
            *lock(&exit) = value["code"].as_i64().map(|code| code as i32);
        });
        capture
    }

    fn app() -> tauri::App<MockRuntime> {
        mock_builder().build(mock_context(noop_assets())).expect("시험용 앱을 만들어야 합니다")
    }

    fn window(app: &tauri::App<MockRuntime>, label: &str) -> WebviewWindow<MockRuntime> {
        tauri::WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into())).build().expect("시험용 창을 만들어야 합니다")
    }

    fn spec(server: &str) -> SessionSpec {
        SessionSpec { server_id: server.to_string(), container_id: None, container_name: None, login: "kim@192.168.0.10".into(), host: "192.168.0.10".into(), port: 22 }
    }

    fn start(app: &tauri::App<MockRuntime>, terminals: &Terminals, owner: &str, server: &str, script: &str) -> Arc<Session> {
        start_session(app.handle(), terminals, owner, spec(server), "/bin/sh", vec!["-c".into(), script.into()], (100, 30)).expect("세션을 시작해야 합니다")
    }

    fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition() {
            assert!(Instant::now() < deadline, "시간 안에 {what} 상태가 되지 않았습니다");
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn detached_labels_are_window_safe() {
        assert_eq!(detached_label("6f1c-aa_01"), "term-6f1c-aa_01");
        assert_eq!(detached_label("a b/c:d"), "term-a_b_c_d");
        assert!(detached_label(&"x".repeat(200)).len() <= 65);
    }

    #[test]
    fn reports_output_and_the_exit_code() {
        let (app, terminals) = (app(), Terminals::default());
        let capture = watch(&window(&app, MAIN_LABEL));
        let session = start(&app, &terminals, MAIN_LABEL, "g10", "printf 'hello\\n'; exit 7");
        wait_until("종료", || capture.exit() == Some(7));
        assert!(capture.text().contains("hello"), "{:?}", capture.text());
        assert_eq!(*lock(&session.exit_code), Some(7));
        assert_eq!(session.view().exit_code, Some(7));
    }

    #[test]
    fn typed_input_reaches_the_program() {
        let (app, terminals) = (app(), Terminals::default());
        let capture = watch(&window(&app, MAIN_LABEL));
        let session = start(&app, &terminals, MAIN_LABEL, "g10", "read name; echo \"hi,$name\"");
        lock(&session.writer).write_all(b"minsu\r").unwrap();
        wait_until("응답", || capture.text().contains("hi,minsu"));
        wait_until("종료", || capture.exit() == Some(0));
    }

    #[test]
    fn resizing_changes_the_terminal_size_seen_by_the_program() {
        let (app, terminals) = (app(), Terminals::default());
        let capture = watch(&window(&app, MAIN_LABEL));
        let session = start(&app, &terminals, MAIN_LABEL, "g10", "stty size; read go; stty size");
        wait_until("처음 크기", || capture.text().contains("30 100"));
        lock(&session.master).resize(PtySize { rows: 41, cols: 123, pixel_width: 0, pixel_height: 0 }).unwrap();
        lock(&session.writer).write_all(b"\r").unwrap();
        wait_until("바뀐 크기", || capture.text().contains("41 123"));
    }

    #[test]
    fn closing_a_session_kills_the_process_without_an_exit_event() {
        let (app, terminals) = (app(), Terminals::default());
        let capture = watch(&window(&app, MAIN_LABEL));
        let session = start(&app, &terminals, MAIN_LABEL, "g10", "sleep 60");
        assert_eq!(terminals.views(Some("g10")).len(), 1);
        terminals.remove(app.handle(), &session);
        wait_until("프로세스 정리", || lock(&session.exit_code).is_some());
        assert!(terminals.views(None).is_empty());
        thread::sleep(Duration::from_millis(200));
        assert_eq!(capture.exit(), None, "사용자가 닫은 세션은 종료 알림을 보내지 않습니다");
    }

    #[test]
    fn attach_moves_the_stream_and_replays_earlier_output() {
        let (app, terminals) = (app(), Terminals::default());
        let first = watch(&window(&app, MAIN_LABEL));
        let second = watch(&window(&app, "term-g10"));
        let session = start(&app, &terminals, MAIN_LABEL, "g10", "echo before; read go; echo after");
        wait_until("처음 출력", || first.text().contains("before"));

        // 두 번째 창이 출력을 이어받으면서 지금까지의 출력을 돌려받습니다.
        let replay = {
            let mut stream = lock(&session.stream);
            stream.owner = "term-g10".to_string();
            String::from_utf8_lossy(&stream.replay).to_string()
        };
        assert!(replay.contains("before"));
        lock(&session.writer).write_all(b"\r").unwrap();
        wait_until("이어받은 출력", || second.text().contains("after"));
        wait_until("종료", || second.exit() == Some(0));
        assert!(!first.text().contains("after"), "이전 창에는 더 이상 출력이 가지 않아야 합니다");
        assert_eq!(terminals.views(None)[0].owner, "term-g10");
    }

    #[test]
    fn large_output_arrives_complete() {
        let (app, terminals) = (app(), Terminals::default());
        let capture = watch(&window(&app, MAIN_LABEL));
        let started = Instant::now();
        let session = start(&app, &terminals, MAIN_LABEL, "g10", "yes y | head -c 2000000");
        wait_until("종료", || capture.exit() == Some(0));
        // 줄마다 "y\r\n"으로 바뀌어 전달되므로 y 1,000,000개가 와야 합니다.
        let count = lock(&capture.output).iter().filter(|byte| **byte == b'y').count();
        assert_eq!(count, 1_000_000, "출력이 빠지거나 겹쳤습니다");
        assert!(started.elapsed() < Duration::from_secs(8), "출력이 너무 느립니다: {:?}", started.elapsed());
        assert!(lock(&session.stream).replay.len() <= REPLAY_LIMIT);
    }

    #[test]
    fn replay_keeps_only_the_most_recent_output() {
        let (app, terminals) = (app(), Terminals::default());
        let capture = watch(&window(&app, MAIN_LABEL));
        let session = start(&app, &terminals, MAIN_LABEL, "g10", "seq 0 60000 | sed 's/^/line-/'; echo last-line");
        wait_until("종료", || capture.exit() == Some(0));
        let replay = String::from_utf8_lossy(&lock(&session.stream).replay).to_string();
        assert!(replay.len() <= REPLAY_LIMIT);
        assert!(replay.contains("last-line") && !replay.contains("line-0\r"));
        assert!(replay.starts_with("line-"), "줄 중간에서 시작하면 안 됩니다: {:?}", &replay[..20]);
    }

    #[test]
    fn each_server_is_limited_to_eight_sessions() {
        let (app, terminals) = (app(), Terminals::default());
        let sessions: Vec<_> = (0..MAX_PER_SERVER).map(|_| start(&app, &terminals, MAIN_LABEL, "g10", "sleep 60")).collect();
        let ninth = start_session(app.handle(), &terminals, MAIN_LABEL, spec("g10"), "/bin/sh", vec!["-c".into(), "sleep 60".into()], (80, 24));
        assert!(ninth.is_err());
        let other = start_session(app.handle(), &terminals, MAIN_LABEL, spec("nas"), "/bin/sh", vec!["-c".into(), "sleep 60".into()], (80, 24));
        assert!(other.is_ok(), "다른 서버의 세션 수와는 별개입니다");
        terminals.shutdown();
        for session in sessions { wait_until("정리", || lock(&session.exit_code).is_some()); }
    }

    #[test]
    fn missing_servers_lose_their_sessions() {
        let (app, terminals) = (app(), Terminals::default());
        let gone = start(&app, &terminals, MAIN_LABEL, "old", "sleep 60");
        let kept = start(&app, &terminals, MAIN_LABEL, "g10", "sleep 60");
        terminals.close_missing_servers(app.handle(), &["g10".to_string()]);
        wait_until("정리", || lock(&gone.exit_code).is_some());
        assert_eq!(terminals.views(None).iter().map(|view| view.server_id.as_str()).collect::<Vec<_>>(), ["g10"]);
        assert!(lock(&kept.exit_code).is_none());
        terminals.shutdown();
    }

    #[test]
    fn a_missing_program_is_reported() {
        let (app, terminals) = (app(), Terminals::default());
        let result = start_session(app.handle(), &terminals, MAIN_LABEL, spec("g10"), "/nonexistent/ssh", vec![], (80, 24));
        assert!(result.is_err());
        assert!(terminals.views(None).is_empty());
    }
}
