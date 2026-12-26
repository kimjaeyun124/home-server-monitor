//! 검증된 게스트의 SSH 표준 입출력만 사용한다. 로컬에 포트나 설정 파일을 만들지 않는다.
use super::{Destination, Result, SSH, guest::GuestRoute};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::Weak,
};

const BRIDGE: &str = include_str!("dokploy_guest.py");
const CHANGED: &str = "게스트 또는 연결이 변경되었습니다. 해당 게스트에서 다시 연결하세요.";
const INVALID: &str = "Dokploy 응답 형식을 확인할 수 없습니다. 포트와 API 버전을 확인하세요.";
const CONNECTION: &str = "게스트 SSH 연결과 Dokploy 포트를 확인하세요.";
const UNKNOWN: &str =
    "작업 결과를 확인하지 못했습니다. 다시 실행하기 전에 상태와 배포 이력을 조회하세요.";
const LIMIT: u64 = 4 * 1024 * 1024;

#[cfg(test)]
#[path = "dokploy_tests.rs"]
mod tests;

pub struct Session {
    key: Vec<u8>,
    pub port: u16,
    target: Weak<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.key.fill(0);
    }
}

impl Session {
    pub fn new(target: Weak<()>, port: &str, key: &str) -> Result<Self> {
        let port = port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
            .ok_or("포트는 1~65535 사이의 숫자로 입력하세요.")?;
        let key = key.trim();
        if key.is_empty() || key.len() > 768 || !key.bytes().all(|v| v.is_ascii_graphic()) {
            return Err("Dokploy에서 발급한 API 키를 입력하세요.");
        }
        if target.upgrade().is_none() {
            return Err(CHANGED);
        }
        Ok(Self {
            key: key.as_bytes().to_vec(),
            port,
            target,
        })
    }
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Application,
    Compose,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Application => "앱",
            Self::Compose => "Compose",
        }
    }
}

#[derive(Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub environments: Vec<Environment>,
}
#[derive(Deserialize)]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub services: Vec<Service>,
}
#[derive(Deserialize)]
pub struct Service {
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub status: String,
}

#[derive(Clone, Serialize, PartialEq, Eq)]
pub struct Target {
    pub project_id: String,
    pub project: String,
    pub environment_id: String,
    pub environment: String,
    pub kind: Kind,
    pub id: String,
    pub name: String,
}
impl Target {
    pub fn new(p: &Project, e: &Environment, s: &Service) -> Self {
        Self {
            project_id: p.id.clone(),
            project: p.name.clone(),
            environment_id: e.id.clone(),
            environment: e.name.clone(),
            kind: s.kind,
            id: s.id.clone(),
            name: s.name.clone(),
        }
    }

