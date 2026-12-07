//! 서버 재시동 · 종료. 서버에 SSH로 전원 명령 하나를 보내고, 서버가 실제로 내려갔다가(재시동은 다시) 올라오는 것을
//! 지켜봅니다. 진행 상태는 이 모듈이 소유하고 `power-state` 이벤트로 모든 창에 알립니다.
//!
//! - 명령은 서버별 SSH 설정으로 한 번만 실행합니다(BatchMode: 비밀번호를 묻지 않고, 앱은 어떤 비밀번호도 다루지 않습니다).
//!   서버에는 이 명령 하나만 비밀번호 없이 허용하는 sudoers 규칙을 두는 것을 권장합니다.
//! - 실행할 명령과 접속 대상은 프런트엔드가 보낸 값이 아니라 저장된 설정에서 읽고, 형식을 다시 검증합니다.
//! - 성공 여부는 ssh 종료 코드가 아니라 서버가 실제로 응답을 멈췄는지, 다시 응답하는지로 판단합니다.
//!   종료되는 서버는 연결이 끊기며 255로 끝나는 일이 흔합니다.

use std::{
    collections::HashMap,
    io::Read,
    net::{TcpStream, ToSocketAddrs},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{read_config, ssh};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action { Reboot, Shutdown }

impl Action {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "reboot" => Ok(Self::Reboot),
            "shutdown" => Ok(Self::Shutdown),
            _ => Err("알 수 없는 전원 작업입니다.".to_string()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    /// ssh로 전원 명령을 보내는 중
    Sending,
    /// 명령을 보냈고 서버가 응답을 멈추길 기다리는 중
    Stopping,
    /// (재시동) 서버가 내려갔고 다시 켜지길 기다리는 중
    Booting,
    /// (종료) 서버가 꺼졌습니다. 다시 켜지면 알려 줍니다.
    Off,
    /// 서버는 다시 켜졌고 에이전트 응답을 기다리는 중
    Reconnecting,
    /// 끝
    Done,
    /// (재시동) 5분 안에 돌아오지 않았지만 계속 기다리는 중
    Overdue,
    Failed,
}

impl Phase {
    fn active(self) -> bool { !matches!(self, Self::Done | Self::Failed) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

fn failure(code: &'static str, message: &str) -> Failure { Failure { code, message: message.to_string() } }

/// 단계마다 기다릴 시간. 시험에서는 짧게 바꿔 씁니다.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// 명령을 보낸 뒤 서버가 응답을 멈추길 기다리는 한도
    pub stop_timeout: Duration,
    /// 재시동 후 이 시간이 지나도 돌아오지 않으면 `Overdue`
    pub overdue_after: Duration,
    /// 서버가 켜진 뒤 에이전트를 기다리는 한도
    pub reconnect_timeout: Duration,
    /// 응답이 연속으로 끊겨야 "내려갔다"로 보는 횟수 · 연속으로 돌아와야 "올라왔다"로 보는 횟수
    pub down_needed: u32,
    pub up_needed: u32,
}

pub const TIMING: Timing = Timing {
    stop_timeout: Duration::from_secs(60),
    overdue_after: Duration::from_secs(5 * 60),
    reconnect_timeout: Duration::from_secs(120),
    down_needed: 2,
    up_needed: 2,
};

/// 전원 작업의 진행 단계를 판단하는 순수 상태 기계(시간은 시작 이후 경과 시간으로 받습니다).
#[derive(Clone, Debug)]
pub struct Machine {
    pub action: Action,
    pub phase: Phase,
    pub failure: Option<Failure>,
    /// 서버가 켜졌지만 에이전트가 끝내 응답하지 않았는지
    pub agent_missing: bool,
    entered: Duration,
    down_hits: u32,
    up_hits: u32,
    timing: Timing,
}

impl Machine {
    pub fn new(action: Action, timing: Timing) -> Self {
        Self { action, phase: Phase::Sending, failure: None, agent_missing: false, entered: Duration::ZERO, down_hits: 0, up_hits: 0, timing }
    }

    fn enter(&mut self, phase: Phase, now: Duration) {
        self.phase = phase;
        self.entered = now;
        self.down_hits = 0;
        self.up_hits = 0;
    }

    pub fn command_sent(&mut self, now: Duration) { self.enter(Phase::Stopping, now); }

    pub fn fail(&mut self, failure: Failure) {
        self.phase = Phase::Failed;
        self.failure = Some(failure);
    }

    /// 한 번 확인한 결과를 반영합니다. 단계가 바뀌었으면 true.
    pub fn observe(&mut self, now: Duration, ssh_up: bool, agent_up: bool) -> bool {
        let before = (self.phase, self.agent_missing);
        let waited = now.saturating_sub(self.entered);
        match self.phase {
            Phase::Stopping => {
                self.down_hits = if ssh_up { 0 } else { self.down_hits + 1 };
                if self.down_hits >= self.timing.down_needed { self.enter(if self.action == Action::Reboot { Phase::Booting } else { Phase::Off }, now); }
                else if waited >= self.timing.stop_timeout {
                    self.fail(failure("not-stopped", "명령은 전송됐지만 서버가 꺼지지 않았습니다. 서버에서 명령이 거부됐는지 확인해 주세요."));
                }
            }
            Phase::Booting | Phase::Overdue | Phase::Off => {
                self.up_hits = if ssh_up { self.up_hits + 1 } else { 0 };
                if self.up_hits >= self.timing.up_needed { self.enter(Phase::Reconnecting, now); }
                else if self.phase == Phase::Booting && waited >= self.timing.overdue_after { self.phase = Phase::Overdue; }
            }
            Phase::Reconnecting => {
                if agent_up { self.phase = Phase::Done; }
                else if waited >= self.timing.reconnect_timeout { self.agent_missing = true; self.phase = Phase::Done; }
            }
            Phase::Sending | Phase::Done | Phase::Failed => {}
        }
        before != (self.phase, self.agent_missing)
    }
}

/// ssh가 끝난 결과를 전원 명령이 전달됐는지 여부로 해석합니다.
pub fn classify_ssh(exit_code: Option<i32>, stderr: &str) -> Result<(), Failure> {
    let text = stderr.to_lowercase();
    let has = |needle: &str| text.contains(needle);
    if has("host key verification failed") || has("remote host identification has changed") {
        return Err(if has("identification has changed") {
            failure("host-key-changed", "서버의 SSH 호스트 키가 바뀌었습니다. 안전한 변경인지 확인한 뒤 known_hosts를 정리해 주세요.")
        } else {
            failure("host-key", "이 서버의 SSH 호스트 키가 아직 등록되지 않았습니다. 터미널에서 한 번 접속해 지문을 확인한 뒤 다시 시도해 주세요.")
        });
    }
    if has("sudo: a password is required") || has("sudo: a terminal is required") || has("no tty present") || has("askpass") {
        return Err(failure("sudo-password", "서버가 sudo 비밀번호를 요구합니다. 이 명령 하나만 비밀번호 없이 허용하는 sudoers 규칙이 필요합니다. 예) kim ALL=(root) NOPASSWD: /usr/bin/systemctl reboot"));
    }
    if has("permission denied") && (has("publickey") || has("password") || has("keyboard-interactive")) {
        return Err(failure("auth", "SSH 인증에 실패했습니다. 이 Mac의 SSH 키(ssh-agent)로 서버에 로그인할 수 있는지 확인해 주세요."));
    }
    let refused_early = has("connection closed by") && has(" port ");
    if has("could not resolve") || has("connection refused") || has("timed out") || has("no route to host") || has("network is unreachable") || refused_early {
        return Err(failure("unreachable", "SSH로 서버에 연결하지 못했습니다. 주소와 SSH 포트를 확인해 주세요."));
    }
    if has("command not found") || exit_code == Some(127) {
        return Err(failure("command-not-found", "서버에서 전원 명령을 찾지 못했습니다. 설정 → 메뉴 막대의 실행 명령을 확인해 주세요."));
    }
    match exit_code {
        Some(0) => Ok(()),
        // 종료되는 서버가 연결을 끊으며 255로 끝나는 경우입니다.
        Some(255) | None => Ok(()),
        Some(code) => {
            let line = stderr.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
            Err(Failure { code: "command-failed", message: if line.is_empty() { format!("서버에서 명령이 실패했습니다 (코드 {code}).") } else { format!("서버에서 명령이 실패했습니다 (코드 {code}): {line}") } })
        }
    }
}

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64) }

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerState {
    server_id: String,
    server_name: String,
    action: Action,
    phase: Phase,
    /// 이 작업으로 실행한 명령(화면 표시용)
    command: String,
    started_at: u64,
    sent_at: Option<u64>,
    stopped_at: Option<u64>,
    up_at: Option<u64>,
    done_at: Option<u64>,
    agent_missing: bool,
    error: Option<Failure>,
}

#[derive(Default)]
pub struct PowerOps {
    states: Mutex<HashMap<String, PowerState>>,
    cancels: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl PowerOps {
    fn publish(&self, app: &AppHandle, state: PowerState) {
        lock(&self.states).insert(state.server_id.clone(), state.clone());
        let _ = app.emit("power-state", state);
    }

    fn clear(&self, app: &AppHandle, server_id: &str) {
        lock(&self.states).remove(server_id);
        lock(&self.cancels).remove(server_id);
        let _ = app.emit("power-cleared", server_id.to_string());
    }
}

fn resolve(host: &str, port: u16) -> Vec<std::net::SocketAddr> {
    (host, port).to_socket_addrs().map(|addresses| addresses.collect()).unwrap_or_default()
}

/// SSH 배너("SSH-")까지 받으면 서버가 켜져 있는 것으로 봅니다. 연결만 되는 경우(소켓 활성화 · 프록시)와 구분됩니다.
fn ssh_up(host: &str, port: u16) -> bool {
    resolve(host, port).into_iter().any(|address| {
        let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(1500)) else { return false };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(2000)));
        let mut banner = [0u8; 4];
        stream.read_exact(&mut banner).is_ok() && &banner == b"SSH-"
    })
}

