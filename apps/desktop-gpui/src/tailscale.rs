//! 개인용 앱이 G10에 연결할 때 중지된 Tailscale 세션만 다시 시작한다.
use serde::Deserialize;
use std::{
    process::{Command, Stdio},
    sync::{Arc, Weak},
    thread,
    time::{Duration, Instant},
};

const CLI: &str = "/Applications/Tailscale.app/Contents/MacOS/Tailscale";
const STATUS: &[&str] = &["status", "--json", "--peers=false"];

#[derive(Deserialize)]
struct Status {
    #[serde(rename = "BackendState")]
    state: String,
    #[serde(rename = "Self")]
    device: Option<Device>,
}

#[derive(Deserialize)]
struct Device {
    #[serde(rename = "Online")]
    online: bool,
}

#[derive(Debug, PartialEq)]
pub enum Startup {
    Running,
    Starting,
    Started,
    Login,
    Approval,
    Unavailable,
    Failed,
}

impl Startup {
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Self::Running | Self::Started => None,
            _ => Some(self.message()),
        }
    }

    pub fn message(&self) -> &'static str {
        match self {
            Self::Running => "Tailscale이 이미 실행 중입니다.",
            Self::Starting => "Tailscale 연결을 기다리고 있습니다.",
            Self::Started => "앱에서 Tailscale을 자동으로 켰습니다.",
            Self::Login => "Tailscale 앱에서 로그인하세요.",
            Self::Approval => "Tailscale 기기 승인을 확인하세요.",
            Self::Unavailable => "Tailscale 앱의 설치 및 연결 상태를 확인하세요.",
            Self::Failed => "Tailscale 자동 연결에 실패했습니다. Tailscale 앱을 확인하세요.",
        }
    }
}

// G10의 일반 조회 주기와 별개로 CLI 호출만 늦춘다. 세션 교체나 일시 정지로
// Recovery가 사라지면 상태 확인 중이던 작업도 다음 명령을 실행할 수 없다.
#[derive(Default)]
pub struct Recovery {
    owner: Arc<()>,
    next: Option<Instant>,
    delay_secs: u64,
}

impl Recovery {
    pub fn due(&self, now: Instant) -> Option<Weak<()>> {
        self.next
            .is_none_or(|next| now >= next)
            .then(|| Arc::downgrade(&self.owner))
    }

    pub fn checked(&mut self, now: Instant) {
        self.delay_secs = (self.delay_secs * 2).clamp(10, 60);
        self.next = Some(now + Duration::from_secs(self.delay_secs));
    }
}

pub fn start(allowed: impl Fn() -> bool) -> Startup {
    check_and_start(|args| {
        if !allowed() {
            return None;
        }
        run(args)
    })
}

fn check_and_start(mut invoke: impl FnMut(&[&str]) -> Option<Vec<u8>>) -> Startup {
    let mut requested = false;
    loop {
        let Some(status) =
            invoke(STATUS).and_then(|data| serde_json::from_slice::<Status>(&data).ok())
        else {
            return Startup::Unavailable;
        };
        match status.state.as_str() {
            "Running" if !status.device.is_some_and(|device| device.online) => {
                return Startup::Starting;
            }
            "Running" if requested => return Startup::Started,
            "Running" => return Startup::Running,
            "Starting" => return Startup::Starting,
            "NeedsLogin" => return Startup::Login,
            "NeedsMachineAuth" => return Startup::Approval,
            "Stopped" if !requested => {
                requested = true;
                // 종료 코드만으로 연결 성공을 판정하지 않는다. 실패해도 상태만 한 번 더 읽는다.
                invoke(&["up"]);
            }
            "Stopped" => return Startup::Failed,
            _ => return Startup::Unavailable,
        }
    }
}

// Finder에서 실행해도 셸 환경 없이 CLI로 동작해야 한다. 상태 원문과 로그인 URL은 기록하지 않는다.
fn run(args: &[&str]) -> Option<Vec<u8>> {
    let status = args == STATUS;
    let mut child = Command::new(CLI)
        .env("TAILSCALE_BE_CLI", "1")
        .args(args)
        .stdin(Stdio::null())
        .stdout(if status {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let limit = Duration::from_secs(if status { 3 } else { 12 });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(code)) if code.success() => {
                return child.wait_with_output().ok().map(|o| o.stdout);
            }
            Ok(Some(_)) => return None,
            Ok(None) if started.elapsed() < limit => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(state: &str, online: bool) -> Vec<u8> {
        serde_json::json!({"BackendState": state, "Self": {"Online": online}})
            .to_string()
            .into_bytes()
    }

    #[test]
    fn recovery_limits_repeated_checks_and_cancels_pending_work_on_reset() {
        let mut recovery = Recovery::default();
        let mut now = Instant::now();
        let pending = recovery.due(now).unwrap();
        for seconds in [10, 20, 40, 60, 60] {
            recovery.checked(now);
            now += Duration::from_secs(seconds);
            assert!(recovery.due(now - Duration::from_millis(1)).is_none());
            assert!(recovery.due(now).is_some());
        }
        recovery.checked(now);
        recovery = Recovery::default();
        assert!(pending.upgrade().is_none());
        assert!(recovery.due(now).is_some());
    }

    #[test]
    fn only_stopped_may_request_up() {
        for (reply, expected) in [
            (Some(status("Running", true)), Startup::Running),
            (Some(status("Running", false)), Startup::Starting),
            (Some(status("Starting", false)), Startup::Starting),
            (Some(status("NeedsLogin", false)), Startup::Login),
            (Some(status("NeedsMachineAuth", false)), Startup::Approval),
            (Some(status("NoState", false)), Startup::Unavailable),
            (Some(b"invalid".to_vec()), Startup::Unavailable),
            (None, Startup::Unavailable),
        ] {
            let outcome = check_and_start(|args| {
                assert_eq!(args, STATUS);
                reply.clone()
            });
            assert_eq!(outcome, expected);
        }
    }

    #[test]
    fn stopped_uses_existing_settings_once_and_checks_actual_state() {
        for (after, expected) in [
            (Some(status("Running", true)), Startup::Started),
            (Some(status("Stopped", false)), Startup::Failed),
            (Some(status("Starting", false)), Startup::Starting),
            (Some(status("NeedsLogin", false)), Startup::Login),
            (None, Startup::Unavailable),
        ] {
            let mut calls = [
                (STATUS, Some(status("Stopped", false))),
                (&["up"][..], Some(Vec::new())),
                (STATUS, after),
            ]
            .into_iter();
            let outcome = check_and_start(|args| {
                let (command, reply) = calls.next().expect("중복 명령");
                assert_eq!(args, command);
                reply
            });
            assert_eq!(calls.len(), 0);
            assert_eq!(outcome, expected);
        }
    }
}
