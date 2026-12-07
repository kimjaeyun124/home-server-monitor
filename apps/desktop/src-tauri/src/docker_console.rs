//! Docker 명령 입력줄: Docker 화면 아래 한 줄에 `docker` 명령(`ps`, `logs -f nginx` …)을 입력하면 SSH로 서버에서 실행하고, 출력을 실시간으로 돌려줍니다.
//!
//! 안전 규칙은 터미널 · 전원 · Docker 정리와 같습니다.
//! - 서버별로 사용자가 설정에서 직접 켠 경우(`dockerConsole`)에만 동작합니다. 접속 대상(사용자 · 호스트 · 포트 · docker 명령)은 저장된 설정에서 읽고 검증하며,
//!   화면(webview)은 호스트나 접속 방법을 보내지 못합니다. 화면이 보내는 것은 사용자가 입력한 docker 인자뿐이고, 그것도 여기서 다시 해석 · 분류합니다.
//! - 입력은 셸 문법 없이 따옴표만 해석해 인자 목록(argv)으로 나눕니다. 파이프 · 리다이렉션 · `;` `&` · `$(…)`는 거절하고, 인자는 서버 쪽에서 모두 작은따옴표로 감싸
//!   `docker`에 그대로 넘기므로(`ssh::console_remote_command`) 서버의 셸이 해석할 여지가 없습니다.
//! - 명령은 읽기 · 변경 · 위험 · 막힘으로 나뉩니다. 읽기만 바로 실행하고, 변경은 확인(`confirmed`), 위험은 확인과 함께 "실행" 입력(`typed`)이 있어야 합니다.
//!   `docker login/logout`(비밀번호), `attach`(중지하면 컨테이너에 종료 신호가 갑니다), 전역 옵션(-H, --context …)은 막습니다.
//! - 비밀번호를 묻지 않는 BatchMode로 실행하고, 출력은 4 MiB · 30분으로 제한합니다. 중지하면 ssh를 끊고, 서버 쪽 감시 스크립트가 docker를 끝냅니다.

use std::{
    collections::HashMap,
    io::Read,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

use crate::{docker_ports, read_config, ssh};

pub const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
pub const RUN_LIMIT: Duration = Duration::from_secs(30 * 60);
const FLUSH_INTERVAL: Duration = Duration::from_millis(40);
const FLUSH_BYTES: usize = 32 * 1024;
/// ssh가 끝난 뒤 남은 출력을 읽어 내는 데 더 기다려 주는 시간
const DRAIN_GRACE: Duration = Duration::from_millis(400);
const MAX_CONCURRENT: usize = 4;
const STDERR_TAIL: usize = 4096;
/// 위험한 명령은 확인과 함께 이 낱말을 입력해야 합니다.
pub const TYPED_WORD: &str = "실행";

pub const MAX_INPUT: usize = 2000;
pub const MAX_ARGS: usize = 64;
pub const MAX_ARG: usize = 1024;

const OPERATOR_HINT: &str = "파이프(|) · 리다이렉션(<, >) · 명령 연결(;, &)은 쓸 수 없습니다. 결과를 걸러 보려면 출력 필터를 쓰세요.";
const SUBSTITUTION_HINT: &str = "변수($)와 명령 치환($(…), 백틱)은 지원하지 않습니다. 값을 직접 입력해 주세요.";

// ── 입력 해석 ────────────────────────────────────────────────────────────────

/// 셸 문법 없이 따옴표만 해석해 인자로 나눕니다: 공백은 구분자, `'…'`는 그대로, `"…"`는 `\"`와 `\\`만 풀고, 따옴표 밖의 `\`는 다음 글자를 그대로 둡니다.
/// 따옴표 밖의 `| & ; < >`와 `$` · 백틱은 셸 문법이므로 오류로 돌려줍니다(작은따옴표 안에서는 글자 그대로입니다).
pub fn tokenize(input: &str) -> Result<Vec<String>, String> {
    if input.chars().count() > MAX_INPUT { return Err(format!("명령이 너무 깁니다({MAX_INPUT}자까지).")); }
    if input.chars().any(|ch| ch.is_control() && ch != '\t') { return Err("줄바꿈 · 제어 문자는 쓸 수 없습니다.".to_string()); }
    const UNCLOSED: &str = "따옴표가 닫히지 않았습니다.";
    let mut args: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        match ch {
            ' ' | '\t' => { if let Some(arg) = current.take() { args.push(arg); } }
            '\'' => {
                let buffer = current.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(inner) => buffer.push(inner),
                        None => return Err(UNCLOSED.to_string()),
                    }
                }
            }
            '"' => {
                let buffer = current.get_or_insert_with(String::new);
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(escaped @ ('"' | '\\')) => buffer.push(escaped),
                            Some(other) => { buffer.push('\\'); buffer.push(other); }
                            None => return Err(UNCLOSED.to_string()),
                        },
                        Some('$' | '`') => return Err(SUBSTITUTION_HINT.to_string()),
                        Some(inner) => buffer.push(inner),
                        None => return Err(UNCLOSED.to_string()),
                    }
                }
            }
            '\\' => match chars.next() {
                Some(escaped) => current.get_or_insert_with(String::new).push(escaped),
                None => return Err("명령이 역슬래시(\\)로 끝났습니다.".to_string()),
            },
            '|' | '&' | ';' | '<' | '>' => return Err(OPERATOR_HINT.to_string()),
            '$' | '`' => return Err(SUBSTITUTION_HINT.to_string()),
            other => current.get_or_insert_with(String::new).push(other),
        }
    }
    if let Some(arg) = current.take() { args.push(arg); }
    if args.len() > MAX_ARGS { return Err(format!("인자가 너무 많습니다({MAX_ARGS}개까지).")); }
    if args.iter().any(|arg| arg.chars().count() > MAX_ARG) { return Err(format!("인자 하나가 너무 깁니다({MAX_ARG}자까지).")); }
    Ok(args)
}

/// 화면에 보여 주는 형태: 안전한 글자만 있으면 그대로, 아니면 작은따옴표로 감쌉니다.
fn display_word(arg: &str) -> String {
    let plain = !arg.is_empty() && arg.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '%' | '+' | '=' | ':' | ',' | '.' | '/' | '~' | '-'));
    if plain { arg.to_string() } else { ssh::shell_quote(arg) }
}

pub fn display(args: &[String]) -> String {
    std::iter::once("docker".to_string()).chain(args.iter().map(|arg| display_word(arg))).collect::<Vec<_>>().join(" ")
}

// ── 분류 ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// 읽기만 합니다 → 바로 실행
    Read,
    /// 서버의 상태를 바꿉니다 → 확인 뒤 실행
    Change,
    /// 지우거나 서버에서 프로그램을 실행합니다 → 확인 + "실행" 입력 뒤 실행
    Destructive,
    /// 여기서는 실행하지 않습니다
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict { pub level: Level, pub reason: Option<String> }

const READ_COMMANDS: &[&str] = &["ps", "images", "inspect", "logs", "top", "stats", "port", "diff", "history", "info", "version", "events", "search", "help", "wait"];
const CHANGE_COMMANDS: &[&str] = &["start", "stop", "restart", "pause", "unpause", "kill", "rename", "update", "pull", "push", "tag", "create", "commit", "build", "save", "load", "export", "import"];
const DESTRUCTIVE_COMMANDS: &[&str] = &["run", "exec", "cp", "rm", "rmi"];
/// `docker <그룹> <동작>` 꼴의 관리 명령 묶음
const GROUPS: &[&str] = &["container", "image", "volume", "network", "system", "builder", "buildx", "context", "manifest", "plugin", "node", "service", "stack", "swarm", "secret", "config", "trust", "checkpoint"];
const READ_VERBS: &[&str] = &["ls", "list", "ps", "inspect", "logs", "top", "stats", "port", "diff", "history", "df", "du", "info", "events", "show", "version", "search"];
const DESTRUCTIVE_VERBS: &[&str] = &["rm", "remove", "prune", "rmi", "run", "exec", "cp", "leave"];
const COMPOSE_READ: &[&str] = &["ps", "ls", "logs", "top", "config", "convert", "images", "port", "version", "events", "help"];
const COMPOSE_DESTRUCTIVE: &[&str] = &["down", "rm", "run", "exec", "cp"];
/// `docker compose` 바로 뒤에 올 수 있는, 값을 따로 받는 옵션(하위 명령을 찾을 때 값까지 건너뜁니다)
const COMPOSE_VALUE_FLAGS: &[&str] = &["-f", "--file", "-p", "--project-name", "--project-directory", "--profile", "--env-file", "--parallel", "--ansi", "--progress"];

