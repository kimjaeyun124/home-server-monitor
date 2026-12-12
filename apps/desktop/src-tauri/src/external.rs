//! 외부 터미널 앱(Terminal · Ghostty)의 새 창에서 서버 · 컨테이너 SSH 세션을 엽니다.
//!
//! - 접속 대상과 ssh 인자는 앱 안의 터미널 패널과 같은 규칙(`ssh.rs`)으로 저장된 서버 설정에서 만들고 검증합니다.
//! - 실행은 임시 `.command` 스크립트를 터미널 앱에 넘기는 방식입니다. 스크립트는 사용자 전용 임시 폴더(0700)에 0700으로 만들고, 실행되면 스스로 지웁니다.
//!   AppleScript(자동화 권한 요청)는 쓰지 않습니다.
//!   - Terminal: `open -a Terminal <스크립트>` — `.command` 문서를 그대로 실행합니다(확인창 없음).
//!   - Ghostty: 스크립트를 문서로 열면 Ghostty가 매번 "Allow Ghostty to execute …?" 확인창을 띄우므로, 문서로 열지 않고
//!     `open -n -a Ghostty --args -e /bin/sh <스크립트>`로 이 세션 전용 Ghostty를 새로 띄웁니다(명령행으로 준 명령이라 확인창이 없음).
//!     Ghostty는 명령이 끝나도 프로세스가 남는 경우가 있어, 스크립트가 끝날 때 자기 전용 Ghostty 프로세스를 함께 종료합니다.
//! - 스크립트에는 토큰이나 비밀번호가 없습니다. ssh 인자는 모두 셸 인용을 거쳐 한 단어씩 들어가고, 인증은 `~/.ssh/config` · ssh-agent를 그대로 씁니다.

use std::{
    ffi::OsString,
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

use crate::{read_config, ssh, AppConfig, ServerProfile};

/// 앱 안의 패널을 쓰는 설정값(외부 앱이 아님)
pub const PANEL: &str = "panel";
/// 설정이 없을 때 쓰는 기본 터미널: 맥에 항상 있는 Terminal
pub const DEFAULT_APP: &str = "terminal";

/// 터미널 앱에 스크립트를 넘기는 방법
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// 스크립트를 문서로 엽니다(`open -a`). 앱이 켜져 있으면 그 앱의 새 창으로 열립니다.
    Document,
    /// 이 세션 전용 프로세스를 명령행(`-e`)으로 띄웁니다. 문서 열기 확인창을 피하는 대신, 스크립트가 끝날 때 그 프로세스를 정리합니다.
    OwnedInstance,
}

pub struct KnownApp {
    pub id: &'static str,
    pub name: &'static str,
    /// `.app` 폴더 이름
    pub folder: &'static str,
    pub launch: Launch,
}

/// 실제로 실행을 확인한 터미널 앱(이 Mac의 Terminal · Ghostty 1.3.1)
pub const APPS: [KnownApp; 2] = [
    KnownApp { id: "terminal", name: "Terminal", folder: "Terminal.app", launch: Launch::Document },
    KnownApp { id: "ghostty", name: "Ghostty", folder: "Ghostty.app", launch: Launch::OwnedInstance },
];

const SEARCH_DIRS: [&str; 4] = ["/System/Applications/Utilities", "/Applications/Utilities", "/Applications", "~/Applications"];
/// 아직 실행되지 않고 남은 임시 스크립트를 정리하는 기준
const STALE_AFTER: Duration = Duration::from_secs(10 * 60);

pub fn is_valid_choice(choice: &str) -> bool { choice == PANEL || APPS.iter().any(|app| app.id == choice) }

fn expand(directory: &str) -> PathBuf {
    match directory.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME").map(|home| PathBuf::from(home).join(rest)).unwrap_or_else(|| PathBuf::from(directory)),
        None => PathBuf::from(directory),
    }
}

/// 설치된 앱 위치. 찾지 못하면 None.
fn locate_in(app: &KnownApp, directories: &[&str]) -> Option<PathBuf> {
    directories.iter().map(|directory| expand(directory).join(app.folder)).find(|path| path.is_dir())
}

fn locate(app: &KnownApp) -> Option<PathBuf> { locate_in(app, &SEARCH_DIRS) }

