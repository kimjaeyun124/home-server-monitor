//! Ubuntu와 Proxmox 게스트의 OpenSSH 전송 계층. 파일 경로와 배포 설정은 표준 입력으로만 보낸다.
#[path = "ssh_deploy.rs"]
pub mod deploy;
#[path = "dokploy.rs"]
pub mod dokploy;
#[path = "ssh_files.rs"]
pub mod files;
#[path = "ssh_guest.rs"]
pub mod guest;
#[path = "deploy_inventory.rs"]
pub mod inventory;
#[path = "node_metrics.rs"]
pub mod node;
#[path = "guest_ops.rs"]
pub mod ops;
pub use guest::Destination;

use async_channel::{Receiver, Sender};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const SSH: &str = "/usr/bin/ssh";
const OPTIONS: &[&str] = &[
    "-oBatchMode=yes",
    "-oStrictHostKeyChecking=yes",
    "-oUpdateHostKeys=no",
    "-oForwardAgent=no",
    "-oForwardX11=no",
    "-oClearAllForwardings=yes",
    "-oControlPath=none",
    "-oPermitLocalCommand=no",
    "-oEscapeChar=none",
    "-oConnectTimeout=8",
    "-oServerAliveInterval=10",
    "-oServerAliveCountMax=2",
];
const HOST: &str = "g10-server";
const CHECK: &str = r#"test "$(hostname)" = g10-server || exit 79; "#;
const READY: &[u8] = b"\x1eG10\x1f";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Healthy,
    Starting,
    Unhealthy,
}

impl Health {
    fn from_status(state: &str, status: &str) -> Option<Self> {
        if state != "running" {
            return None;
        }
        // Docker가 실행 시간 뒤에 붙인 단일 표식만 신뢰한다.
        let (uptime, marker) = status.strip_prefix("Up ")?.split_once(" (")?;
        if uptime.trim().is_empty()
            || uptime.contains(['(', ')'])
            || uptime.chars().any(char::is_control)
        {
            return None;
        }
        match marker.strip_suffix(')')? {
            "healthy" => Some(Self::Healthy),
            "health: starting" => Some(Self::Starting),
            "unhealthy" => Some(Self::Unhealthy),
            _ => None,
        }
    }
}

#[derive(Clone, Eq)]
pub struct Container {
    id: String,
    pub name: String,
    pub state: String,
    pub health: Option<Health>,
    pub project: Option<String>,
    pub image: String,
}

// 같은 컨테이너를 에이전트와 SSH에서 열 때 표시용 라벨 유무로 세션이 중복되지 않게 한다.
impl PartialEq for Container {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.name == other.name && self.state == other.state
    }
}

impl Container {
    // 같은 이름의 컨테이너로 교체되어도 항상 선택했던 전체 ID로만 접속한다.
    pub fn from_snapshot(c: &crate::ubuntu::Container) -> Option<Self> {
        if !valid_id(&c.id) {
            return None;
        }
        Some(Self {
            id: c.id.clone(),
            name: c.name.clone(),
            state: c.state.clone(),
            health: match (c.state.as_str(), c.health.as_deref()) {
                ("running", Some("healthy")) => Some(Health::Healthy),
                ("running", Some("starting")) => Some(Health::Starting),
                ("running", Some("unhealthy")) => Some(Health::Unhealthy),
                _ => None,
            },
            project: None,
            image: c.image.clone(),
        })
    }
    pub fn running(&self) -> bool {
        self.state == "running"
    }
    pub fn identifier(&self) -> &str {
        &self.id
    }
    pub fn label(&self) -> &str {
        match self.state.as_str() {
            "running" => "실행 중",
            "paused" => "일시 정지",
            "restarting" => "재시작 중",
            "exited" | "dead" => "정지",
            "created" => "생성됨",
            _ => "대기",
        }
    }
}

type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "Docker 목록 형식을 확인할 수 없습니다.";
const CONNECTION: &str = "SSH 키와 등록된 호스트 키, 네트워크를 확인하세요.";

pub fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