const REASON_CHANGE: &str = "서버의 컨테이너 · 이미지 · 설정을 바꿀 수 있는 명령입니다.";
const REASON_DESTRUCTIVE: &str = "컨테이너 · 이미지 · 볼륨을 지우거나 서버에서 프로그램을 실행하는 명령입니다. 되돌릴 수 없을 수 있습니다.";
const REASON_UNKNOWN: &str = "알 수 없는 docker 명령입니다. 철자를 확인해 주세요. 그래도 보내려면 확인해 주세요.";

fn verdict(level: Level, reason: Option<&str>) -> Verdict { Verdict { level, reason: reason.map(str::to_string) } }
fn blocked(reason: &str) -> Verdict { verdict(Level::Blocked, Some(reason)) }

/// `docker compose [옵션…] <하위 명령>`에서 하위 명령을 찾습니다(옵션과 그 값은 건너뜁니다).
fn compose_verb(rest: &[String]) -> Option<&str> {
    let mut index = 0;
    while index < rest.len() {
        let word = rest[index].as_str();
        if word.starts_with('-') {
            index += if COMPOSE_VALUE_FLAGS.contains(&word) { 2 } else { 1 };
        } else {
            return Some(word);
        }
    }
    None
}

pub fn classify(args: &[String]) -> Verdict {
    let Some(first) = args.first().map(String::as_str) else { return blocked("명령을 입력해 주세요."); };
    if first.starts_with('-') {
        return if args.len() == 1 && matches!(first, "--version" | "-v" | "--help" | "-h") { verdict(Level::Read, None) }
        else { blocked("첫 단어는 docker 하위 명령이어야 합니다(예: ps, logs). -H · --context 같은 전역 옵션은 쓸 수 없습니다.") };
    }
    if matches!(first, "login" | "logout") { return blocked("docker login · logout은 여기서 쓸 수 없습니다. 비밀번호는 이 앱이 다루지 않으니 서버에서 직접 로그인해 주세요."); }
    if first == "attach" { return blocked("docker attach는 여기서 쓸 수 없습니다. 중지하면 컨테이너에 종료 신호가 가므로, 로그는 logs -f로 보고 셸은 터미널 패널(⌃`)에서 여세요."); }

    if first == "compose" {
        return match compose_verb(&args[1..]) {
            None => verdict(Level::Read, None),
            Some("attach") => blocked("docker compose attach는 여기서 쓸 수 없습니다. 터미널 패널(⌃`)에서 실행해 주세요."),
            Some(verb) if COMPOSE_READ.contains(&verb) => verdict(Level::Read, None),
            Some(verb) if COMPOSE_DESTRUCTIVE.contains(&verb) => verdict(Level::Destructive, Some(REASON_DESTRUCTIVE)),
            Some(_) => verdict(Level::Change, Some(REASON_CHANGE)),
        };
    }
    if GROUPS.contains(&first) {
        let verb = args[1..].iter().map(String::as_str).find(|word| !word.starts_with('-'));
        return match verb {
            None => verdict(Level::Read, None),
            Some("attach") => blocked("docker container attach는 여기서 쓸 수 없습니다. 터미널 패널(⌃`)에서 실행해 주세요."),
            Some(verb) if READ_VERBS.contains(&verb) => verdict(Level::Read, None),
            Some(verb) if DESTRUCTIVE_VERBS.contains(&verb) => verdict(Level::Destructive, Some(REASON_DESTRUCTIVE)),
            Some(_) => verdict(Level::Change, Some(REASON_CHANGE)),
        };
    }
    if READ_COMMANDS.contains(&first) { return verdict(Level::Read, None); }
    if CHANGE_COMMANDS.contains(&first) { return verdict(Level::Change, Some(REASON_CHANGE)); }
    if DESTRUCTIVE_COMMANDS.contains(&first) { return verdict(Level::Destructive, Some(REASON_DESTRUCTIVE)); }
    verdict(Level::Change, Some(REASON_UNKNOWN))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed { pub args: Vec<String>, pub level: Level, pub reason: Option<String> }

/// 입력 한 줄을 해석합니다. 맨 앞의 `docker`는 있어도 없어도 됩니다. 해석할 수 없으면 `Blocked`와 이유를 돌려줍니다.
pub fn parse(command: &str) -> Parsed {
    let mut args = match tokenize(command) {
        Ok(args) => args,
        Err(message) => return Parsed { args: Vec::new(), level: Level::Blocked, reason: Some(message) },
    };
    if args.first().map(String::as_str) == Some("docker") { args.remove(0); }
    let Verdict { level, reason } = classify(&args);
    Parsed { args, level, reason }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    /// 실행할 수 있는 명령인지(막힘이 아님)
    pub ok: bool,
    pub level: Level,
    /// 해석한 인자(맨 앞 `docker` 제외). 화면의 자동 완성에 씁니다.
    pub args: Vec<String>,
    /// 서버에 보낼 명령을 알아보기 쉽게 정리한 것
    pub display: String,
    pub message: Option<String>,
}

pub fn check(command: &str) -> CheckResult {
    let parsed = parse(command);
    CheckResult { ok: parsed.level != Level::Blocked, level: parsed.level, display: if parsed.args.is_empty() { String::new() } else { display(&parsed.args) }, args: parsed.args, message: parsed.reason }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRequest {
    /// 화면이 정한 실행 번호(출력 이벤트를 이 번호로 구분합니다)
    pub id: String,
    pub command: String,
    #[serde(default)]
    pub confirmed: bool,
    #[serde(default)]
    pub typed: Option<String>,
}

fn valid_run_id(id: &str) -> bool { (1..=40).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')) }

/// 분류에 맞는 확인이 모두 있는지 보고, 있으면 실행할 인자를 돌려줍니다.
pub fn authorize(request: &RunRequest) -> Result<(Vec<String>, Level), String> {
    let parsed = parse(&request.command);
    match parsed.level {
        Level::Blocked => Err(parsed.reason.unwrap_or_else(|| "이 명령은 여기서 실행할 수 없습니다.".to_string())),
        Level::Read => Ok((parsed.args, Level::Read)),
        Level::Change if request.confirmed => Ok((parsed.args, Level::Change)),
        Level::Change => Err("서버의 상태를 바꿀 수 있는 명령이라 확인이 필요합니다.".to_string()),
        Level::Destructive if request.confirmed && request.typed.as_deref().map(str::trim) == Some(TYPED_WORD) => Ok((parsed.args, Level::Destructive)),
        Level::Destructive => Err(format!("위험한 명령이라 확인과 함께 \"{TYPED_WORD}\" 입력이 필요합니다.")),
    }
}

// ── 출력 해석 ────────────────────────────────────────────────────────────────

/// 바이트 덩어리를 이어 붙이며 UTF-8 글자가 덩어리 경계에서 잘려도(한글은 3바이트) 깨지지 않게 문자열로 바꿉니다. 잘못된 바이트는 U+FFFD로 바꿉니다.
#[derive(Default)]
pub struct Utf8Chunker { carry: Vec<u8> }

impl Utf8Chunker {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.carry.extend_from_slice(bytes);
        let mut out = String::new();
        let mut start = 0;
        loop {
            match std::str::from_utf8(&self.carry[start..]) {
                Ok(valid) => { out.push_str(valid); start = self.carry.len(); break; }
                Err(error) => {
                    let end = start + error.valid_up_to();
                    out.push_str(&String::from_utf8_lossy(&self.carry[start..end]));
                    start = end;
                    match error.error_len() {
                        Some(length) => { out.push('\u{fffd}'); start += length; }
                        None => break, // 글자가 덜 도착했습니다: 다음 덩어리와 이어 붙입니다.
                    }
                }
            }
        }
        self.carry.drain(..start);
        out
    }
}

/// 화면 지우기(`ESC[2J` 등)를 알리는 표시. 일반 출력에는 나오지 않으므로(들어오는 폼 피드는 버립니다) 화면은 이 글자를 만나면 그 앞을 지웁니다(`docker stats`의 갱신).
pub const CLEAR_MARK: char = '\u{c}';

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AnsiState { #[default] Normal, Escape, Csi, Osc, OscEscape, SkipOne }

/// 터미널 제어 문장(색 · 커서 이동 · 제목 …)을 지우고 화면 지우기만 `CLEAR_MARK`로 남깁니다. 덩어리 경계에서 잘려도 이어서 해석합니다.
#[derive(Default)]
pub struct AnsiFilter { state: AnsiState, params: String }

impl AnsiFilter {
    pub fn push(&mut self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match self.state {
                AnsiState::Normal => match ch {
                    '\u{1b}' => self.state = AnsiState::Escape,
                    '\n' | '\t' | '\r' => out.push(ch),
                    ch if ch.is_control() => {} // BEL · 백스페이스 · 폼 피드 등은 버립니다.
                    ch => out.push(ch),
                },
                AnsiState::Escape => match ch {
                    '[' => { self.params.clear(); self.state = AnsiState::Csi; }
                    ']' => self.state = AnsiState::Osc,
                    '(' | ')' | '*' | '+' | '#' | '%' => self.state = AnsiState::SkipOne,
                    'c' => { out.push(CLEAR_MARK); self.state = AnsiState::Normal; }
                    _ => self.state = AnsiState::Normal,
                },
                AnsiState::SkipOne => self.state = AnsiState::Normal,
                AnsiState::Csi => {
                    if ('@'..='~').contains(&ch) {
                        if ch == 'J' && matches!(self.params.as_str(), "2" | "3") { out.push(CLEAR_MARK); }
                        self.state = AnsiState::Normal;
                    } else if self.params.len() < 32 {
                        self.params.push(ch);
                    } else {
                        self.state = AnsiState::Normal;
                    }
                }
                AnsiState::Osc => match ch {
                    '\u{7}' => self.state = AnsiState::Normal,
                    '\u{1b}' => self.state = AnsiState::OscEscape,
                    _ => {}
                },
                AnsiState::OscEscape => self.state = if ch == '\\' { AnsiState::Normal } else { AnsiState::Osc },
            }
        }
        out
    }
}

#[derive(Default)]
struct Decoder { utf8: Utf8Chunker, ansi: AnsiFilter }

impl Decoder {
    fn push(&mut self, bytes: &[u8]) -> String {
        let text = self.utf8.push(bytes);
        self.ansi.push(&text)
    }
}

// ── 실행 ─────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream { Stdout, Stderr }

impl Stream {
    fn name(self) -> &'static str { match self { Stream::Stdout => "stdout", Stream::Stderr => "stderr" } }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub exit_code: Option<i32>,
    pub canceled: bool,
    pub timed_out: bool,
    pub truncated: bool,
    /// ssh · docker 접근 오류를 풀어 쓴 안내(docker 자신의 오류 메시지는 출력에 이미 있으므로 여기에 없습니다)
    pub note: Option<String>,
    pub duration: Duration,
}

/// 종료 코드와 오류 출력에서 사용자에게 도움이 되는 안내를 만듭니다. docker가 낸 평범한 오류는 출력에 이미 보이므로 `None`입니다.
fn explain_failure(exit_code: Option<i32>, stderr: &str, user: &str) -> Option<String> {
    if exit_code == Some(0) { return None; }
    let lower = stderr.to_lowercase();
    if lower.contains("the input device is not a tty") { return Some("터미널이 필요한 명령입니다. 터미널 패널(⌃`)에서 실행해 주세요.".to_string()); }
    let infrastructure = exit_code == Some(255) || exit_code == Some(127) || lower.contains("sudo:") || lower.contains("permission denied while trying to connect to the docker") || lower.contains("cannot connect to the docker daemon");
    if !infrastructure { return None; }
    docker_ports::known_failure(exit_code, stderr, user).or_else(|| (exit_code == Some(255)).then(|| "SSH 연결 중 오류가 발생했습니다. 서버 주소와 SSH 인증을 확인해 주세요.".to_string()))
}

fn spawn_pump(stream: Stream, mut source: impl Read + Send + 'static, tx: mpsc::Sender<(Stream, Vec<u8>)>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buffer = vec![0u8; 16 * 1024];
        loop {
            match source.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => { if tx.send((stream, buffer[..count].to_vec())).is_err() { break; } }
            }
        }
    })
}