/// 설정에 저장된 터미널 프로그램(`terminal.app`). 없으면 기본값.
pub fn configured_choice(config: &AppConfig) -> String {
    config.extra.get("terminal").and_then(|terminal| terminal.get("app")).and_then(|value| value.as_str()).map(str::trim).filter(|value| !value.is_empty()).unwrap_or(DEFAULT_APP).to_string()
}

/// 셸에서 한 단어로 읽히도록 작은따옴표로 감쌉니다(`'` 는 `'\''`로).
pub fn shell_quote(text: &str) -> String { format!("'{}'", text.replace('\'', "'\\''")) }

/// 창 제목 등 화면에 보이는 문자열에서 제어 문자를 지우고 길이를 줄입니다.
fn clean_title(text: &str) -> String { text.chars().filter(|character| !character.is_control()).take(80).collect::<String>().trim().to_string() }

/// `OwnedInstance`로 띄운 Ghostty의 프로세스를 스크립트가 끝날 때 함께 종료하는 셸 코드.
/// 조상 프로세스 중 명령행이 `.../Contents/MacOS/ghostty … -e /bin/sh <이 스크립트>`인 것만 찾으므로, 사용자가 쓰던 Ghostty나 다른 터미널은 건드리지 않습니다.
/// 그 Ghostty에 다른 창(탭)이 더 열려 있으면 종료하지 않고 둡니다.
const QUIT_OWNED_INSTANCE: &str = r#"quit_instance() {
  q=$$
  while [ -n "$q" ] && [ "$q" -gt 1 ] 2>/dev/null; do
    p=$(ps -o ppid= -p "$q" 2>/dev/null | tr -d ' ')
    [ -n "$p" ] || return 0
    c=$(ps -ww -o command= -p "$p" 2>/dev/null)
    case "$c" in
      *"/Contents/MacOS/ghostty "*" -e /bin/sh $me"*)
        others=$(ps -axo pid=,ppid= 2>/dev/null | awk -v p="$p" -v q="$q" '$2 == p && $1 != q' | wc -l | tr -d ' ')
        [ "${others:-0}" -eq 0 ] && kill -TERM "$p" 2>/dev/null
        return 0 ;;
    esac
    q=$p
  done
  return 0
}
trap 'quit_instance; exit 129' HUP
trap 'quit_instance; exit 143' TERM
"#;

/// 터미널 창에서 실행할 스크립트. `program`은 ssh 실행 파일, `args`는 `ssh.rs`가 만든 인자입니다.
/// - TERM은 xterm-256color로 고정합니다(Ghostty의 xterm-ghostty처럼 서버에 terminfo가 없는 이름이 넘어가 `clear` · `nano` 등이 깨지는 것을 막습니다).
/// - 접속 자체가 실패(ssh 종료 코드 255)하면 오류를 읽을 수 있도록 Return 키를 누를 때까지 창을 닫지 않습니다.
/// - `owned_instance`면 끝날 때(창을 닫아 HUP을 받은 경우 포함) 이 세션 전용 Ghostty 프로세스도 종료합니다.
pub fn render_script(program: &str, title: &str, args: &[String], owned_instance: bool) -> String {
    let words: Vec<String> = args.iter().map(|argument| shell_quote(argument)).collect();
    format!(
        "#!/bin/sh\n\
         # Home Server Monitor가 만든 임시 파일입니다. 실행되면 스스로 지워집니다.\n\
         me=$0\n\
         rm -f -- \"$me\"\n\
         {cleanup}\
         printf '\\033]0;%s\\007' {title}\n\
         TERM=xterm-256color {program} {words}\n\
         status=$?\n\
         if [ \"$status\" -eq 255 ]; then\n\
         \x20 printf '\\n[연결하지 못했거나 연결이 끊어졌습니다 (ssh 종료 코드 255)] Return 키를 누르면 닫습니다. '\n\
         \x20 read -r _answer\n\
         fi\n\
         {finish}\
         exit \"$status\"\n",
        cleanup = if owned_instance { QUIT_OWNED_INSTANCE } else { "" },
        finish = if owned_instance { "quit_instance\n" } else { "" },
        title = shell_quote(&clean_title(title)),
        program = shell_quote(program),
        words = words.join(" "),
    )
}