// 사용자 입력은 SSH 명령 문자열에 삽입하지 않고 JSON으로만 전달한다.
pub fn deployment(input: Vec<u8>) -> Result<Vec<u8>> {
    run_script(input, include_str!("deploy_g10.py"), 1800)
}

#[derive(Clone, serde::Deserialize)]
pub struct ConnectorStatus {
    pub id: String,
    pub state: String,
}

pub fn connector(
    profile: &crate::ubuntu::Profile,
    input: serde_json::Value,
) -> Result<ConnectorStatus> {
    if crate::ubuntu::Profile::load().as_ref() != Some(profile) {
        return Err("G10 등록 정보가 바뀌었습니다. 다시 연결하세요.");
    }
    let reply = run_script(
        input.to_string().into_bytes(),
        include_str!("tunnel_g10.py"),
        210,
    )
    .map_err(|_| "G10 SSH, 전용 커넥터와 게시 포트를 확인하세요. 재시도 전에 상태를 조회하세요.")?;
    serde_json::from_slice(&reply).map_err(|_| "G10 커넥터 응답을 확인할 수 없습니다.")
}

fn run_script(input: Vec<u8>, source: &str, timeout: u32) -> Result<Vec<u8>> {
    const LIMIT: u64 = 4 * 1024 * 1024;
    let script = source.replace('\'', "'\\''");
    let mut child = Command::new(SSH)
        .args(OPTIONS)
        .args(["-T", "--", HOST])
        .arg(format!(
            "{CHECK}exec timeout {timeout} python3 -I -c '{script}'"
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| CONNECTION)?;
    let mut stdin = child.stdin.take().ok_or(CONNECTION)?;
    let writer = thread::spawn(move || stdin.write_all(&input));
    let stdout = child.stdout.take().ok_or(CONNECTION)?;
    let mut bytes = Vec::new();
    let read = stdout.take(LIMIT + 1).read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > LIMIT {
        let _ = child.kill();
    }
    let code = child.wait().map_err(|_| CONNECTION)?.code();
    let sent = matches!(writer.join(), Ok(Ok(())));
    match code {
        Some(0) if sent && read.is_ok() && bytes.len() as u64 <= LIMIT => Ok(bytes),
        Some(79) => Err("G10 호스트 이름이 일치하지 않습니다."),
        Some(124) => Err("배포 시간이 초과됐습니다. 재실행 전 프로젝트 상태를 확인하세요."),
        Some(127) => Err("G10에 Python 3와 timeout 명령이 필요합니다."),
        _ => Err("G10 SSH 연결 또는 배포 응답을 확인하세요. 재실행 전에 이력을 확인하세요."),
    }
}

fn parse_list(bytes: &[u8]) -> Result<Vec<Container>> {
    let mut items = Vec::new();
    for line in std::str::from_utf8(bytes).map_err(|_| INVALID)?.lines() {
        let mut fields = line.splitn(5, '|');
        let id = fields.next().ok_or(INVALID)?;
        let name = fields.next().ok_or(INVALID)?;
        let state = fields.next().ok_or(INVALID)?;
        // 라벨에 |가 들어가도 마지막 열 전체를 JSON으로 읽는다. 이전 형식은 라벨만 담았다.
        let (image, project, health) = match (fields.next(), fields.next()) {
            (Some(image), Some(raw)) => match serde_json::from_str::<(Option<String>, String)>(raw)
            {
                Ok((project, status)) => (image, project, Health::from_status(state, &status)),
                Err(_) => (image, serde_json::from_str::<String>(raw).ok(), None),
            },
            (None, None) => ("", None, None),
            _ => return Err(INVALID),
        };
        let project = project.filter(|s| {
            !s.is_empty()
                && s.len() <= 160
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        });
        if !valid_id(id)
            || name.is_empty()
            || name.len() > 255
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            || state.is_empty()
            || !state.bytes().all(|b| b.is_ascii_lowercase())
            || image.len() > 512
            || image.chars().any(char::is_control)
            || items.len() >= 2048
        {
            return Err(INVALID);
        }
        items.push(Container {
            id: id.into(),
            name: name.into(),
            state: state.into(),
            health,
            project,
            image: image.to_owned(),
        });
    }
    items.sort_by(|a, b| b.running().cmp(&a.running()).then(a.name.cmp(&b.name)));
    Ok(items)
}

// 에이전트나 키체인 연결과 독립적으로 SSH에서 대상 ID와 실행 상태를 함께 확인한다.
#[cfg(test)]
pub fn inventory() -> Result<Vec<Container>> {
    inventory_on(&Destination::Ubuntu)
}
pub fn inventory_on(destination: &Destination) -> Result<Vec<Container>> {
    parse_list(&read_docker(destination, LIST)?)
}

const LIST: &str = r#"docker_read 12 ps -a --no-trunc --format '{{.ID}}|{{.Names}}|{{.State}}|{{.Image}}|[{{json (.Label "com.docker.compose.project")}},{{json .Status}}]'"#;

// VM에서만 고정 조회를 재시도한다. 명령별로 표준 출력을 보류해 실패한 시도의 일부가
// 목록에 섞이지 않게 하고, 소켓 권한 판별에는 표준 오류만 사용한다.
const VM_DOCKER_READ: &str = r#"
docker_attempt() {
    error=$(LC_ALL=C timeout "$@" 2>&1 >&3) && return 0
    case "$error" in
        *"permission denied while trying to connect "*"unix:///var/run/docker.sock"|\
        *"permission denied while trying to connect "*"unix:///var/run/docker.sock:"*|\
        *"dial unix /var/run/docker.sock: connect: permission denied"*) return 80 ;;
        *"sudo:"*) if [ "$2" = sudo ]; then return 80; fi ;;
        *"No such service"*|*"service "*" not found"*) return 77 ;;
    esac
    return 81
} 3>&1
docker_read() {
    seconds=$1
    shift
    output=$(docker_attempt "$seconds" docker "$@") || {
        code=$?
        [ "$code" = 80 ] || return "$code"
        case "$1 $2" in
            "ps -a"|"stats --no-stream"|"info --format"|"service ls"|"service ps") ;;
            "service inspect") [ "$#" = 5 ] && [ "$3" = --format ] && [ "$4" = '{{.ID}}' ] || return 80 ;;
            *) return 80 ;;
        esac
        command -v sudo >/dev/null 2>&1 || return 80
        output=$(docker_attempt "$seconds" sudo -n /usr/bin/docker --context default "$@") || return $?
    }
    if [ -n "$output" ]; then printf '%s\n' "$output"; fi
}"#;