fn agent_up(host: &str, port: u16) -> bool {
    resolve(host, port).into_iter().any(|address| TcpStream::connect_timeout(&address, Duration::from_millis(1500)).is_ok())
}

/// 전원 명령을 보내고 ssh가 끝나길 기다립니다(최대 `limit`).
fn send_command(args: &[String], limit: Duration) -> Result<(), Failure> {
    let mut child = Command::new(ssh::SSH_PROGRAM)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| failure("ssh-missing", "ssh를 실행하지 못했습니다."))?;
    let mut stderr = child.stderr.take();
    let reader = thread::spawn(move || {
        let mut text = String::new();
        if let Some(stream) = stderr.as_mut() { let _ = stream.take(8 * 1024).read_to_string(&mut text); }
        text
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if started.elapsed() >= limit => { let _ = child.kill(); let _ = child.wait(); break None; }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(_) => break None,
        }
    };
    let text = reader.join().unwrap_or_default();
    match status {
        Some(status) => classify_ssh(status.code(), &text),
        // 연결은 됐는데 ssh가 끝나지 않은 경우입니다. 명령이 이미 실행됐을 수 있어 실패로 단정하지 않고,
        // 서버가 실제로 내려가는지 지켜보는 단계에서 판단합니다.
        None => Ok(()),
    }
}