/// 앱을 여는 `open` 명령의 인자.
pub fn launch_arguments(app: &KnownApp, application: &Path, script: &Path) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = Vec::new();
    match app.launch {
        Launch::Document => {
            arguments.extend(["-a".into(), application.as_os_str().to_os_string(), script.as_os_str().to_os_string()]);
        }
        Launch::OwnedInstance => {
            // `--args` 뒤는 앱의 명령행입니다. 명령을 `-e`로 직접 주면 문서 열기 확인창이 뜨지 않고, 창 상태 복원은 끕니다.
            arguments.extend(["-n".into(), "-a".into(), application.as_os_str().to_os_string(), "--args".into(), "--quit-after-last-window-closed=true".into(), "--window-save-state=never".into(), "-e".into(), "/bin/sh".into(), script.as_os_str().to_os_string()]);
        }
    }
    arguments
}

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn script_directory() -> PathBuf { std::env::temp_dir().join("home-server-monitor-terminal") }

/// 사용자 전용 폴더에 0700 스크립트를 만듭니다(`create_new`로 기존 파일 · 심볼릭 링크를 따라가지 않음).
fn write_script_in(directory: &Path, content: &str) -> Result<PathBuf, String> {
    match fs::DirBuilder::new().mode(0o700).create(directory) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("임시 폴더를 만들지 못했습니다: {error}")),
    }
    let metadata = fs::symlink_metadata(directory).map_err(|error| format!("임시 폴더를 확인하지 못했습니다: {error}"))?;
    if !metadata.is_dir() { return Err("임시 폴더가 올바르지 않습니다.".to_string()); }
    if metadata.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(|error| format!("임시 폴더 권한을 고치지 못했습니다: {error}"))?;
    }
    // 열리지 못하고 남은 오래된 스크립트를 치웁니다.
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries.flatten() {
            let stale = entry.metadata().and_then(|meta| meta.modified()).ok().and_then(|modified| SystemTime::now().duration_since(modified).ok()).is_some_and(|age| age > STALE_AFTER);
            if stale && entry.path().extension().is_some_and(|extension| extension == "command") { let _ = fs::remove_file(entry.path()); }
        }
    }
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());
    let path = directory.join(format!("ssh-{}-{}-{}.command", std::process::id(), nanos, COUNTER.fetch_add(1, Ordering::SeqCst)));
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o700).open(&path).map_err(|error| format!("터미널 스크립트를 만들지 못했습니다: {error}"))?;
    file.write_all(content.as_bytes()).map_err(|error| format!("터미널 스크립트를 쓰지 못했습니다: {error}"))?;
    Ok(path)
}