fn read_docker(destination: &Destination, command: &str) -> Result<Vec<u8>> {
    let reader = match destination {
        Destination::Guest(route) if route.guest.kind == "qemu" && route.vm.is_some() => {
            VM_DOCKER_READ
        }
        _ => r#"docker_read() { seconds=$1; shift; timeout "$seconds" docker "$@"; }"#,
    };
    let script = format!("command -v docker >/dev/null 2>&1 || exit 78\n{reader}\n{command}");
    run_query(destination, &script)
}

fn run_query(destination: &Destination, command: &str) -> Result<Vec<u8>> {
    query_args(
        destination.args(false, command)?,
        "Docker 요청을 확인할 수 없습니다. 권한과 실행 상태를 확인하세요.",
    )
}

fn query_args(args: Vec<String>, failure: &'static str) -> Result<Vec<u8>> {
    const LIMIT: u64 = 1024 * 1024;
    let mut child = Command::new(SSH)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| CONNECTION)?;
    let stdout = child.stdout.take().ok_or(CONNECTION)?;
    let reader = thread::spawn(move || {
        let mut data = Vec::new();
        stdout.take(LIMIT + 1).read_to_end(&mut data).map(|_| data)
    });
    let deadline = Instant::now() + Duration::from_secs(23);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("SSH 작업 시간이 초과됐습니다. 재시도 전에 상태를 확인하세요.");
            }
        }
    };
    let bytes = reader.join().map_err(|_| INVALID)?.map_err(|_| INVALID)?;
    if bytes.len() as u64 > LIMIT {
        return Err(INVALID);
    }
    match status.code() {
        Some(0) => Ok(bytes),
        Some(76) => Err("파일시스템 정보를 읽을 수 없습니다. df와 timeout을 확인하세요."),
        Some(77) => Err("컨테이너의 이름이나 상태가 바뀌었습니다. 다시 조회하세요."),
        Some(78) => Err("Docker 명령을 찾을 수 없습니다. 설치 여부와 실행 경로를 확인하세요."),
        Some(79) => Err("선택한 대상과 호스트 이름이 일치하지 않습니다."),
        Some(80) => Err(
            "VM의 Docker 조회 권한이 없습니다. 소켓 접근 권한과 비대화식 sudo 허용 여부를 확인하세요.",
        ),
        Some(81) => Err("VM의 Docker 조회에 실패했습니다. Docker 엔진의 실행 상태를 확인하세요."),
        Some(255) => Err(CONNECTION),
        _ => Err(failure),
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Target {
    Host,
    Shell(Container),
    Logs(Container),
}
impl Target {
    pub fn name(&self) -> &str {
        match self {
            Self::Host => "G10",
            Self::Shell(c) | Self::Logs(c) => &c.name,
        }
    }
    pub fn read_only(&self) -> bool {
        matches!(self, Self::Logs(_))
    }

    pub fn missing_shell(&self, ready: bool, code: i32) -> bool {
        matches!(self, Self::Shell(_)) && !ready && code == 127
    }
    fn command(&self) -> Result<String> {
        let command = match self {
            Self::Host => r#"exec "${SHELL:-/bin/sh}" -l"#.to_string(),
            // 컨테이너 안의 sh가 실제로 실행된 다음에만 키 입력을 허용한다.
            Self::Shell(c) if c.running() => {
                return Ok(format!(
                    r#"exec docker exec -it -e TERM=xterm-256color {} sh -c 'printf "\036G10\037"; if command -v bash >/dev/null 2>&1; then exec bash; else exec sh; fi'"#,
                    c.id
                ));
            }
            Self::Shell(_) => return Err("실행 중인 컨테이너에서만 셸을 열 수 있습니다."),
            Self::Logs(c) => format!(
                "exec docker logs --tail 100 {}{}",
                if c.running() { "--follow " } else { "" },
                c.id
            ),
        };
        Ok(format!("printf '\\036G10\\037'; {command}"))
    }
}

pub enum Event {
    Ready,
    Data(Vec<u8>),
    NetworkLost,
}

// PTY는 로그에도 할당한다. SSH 연결을 닫으면 원격의 대기 중인 logs -f에도 HUP이 전달된다.
pub struct Transport {
    master: Box<dyn MasterPty + Send>,
    input: Option<mpsc::SyncSender<Vec<u8>>>,
    _log_writer: Option<Box<dyn Write + Send>>,
    child: Option<Box<dyn Child + Send + Sync>>,
}

impl Transport {
    #[cfg(test)]
    pub fn open(target: &Target, size: PtySize) -> Result<(Self, Receiver<Event>)> {
        Self::open_on(&Destination::Ubuntu, target, size)
    }
    pub fn open_on(
        endpoint: &Destination,
        target: &Target,
        size: PtySize,
    ) -> Result<(Self, Receiver<Event>)> {
        let mut command = CommandBuilder::new(SSH);
        let mut remote = target.command()?;
        if matches!(endpoint, Destination::Guest(_)) && matches!(target, Target::Host) {
            // 최소 설치 게스트는 LANG에 지정된 로케일이 없을 수 있다. 이 셸에서만 지원되는 UTF-8을 쓴다.
            let locale = r#"if [ "$(locale charmap 2>/dev/null)" != UTF-8 ] && [ "$(LC_ALL=C.UTF-8 locale charmap 2>/dev/null)" = UTF-8 ]; then export LANG=C.UTF-8 LC_ALL=C.UTF-8; fi"#;
            remote = format!("{locale}; {remote}");
        }
        command.args(endpoint.args(true, &remote)?);
        command.env("TERM", "xterm-256color");
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|_| "터미널을 준비할 수 없습니다.")?;
        let reader = pair.master.try_clone_reader().map_err(|_| CONNECTION)?;
        let mut writer = pair.master.take_writer().map_err(|_| CONNECTION)?;
        let child = pair.slave.spawn_command(command).map_err(|_| CONNECTION)?;
        drop(pair.slave);
        let mut transport = Self {
            master: pair.master,
            input: None,
            _log_writer: None,
            child: Some(child),
        };
        // 로그 세션에는 키 입력이나 터미널 질의 응답을 되돌려 보낼 경로를 두지 않는다.
        // 읽기 전용 PTY도 writer를 먼저 버리면 EOF가 전달되어 접속이 끊길 수 있다.
        let (tx, rx) = async_channel::bounded(16);
        thread::spawn(move || receive(reader, &tx));
        if !target.read_only() {
            let (input, pending) = mpsc::sync_channel::<Vec<u8>>(128);
            transport.input = Some(input);
            thread::spawn(move || {
                for bytes in pending {
                    if writer
                        .write_all(&bytes)
                        .and_then(|_| writer.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            });
        } else {
            transport._log_writer = Some(writer);
        }
        Ok((transport, rx))
    }

    pub fn send(&self, bytes: Vec<u8>) -> bool {
        bytes.len() <= 65536
            && self
                .input
                .as_ref()
                .is_some_and(|i| i.try_send(bytes).is_ok())
    }
    pub fn resize(&self, size: PtySize) -> bool {
        self.master.resize(size).is_ok()
    }
    pub fn finish(mut self) -> i32 {
        let mut child = self.child.take().unwrap();
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            match child.try_wait() {
                Ok(Some(exit)) => return exit.exit_code() as i32,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return -1;
                }
            }
        }
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            self.input.take();
            // 맥의 PTY 종료 대기는 UI 스레드에서 하지 않는다.
            thread::spawn(move || {
                if !matches!(child.try_wait(), Ok(Some(_))) {
                    let _ = child.kill();
                }
                let _ = child.wait();
            });
        }
    }
}