struct Job {
    app: AppHandle,
    server_id: String,
    state: PowerState,
    args: Vec<String>,
    ssh_host: String,
    ssh_port: u16,
    agent: Option<(String, u16)>,
    cancel: Arc<AtomicBool>,
}

impl Job {
    fn publish(&self, machine: &Machine, state: &mut PowerState) {
        state.phase = machine.phase;
        state.agent_missing = machine.agent_missing;
        state.error = machine.failure.clone();
        self.app.state::<PowerOps>().publish(&self.app, state.clone());
    }

    fn run(self) {
        let started = Instant::now();
        let mut machine = Machine::new(self.state.action, TIMING);
        let mut state = self.state.clone();

        if let Err(error) = send_command(&self.args, Duration::from_secs(25)) {
            machine.fail(error);
            self.publish(&machine, &mut state);
            return;
        }
        if self.cancel.load(Ordering::SeqCst) { return; }
        state.sent_at = Some(now_ms());
        machine.command_sent(started.elapsed());
        self.publish(&machine, &mut state);

        while machine.phase.active() {
            // 종료된 서버는 천천히, 그 밖에는 자주 확인합니다.
            let pause = if machine.phase == Phase::Off { Duration::from_secs(5) } else { Duration::from_secs(2) };
            let mut slept = Duration::ZERO;
            while slept < pause && !self.cancel.load(Ordering::SeqCst) { thread::sleep(Duration::from_millis(250)); slept += Duration::from_millis(250); }
            if self.cancel.load(Ordering::SeqCst) { return; }

            let up = ssh_up(&self.ssh_host, self.ssh_port);
            let agent = machine.phase == Phase::Reconnecting && self.agent.as_ref().is_none_or(|(host, port)| agent_up(host, *port));
            if machine.observe(started.elapsed(), up, agent) {
                match machine.phase {
                    Phase::Booting | Phase::Off => state.stopped_at = Some(now_ms()),
                    Phase::Reconnecting => state.up_at = Some(now_ms()),
                    Phase::Done => state.done_at = Some(now_ms()),
                    _ => {}
                }
                self.publish(&machine, &mut state);
            }
        }
        if machine.phase == Phase::Done {
            // 끝났다는 표시를 잠시 보여 준 뒤 정리합니다.
            thread::sleep(Duration::from_secs(8));
            if !self.cancel.load(Ordering::SeqCst) { self.app.state::<PowerOps>().clear(&self.app, &self.server_id); }
        }
    }
}