/// `program args…`를 실행하며 출력을 `sink`로 흘려 보냅니다(약 40ms 단위로 모아서). `cancel`이 켜지면 · 시간 제한 · 출력 한도를 넘으면 프로세스를 죽입니다.
/// 입력(stdin)은 닫지 않고 끝까지 붙들고 있습니다: 서버 쪽 감시 스크립트가 입력이 닫히면 docker를 끝내기 때문입니다.
pub fn run_streaming(program: &str, args: &[String], limit: Duration, output_limit: usize, cancel: &AtomicBool, user: &str, sink: &mut dyn FnMut(Stream, String)) -> Result<Outcome, String> {
    let started = Instant::now();
    let mut child = Command::new(program).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| "ssh를 실행하지 못했습니다.".to_string())?;
    let _stdin = child.stdin.take();
    let (tx, rx) = mpsc::channel::<(Stream, Vec<u8>)>();
    let mut readers = Vec::new();
    if let Some(stdout) = child.stdout.take() { readers.push(spawn_pump(Stream::Stdout, stdout, tx.clone())); }
    if let Some(stderr) = child.stderr.take() { readers.push(spawn_pump(Stream::Stderr, stderr, tx.clone())); }
    drop(tx);

    let mut decoders = (Decoder::default(), Decoder::default());
    let mut queue: Vec<(Stream, String)> = Vec::new();
    let mut queued = 0usize;
    let mut last_flush = Instant::now();
    let mut total = 0usize;
    let mut stderr_tail = String::new();
    let (mut canceled, mut timed_out, mut truncated, mut killed) = (false, false, false, false);
    let mut exited: Option<(std::process::ExitStatus, Instant)> = None;

    let mut flush = |queue: &mut Vec<(Stream, String)>, queued: &mut usize, last_flush: &mut Instant| {
        for (stream, text) in queue.drain(..) { sink(stream, text); }
        *queued = 0;
        *last_flush = Instant::now();
    };

    loop {
        match rx.recv_timeout(FLUSH_INTERVAL) {
            Ok((stream, bytes)) => {
                total += bytes.len();
                if total > output_limit {
                    truncated = true; // 한도를 넘은 뒤의 출력은 버립니다.
                } else {
                    let text = match stream { Stream::Stdout => decoders.0.push(&bytes), Stream::Stderr => decoders.1.push(&bytes) };
                    if !text.is_empty() {
                        if stream == Stream::Stderr {
                            stderr_tail.push_str(&text);
                            if stderr_tail.len() > STDERR_TAIL { let cut = stderr_tail.len() - STDERR_TAIL; let cut = (cut..stderr_tail.len()).find(|index| stderr_tail.is_char_boundary(*index)).unwrap_or(stderr_tail.len()); stderr_tail.drain(..cut); }
                        }
                        queued += text.len();
                        match queue.last_mut() {
                            Some((last, existing)) if *last == stream => existing.push_str(&text),
                            _ => queue.push((stream, text)),
                        }
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !killed {
            let reason = if cancel.load(Ordering::SeqCst) { canceled = true; true } else if started.elapsed() >= limit { timed_out = true; true } else { truncated };
            if reason { killed = true; let _ = child.kill(); }
        }
        if exited.is_none() && let Ok(Some(status)) = child.try_wait() { exited = Some((status, Instant::now())); }
        if let Some((_, at)) = &exited && at.elapsed() >= DRAIN_GRACE { break; } // 출력 파이프를 붙든 자식이 남아 있어도 더 기다리지 않습니다.
        if !queue.is_empty() && (queued >= FLUSH_BYTES || last_flush.elapsed() >= FLUSH_INTERVAL) { flush(&mut queue, &mut queued, &mut last_flush); }
    }
    flush(&mut queue, &mut queued, &mut last_flush);

    let status = match exited { Some((status, _)) => Some(status), None => child.wait().ok() };
    if !killed && status.is_none() { let _ = child.kill(); }
    drop(rx);
    for reader in readers { if reader.is_finished() { let _ = reader.join(); } }
    let exit_code = status.and_then(|status| status.code());
    let note = if canceled { None }
        else if timed_out { Some(format!("시간 제한({}분)을 넘어 중단했습니다.", limit.as_secs() / 60)) }
        else if truncated { Some(format!("출력이 너무 많아({} MiB) 중단했습니다.", output_limit / (1024 * 1024))) }
        else { explain_failure(exit_code, &stderr_tail, user) };
    Ok(Outcome { exit_code, canceled, timed_out, truncated, note, duration: started.elapsed() })
}

// ── 실행 목록 · 명령 ─────────────────────────────────────────────────────────

/// 지금 실행 중인 명령들(실행 번호 → 중지 신호). 앱이 끝날 때 모두 중지합니다.
#[derive(Clone, Default)]
pub struct Consoles { runs: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> }

impl Consoles {
    fn begin(&self, id: &str) -> Result<Arc<AtomicBool>, String> {
        let mut runs = self.runs.lock().map_err(|_| "내부 상태를 읽지 못했습니다.".to_string())?;
        if runs.contains_key(id) { return Err("같은 실행 번호가 이미 쓰이고 있습니다.".to_string()); }
        if runs.len() >= MAX_CONCURRENT { return Err(format!("동시에 {MAX_CONCURRENT}개까지만 실행할 수 있습니다. 하나를 중지한 뒤 다시 시도해 주세요.")); }
        let flag = Arc::new(AtomicBool::new(false));
        runs.insert(id.to_string(), flag.clone());
        Ok(flag)
    }

    fn finish(&self, id: &str) { if let Ok(mut runs) = self.runs.lock() { runs.remove(id); } }

    pub fn cancel(&self, id: &str) -> bool {
        match self.runs.lock() { Ok(runs) => runs.get(id).map(|flag| flag.store(true, Ordering::SeqCst)).is_some(), Err(_) => false }
    }

    /// 앱을 끝낼 때: 실행 중인 명령을 모두 중지하고 잠시 정리를 기다립니다.
    pub fn shutdown(&self) {
        if let Ok(runs) = self.runs.lock() { for flag in runs.values() { flag.store(true, Ordering::SeqCst); } }
        for _ in 0..25 {
            if self.runs.lock().map(|runs| runs.is_empty()).unwrap_or(true) { break; }
            thread::sleep(Duration::from_millis(20));
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutputEvent { id: String, stream: &'static str, text: String }

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DoneEvent { id: String, exit_code: Option<i32>, duration_ms: u64, canceled: bool, timed_out: bool, truncated: bool, note: Option<String> }

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunStarted { pub id: String, pub level: Level, pub display: String }

fn enabled_target(app: &AppHandle, server_id: &str) -> Result<ssh::SshTarget, String> {
    let config = read_config(app)?;
    let profile = config.servers.iter().find(|server| server.id == server_id).ok_or_else(|| "서버를 찾지 못했습니다.".to_string())?;
    if profile.extra.get("dockerConsole") != Some(&Value::Bool(true)) { return Err("이 서버의 Docker 명령 보내기가 꺼져 있습니다. 설정 → 서버에서 켜 주세요.".to_string()); }
    ssh::target_for(profile)
}

/// 입력한 명령을 분류만 합니다(서버에 아무것도 보내지 않습니다). 화면이 "바로 실행 · 확인 필요 · 막힘"을 미리 보여 주는 데 씁니다.
#[tauri::command]
pub fn docker_console_check(command: String) -> CheckResult { check(&command) }

/// 명령을 서버에서 실행하기 시작합니다. 출력은 `docker-console-output`, 끝나면 `docker-console-done` 이벤트로 알립니다(둘 다 `id` 포함).
#[tauri::command(async)]
pub fn docker_console_run(app: AppHandle, consoles: State<'_, Consoles>, server_id: String, request: RunRequest) -> Result<RunStarted, String> {
    if !valid_run_id(&request.id) { return Err("실행 번호 형식이 올바르지 않습니다.".to_string()); }
    let target = enabled_target(&app, &server_id)?;
    let (args, level) = authorize(&request)?;
    let ssh_args = ssh::console_args(&target, &args)?;
    let registry = consoles.inner().clone();
    let cancel = registry.begin(&request.id)?;
    let id = request.id.clone();
    let started = RunStarted { id: id.clone(), level, display: display(&args) };
    let user = target.user.clone();
    thread::spawn(move || {
        let mut emit_output = |stream: Stream, text: String| { let _ = app.emit("docker-console-output", OutputEvent { id: id.clone(), stream: stream.name(), text }); };
        let result = run_streaming(ssh::SSH_PROGRAM, &ssh_args, RUN_LIMIT, OUTPUT_LIMIT, &cancel, &user, &mut emit_output);
        let done = match result {
            Ok(outcome) => DoneEvent { id: id.clone(), exit_code: outcome.exit_code, duration_ms: outcome.duration.as_millis() as u64, canceled: outcome.canceled, timed_out: outcome.timed_out, truncated: outcome.truncated, note: outcome.note },
            Err(message) => DoneEvent { id: id.clone(), exit_code: None, duration_ms: 0, canceled: false, timed_out: false, truncated: false, note: Some(message) },
        };
        registry.finish(&id);
        let _ = app.emit("docker-console-done", done);
    });
    Ok(started)
}

/// 실행 중인 명령을 중지합니다(ssh를 끊고, 서버 쪽 감시 스크립트가 docker를 끝냅니다).
#[tauri::command]
pub fn docker_console_cancel(consoles: State<'_, Consoles>, id: String) -> bool { consoles.cancel(&id) }

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write, os::unix::fs::PermissionsExt, path::{Path, PathBuf}};

    fn words(input: &str) -> Vec<String> { tokenize(input).unwrap() }
    fn level(input: &str) -> Level { parse(input).level }

    #[test]
    fn tokens_follow_quotes_without_shell_syntax() {
        assert_eq!(words("ps -a"), ["ps", "-a"]);
        assert_eq!(words("  logs   --tail  100\tnginx "), ["logs", "--tail", "100", "nginx"]);
        assert_eq!(words(r#"ps --format '{{.Names}} | {{.Status}}'"#), ["ps", "--format", "{{.Names}} | {{.Status}}"]);
        assert_eq!(words(r#"exec web sh -c "echo \"hi\" \\ done""#), ["exec", "web", "sh", "-c", r#"echo "hi" \ done"#]);
        assert_eq!(words(r"run my\ image"), ["run", "my image"]);
        assert_eq!(words("run '' x"), ["run", "", "x"]);
        assert_eq!(words("a'b c'd"), ["ab cd"]);
        assert_eq!(words("run -e 'PASS=a$b'"), ["run", "-e", "PASS=a$b"]);
        assert!(words("").is_empty());
        assert!(words("   ").is_empty());
    }

    #[test]
    fn shell_syntax_and_bad_input_are_refused_with_a_reason() {
        for bad in ["ps | grep x", "ps > out", "ps < in", "ps; reboot", "ps && reboot", "ps &", "ps `id`", "ps $(id)", "ps $HOME", r#"ps "$HOME""#, r#"ps "`id`""#] {
            assert!(tokenize(bad).is_err(), "{bad}");
        }
        for bad in ["ps 'abc", "ps \"abc", "ps abc\\", "ps a\nb", "ps a\rb", "ps a\u{0}b", "ps \u{1b}[31m"] { assert!(tokenize(bad).is_err(), "{bad:?}"); }
        assert!(tokenize(&"a".repeat(MAX_INPUT + 1)).is_err());
        assert!(tokenize(&vec!["a"; MAX_ARGS + 1].join(" ")).is_err());
        assert!(tokenize(&format!("x {}", "a".repeat(MAX_ARG + 1))).is_err());
        assert!(tokenize(&vec!["a"; MAX_ARGS].join(" ")).is_ok());
    }

    #[test]
    fn display_quotes_only_what_needs_it() {
        assert_eq!(display(&words("ps -a")), "docker ps -a");
        assert_eq!(display(&words(r#"ps --format '{{.Names}}'"#)), "docker ps --format '{{.Names}}'");
        assert_eq!(display(&["exec".to_string(), "it's".to_string(), String::new()]), "docker exec 'it'\\''s' ''");
        assert_eq!(display(&words("compose -f ~/stack/compose.yml up -d")), "docker compose -f ~/stack/compose.yml up -d");
    }

    #[test]
    fn read_commands_run_immediately() {
        for ok in ["ps", "ps -a", "docker ps -a", "images", "inspect nginx", "logs -f --tail 100 nginx", "top nginx", "stats --no-stream", "port nginx", "diff nginx", "history nginx", "info", "version", "events --since 1m", "search nginx", "help", "--version", "-v", "--help", "-h",
            "container ls", "container ls -a", "container inspect x", "image ls", "image inspect x", "image history x", "volume ls", "volume inspect x", "network ls", "network inspect bridge", "system df", "system info", "system events", "context ls",
            "compose ps", "compose -f ~/a/compose.yml ps", "compose --project-name x logs -f web", "compose config", "compose ls", "compose top", "container", "compose", "wait web", "buildx ls", "builder du"] {
            assert_eq!(level(ok), Level::Read, "{ok}");
        }
    }

    #[test]
    fn state_changing_commands_need_confirmation() {
        for change in ["start web", "stop web", "restart web", "pause web", "unpause web", "kill web", "rename a b", "update --memory 1g web", "pull nginx", "push me/img", "tag a b", "create nginx", "commit web img", "build .", "save img", "load", "export web", "import x",
            "container start web", "container stop web", "container restart web", "container kill web", "container pause web", "image pull nginx", "image tag a b", "image build .", "volume create v", "network create n", "network connect n web", "network disconnect n web", "context use x", "buildx build .",
            "compose up -d", "compose restart web", "compose -f x.yml stop", "compose pull", "compose build", "compose start", "compose kill", "compose pause", "foobar", "psx"] {
            assert_eq!(level(change), Level::Change, "{change}");
        }
        assert!(parse("foobar").reason.unwrap().contains("알 수 없는"));
    }

    #[test]
    fn destructive_commands_need_a_typed_confirmation() {
        for danger in ["rm web", "rm -f web", "rmi nginx", "run -d nginx", "run alpine echo hi", "exec web ls", "exec web nginx -t", "cp web:/a ./b", "container rm web", "container prune", "container run x", "container exec web ls", "container cp a b",
            "image rm x", "image prune -a", "volume rm v", "volume prune", "network rm n", "network prune", "system prune -a", "builder prune", "buildx prune", "context rm x", "swarm leave", "node rm n",
            "compose down", "compose down -v", "compose -f x.yml rm -f", "compose run web sh", "compose exec web ls", "compose --profile x down"] {
            assert_eq!(level(danger), Level::Destructive, "{danger}");
        }
    }

    #[test]
    fn credentials_attach_and_global_options_are_blocked() {
        for no in ["login", "login -u me", "logout", "attach web", "container attach web", "compose attach web", "-H tcp://x:2375 ps", "--host=tcp://x ps", "--context other ps", "-c other ps", "--config /tmp ps", "--tlsverify ps", "-D ps", "--version x", "-x"] {
            assert_eq!(level(no), Level::Blocked, "{no}");
            assert!(parse(no).reason.is_some(), "{no}");
        }
        assert_eq!(level(""), Level::Blocked);
        assert_eq!(level("docker"), Level::Blocked);
        assert_eq!(level("ps | grep x"), Level::Blocked);
    }

    #[test]
    fn a_leading_docker_word_is_optional_and_only_the_first_is_dropped() {
        assert_eq!(parse("docker ps -a").args, ["ps", "-a"]);
        assert_eq!(parse("ps -a").args, ["ps", "-a"]);
        assert_eq!(parse("docker docker ps").level, Level::Change); // 두 번째 docker는 알 수 없는 하위 명령
    }

    fn request(command: &str, confirmed: bool, typed: Option<&str>) -> RunRequest { RunRequest { id: "r1".into(), command: command.into(), confirmed, typed: typed.map(str::to_string) } }

    #[test]
    fn confirmation_levels_are_enforced_here_not_in_the_webview() {
        assert!(authorize(&request("ps", false, None)).is_ok());
        assert!(authorize(&request("restart web", false, None)).is_err());
        assert!(authorize(&request("restart web", true, None)).is_ok());
        assert!(authorize(&request("rm web", true, None)).is_err());
        assert!(authorize(&request("rm web", false, Some("실행"))).is_err());
        assert!(authorize(&request("rm web", true, Some("삭제"))).is_err());
        assert_eq!(authorize(&request("rm web", true, Some(" 실행 "))).unwrap(), (vec!["rm".to_string(), "web".to_string()], Level::Destructive));
        assert!(authorize(&request("login", true, Some("실행"))).is_err());
        assert!(authorize(&request("ps | x", true, Some("실행"))).is_err());
        assert!(valid_run_id("abc-123_X"));
        for bad in ["", "a b", "a;b", &"a".repeat(41), "한글"] { assert!(!valid_run_id(bad), "{bad}"); }
    }

    #[test]
    fn check_reports_level_display_and_reason() {
        let result = check("docker logs --tail 50 'my app'");
        assert!(result.ok);
        assert_eq!(result.level, Level::Read);
        assert_eq!(result.display, "docker logs --tail 50 'my app'");
        let result = check("ps | grep x");
        assert!(!result.ok);
        assert_eq!(result.level, Level::Blocked);
        assert!(result.message.unwrap().contains("파이프"));
        assert_eq!(check("").display, "");
    }

    #[test]
    fn registry_limits_concurrency_and_cancels() {
        let consoles = Consoles::default();
        let flags: Vec<_> = (0..MAX_CONCURRENT).map(|index| consoles.begin(&format!("r{index}")).unwrap()).collect();
        assert!(consoles.begin("r0").is_err(), "같은 번호");
        assert!(consoles.begin("extra").unwrap_err().contains("동시에"));
        assert!(consoles.cancel("r1"));
        assert!(flags[1].load(Ordering::SeqCst) && !flags[0].load(Ordering::SeqCst));
        assert!(!consoles.cancel("none"));
        consoles.finish("r1");
        assert!(consoles.begin("again").is_ok());
        consoles.shutdown(); // 실행 목록이 비지 않아도 오래 막히지 않습니다.
        assert!(flags.iter().all(|flag| flag.load(Ordering::SeqCst)));
    }

    #[test]
    fn utf8_survives_any_chunk_boundary() {
        let text = "한글 로그 ✓ docker 🐳 끝\n";
        let bytes = text.as_bytes();
        for split in 0..=bytes.len() {
            let mut chunker = Utf8Chunker::default();
            let joined = format!("{}{}", chunker.push(&bytes[..split]), chunker.push(&bytes[split..]));
            assert_eq!(joined, text, "split {split}");
        }
        let mut chunker = Utf8Chunker::default();
        assert_eq!(chunker.push(&[b'a', 0xff, b'b']), "a\u{fffd}b");
        let mut many = Utf8Chunker::default();
        let joined: String = bytes.iter().map(|byte| many.push(&[*byte])).collect();
        assert_eq!(joined, text);
    }

    #[test]
    fn terminal_control_text_is_removed_and_screen_clears_are_marked() {
        let mut filter = AnsiFilter::default();
        assert_eq!(filter.push("\u{1b}[31mred\u{1b}[0m plain \u{1b}[1;32mgreen\u{1b}[m"), "red plain green");
        assert_eq!(filter.push("a\u{7}b\u{8}c\tt\r\nnext"), "abc\tt\r\nnext");
        assert_eq!(filter.push("\u{1b}]0;title\u{7}x\u{1b}]8;;http://a\u{1b}\\y"), "xy");
        assert_eq!(filter.push("\u{1b}(Bz\u{1b}=w\u{1b}[?25lq\u{1b}[10;20Hr"), "zwqr");
        assert_eq!(filter.push("\u{1b}[2J\u{1b}[Hframe"), format!("{CLEAR_MARK}frame"));
        assert_eq!(filter.push("\u{1b}[3Jx"), format!("{CLEAR_MARK}x"));
        assert_eq!(filter.push("\u{1b}[Kerase\u{1b}[0Jmore"), "erasemore");
        assert_eq!(filter.push("form\u{c}feed"), "formfeed", "들어오는 폼 피드는 화면 지우기로 오해되지 않게 버립니다");
        // 덩어리 경계에서 잘려도 같은 결과
        let mut split = AnsiFilter::default();
        let joined = ["\u{1b}", "[", "2", "J", "\u{1b}[3", "1mA", "\u{1b}]0;t", "itle\u{7}B"].iter().map(|part| split.push(part)).collect::<String>();
        assert_eq!(joined, format!("{CLEAR_MARK}AB"));
        // 끝나지 않는 제어 문장이 뒤의 글을 삼키지 않습니다
        let mut broken = AnsiFilter::default();
        assert!(broken.push(&format!("\u{1b}[{}x ok", "9".repeat(40))).ends_with("x ok"));
    }

    #[test]
    fn failures_are_explained_only_when_the_output_does_not_already() {
        assert_eq!(explain_failure(Some(0), "anything", "kim"), None);
        assert_eq!(explain_failure(Some(1), "Error response from daemon: No such container: x", "kim"), None);
        assert_eq!(explain_failure(Some(125), "docker: invalid reference format", "kim"), None);
        assert!(explain_failure(Some(1), "the input device is not a TTY", "kim").unwrap().contains("터미널"));
        assert!(explain_failure(Some(255), "ssh: connect to host 10.0.0.1 port 22: Connection refused", "kim").unwrap().contains("연결하지 못했습니다"));
        assert!(explain_failure(Some(255), "kim@host: Permission denied (publickey).", "kim").unwrap().contains("인증"));
        assert!(explain_failure(Some(255), "weird", "kim").unwrap().contains("SSH 연결 중 오류"));
        assert!(explain_failure(Some(1), "permission denied while trying to connect to the Docker daemon socket", "kim").unwrap().contains("docker 그룹"));
        assert!(explain_failure(Some(127), "sh: 1: docker: not found", "kim").unwrap().contains("찾지 못했습니다"));
        assert!(explain_failure(Some(1), "sudo: a password is required", "kim").unwrap().contains("sudo"));
        assert_eq!(explain_failure(Some(1), "context deadline exceeded: request timed out", "kim"), None, "docker 자신의 시간 초과를 SSH 문제로 오해하지 않습니다");
    }

    // ── 서버 쪽 감시 스크립트 · 실행기 시험(진짜 sh와 가짜 docker · 가짜 ssh) ─────────────────

    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("hsm-console-{name}-{}-{}", std::process::id(), Instant::now().elapsed().as_nanos() ^ rand_tag()));
            fs::create_dir_all(&dir).unwrap();
            Sandbox(dir)
        }
        fn script(&self, name: &str, body: &str) -> String {
            let path = self.0.join(name);
            let mut file = fs::File::create(&path).unwrap();
            file.write_all(format!("#!/bin/sh\n{body}\n").as_bytes()).unwrap();
            drop(file);
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            path.to_string_lossy().into_owned()
        }
        fn path(&self, name: &str) -> PathBuf { self.0.join(name) }
    }
    impl Drop for Sandbox { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
    fn rand_tag() -> u128 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) }

    fn target(docker: &str) -> ssh::SshTarget { ssh::SshTarget { host: "10.0.0.5".into(), port: 22, user: "kim".into(), docker_command: docker.into() } }
    fn alive(pid: &str) -> bool { Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().map(|status| status.success()).unwrap_or(false) }
    fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool { let start = Instant::now(); while start.elapsed() < limit { if done() { return true; } thread::sleep(Duration::from_millis(25)); } done() }

    /// 서버의 로그인 셸이 하는 일을 흉내 냅니다: 원격 명령 문자열 전체를 `sh -c`로 해석합니다(입력 파이프는 열어 둠).
    fn run_remote(command: &str) -> std::process::Child {
        Command::new("sh").arg("-c").arg(command).env("HOME", "/home/kim").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()
    }
    fn output_of(mut child: std::process::Child) -> (Option<i32>, String, String) {
        let stdin = child.stdin.take();
        let mut out = String::new();
        let mut err = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
        child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
        let code = child.wait().unwrap().code();
        drop(stdin);
        (code, out, err)
    }

    #[test]
    fn the_remote_command_passes_every_argument_through_untouched() {
        let sandbox = Sandbox::new("quote");
        let docker = sandbox.script("fake-docker", r#"for a in "$@"; do printf '[%s]\n' "$a"; done"#);
        let nasty: Vec<String> = ["ps", "-a", "a b", "it's", "$(id)", "`id`", ";rm -rf /", "x && y", "'; touch /tmp/pwned; '", "한글 인자", "", "*", "a|b", "~tilde", "~/stack/x.yml", "~"].iter().map(|arg| arg.to_string()).collect();
        let remote = ssh::console_remote_command(&target(&docker), &nasty);
        let (code, out, err) = output_of(run_remote(&remote));
        assert_eq!(code, Some(0), "{err}");
        let expected: String = nasty.iter().map(|arg| { let shown = if arg == "~" { "/home/kim".to_string() } else if let Some(rest) = arg.strip_prefix("~/") { format!("/home/kim/{rest}") } else { arg.clone() }; format!("[{shown}]\n") }).collect();
        assert_eq!(out, expected);
        assert!(!Path::new("/tmp/pwned").exists());
    }

    #[test]
    fn the_remote_command_has_no_unquoted_user_text() {
        let args = vec!["exec".to_string(), "x'; reboot; echo '".to_string(), "$(reboot)".to_string()];
        let command = ssh::console_remote_command(&target("sudo -n docker"), &args);
        assert!(command.starts_with("sh -c '") && command.contains("' sh 'sudo -n docker' 'exec' "), "{command}");
        assert!(command.ends_with(r#"'x'\''; reboot; echo '\'''  '$(reboot)'"#.replace("  ", " ").as_str()), "{command}");
        assert!(!ssh::CONSOLE_SCRIPT.contains('\''), "감시 스크립트는 작은따옴표 없이 쓰여야 바깥을 작은따옴표로 감쌀 수 있습니다");
        let ssh_args = ssh::console_args(&target("docker"), &["ps".to_string()]).unwrap();
        assert_eq!(&ssh_args[..6], ["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", "-o", "ServerAliveInterval=5"]);
        assert!(ssh_args.contains(&"-T".to_string()) && ssh_args.contains(&"--".to_string()) && ssh_args.contains(&"kim@10.0.0.5".to_string()));
        assert!(ssh::console_args(&target("docker"), &[]).is_err());
        assert!(ssh::console_args(&target("docker"), &["a\nb".to_string()]).is_err());
        assert!(ssh::console_args(&target("docker"), &["a\0b".to_string()]).is_err());
        assert!(ssh::console_args(&target("docker"), &vec!["a".to_string(); 65]).is_err());
    }

    #[test]
    fn exit_codes_and_both_streams_come_back_and_docker_gets_no_input() {
        let sandbox = Sandbox::new("exit");
        let docker = sandbox.script("fake-docker", r#"echo "to-out $1"; echo "to-err" >&2; cat; exit 3"#);
        let (code, out, err) = output_of(run_remote(&ssh::console_remote_command(&target(&docker), &["hello".to_string()])));
        assert_eq!(code, Some(3));
        assert_eq!(out, "to-out hello\n", "`cat`이 입력을 기다리며 멈추지 않아야 합니다");
        assert_eq!(err, "to-err\n");
        let (code, _, err) = output_of(run_remote(&ssh::console_remote_command(&target("/no/such/docker"), &["ps".to_string()])));
        assert_eq!(code, Some(127), "{err}");
    }

    #[test]
    fn closing_the_connection_ends_docker_on_the_server() {
        let sandbox = Sandbox::new("watchdog");
        let pid_file = sandbox.path("pid");
        let docker = sandbox.script("fake-docker", &format!(r#"echo $$ > '{}'; echo started; exec sleep 60"#, pid_file.display()));
        let mut child = run_remote(&ssh::console_remote_command(&target(&docker), &["logs".to_string(), "-f".to_string()]));
        let mut stdout = child.stdout.take().unwrap();
        let mut first = [0u8; 8];
        stdout.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"started\n");
        let pid = fs::read_to_string(&pid_file).unwrap().trim().to_string();
        assert!(alive(&pid), "연결이 열려 있는 동안은 docker가 계속 돕니다");
        thread::sleep(Duration::from_millis(300));
        assert!(alive(&pid));
        drop(child.stdin.take()); // 연결이 끊긴 것과 같습니다(ssh가 죽으면 서버의 입력이 닫힙니다).
        assert!(wait_until(Duration::from_secs(5), || !alive(&pid)), "입력이 닫히면 감시 스크립트가 docker를 끝내야 합니다");
        let started = Instant::now();
        let status = child.wait().unwrap();
        assert!(started.elapsed() < Duration::from_secs(3), "ssh 세션도 곧 끝나야 합니다(출력 파이프를 붙든 프로세스가 없어야 함)");
        assert_ne!(status.code(), Some(0));
    }

    #[test]
    fn finishing_normally_leaves_nothing_behind_even_while_the_connection_stays_open() {
        let sandbox = Sandbox::new("normal");
        let docker = sandbox.script("fake-docker", "echo done");
        let mut child = run_remote(&ssh::console_remote_command(&target(&docker), &["ps".to_string()]));
        let mut out = String::new();
        child.stdout.take().unwrap().read_to_string(&mut out).unwrap(); // 출력 파이프가 닫혀야 읽기가 끝납니다.
        assert_eq!(out, "done\n");
        assert_eq!(child.wait().unwrap().code(), Some(0));
    }

    fn run_with(sandbox: &Sandbox, body: &str, limit: Duration, cap: usize, cancel_after: Option<Duration>) -> (Outcome, Vec<(Stream, String)>) {
        let program = sandbox.script("fake-ssh", body);
        let cancel = Arc::new(AtomicBool::new(false));
        if let Some(after) = cancel_after { let flag = cancel.clone(); thread::spawn(move || { thread::sleep(after); flag.store(true, Ordering::SeqCst); }); }
        let mut events: Vec<(Stream, String)> = Vec::new();
        let outcome = run_streaming(&program, &[], limit, cap, &cancel, "kim", &mut |stream, text| events.push((stream, text))).unwrap();
        (outcome, events)
    }

    #[test]
    fn output_streams_in_order_while_the_command_is_still_running() {
        let sandbox = Sandbox::new("stream");
        let program = sandbox.script("fake-ssh", r#"printf 'one\n'; sleep 0.4; printf 'two\n'; printf 'oops\n' >&2; exit 3"#);
        let cancel = AtomicBool::new(false);
        let mut arrivals: Vec<(Instant, Stream, String)> = Vec::new();
        let outcome = run_streaming(&program, &[], Duration::from_secs(10), OUTPUT_LIMIT, &cancel, "kim", &mut |stream, text| arrivals.push((Instant::now(), stream, text))).unwrap();
        assert_eq!(outcome.exit_code, Some(3));
        assert!(!outcome.canceled && !outcome.timed_out && !outcome.truncated);
        assert_eq!(outcome.note, None, "docker가 낸 평범한 오류는 출력에 이미 있습니다");
        let stdout: String = arrivals.iter().filter(|(_, stream, _)| *stream == Stream::Stdout).map(|(_, _, text)| text.as_str()).collect();
        assert_eq!(stdout, "one\ntwo\n");
        assert!(arrivals.iter().any(|(_, stream, text)| *stream == Stream::Stderr && text == "oops\n"));
        // 첫 줄은 명령이 끝나기를 기다리지 않고 먼저 도착합니다(새로 만든 스크립트의 첫 실행이 느릴 수 있어 절대 시각이 아니라 두 줄 사이의 간격으로 봅니다).
        let first = arrivals.iter().find(|(_, _, text)| text.contains("one")).unwrap().0;
        let second = arrivals.iter().find(|(_, _, text)| text.contains("two")).unwrap().0;
        assert!(second.duration_since(first) >= Duration::from_millis(250), "{:?}", second.duration_since(first));
    }

    #[test]
    fn terminal_codes_and_korean_text_are_cleaned_on_the_way() {
        let sandbox = Sandbox::new("clean");
        let (outcome, events) = run_with(&sandbox, r#"printf '\033[2J\033[H\033[32m한글 상태\033[0m\n'"#, Duration::from_secs(10), OUTPUT_LIMIT, None);
        assert_eq!(outcome.exit_code, Some(0));
        let text: String = events.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(text, format!("{CLEAR_MARK}한글 상태\n"));
    }

    #[test]
    fn stopping_kills_the_process_quickly_and_is_not_reported_as_a_failure() {
        let sandbox = Sandbox::new("cancel");
        let program = sandbox.script("fake-ssh", "echo first; exec sleep 60");
        let cancel = AtomicBool::new(false);
        let mut pressed: Option<Instant> = None;
        let mut text = String::new();
        // 첫 출력이 도착하면 "중지"를 누릅니다(새 스크립트의 첫 실행이 느려도 흔들리지 않도록 시각이 아니라 출력을 기준으로 합니다).
        let outcome = run_streaming(&program, &[], Duration::from_secs(120), OUTPUT_LIMIT, &cancel, "kim", &mut |_, chunk| {
            text.push_str(&chunk);
            if pressed.is_none() { pressed = Some(Instant::now()); cancel.store(true, Ordering::SeqCst); }
        }).unwrap();
        assert!(pressed.unwrap().elapsed() < Duration::from_secs(3), "{:?}", pressed.unwrap().elapsed());
        assert!(outcome.canceled && !outcome.timed_out);
        assert_eq!(outcome.note, None);
        assert_eq!(text, "first\n");
    }

    #[test]
    fn a_runaway_command_hits_the_time_limit() {
        let sandbox = Sandbox::new("limit");
        let begin = Instant::now();
        let (outcome, _) = run_with(&sandbox, "exec sleep 60", Duration::from_millis(300), OUTPUT_LIMIT, None);
        assert!(begin.elapsed() < Duration::from_secs(3));
        assert!(outcome.timed_out && !outcome.canceled);
        assert!(outcome.note.unwrap().contains("시간 제한"));
    }

    #[test]
    fn huge_output_is_cut_off_and_the_process_is_killed() {
        let sandbox = Sandbox::new("cap");
        let begin = Instant::now();
        let (outcome, events) = run_with(&sandbox, "exec yes 'a line of log output'", Duration::from_secs(60), 100 * 1024, None);
        assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", begin.elapsed());
        assert!(outcome.truncated);
        assert!(outcome.note.unwrap().contains("출력이 너무 많아"));
        let delivered: usize = events.iter().map(|(_, text)| text.len()).sum();
        assert!(delivered <= 100 * 1024 + 16 * 1024, "한도를 넘긴 출력은 버립니다: {delivered}");
    }

    #[test]
    fn ssh_level_failures_come_with_what_to_do() {
        let sandbox = Sandbox::new("sshfail");
        let (outcome, events) = run_with(&sandbox, "echo 'ssh: connect to host 10.0.0.5 port 22: Connection refused' >&2; exit 255", Duration::from_secs(10), OUTPUT_LIMIT, None);
        assert_eq!(outcome.exit_code, Some(255));
        assert!(outcome.note.unwrap().contains("SSH로 서버에 연결하지 못했습니다"));
        assert!(events.iter().any(|(stream, text)| *stream == Stream::Stderr && text.contains("Connection refused")));
    }

    #[test]
    fn a_missing_program_is_reported_instead_of_panicking() {
        let cancel = AtomicBool::new(false);
        let result = run_streaming("/no/such/ssh", &[], Duration::from_secs(1), 1024, &cancel, "kim", &mut |_, _| {});
        assert_eq!(result.unwrap_err(), "ssh를 실행하지 못했습니다.");
    }

    /// 실제 `ssh`로 임시 loopback `sshd`에 접속하는 확인(수동): `apps/desktop/tests/e2e-console-ssh.sh`가 환경을 만들고 이 시험을 `--ignored`로 실행합니다.
    #[test]
    #[ignore = "실제 ssh · sshd가 필요합니다(tests/e2e-console-ssh.sh로 실행)"]
    fn e2e_real_ssh_loopback() {
        let port: u16 = std::env::var("HSM_E2E_PORT").unwrap().parse().unwrap();
        let docker = std::env::var("HSM_E2E_DOCKER").unwrap();
        let pid_file = PathBuf::from(std::env::var("HSM_E2E_PIDFILE").unwrap());
        let user = std::env::var("USER").unwrap();
        let target = ssh::SshTarget { host: "127.0.0.1".into(), port, user: user.clone(), docker_command: docker };
        let go = |command: &str, limit: Duration, cancel_on: Option<&str>| -> (Outcome, String, String) {
            let parsed = parse(command);
            assert_ne!(parsed.level, Level::Blocked, "{command}");
            let args = ssh::console_args(&target, &parsed.args).unwrap();
            let cancel = AtomicBool::new(false);
            let (mut out, mut err) = (String::new(), String::new());
            let outcome = run_streaming(ssh::SSH_PROGRAM, &args, limit, OUTPUT_LIMIT, &cancel, &user, &mut |stream, text| {
                match stream { Stream::Stdout => out.push_str(&text), Stream::Stderr => err.push_str(&text) }
                if let Some(needle) = cancel_on && out.contains(needle) { cancel.store(true, Ordering::SeqCst); }
            }).unwrap();
            (outcome, out, err)
        };
        // 1. 읽기 명령
        let (outcome, out, err) = go("ps -a", Duration::from_secs(20), None);
        println!("1) ps: {:?} out={out:?} err={err:?}", outcome.exit_code);
        assert_eq!(outcome.exit_code, Some(0), "{err}");
        assert!(out.contains("CONTAINER ID") && out.contains("web"));
        // 2. 인자 전달(따옴표 · 공백 · 셸 문자 · 한글 · ~)
        let (outcome, out, err) = go(r#"args 'a b' "it's" '$(id)' ';x' 한글 '' ~/x"#, Duration::from_secs(20), None);
        println!("2) args: {:?} out={out:?} err={err:?}", outcome.exit_code);
        let home = std::env::var("HOME").unwrap();
        assert_eq!(out, format!("[a b]\n[it's]\n[$(id)]\n[;x]\n[한글]\n[]\n[{home}/x]\n"));
        // 3. 종료 코드와 stderr
        let (outcome, out, err) = go("fail", Duration::from_secs(20), None);
        println!("3) fail: {:?} out={out:?} err={err:?} note={:?}", outcome.exit_code, outcome.note);
        assert_eq!(outcome.exit_code, Some(3));
        assert_eq!(err, "boom\n");
        assert_eq!(outcome.note, None);
        // 4. 입력이 열려 있어 2초 걸리는 명령이 중간에 끊기지 않음
        let (outcome, out, _) = go("slow", Duration::from_secs(20), None);
        println!("4) slow: {:?} out={out:?}", outcome.exit_code);
        assert_eq!((outcome.exit_code, out.as_str()), (Some(0), "done\n"));
        // 5. 중지: ssh를 끊으면 서버의 docker(logs -f)가 끝나야 합니다.
        let _ = fs::remove_file(&pid_file);
        let begun = Instant::now();
        let (outcome, out, _) = go("logs -f web", Duration::from_secs(60), Some("line 2"));
        println!("5) logs -f canceled: canceled={} exit={:?} after {:?} out={out:?}", outcome.canceled, outcome.exit_code, begun.elapsed());
        assert!(outcome.canceled && outcome.note.is_none());
        let pid = fs::read_to_string(&pid_file).unwrap().trim().to_string();
        assert!(!pid.is_empty());
        let gone = wait_until(Duration::from_secs(8), || !alive(&pid));
        println!("5) remote docker pid {pid} gone after cancel: {gone}");
        assert!(gone, "서버의 docker가 중지 뒤에도 남았습니다");
        // 6. 서버의 docker가 없을 때
        let missing = ssh::SshTarget { docker_command: "/no/such/docker".into(), ..target.clone() };
        let args = ssh::console_args(&missing, &["ps".to_string()]).unwrap();
        let cancel = AtomicBool::new(false);
        let (mut err, mut out) = (String::new(), String::new());
        let outcome = run_streaming(ssh::SSH_PROGRAM, &args, Duration::from_secs(20), OUTPUT_LIMIT, &cancel, &user, &mut |stream, text| { match stream { Stream::Stdout => out.push_str(&text), Stream::Stderr => err.push_str(&text) } }).unwrap();
        println!("6) missing docker: {:?} err={err:?} note={:?}", outcome.exit_code, outcome.note);
        assert_eq!(outcome.exit_code, Some(127));
        assert!(outcome.note.unwrap().contains("찾지 못했습니다"));
        // 7. 연결할 수 없는 포트
        let refused = ssh::SshTarget { port: 1, ..target.clone() };
        let args = ssh::console_args(&refused, &["ps".to_string()]).unwrap();
        let outcome = run_streaming(ssh::SSH_PROGRAM, &args, Duration::from_secs(20), OUTPUT_LIMIT, &AtomicBool::new(false), &user, &mut |_, _| {}).unwrap();
        println!("7) refused: {:?} note={:?}", outcome.exit_code, outcome.note);
        assert_eq!(outcome.exit_code, Some(255));
        assert!(outcome.note.unwrap().contains("연결하지 못했습니다"));
    }

    #[test]
    fn the_ssh_input_stays_open_for_the_whole_run() {
        // 입력이 일찍 닫히면 서버 쪽 감시 스크립트가 docker를 바로 끝내 버립니다. 가짜 ssh가 입력을 2초까지 기다려 보고, 얼마나 기다렸는지 알립니다.
        let sandbox = Sandbox::new("stdin");
        let (outcome, events) = run_with(&sandbox, r#"s=$(date +%s); read -r -t 2 line; e=$(date +%s); echo "waited:$((e-s))""#, Duration::from_secs(20), OUTPUT_LIMIT, None);
        let text: String = events.iter().map(|(_, text)| text.as_str()).collect();
        let waited: i64 = text.trim().strip_prefix("waited:").unwrap_or_else(|| panic!("{text:?}")).parse().unwrap();
        assert!(waited >= 2, "입력이 닫혀 있었습니다(기다린 시간 {waited}초)");
        assert_eq!(outcome.exit_code, Some(0));
    }
}