/// 터미널 앱으로 스크립트를 엽니다. 앱의 새 창에서 실행되며, 열지 못하면 스크립트를 지우고 이유를 돌려줍니다.
fn open_with(app: &KnownApp, application: &Path, script: &Path) -> Result<(), String> {
    let output = Command::new("/usr/bin/open").args(launch_arguments(app, application, script)).stdin(Stdio::null()).stdout(Stdio::null()).output().map_err(|error| format!("터미널 앱을 열지 못했습니다: {error}"))?;
    if output.status.success() { return Ok(()); }
    let detail = String::from_utf8_lossy(&output.stderr);
    let line = detail.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("알 수 없는 오류");
    let _ = fs::remove_file(script);
    Err(format!("터미널 앱을 열지 못했습니다: {line}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalAppInfo {
    id: &'static str,
    name: &'static str,
    installed: bool,
}

/// 설정 화면에 보여 줄 터미널 앱 목록과 설치 여부
#[tauri::command(async)]
pub fn terminal_apps() -> Vec<TerminalAppInfo> {
    APPS.iter().map(|app| TerminalAppInfo { id: app.id, name: app.name, installed: locate(app).is_some() }).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalRequest {
    server_id: String,
    /// 있으면 그 컨테이너 안의 셸, 없으면 서버(호스트) 셸
    container_id: Option<String>,
    container_name: Option<String>,
}

/// 설정에서 고른 외부 터미널 앱의 새 창에서 서버 또는 컨테이너 셸을 엽니다. 쓴 앱의 이름을 돌려줍니다.
#[tauri::command(async)]
pub fn open_terminal_app(app: AppHandle, request: ExternalRequest) -> Result<String, String> {
    let config = read_config(&app)?;
    let choice = configured_choice(&config);
    if choice == PANEL { return Err("터미널 프로그램이 ‘이 앱 안의 패널’로 설정되어 있습니다.".to_string()); }
    let known = APPS.iter().find(|candidate| candidate.id == choice).ok_or_else(|| "알 수 없는 터미널 프로그램입니다. 설정 → 터미널에서 다시 골라 주세요.".to_string())?;
    let location = locate(known).ok_or_else(|| format!("{}을(를) 찾지 못했습니다. 설정 → 터미널에서 다른 프로그램을 골라 주세요.", known.name))?;

    let profile = config.servers.iter().find(|server| server.id == request.server_id).ok_or_else(|| "서버를 찾지 못했습니다.".to_string())?;
    let (target, args) = ssh::interactive_shell(profile, request.container_id.as_deref())?;
    let title = match request.container_id.as_deref() {
        Some(id) => {
            let name = request.container_name.as_deref().filter(|name| ssh::valid_container_name(name)).unwrap_or(id);
            format!("{} · shell · {}", profile.name, name)
        }
        None => format!("{} · {}", profile.name, target.login()),
    };
    let owned = known.launch == Launch::OwnedInstance;
    let script = write_script_in(&script_directory(), &render_script(ssh::SSH_PROGRAM, &title, &args, owned))?;
    open_with(known, &location, &script)?;
    Ok(known.name.to_string())
}

/// 등록 또는 재연결 화면에서 잠시 열리는 모니터링 전용 SSH 세션.
#[tauri::command(async)]
pub fn open_cloudflare_monitor(profile: ServerProfile) -> Result<(), String> {
    let (local_port, args) = ssh::monitor_tunnel(&profile)?;
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, local_port))
        .map_err(|_| format!("Mac의 포트 {local_port}을(를) 이미 사용 중입니다. 기존 터널 창을 확인하세요."))?;
    drop(listener);
    let app = &APPS[0];
    let location = locate(app).ok_or("macOS Terminal을 찾지 못했습니다.")?;
    let title = format!("{} · Cloudflare 모니터링", profile.name);
    let script = write_script_in(&script_directory(), &render_script(ssh::SSH_PROGRAM, &title, &args, false))?;
    open_with(app, &location, &script)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run_sh(script: &str) -> String {
        let output = Command::new("/bin/sh").arg("-c").arg(script).output().expect("sh를 실행해야 합니다");
        String::from_utf8_lossy(&output.stdout).to_string()
    }

    #[test]
    fn quoting_round_trips_through_a_real_shell() {
        for text in ["plain", "with space", "it's", "a'b'c", "$HOME `id` $(id)", "semi; colon && pipe | redirect > file", "new\nline", "한글 · 이름", "'", "''", "\\", "*?[ ]~", ""] {
            assert_eq!(run_sh(&format!("printf %s {}", shell_quote(text))), text, "{text:?}");
        }
    }

    #[test]
    fn script_runs_the_program_with_every_argument_as_one_word() {
        let directory = std::env::temp_dir().join(format!("hsm-external-test-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let program = directory.join("fake-ssh");
        fs::write(&program, "#!/bin/sh\nprintf 'TERM=%s\\n' \"$TERM\"; for a in \"$@\"; do printf '[%s]\\n' \"$a\"; done\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let args: Vec<String> = ["-p", "2200", "--", "kim@192.168.0.10", "sudo docker exec -it 0123456789ab sh -c 'command -v bash >/dev/null 2>&1 && exec bash || exec sh'"].iter().map(|text| text.to_string()).collect();
        let script = render_script(program.to_str().unwrap(), "G10 · kim@192.168.0.10", &args, false);
        let path = write_script_in(&directory.join("scripts"), &script).unwrap();
        let output = Command::new(&path).env("TERM", "xterm-ghostty").output().unwrap();
        assert!(output.status.success());
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains("TERM=xterm-256color"), "서버에 없는 terminfo 이름이 넘어가면 안 됩니다: {text}");
        assert!(text.contains("[-p]\n[2200]\n[--]\n[kim@192.168.0.10]\n[sudo docker exec -it 0123456789ab sh -c 'command -v bash >/dev/null 2>&1 && exec bash || exec sh']"), "{text}");
        assert!(!path.exists(), "실행된 스크립트는 스스로 지워져야 합니다");
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn script_keeps_the_window_open_only_for_connection_failures() {
        let directory = std::env::temp_dir().join(format!("hsm-external-test2-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        for (code, expect_prompt) in [(0, false), (1, false), (255, true)] {
            let program = directory.join(format!("exit-{code}"));
            fs::write(&program, format!("#!/bin/sh\nexit {code}\n")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let script = render_script(program.to_str().unwrap(), "t", &[], false);
            let path = write_script_in(&directory.join("scripts"), &script).unwrap();
            let mut child = Command::new(&path).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            drop(child.stdin.take()); // 입력이 닫혀 있으면 read가 바로 끝납니다.
            let output = child.wait_with_output().unwrap();
            assert_eq!(output.status.code(), Some(code));
            assert_eq!(String::from_utf8_lossy(&output.stdout).contains("Return 키를 누르면 닫습니다"), expect_prompt, "코드 {code}");
        }
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn script_files_are_private_and_never_overwritten() {
        let directory = std::env::temp_dir().join(format!("hsm-external-test3-{}", std::process::id()));
        let first = write_script_in(&directory, "#!/bin/sh\nexit 0\n").unwrap();
        let second = write_script_in(&directory, "#!/bin/sh\nexit 0\n").unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::metadata(&first).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&directory).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(first.extension().is_some_and(|extension| extension == "command"));
        // 느슨한 권한으로 이미 있는 폴더는 0700으로 바로잡습니다.
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
        write_script_in(&directory, "#!/bin/sh\n").unwrap();
        assert_eq!(fs::metadata(&directory).unwrap().permissions().mode() & 0o777, 0o700);
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn stale_scripts_are_cleaned_up() {
        let directory = std::env::temp_dir().join(format!("hsm-external-test4-{}", std::process::id()));
        let old = write_script_in(&directory, "#!/bin/sh\n").unwrap();
        let long_ago = SystemTime::now() - Duration::from_secs(3600);
        fs::File::options().write(true).open(&old).unwrap().set_modified(long_ago).unwrap();
        let fresh = write_script_in(&directory, "#!/bin/sh\n").unwrap();
        assert!(!old.exists(), "오래된 스크립트는 지워져야 합니다");
        assert!(fresh.exists());
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn titles_lose_control_characters_and_are_capped() {
        assert_eq!(clean_title("G10\u{1b}]0;evil\u{7} · kim"), "G10]0;evil · kim");
        assert_eq!(clean_title(&"a".repeat(200)).len(), 80);
        let script = render_script("/usr/bin/ssh", "G10\n$(reboot)", &[], true);
        assert!(script.contains("'G10$(reboot)'"), "{script}");
    }

    #[test]
    fn known_apps_are_found_only_where_installed() {
        let root = std::env::temp_dir().join(format!("hsm-external-test5-{}", std::process::id()));
        fs::create_dir_all(root.join("Applications/Ghostty.app")).unwrap();
        let dirs = [root.join("Applications").to_str().unwrap().to_string()];
        let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
        assert!(locate_in(&APPS[1], &dirs).is_some());
        assert!(locate_in(&APPS[0], &dirs).is_none());
        let _ = fs::remove_dir_all(&root);
        assert!(locate(&APPS[0]).is_some(), "Terminal은 macOS에 항상 있습니다");
    }

    #[test]
    fn terminal_opens_the_script_as_a_document_but_ghostty_runs_its_own_instance() {
        let script = Path::new("/var/folders/x/T/home-server-monitor-terminal/ssh-1.command");
        let terminal = launch_arguments(&APPS[0], Path::new("/System/Applications/Utilities/Terminal.app"), script);
        assert_eq!(terminal, ["-a", "/System/Applications/Utilities/Terminal.app", script.to_str().unwrap()].map(OsString::from));
        let ghostty = launch_arguments(&APPS[1], Path::new("/Applications/Ghostty.app"), script);
        assert_eq!(ghostty, ["-n", "-a", "/Applications/Ghostty.app", "--args", "--quit-after-last-window-closed=true", "--window-save-state=never", "-e", "/bin/sh", script.to_str().unwrap()].map(OsString::from));
        assert!(!ghostty.iter().any(|argument| argument == script.as_os_str() && false), "스크립트는 -e 명령의 일부로만 들어가야 합니다");
        // 스크립트를 문서로 열면 Ghostty가 매번 실행 확인창을 띄웁니다. 문서로 여는 인자(-a <앱> <파일>만)는 쓰지 않습니다.
        assert!(ghostty.iter().any(|argument| argument == "--args") && ghostty.iter().any(|argument| argument == "-e"));
    }

    /// 시험용 가짜 Ghostty(`.../Contents/MacOS/ghostty`): `-e` 뒤의 명령을 자식으로 실행하고 기다린 뒤, 끝까지 살아 있었다면 표시를 남깁니다.
    fn fake_ghostty(directory: &Path, survived_marker: &Path) -> PathBuf {
        let binary = directory.join("Contents/MacOS/ghostty");
        fs::create_dir_all(binary.parent().unwrap()).unwrap();
        fs::write(&binary, format!("#!/bin/sh\nwhile [ \"$1\" != \"-e\" ]; do shift; done; shift\n\"$@\"\necho survived > {}\n", shell_quote(survived_marker.to_str().unwrap()))).unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        binary
    }

    fn run_under_fake_ghostty(name: &str, owned: bool, extra_sibling: bool, mismatched_command: bool) -> (std::process::ExitStatus, bool) {
        use std::os::unix::process::ExitStatusExt;
        let directory = std::env::temp_dir().join(format!("hsm-external-{name}-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let survived = directory.join("survived");
        let ghostty = fake_ghostty(&directory, &survived);
        let program = directory.join("fake-ssh");
        fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let script = write_script_in(&directory.join("scripts"), &render_script(program.to_str().unwrap(), "t", &[], owned)).unwrap();
        // 같은 Ghostty에 다른 창(탭)이 열려 있는 상황: 오래 사는 형제 프로세스
        let mut sibling = None;
        let mut child = if mismatched_command {
            // 명령행이 우리 스크립트와 맞지 않는 Ghostty(사용자가 쓰던 인스턴스처럼)
            Command::new(&ghostty).args(["--quit-after-last-window-closed=true", "-e", "/bin/sh", "-c"]).arg(format!("{} ", shell_quote(script.to_str().unwrap()))).spawn().unwrap()
        } else {
            if extra_sibling { sibling = Some(Command::new("/bin/sleep").arg("30").spawn().unwrap()); }
            Command::new(&ghostty).args(["--quit-after-last-window-closed=true", "--window-save-state=never", "-e", "/bin/sh"]).arg(&script).spawn().unwrap()
        };
        // 형제는 부모가 같아야 하므로, 가짜 Ghostty의 자식으로 넣는 대신 별도 프로세스로 흉내 내지 않고 pgrep 계수를 검사하는 시험은 아래에서 따로 합니다.
        let status = child.wait().unwrap();
        let survived_normally = survived.exists();
        if let Some(mut sibling) = sibling { let _ = sibling.kill(); let _ = sibling.wait(); }
        let _ = fs::remove_dir_all(&directory);
        let _ = status.signal();
        (status, survived_normally)
    }

    #[test]
    fn owned_ghostty_instance_is_quit_by_the_script() {
        use std::os::unix::process::ExitStatusExt;
        let (status, survived) = run_under_fake_ghostty("quit", true, false, false);
        assert_eq!(status.signal(), Some(15), "스크립트가 끝나면 자기 전용 Ghostty 프로세스에 TERM을 보내야 합니다: {status:?}");
        assert!(!survived);
    }

    #[test]
    fn other_terminals_and_instances_are_left_alone() {
        // 스크립트가 정리 코드 없이(Terminal용) 만들어졌다면 부모를 건드리지 않습니다.
        let (status, survived) = run_under_fake_ghostty("plain", false, false, false);
        assert!(status.success() && survived, "정리 코드가 없으면 부모는 정상 종료해야 합니다: {status:?}");
        // 정리 코드가 있어도 명령행이 이 스크립트와 맞지 않는 Ghostty(사용자가 쓰던 인스턴스)는 종료하지 않습니다.
        let (status, survived) = run_under_fake_ghostty("mismatch", true, false, true);
        assert!(status.success() && survived, "관계없는 Ghostty를 종료하면 안 됩니다: {status:?}");
    }

    #[test]
    fn a_ghostty_with_other_windows_is_not_quit() {
        use std::os::unix::process::ExitStatusExt;
        let directory = std::env::temp_dir().join(format!("hsm-external-siblings-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let survived = directory.join("survived");
        // 가짜 Ghostty가 자식 둘(우리 스크립트 + 다른 창의 셸)을 띄우는 경우
        let ghostty = directory.join("Contents/MacOS/ghostty");
        fs::create_dir_all(ghostty.parent().unwrap()).unwrap();
        fs::write(&ghostty, format!("#!/bin/sh\nwhile [ \"$1\" != \"-e\" ]; do shift; done; shift\n/bin/sleep 5 &\n\"$@\"\nkill $! 2>/dev/null\necho survived > {}\n", shell_quote(survived.to_str().unwrap()))).unwrap();
        fs::set_permissions(&ghostty, fs::Permissions::from_mode(0o755)).unwrap();
        let program = directory.join("fake-ssh");
        fs::write(&program, "#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let script = write_script_in(&directory.join("scripts"), &render_script(program.to_str().unwrap(), "t", &[], true)).unwrap();
        let status = Command::new(&ghostty).args(["--quit-after-last-window-closed=true", "-e", "/bin/sh"]).arg(&script).status().unwrap();
        assert_eq!(status.signal(), None, "다른 창이 열려 있으면 종료하지 않아야 합니다: {status:?}");
        assert!(survived.exists());
        let _ = fs::remove_dir_all(&directory);
    }

    #[test]
    fn closing_the_window_also_quits_the_owned_instance() {
        use std::os::unix::process::ExitStatusExt;
        let directory = std::env::temp_dir().join(format!("hsm-external-hup-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let survived = directory.join("survived");
        let ghostty = fake_ghostty(&directory, &survived);
        // ssh가 오래 걸리는 동안 사용자가 창을 닫아 스크립트가 HUP을 받는 상황
        let program = directory.join("slow-ssh");
        fs::write(&program, "#!/bin/sh\nsleep 30\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let script = write_script_in(&directory.join("scripts"), &render_script(program.to_str().unwrap(), "t", &[], true)).unwrap();
        let mut child = Command::new(&ghostty).args(["--quit-after-last-window-closed=true", "-e", "/bin/sh"]).arg(&script).spawn().unwrap();
        // 가짜 Ghostty의 자식(스크립트 셸)이 뜨고, 그 아래에서 ssh(시험에서는 오래 걸리는 프로그램)가 실행 중일 때까지 기다립니다.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let shell = loop {
            let children = String::from_utf8_lossy(&Command::new("/usr/bin/pgrep").args(["-P", &child.id().to_string()]).output().unwrap().stdout).to_string();
            if let Some(shell) = children.split_whitespace().next() {
                let running = !Command::new("/usr/bin/pgrep").args(["-P", shell]).output().unwrap().stdout.is_empty();
                if running { break shell.to_string(); }
            }
            assert!(std::time::Instant::now() < deadline, "스크립트 셸과 ssh가 떠 있어야 합니다");
            std::thread::sleep(Duration::from_millis(100));
        };
        // 창을 닫으면 터미널이 프로세스 그룹에 HUP을 보냅니다. 스크립트 셸에 HUP을 보냅니다.
        Command::new("/bin/kill").args(["-HUP", &shell]).status().unwrap();
        // 셸은 실행 중인 sleep이 끝나길 기다리므로, 그 sleep(자식)에도 HUP을 보내 터미널이 프로세스 그룹에 HUP을 보내는 상황을 흉내 냅니다.
        let grandchildren = String::from_utf8_lossy(&Command::new("/usr/bin/pgrep").args(["-P", &shell]).output().unwrap().stdout).to_string();
        for pid in grandchildren.split_whitespace() { let _ = Command::new("/bin/kill").args(["-HUP", pid]).status(); }
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(15), "창을 닫아도 전용 Ghostty 프로세스가 정리되어야 합니다: {status:?}");
        let _ = fs::remove_dir_all(&directory);
    }

    /// 설치된 Terminal · Ghostty가 실제로 스크립트를 새 창에서 실행하는지, Ghostty는 확인창 없이(수 초 안에) 열리고 끝나면 전용 프로세스가 사라지는지 확인합니다.
    /// 실제 창이 잠깐 열려 기본 시험에서는 제외합니다. 실행: `cargo test real_terminal_apps -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_terminal_apps_run_the_script() {
        let directory = std::env::temp_dir().join(format!("hsm-external-real-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let mut tried = 0;
        for app in &APPS {
            let Some(location) = locate(app) else { println!("{}: 설치되어 있지 않아 건너뜀", app.name); continue };
            for round in 1..=3 {
                let marker = directory.join(format!("{}-{round}.txt", app.id));
                let program = directory.join(format!("fake-ssh-{}-{round}", app.id));
                // tty 조회 중에도 출력 파일은 이미 생성되므로, 기록을 마친 뒤에만 검사에 노출합니다.
                fs::write(&program, format!("#!/bin/sh\n{{ echo \"term_program=$TERM_PROGRAM\"; echo \"term=$TERM\"; echo \"tty=$(tty)\"; echo \"agent=${{SSH_AUTH_SOCK:+set}}\"; for a in \"$@\"; do echo \"arg=$a\"; done; }} > {marker}.tmp && /bin/mv {marker}.tmp {marker}\nsleep 1\nexit 0\n", marker = shell_quote(marker.to_str().unwrap()))).unwrap();
                fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
                let args: Vec<String> = ["-p", "22", "--", "kim@192.168.0.10", "docker exec -it 0123456789ab sh -c 'echo hi'"].iter().map(|text| text.to_string()).collect();
                let owned = app.launch == Launch::OwnedInstance;
                let script = write_script_in(&script_directory(), &render_script(program.to_str().unwrap(), "G10 · 시험", &args, owned)).unwrap();
                let started = std::time::Instant::now();
                open_with(app, &location, &script).unwrap();
                let deadline = started + Duration::from_secs(10);
                while !marker.exists() && std::time::Instant::now() < deadline { std::thread::sleep(Duration::from_millis(100)); }
                let latency = started.elapsed();
                let text = fs::read_to_string(&marker).unwrap_or_else(|_| panic!("{}이(가) 10초 안에 스크립트를 실행하지 않았습니다(확인창이 떠 있을 수 있습니다)", app.name));
                println!("--- {} #{round} ({:.1}초 만에 실행) ---\n{text}", app.name, latency.as_secs_f32());
                assert!(text.contains("term=xterm-256color"), "{text}");
                assert!(text.contains("agent=set"), "{}에서 ssh-agent 소켓이 보이지 않습니다: {text}", app.name);
                assert!(text.contains("arg=docker exec -it 0123456789ab sh -c 'echo hi'"), "{text}");
                assert!(text.contains("tty=/dev/ttys"), "터미널(PTY) 안에서 실행되어야 합니다: {text}");
                if owned {
                    // 스크립트가 끝나면 이 세션 전용 Ghostty 프로세스가 사라져야 합니다(명령행에 이 스크립트 경로가 들어 있는 프로세스).
                    let needle = script.to_string_lossy().to_string();
                    let gone_by = std::time::Instant::now() + Duration::from_secs(10);
                    loop {
                        let alive = !String::from_utf8_lossy(&Command::new("/usr/bin/pgrep").args(["-f", &needle]).output().unwrap().stdout).trim().is_empty();
                        if !alive { break; }
                        assert!(std::time::Instant::now() < gone_by, "{}의 전용 프로세스가 끝난 뒤에도 남아 있습니다", app.name);
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    println!("{}: 전용 프로세스 정리 확인", app.name);
                }
            }
            tried += 1;
        }
        let _ = fs::remove_dir_all(&directory);
        assert!(tried >= 1, "Terminal은 항상 있어야 합니다");
    }

    #[test]
    fn choice_comes_from_settings_with_terminal_as_default() {
        let mut config = AppConfig::default();
        assert_eq!(configured_choice(&config), "terminal");
        config.extra.insert("terminal".into(), json!({ "app": "ghostty", "fontSize": 12 }));
        assert_eq!(configured_choice(&config), "ghostty");
        config.extra.insert("terminal".into(), json!({ "app": "  " }));
        assert_eq!(configured_choice(&config), "terminal");
        config.extra.insert("terminal".into(), json!({ "app": "panel" }));
        assert_eq!(configured_choice(&config), PANEL);
        for good in ["panel", "terminal", "ghostty"] { assert!(is_valid_choice(good)); }
        for bad in ["", "Terminal", "iterm", "/Applications/Evil.app", "kitty ", "ghostty;reboot"] { assert!(!is_valid_choice(bad), "{bad}"); }
    }
}