fn configured_command(app: &AppHandle, action: Action) -> Result<String, String> {
    let config = read_config(app)?;
    let (key, default) = match action {
        Action::Reboot => ("rebootCommand", ssh::DEFAULT_REBOOT_COMMAND),
        Action::Shutdown => ("shutdownCommand", ssh::DEFAULT_SHUTDOWN_COMMAND),
    };
    let command = config.menu_bar.extra.get(key).and_then(|value| value.as_str()).map(str::trim).filter(|value| !value.is_empty()).unwrap_or(default);
    if !ssh::valid_power_command(command) { return Err("전원 명령 형식이 올바르지 않습니다. 설정 → 메뉴 막대에서 확인해 주세요.".to_string()); }
    Ok(command.to_string())
}

fn agent_endpoint(base_url: &str) -> Option<(String, u16)> {
    let parsed = url::Url::parse(base_url).ok()?;
    let host = parsed.host_str()?.trim_start_matches('[').trim_end_matches(']').to_string();
    Some((host, parsed.port_or_known_default()?))
}

/// 서버 재시동 또는 종료를 시작합니다. 서버마다 한 번에 하나만 진행합니다.
#[tauri::command(async)]
pub fn power_start(app: AppHandle, state: State<'_, PowerOps>, server_id: String, action: String) -> Result<(), String> {
    let action = Action::parse(&action)?;
    let config = read_config(&app)?;
    let profile = config.servers.iter().find(|server| server.id == server_id).ok_or_else(|| "서버를 찾지 못했습니다.".to_string())?;
    let target = ssh::target_for(profile)?;
    let command = configured_command(&app, action)?;
    let args = ssh::power_args(&target, &command)?;

    {
        let states = lock(&state.states);
        if states.get(&server_id).is_some_and(|existing| existing.phase.active()) { return Err("이 서버는 이미 재시동 또는 종료가 진행 중입니다.".to_string()); }
    }
    let cancel = Arc::new(AtomicBool::new(false));
    lock(&state.cancels).insert(server_id.clone(), cancel.clone());
    let initial = PowerState {
        server_id: server_id.clone(), server_name: profile.name.clone(), action, phase: Phase::Sending, command: format!("{} · {}", target.login(), command),
        started_at: now_ms(), sent_at: None, stopped_at: None, up_at: None, done_at: None, agent_missing: false, error: None,
    };
    state.publish(&app, initial.clone());
    let job = Job { app: app.clone(), server_id: server_id.clone(), state: initial, args, ssh_host: target.host.clone(), ssh_port: target.port, agent: agent_endpoint(&profile.base_url), cancel };
    thread::Builder::new().name(format!("power-{server_id}")).spawn(move || job.run()).map_err(|error| format!("작업을 시작하지 못했습니다: {error}"))?;
    Ok(())
}