// OpenSSH는 인증 거부와 네트워크 장애 모두 255로 종료한다. 마지막 진단이
// 일시적인 네트워크 장애일 때만 재시도 대상으로 알린다.
fn network_diagnostic(tail: &[u8]) -> bool {
    let text = String::from_utf8_lossy(tail);
    let last = text
        .trim_end()
        .rsplit(['\n', '\r'])
        .next()
        .unwrap_or_default();
    let line = last.to_ascii_lowercase();
    (line.contains("timeout, server ") && line.ends_with(" not responding."))
        || line.contains("ssh: could not resolve hostname ")
        || (line.contains("ssh: connect to host ")
            || line.contains("connection to ")
            || line.contains("ssh_dispatch_run_fatal:")
            || line.contains("client_loop: send disconnect:")
            || line.contains("kex_exchange_identification:")
            || line.starts_with("connection "))
            && [
                "timed out",
                "broken pipe",
                "connection refused",
                "no route to host",
                "network is unreachable",
                "host is down",
                "reset by peer",
                "closed by remote host.",
                "connection reset",
                "connection closed by",
                "network is down",
                "timeout during banner exchange",
            ]
            .iter()
            .any(|msg| line.contains(msg))
}

fn receive(mut reader: impl Read, tx: &Sender<Event>) {
    const TAIL: usize = 1024;
    let mut tail = Vec::with_capacity(TAIL);
    let mut startup = Vec::new();
    let mut ready = false;
    let mut buf = [0u8; 8192];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        // 진단 문구가 여러 번에 나뉘어 읽히거나 Ready 전에 끝날 수 있다.
        let end = &buf[n.saturating_sub(TAIL)..n];
        tail.drain(..(tail.len() + end.len()).saturating_sub(TAIL));
        tail.extend_from_slice(end);
        let part = if !ready {
            startup.extend_from_slice(&buf[..n]);
            if let Some(i) = startup.windows(READY.len()).position(|b| b == READY) {
                ready = true;
                if tx.send_blocking(Event::Ready).is_err() {
                    return;
                }
                &startup[i + READY.len()..]
            } else if startup.len() > 65536 {
                break;
            } else {
                continue;
            }
        } else {
            &buf[..n]
        };
        if !part.is_empty() && tx.send_blocking(Event::Data(part.to_vec())).is_err() {
            return;
        }
    }
    if network_diagnostic(&tail) {
        let _ = tx.send_blocking(Event::NetworkLost);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vm_retries_only_socket_denied_docker_reads_and_discards_failed_output() {
        // 실제 바이너리를 찾을 수 없게 하고, 시도 순서는 Docker의 표준 오류와 분리한다.
        const MOCK: &str = r#"
exec 4>&2
sudo() { return 99; }
timeout() {
    printf '%s ' "$2" >&4
    if [ "$2" = docker ]; then
        failure=$direct
    else
        [ "$2 $3 $4 $5 $6 $7 $8" = "sudo -n /usr/bin/docker --context default ps -a" ] || return 1
        failure=$retry
    fi
    if [ -n "$failure" ]; then
        echo partial
        echo "$failure" >&2
        return 1
    fi
    echo complete
}"#;
        let socket = "permission denied while trying to connect to the docker API at unix:///var/run/docker.sock";
        let engine = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock";
        let denied = "sudo: a password is required";
        let inspect = "docker_read 5 service inspect web";
        for (query, direct, retry, code, stdout, calls) in [
            (LIST, "", "", 0, "complete\n", "docker "),
            (LIST, socket, "", 0, "complete\n", "docker sudo "),
            (LIST, socket, denied, 80, "", "docker sudo "),
            (LIST, socket, engine, 81, "", "docker sudo "),
            (LIST, engine, "", 81, "", "docker "),
            (LIST, "permission denied", "", 81, "", "docker "),
            ("docker_read 5 stop web", socket, "", 80, "", "docker "),
            (inspect, socket, "", 80, "", "docker "),
        ] {
            let out = Command::new("/bin/sh")
                .env_clear()
                .env("PATH", "/dev/null")
                .env("direct", direct)
                .env("retry", retry)
                .args(["-c", &format!("{MOCK}\n{VM_DOCKER_READ}\n{query}")])
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(code), "{query} {direct} {retry}");
            assert_eq!(out.stdout, stdout.as_bytes(), "{query}");
            assert_eq!(out.stderr, calls.as_bytes(), "{query}");
        }
    }

    #[test]
    fn list_accepts_only_one_explicit_docker_health_marker() {
        let id = "a".repeat(64);
        for (status, expected) in [
            ("Up 3 minutes (healthy)", Some(Health::Healthy)),
            ("Up 4 seconds (health: starting)", Some(Health::Starting)),
            ("Up About an hour (unhealthy)", Some(Health::Unhealthy)),
            ("Up 3 minutes", None),
            ("Up 3 minutes (unknown)", None),
            ("Up 3 minutes (healthy) (unhealthy)", None),
            ("Exited (unhealthy)", None),
        ] {
            let line = format!(r#"{id}|api|running|demo|["shop","{status}"]"#);
            let list = parse_list(line.as_bytes()).unwrap();
            assert_eq!(list[0].project.as_deref(), Some("shop"));
            assert_eq!(list[0].health, expected, "{status}");
        }
    }

    #[test]
    fn legacy_and_damaged_labels_cannot_supply_health_markers() {
        let id = "b".repeat(64);
        for (suffix, project, health) in [
            ("", None, None),
            (r#"|demo|"shop""#, Some("shop"), None),
            (r#"|demo|"Up 1 hour (unhealthy)""#, None, None),
            (r#"|demo|["shop","Up 1 hour (healthy)""#, None, None),
            (
                r#"|demo|["shop|api (healthy)","Up 1 hour (unhealthy)"]"#,
                None,
                Some(Health::Unhealthy),
            ),
        ] {
            let line = format!("{id}|api|running{suffix}");
            let list = parse_list(line.as_bytes()).unwrap();
            assert_eq!(list[0].project.as_deref(), project, "{suffix}");
            assert_eq!(list[0].health, health, "{suffix}");
        }
    }

    #[test]
    fn health_changes_preserve_session_identity_and_state_based_controls() {
        use ops::Action;
        let id = "c".repeat(64);
        let snapshot = serde_json::from_value(serde_json::json!({
            "id": id, "name": "api", "image": "demo", "state": "running", "health": "healthy"
        }))
        .unwrap();
        let original = Container::from_snapshot(&snapshot).unwrap();
        assert_eq!(original.health, Some(Health::Healthy));
        for (state, health, running) in [
            ("running", Some(Health::Unhealthy), true),
            ("exited", None, false),
        ] {
            let line = format!(r#"{id}|api|{state}|demo|["","Up 1 hour (unhealthy)"]"#);
            let list = parse_list(line.as_bytes()).unwrap();
            let c = &list[0];
            assert_eq!(c.health, health);
            assert_eq!(c.running(), running);
            assert_eq!(c.label(), if running { "실행 중" } else { "정지" });
            assert_eq!(
                Target::Logs(original.clone()) == Target::Logs(c.clone()),
                running
            );
            assert_eq!(Target::Shell(c.clone()).command().is_ok(), running);
            assert_eq!(Action::Start.allowed(c), !running);
            assert_eq!(Action::Stop.allowed(c), running);
            assert_eq!(Action::Restart.allowed(c), running);
        }
    }

    #[test]
    fn only_complete_container_ids_reach_ssh_commands() {
        let id = "abcd".repeat(16);
        let mut list = parse_list(format!("{id}|api-1|running\n").as_bytes()).unwrap();
        let c = list.pop().unwrap();
        let cmd = Target::Shell(c.clone()).command().unwrap();
        assert!(cmd.contains(&id));
        assert!(!cmd.contains("api-1"));
        assert!(Target::Logs(c).command().unwrap().contains("--follow"));
        for bad in ["a", "abcd;id", &"1".repeat(65), &"z".repeat(64)] {
            assert!(parse_list(format!("{bad}|api|running").as_bytes()).is_err());
        }
        assert!(parse_list(format!("{id}|bad; echo x|running").as_bytes()).is_err());
    }

    #[test]
    fn only_a_missing_executable_before_the_container_handshake_is_unsupported() {
        let c = parse_list(format!("{}|job|running", "e".repeat(64)).as_bytes())
            .unwrap()
            .pop()
            .unwrap();
        let shell = Target::Shell(c.clone());
        assert!(shell.missing_shell(false, 127));
        assert!(!shell.missing_shell(true, 127));
        assert!(!shell.missing_shell(false, 255));
        assert!(!Target::Host.missing_shell(false, 127));
        assert!(!Target::Logs(c).missing_shell(false, 127));
        let command = shell.command().unwrap();
        assert!(command.find("docker exec").unwrap() < command.find("printf").unwrap());
    }

    #[test]
    fn exited_container_only_allows_historical_logs() {
        let c = parse_list(format!("{}|job|exited", "f".repeat(64)).as_bytes())
            .unwrap()
            .pop()
            .unwrap();
        assert!(Target::Shell(c.clone()).command().is_err());
        let command = Target::Logs(c).command().unwrap();
        assert!(command.contains("--tail 100"));
        assert!(!command.contains("--follow"));
    }

    #[test]
    fn startup_banner_never_becomes_terminal_input() {
        let (tx, rx) = async_channel::bounded(4);
        receive(&b"banner\x1eG10\x1foutput"[..], &tx);
        assert!(matches!(rx.try_recv(), Ok(Event::Ready)));
        assert!(matches!(rx.try_recv(),Ok(Event::Data(data)) if data==b"output"));
        receive(&b"banner only"[..], &tx);
        assert!(rx.try_recv().is_err());
    }
}