    pub fn label(&self) -> String {
        format!(
            "{}  /  {}  /  {}",
            self.project, self.environment, self.name
        )
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Revision {
    pub app_name: String,
    pub created: String,
    pub status: String,
    pub local: bool,
    pub latest: Option<String>,
    pub in_progress: bool,
}

#[derive(Deserialize)]
pub struct Deployment {
    pub id: String,
    pub title: String,
    pub status: String,
    pub created: String,
    pub started: Option<String>,
    pub finished: Option<String>,
}
#[derive(Deserialize)]
pub struct Details {
    pub revision: Revision,
    pub history: Vec<Deployment>,
    pub total: usize,
}

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Start,
    Stop,
    Redeploy,
}
impl Action {
    pub fn title(self) -> &'static str {
        match self {
            Self::Start => "시작",
            Self::Stop => "중지",
            Self::Redeploy => "재배포",
        }
    }
    pub fn allowed(self, rev: &Revision) -> bool {
        rev.local
            && !rev.in_progress
            && match self {
                Self::Start => rev.status == "idle",
                Self::Stop => matches!(rev.status.as_str(), "done" | "error"),
                Self::Redeploy => matches!(rev.status.as_str(), "idle" | "done" | "error"),
            }
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Request {
    List,
    Read {
        target: Target,
    },
    Change {
        target: Target,
        revision: Revision,
        action: Action,
    },
}

#[derive(Deserialize)]
#[serde(tag = "result", rename_all = "lowercase")]
pub enum Reply {
    Catalog {
        projects: Vec<Project>,
    },
    Detail {
        projects: Vec<Project>,
        detail: Details,
    },
    Accepted,
    Error {
        code: String,
    },
}

fn message(code: &str) -> &'static str {
    match code {
        "key" => "API 키가 유효하지 않습니다. 연결을 해제하고 키를 다시 입력하세요.",
        "denied" => "이 프로젝트 또는 배포 작업을 사용할 권한이 없습니다.",
        "limited" => "Dokploy의 요청 한도에 도달했습니다. 잠시 후 다시 조회하세요.",
        "missing" => "프로젝트 또는 API를 찾지 못했습니다. 목록과 포트를 확인하세요.",
        "changed" => "프로젝트, 환경, 서비스 또는 배포 상태가 바뀌었습니다. 다시 조회하세요.",
        "blocked" => "이 게스트에서 실행할 수 없는 작업입니다. 배포 상태와 대상 서버를 확인하세요.",
        "large" => "프로젝트 또는 배포 응답이 4 MiB를 초과했습니다.",
        "http" | "connection" => CONNECTION,
        "unconfirmed" => UNKNOWN,
        _ => INVALID,
    }
}

pub fn send(route: GuestRoute, session: Weak<Session>, req: Request) -> Result<Reply> {
    let target = route.session.clone();
    if !session.upgrade().is_some_and(|s| s.target.ptr_eq(&target)) {
        return Err(CHANGED);
    }
    let script = BRIDGE.replace('\'', "'\\''");
    let args = Destination::Guest(route)
        .args(false, &format!("exec timeout 50 python3 -I -c '{script}'"))?;
    exchange(Command::new(SSH).args(args), session, req)
}

fn read_line(reader: &mut impl BufRead, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take(limit + 1)
        .read_until(b'\n', &mut bytes)
        .map_err(|_| CONNECTION)?;
    if bytes.len() as u64 > limit || bytes.last() != Some(&b'\n') {
        return Err(INVALID);
    }
    Ok(bytes)
}

fn exchange(command: &mut Command, session: Weak<Session>, req: Request) -> Result<Reply> {
    let active = || {
        session
            .upgrade()
            .filter(|s| s.target.upgrade().is_some())
            .ok_or(CHANGED)
    };
    active()?;
    if let Request::Change {
        action, revision, ..
    } = &req
        && !action.allowed(revision)
    {
        return Err(CHANGED);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| CONNECTION)?;
    let mut sent = false;
    let reply = (|| {
        let mut input = child.stdin.take().ok_or(CONNECTION)?;
        let mut output = BufReader::new(child.stdout.take().ok_or(CONNECTION)?);
        if read_line(&mut output, 64)? != b"HSM-DOKPLOY/1\n" {
            return Err(INVALID);
        }
        // 호스트 이름 검사와 프로그램 시작이 끝난 뒤에만 키를 전달한다.
        {
            #[derive(Serialize)]
            struct Payload<'a> {
                port: u16,
                key: &'a str,
                request: &'a Request,
            }
            let current = active()?;
            let payload = Payload {
                port: current.port,
                key: std::str::from_utf8(&current.key).map_err(|_| INVALID)?,
                request: &req,
            };
            serde_json::to_writer(&mut input, &payload).map_err(|_| CONNECTION)?;
            input.write_all(b"\n").map_err(|_| CONNECTION)?;
        }
        let mut line = read_line(&mut output, LIMIT)?;
        if line == b"CONFIRM\n" {
            if !matches!(req, Request::Change { .. }) {
                return Err(INVALID);
            }
            active()?;
            sent = true;
            input.write_all(b"OK\n").map_err(|_| UNKNOWN)?;
            line = read_line(&mut output, LIMIT)?;
        }
        let parsed = serde_json::from_slice(&line).map_err(|_| INVALID)?;
        match (&req, &parsed) {
            (_, Reply::Error { .. })
            | (Request::List, Reply::Catalog { .. })
            | (Request::Read { .. }, Reply::Detail { .. }) => Ok(parsed),
            (Request::Change { .. }, Reply::Accepted) if sent => Ok(parsed),
            _ => Err(INVALID),
        }
    })();
    if reply.is_err() && child.try_wait().ok().flatten().is_none() {
        let _ = child.kill();
    }
    let code = child.wait().ok().and_then(|s| s.code());
    if sent && (code != Some(0) || reply.is_err()) {
        return Err(UNKNOWN);
    }
    match code {
        Some(0) => match reply? {
            Reply::Error { code } => Err(message(&code)),
            response => Ok(response),
        },
        Some(79) => Err("선택한 게스트와 호스트 이름이 일치하지 않습니다."),
        Some(127) => Err("게스트에 Python 3와 timeout이 필요합니다."),
        Some(124) => Err("Dokploy 조회 시간이 초과됐습니다."),
        Some(255) => Err(CONNECTION),
        _ if reply.is_err() => reply,
        _ => Err(CONNECTION),
    }
}