#[tauri::command(async)]
pub fn power_status(state: State<'_, PowerOps>) -> Vec<PowerState> {
    let mut states: Vec<PowerState> = lock(&state.states).values().cloned().collect();
    states.sort_by_key(|state| state.started_at);
    states
}

/// 진행 표시를 닫습니다(실패 안내를 닫거나, 종료된 서버를 더 지켜보지 않을 때). 이미 보낸 명령은 되돌리지 않습니다.
#[tauri::command(async)]
pub fn power_dismiss(app: AppHandle, state: State<'_, PowerOps>, server_id: String) {
    if let Some(cancel) = lock(&state.cancels).get(&server_id) { cancel.store(true, Ordering::SeqCst); }
    state.clear(&app, &server_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast() -> Timing {
        Timing { stop_timeout: Duration::from_secs(60), overdue_after: Duration::from_secs(300), reconnect_timeout: Duration::from_secs(120), down_needed: 2, up_needed: 2 }
    }
    fn at(seconds: u64) -> Duration { Duration::from_secs(seconds) }

    #[test]
    fn reboot_goes_down_then_up_then_reconnects() {
        let mut machine = Machine::new(Action::Reboot, fast());
        assert_eq!(machine.phase, Phase::Sending);
        machine.command_sent(at(3));
        assert_eq!(machine.phase, Phase::Stopping);

        assert!(!machine.observe(at(5), true, false), "아직 응답하면 그대로입니다");
        assert!(!machine.observe(at(7), false, false), "한 번 끊긴 것만으로는 내려간 것으로 보지 않습니다");
        assert!(machine.observe(at(9), false, false));
        assert_eq!(machine.phase, Phase::Booting);

        assert!(!machine.observe(at(40), true, false), "한 번 응답한 것만으로는 올라온 것으로 보지 않습니다");
        assert!(!machine.observe(at(42), false, false), "다시 끊기면 연속 횟수를 처음부터 셉니다");
        assert!(!machine.observe(at(60), true, false));
        assert!(machine.observe(at(62), true, false));
        assert_eq!(machine.phase, Phase::Reconnecting);

        assert!(!machine.observe(at(64), true, false));
        assert!(machine.observe(at(70), true, true));
        assert_eq!(machine.phase, Phase::Done);
        assert!(!machine.agent_missing);
    }

    #[test]
    fn a_flaky_probe_while_stopping_does_not_count_as_down() {
        let mut machine = Machine::new(Action::Reboot, fast());
        machine.command_sent(at(0));
        for (index, up) in [false, true, false, true, false, true].into_iter().enumerate() {
            machine.observe(at(2 * (index as u64 + 1)), up, false);
        }
        assert_eq!(machine.phase, Phase::Stopping);
    }

    #[test]
    fn stays_up_after_the_command_means_not_stopped() {
        let mut machine = Machine::new(Action::Reboot, fast());
        machine.command_sent(at(2));
        assert!(!machine.observe(at(40), true, false));
        assert!(machine.observe(at(62), true, false));
        assert_eq!(machine.phase, Phase::Failed);
        assert_eq!(machine.failure.as_ref().unwrap().code, "not-stopped");
    }

    #[test]
    fn reboot_turns_overdue_after_five_minutes_but_keeps_waiting() {
        let mut machine = Machine::new(Action::Reboot, fast());
        machine.command_sent(at(0));
        machine.observe(at(2), false, false);
        machine.observe(at(4), false, false);
        assert_eq!(machine.phase, Phase::Booting);
        assert!(machine.observe(at(4 + 300), false, false));
        assert_eq!(machine.phase, Phase::Overdue);
        assert!(!machine.observe(at(4 + 310), false, false));
        machine.observe(at(4 + 320), true, false);
        machine.observe(at(4 + 322), true, false);
        assert_eq!(machine.phase, Phase::Reconnecting, "늦게라도 돌아오면 이어서 진행합니다");
    }

    #[test]
    fn shutdown_stays_off_until_the_server_returns() {
        let mut machine = Machine::new(Action::Shutdown, fast());
        machine.command_sent(at(1));
        machine.observe(at(3), false, false);
        machine.observe(at(5), false, false);
        assert_eq!(machine.phase, Phase::Off);
        for second in (10..2000).step_by(5) { assert!(!machine.observe(at(second), false, false)); }
        assert_eq!(machine.phase, Phase::Off, "종료한 서버는 시간이 지나도 실패로 보지 않습니다");
        machine.observe(at(2100), true, false);
        machine.observe(at(2105), true, false);
        assert_eq!(machine.phase, Phase::Reconnecting);
    }

    #[test]
    fn reconnect_gives_up_waiting_for_the_agent_but_still_finishes() {
        let mut machine = Machine::new(Action::Reboot, fast());
        machine.command_sent(at(0));
        machine.observe(at(2), false, false);
        machine.observe(at(4), false, false);
        machine.observe(at(50), true, false);
        machine.observe(at(52), true, false);
        assert_eq!(machine.phase, Phase::Reconnecting);
        assert!(!machine.observe(at(100), true, false));
        assert!(machine.observe(at(52 + 120), true, false));
        assert_eq!(machine.phase, Phase::Done);
        assert!(machine.agent_missing);
    }

    #[test]
    fn terminal_phases_do_not_move() {
        let mut machine = Machine::new(Action::Reboot, fast());
        machine.fail(failure("auth", "x"));
        assert!(!machine.observe(at(100), false, true));
        assert_eq!(machine.phase, Phase::Failed);
        assert!(!machine.phase.active());
    }

    #[test]
    fn classify_success_and_dropped_connections() {
        assert!(classify_ssh(Some(0), "").is_ok());
        assert!(classify_ssh(Some(255), "Connection to 192.168.0.10 closed by remote host.").is_ok(), "종료되는 서버가 연결을 끊은 경우");
        assert!(classify_ssh(Some(255), "Read from remote host g10: Connection reset by peer").is_ok());
        assert!(classify_ssh(None, "").is_ok(), "시그널로 끝난 경우");
    }

    #[test]
    fn classify_known_failures() {
        let code = |exit: Option<i32>, text: &str| classify_ssh(exit, text).unwrap_err().code;
        assert_eq!(code(Some(1), "sudo: a password is required"), "sudo-password");
        assert_eq!(code(Some(1), "sudo: a terminal is required to read the password"), "sudo-password");
        assert_eq!(code(Some(255), "kim@192.168.0.10: Permission denied (publickey,password)."), "auth");
        assert_eq!(code(Some(255), "Host key verification failed."), "host-key");
        assert_eq!(code(Some(255), "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!\nHost key verification failed."), "host-key-changed");
        assert_eq!(code(Some(255), "ssh: connect to host 192.168.0.10 port 22: Connection refused"), "unreachable");
        assert_eq!(code(Some(255), "ssh: connect to host g10 port 22: Operation timed out"), "unreachable");
        assert_eq!(code(Some(255), "ssh: Could not resolve hostname g10: nodename nor servname provided"), "unreachable");
        assert_eq!(code(Some(127), "bash: sudo: command not found"), "command-not-found");
        assert_eq!(code(Some(1), "Failed to reboot system via logind: Interactive authentication required."), "command-failed");
    }

    #[test]
    fn command_failures_quote_the_first_error_line() {
        let error = classify_ssh(Some(1), "\nFailed to power off: Access denied\nmore").unwrap_err();
        assert_eq!(error.code, "command-failed");
        assert!(error.message.contains("코드 1") && error.message.contains("Failed to power off: Access denied"));
    }

    #[test]
    fn action_and_endpoint_parsing() {
        assert_eq!(Action::parse("reboot"), Ok(Action::Reboot));
        assert_eq!(Action::parse("shutdown"), Ok(Action::Shutdown));
        assert!(Action::parse("halt").is_err());
        assert_eq!(agent_endpoint("http://192.168.0.10:8787"), Some(("192.168.0.10".to_string(), 8787)));
        assert_eq!(agent_endpoint("https://g10.tail.ts.net"), Some(("g10.tail.ts.net".to_string(), 443)));
        assert_eq!(agent_endpoint("http://[fd7a::1]:8787/"), Some(("fd7a::1".to_string(), 8787)));
        assert_eq!(agent_endpoint("nonsense"), None);
    }
}
