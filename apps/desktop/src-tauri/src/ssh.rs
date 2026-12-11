//! 서버 프로필에서 SSH 접속 정보를 만들고 검증합니다. 터미널과 전원 제어가 같은 규칙을 씁니다.
//!
//! 사용자·호스트·포트·명령은 모두 로컬 셸을 거치지 않고 argv로만 전달하며, 옵션으로 해석될 수 있는
//! 값(`-`로 시작)과 셸 메타문자는 여기서 걸러 냅니다. 인증은 `~/.ssh/config`와 ssh-agent를 그대로
//! 따릅니다. Cloudflare 방식은 별도의 SSH 비밀번호 인증 옵션을 사용합니다.

use std::{net::{Ipv4Addr, Ipv6Addr}, path::Path};

use serde_json::Value;

use crate::ServerProfile;

pub const SSH_PROGRAM: &str = "/usr/bin/ssh";
pub const DEFAULT_PORT: u16 = 22;
pub const DEFAULT_DOCKER_COMMAND: &str = "docker";
pub const DEFAULT_REBOOT_COMMAND: &str = "sudo -n systemctl reboot";
pub const DEFAULT_SHUTDOWN_COMMAND: &str = "sudo -n systemctl poweroff";

/// 컨테이너 안에서 bash가 있으면 bash, 없으면 sh를 엽니다. 고정 문자열이라 사용자 입력이 섞이지 않습니다.
const CONTAINER_SHELL: &str = "command -v bash >/dev/null 2>&1 && exec bash || exec sh";
const CLOUDFLARED_PATHS: [&str; 3] = ["/opt/homebrew/bin/cloudflared", "/usr/local/bin/cloudflared", "/opt/local/bin/cloudflared"];

pub fn valid_tunnel_host(host: &str) -> bool {
    host.contains('.') && !host.ends_with('.') && host.parse::<Ipv4Addr>().is_err()
        && !host.contains(|c| matches!(c, ':' | '_' | '%')) && valid_host(host)
}

fn tunnel_host(profile: &ServerProfile) -> Result<Option<&str>, String> {
    match profile.extra.get("cloudflareSshHost") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(host)) if valid_tunnel_host(host) => Ok(Some(host)),
        _ => Err("Cloudflare Tunnel의 SSH 도메인 이름을 확인해 주세요.".into()),
    }
}

pub fn tunnel_local_port(profile: &ServerProfile) -> Result<Option<u16>, String> {
    if tunnel_host(profile)?.is_none() { return Ok(None); }
    let url = url::Url::parse(&profile.base_url).map_err(|_| "터널 주소를 확인해 주세요.")?;
    let port = url.port().filter(|port| *port >= 1024).ok_or("Mac 로컬 포트는 1024–65535를 사용해 주세요.")?;
    if profile.base_url != format!("http://127.0.0.1:{port}") { return Err("Cloudflare Tunnel 모니터링 주소는 Mac의 127.0.0.1이어야 합니다.".into()); }
    if text(profile, "sshUser").is_none_or(|user| !valid_user(user)) { return Err("Cloudflare Tunnel에 사용할 SSH 사용자를 입력해 주세요.".into()); }
    tunnel_agent_port(profile)?;
    Ok(Some(port))
}

fn tunnel_agent_port(profile: &ServerProfile) -> Result<u16, String> {
    match profile.extra.get("cloudflareAgentPort") {
        None | Some(Value::Null) => Ok(8787),
        Some(value) => value.as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 0)
            .ok_or_else(|| "서버의 Go 에이전트 포트를 확인해 주세요.".into()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshTarget {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub docker_command: String,
}

impl SshTarget {
    /// 화면에 보여 주는 `user@host` 형태
    pub fn login(&self) -> String { format!("{}@{}", self.user, self.host) }
}

fn is_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 63
        && bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || *byte == b'-' || *byte == b'_')
        && bytes[0] != b'-'
        && bytes[bytes.len() - 1] != b'-'
}

/// 호스트 이름 · IPv4 · IPv6 주소만 받습니다. `-`로 시작하는 값은 ssh가 옵션으로 읽을 수 있어 거절합니다.
pub fn valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || host.starts_with('-') { return false; }
    if host.parse::<Ipv4Addr>().is_ok() { return true; }
    if host.contains(':') {
        let (address, zone) = host.split_once('%').map_or((host, None), |(address, zone)| (address, Some(zone)));
        let zone_ok = zone.is_none_or(|zone| !zone.is_empty() && zone.len() <= 32 && zone.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_' || byte == b'-'));
        return zone_ok && address.parse::<Ipv6Addr>().is_ok();
    }
    host.trim_end_matches('.').split('.').all(is_label)
}

pub fn valid_user(user: &str) -> bool {
    let bytes = user.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0] != b'-'
        && bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// Docker 컨테이너 ID(짧은 12자 ~ 전체 64자 16진수)
pub fn valid_container_id(id: &str) -> bool {
    (12..=64).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 화면에 이름만 보여 주는 용도(탭 제목)이므로 길이와 문자 종류만 확인합니다.
pub fn valid_container_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// `sudo docker`처럼 공백으로 나뉜 단어 몇 개만 받습니다. 따옴표 · 파이프 · 세미콜론 같은 셸 문법은 허용하지 않습니다.
pub fn valid_command_line(command: &str) -> bool {
    if command.is_empty() || command.len() > 120 || command != command.trim() { return false; }
    let words: Vec<&str> = command.split(' ').collect();
    words.len() <= 6 && words.iter().all(|word| !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/' | b'=' | b'+' | b'-')))
}

/// 전원 명령은 위 규칙에 더해 재시동·종료 명령어가 들어 있어야 합니다.
pub fn valid_power_command(command: &str) -> bool {
    valid_command_line(command) && command.split(' ').any(|word| {
        let name = word.rsplit('/').next().unwrap_or(word);
        matches!(name, "reboot" | "poweroff" | "halt" | "shutdown")
    })
}

pub(crate) fn text<'a>(profile: &'a ServerProfile, key: &str) -> Option<&'a str> {
    profile.extra.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty())
}

/// 에이전트 주소(`baseUrl`)의 호스트. IPv6는 대괄호를 벗깁니다.
pub fn agent_host(profile: &ServerProfile) -> Option<String> {
    let parsed = url::Url::parse(&profile.base_url).ok()?;
    parsed.host_str().map(|host| host.trim_start_matches('[').trim_end_matches(']').to_string())
}

/// 프로필의 서버별 SSH 설정을 읽고 검증합니다. 사용자가 비어 있으면 터미널 · 전원 기능이 꺼진 서버입니다.
pub fn target_for(profile: &ServerProfile) -> Result<SshTarget, String> {
    if tunnel_host(profile)?.is_some() {
        return Err("Cloudflare Tunnel에서는 비밀번호를 입력하는 터미널로 작업을 실행해 주세요.".into());
    }
    parse_target(profile)
}

fn parse_target(profile: &ServerProfile) -> Result<SshTarget, String> {
    let user = text(profile, "sshUser").ok_or_else(|| "이 서버의 SSH 사용자가 설정되지 않았습니다. 설정 → 서버에서 입력해 주세요.".to_string())?;
    if !valid_user(user) { return Err("SSH 사용자 이름 형식이 올바르지 않습니다.".to_string()); }
    let host = match text(profile, "sshHost") {
        Some(host) => host.to_string(),
        None => agent_host(profile).ok_or_else(|| "서버 주소에서 호스트를 찾지 못했습니다.".to_string())?,
    };
    if !valid_host(&host) { return Err("SSH 호스트 형식이 올바르지 않습니다.".to_string()); }
    let port = match profile.extra.get("sshPort") {
        None | Some(Value::Null) => DEFAULT_PORT,
        Some(value) => value.as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port > 0).ok_or_else(|| "SSH 포트는 1–65535 사이여야 합니다.".to_string())?,
    };
    let docker_command = text(profile, "dockerCommand").unwrap_or(DEFAULT_DOCKER_COMMAND).to_string();
    if !valid_command_line(&docker_command) { return Err("Docker 실행 명령 형식이 올바르지 않습니다.".to_string()); }
    Ok(SshTarget { host, port, user: user.to_string(), docker_command })
}

/// 설정 저장 시 서버별 SSH 값이 올바른지 확인합니다(비어 있으면 기능을 끈 것으로 보고 통과).
pub fn validate_profile_fields(profile: &ServerProfile) -> Result<(), String> {
    tunnel_local_port(profile)?;
    if let Some(user) = text(profile, "sshUser") && !valid_user(user) { return Err("SSH 사용자 이름에는 영문, 숫자, ., _, -만 쓸 수 있습니다.".to_string()); }
    if let Some(host) = text(profile, "sshHost") && !valid_host(host) { return Err("SSH 호스트는 호스트 이름이나 IP 주소여야 합니다.".to_string()); }
    if let Some(value) = profile.extra.get("sshPort") && !value.is_null() && value.as_u64().and_then(|port| u16::try_from(port).ok()).is_none_or(|port| port == 0) {
        return Err("SSH 포트는 1–65535 사이여야 합니다.".to_string());
    }
    if let Some(command) = text(profile, "dockerCommand") && !valid_command_line(command) { return Err("Docker 실행 명령에는 영문, 숫자와 / . = + - 만 쓸 수 있습니다(예: sudo docker).".to_string()); }
    Ok(())
}

fn cloudflared() -> Result<&'static str, String> {
    CLOUDFLARED_PATHS.into_iter().find(|path| Path::new(path).is_file())
        .ok_or_else(|| "Mac에 cloudflared를 설치해 주세요. Homebrew에서는 brew install cloudflared로 설치할 수 있습니다.".into())
}

fn tunnel_args(proxy: &str, host: &str) -> Vec<String> {
    // OpenSSH runs ProxyCommand through a shell. Both the binary and DNS name are checked before reaching here.
    [
        "-F", "/dev/null",
        "-o", "BatchMode=no",
        "-o", "ControlPath=none",
        "-o", "PreferredAuthentications=password",
        "-o", "PasswordAuthentication=yes",
        "-o", "PubkeyAuthentication=no",
        "-o", "KbdInteractiveAuthentication=no",
        "-o", "GSSAPIAuthentication=no",
        "-o", "HostbasedAuthentication=no",
        "-o", "NumberOfPasswordPrompts=3",
        "-o", "ServerAliveInterval=30",
        "-o", "ServerAliveCountMax=3",
        "-o",
    ].into_iter().map(str::to_string).chain([format!("ProxyCommand=exec {proxy} access ssh --hostname {host}")]).collect()
}

pub fn interactive_shell(profile: &ServerProfile, container_id: Option<&str>) -> Result<(SshTarget, Vec<String>), String> {
    let mut target = parse_target(profile)?;
    if let Some(host) = tunnel_host(profile)? {
        tunnel_local_port(profile)?;
        target.host = host.to_string();
        target.port = DEFAULT_PORT;
        let mut args = tunnel_args(cloudflared()?, host);
        if let Some(id) = container_id {
            if !valid_container_id(id) { return Err("컨테이너 ID 형식이 올바르지 않습니다.".into()); }
            args.push("-t".into());
            args.extend(["--".into(), target.login(), container_command(&target, id)]);
        } else {
            args.extend(["--".into(), target.login()]);
        }
        return Ok((target, args));
    }
    let args = match container_id {
        Some(id) => container_shell_args(&target, id)?,
        None => host_shell_args(&target),
    };
    Ok((target, args))
}

pub fn monitor_tunnel(profile: &ServerProfile) -> Result<(u16, Vec<String>), String> {
    let local = tunnel_local_port(profile)?.ok_or("Cloudflare Tunnel 방식의 서버가 아닙니다.")?;
    let host = tunnel_host(profile)?.ok_or("Cloudflare Tunnel의 SSH 도메인이 필요합니다.")?;
    let user = text(profile, "sshUser").ok_or("SSH 사용자를 입력해 주세요.")?;
    let agent = tunnel_agent_port(profile)?;
    let mut args = tunnel_args(cloudflared()?, host);
    args.extend(["-N".into(), "-o".into(), "ExitOnForwardFailure=yes".into(),
        "-o".into(), "PermitLocalCommand=yes".into(),
        "-o".into(), "LocalCommand=/bin/echo '모니터링 터널이 연결되었습니다. 이 창을 열어 두세요.'".into(),
        "-L".into(), format!("127.0.0.1:{local}:127.0.0.1:{agent}"),
        "--".into(), format!("{user}@{host}")]);
    Ok((local, args))
}

fn connection_args(target: &SshTarget, connect_timeout: u32) -> Vec<String> {
    vec![
        "-o".into(), format!("ConnectTimeout={connect_timeout}"),
        "-o".into(), "ServerAliveInterval=30".into(),
        "-o".into(), "ServerAliveCountMax=4".into(),
        "-p".into(), target.port.to_string(),
    ]
}

/// 호스트 셸: `ssh -p PORT -- user@host` (원격 명령 없음 → 로그인 셸)
pub fn host_shell_args(target: &SshTarget) -> Vec<String> {
    let mut args = connection_args(target, 15);
    args.extend(["--".to_string(), target.login()]);
    args
}

/// 컨테이너 셸: `ssh -t -p PORT -- user@host '<docker> exec -it <id> sh -c …'`
pub fn container_shell_args(target: &SshTarget, container_id: &str) -> Result<Vec<String>, String> {
    if !valid_container_id(container_id) { return Err("컨테이너 ID 형식이 올바르지 않습니다.".to_string()); }
    let mut args = connection_args(target, 15);
    args.push("-t".to_string());
    args.extend(["--".to_string(), target.login()]);
    args.push(container_command(target, container_id));
    Ok(args)
}

fn container_command(target: &SshTarget, id: &str) -> String {
    format!("{} exec -it {} sh -c '{}'", target.docker_command, id, CONTAINER_SHELL)
}

/// 비밀번호 입력 없이(BatchMode) 원격 명령 하나를 실행하고 끝내는 ssh 인자. 터미널은 만들지 않습니다.
fn batch_args(target: &SshTarget, command: String) -> Vec<String> {
    vec![
        "-o".to_string(), "BatchMode=yes".to_string(),
        "-o".to_string(), "ConnectTimeout=8".to_string(),
        "-o".to_string(), "ServerAliveInterval=5".to_string(),
        "-o".to_string(), "ServerAliveCountMax=2".to_string(),
        "-T".to_string(),
        "-p".to_string(), target.port.to_string(),
        "--".to_string(), target.login(),
        command,
    ]
}

/// 전원 명령: 서버에 재시동 · 종료 명령 하나를 보냅니다.
pub fn power_args(target: &SshTarget, command: &str) -> Result<Vec<String>, String> {
    if !valid_power_command(command) { return Err("전원 명령 형식이 올바르지 않습니다. 설정 → 메뉴 막대에서 확인해 주세요.".to_string()); }
    Ok(batch_args(target, command.to_string()))
}

/// 컨테이너 ID · 네트워크 · 포트만 `|`로 이어 한 줄씩 출력하는 `docker ps` 형식(고정 문자열, 사용자 입력이 섞이지 않습니다).
pub const PORTS_FORMAT: &str = "{{.ID}}|{{.Networks}}|{{.Ports}}";

/// 에이전트가 포트를 보내지 않는 서버에서 `docker ps`로 컨테이너 포트를 읽어 오는 ssh 인자(읽기 전용).
pub fn ports_args(target: &SshTarget) -> Vec<String> {
    batch_args(target, format!("{} ps -a --no-trunc --format '{}'", target.docker_command, PORTS_FORMAT))
}

/// 원격에서 사용자가 입력한 인자 하나를 작은따옴표로 감쌉니다(`'`는 `'\''`로). 서버의 셸이 해석할 문자가 남지 않습니다.
pub fn shell_quote(arg: &str) -> String { format!("'{}'", arg.replace('\'', "'\\''")) }

/// 원격 명령에 넣는 인자: `~`와 `~/…`만 서버 사용자의 홈 디렉터리로 풀고(`"$HOME"`), 나머지는 모두 작은따옴표로 감쌉니다.
fn remote_word(arg: &str) -> String {
    if arg == "~" { return "\"$HOME\"".to_string(); }
    if let Some(rest) = arg.strip_prefix("~/") { return format!("\"$HOME\"{}", shell_quote(&format!("/{rest}"))); }
    shell_quote(arg)
}

/// Docker 명령 입력줄이 서버에서 실행하는 고정 스크립트(작은따옴표 없음). `$1`은 docker 명령, 나머지는 사용자가 입력한 인자입니다.
/// docker는 입력을 비운(`</dev/null`) 채 백그라운드로 돌고, 별도의 감시 프로세스가 ssh 입력(fd 3)이 닫히기를 기다렸다가 닫히면(= 이 앱이 연결을 끊으면) docker를 끝냅니다.
/// 그래서 `logs -f` · `events`처럼 끝나지 않는 명령도 중지하면 서버에 남지 않습니다. 감시 프로세스는 출력 파이프를 붙들지 않아 ssh가 정상적으로 끝납니다.
pub const CONSOLE_SCRIPT: &str = r#"exec 3<&0; D="$1"; shift; $D "$@" </dev/null & p=$!; ( exec >/dev/null 2>&1; read -r _ <&3; kill $p ) & w=$!; wait $p; r=$?; kill $w 2>/dev/null; exit $r"#;

/// 원격 명령 전체: `sh -c '<감시 스크립트>' sh '<docker>' '인자'…`
pub fn console_remote_command(target: &SshTarget, args: &[String]) -> String {
    let words: Vec<String> = args.iter().map(|arg| remote_word(arg)).collect();
    format!("sh -c '{}' sh '{}' {}", CONSOLE_SCRIPT, target.docker_command, words.join(" "))
}

/// Docker 명령 입력줄: 사용자가 입력한 docker 인자(이미 해석 · 분류를 마친 것)를 서버에서 실행하는 ssh 인자.
/// 이 ssh는 입력을 열어 둔 채(닫으면 감시 스크립트가 docker를 끝냅니다) 실행해야 합니다.
pub fn console_args(target: &SshTarget, args: &[String]) -> Result<Vec<String>, String> {
    if args.is_empty() { return Err("명령을 입력해 주세요.".to_string()); }
    if args.len() > 64 || args.iter().any(|arg| arg.len() > 1024 || arg.contains('\0') || arg.contains('\n') || arg.contains('\r')) { return Err("명령이 너무 길거나 줄바꿈이 들어 있습니다.".to_string()); }
    Ok(batch_args(target, console_remote_command(target, args)))
}

/// Docker 이미지 ID: `docker images --no-trunc`는 `sha256:` + 64자리 16진수, 짧게 쓰면 12~64자리 16진수입니다.
pub fn valid_image_id(id: &str) -> bool {
    let hex = id.strip_prefix("sha256:").unwrap_or(id);
    (12..=64).contains(&hex.len()) && hex.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Docker 볼륨 이름: 영문 · 숫자로 시작하고 영문 · 숫자 · `_` `.` `-`만 씁니다(Docker 규칙).
pub fn valid_volume_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty() && bytes.len() <= 255 && bytes[0].is_ascii_alphanumeric() && bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// Docker 정리: 컨테이너 · 이미지 · 볼륨 목록과 볼륨 크기를 한 번에 읽습니다(읽기 전용).
/// 문자열은 모두 고정이고 `<docker>`만 서버별 설정에서 검증된 값이라 따옴표 안에 그대로 넣어도 안전합니다.
/// 목록 명령이 하나라도 실패하면 종료 코드로 알리고, 크기를 알려 주는 `system df -v`는 실패해도 무시합니다.
pub fn cleanup_inventory_args(target: &SshTarget) -> Vec<String> {
    let script = format!(
        concat!(
            "D='{docker}'; ",
            "echo '#C' && $D ps -a --no-trunc --format '{{{{.ID}}}}|{{{{.Names}}}}|{{{{.Image}}}}|{{{{.State}}}}|{{{{.Status}}}}|{{{{.Mounts}}}}' ",
            "&& echo '#I' && $D images --no-trunc --format '{{{{.ID}}}}|{{{{.Repository}}}}|{{{{.Tag}}}}|{{{{.Size}}}}|{{{{.CreatedSince}}}}' ",
            "&& echo '#V' && $D volume ls --format '{{{{.Name}}}}|{{{{.Driver}}}}' ",
            "&& echo '#U' && $D volume ls -f dangling=true --format '{{{{.Name}}}}'; ",
            "r=$?; echo '#D'; $D system df -v 2>/dev/null; exit $r"
        ),
        docker = target.docker_command
    );
    batch_args(target, script)
}

/// 지울 대상의 종류와 옵션. 옵션은 여기서 고른 고정 문자열로만 명령에 들어갑니다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveVerb {
    /// `docker rm [-f] [-v]`: `force`는 실행 중인 컨테이너도 멈추고 지우고, `volumes`는 컨테이너에 딸린 익명 볼륨도 지웁니다.
    Container { force: bool, volumes: bool },
    /// `docker rmi`: 다른 컨테이너가 쓰는 이미지는 Docker가 알아서 거절합니다(`-f`는 쓰지 않습니다).
    Image,
    /// `docker volume rm`: 컨테이너가 쓰는 볼륨은 Docker가 거절합니다.
    Volume,
}

impl RemoveVerb {
    fn command_words(self) -> String {
        match self {
            RemoveVerb::Container { force, volumes } => format!("rm{}{}", if force { " -f" } else { "" }, if volumes { " -v" } else { "" }),
            RemoveVerb::Image => "rmi".to_string(),
            RemoveVerb::Volume => "volume rm".to_string(),
        }
    }

    fn valid_id(self, id: &str) -> bool {
        match self {
            RemoveVerb::Container { .. } => valid_container_id(id),
            RemoveVerb::Image => valid_image_id(id),
            RemoveVerb::Volume => valid_volume_name(id),
        }
    }
}

/// 한 번에 지울 수 있는 항목 수의 상한(화면은 이보다 많이 골라도 나눠서 보냅니다).
pub const MAX_REMOVE_IDS: usize = 100;

/// 고정 스크립트: 항목마다 하나씩 지우고 `OK|<id>` 또는 `ERR|<id>|<메시지>` 한 줄씩 출력합니다. 종료 코드는 항상 0입니다.
/// `$1`은 docker 명령, 나머지는 검증된 ID입니다. 스크립트에는 작은따옴표가 없어 바깥을 작은따옴표로 감쌀 수 있습니다.
const REMOVE_SCRIPT: &str = r#"D="$1"; shift; for x in "$@"; do if o=$($D @VERB@ "$x" 2>&1); then echo "OK|$x"; else printf "ERR|%s|%s\n" "$x" "$(printf "%s" "$o" | tr "\n\r|" "   " | cut -c1-300)"; fi; done"#;

/// Docker 정리: 고른 항목을 지우는 ssh 인자. ID는 종류별 형식을 모두 통과해야 하고, 사용자 입력은 명령 문자열에 따로 섞이지 않습니다.
pub fn cleanup_remove_args(target: &SshTarget, verb: RemoveVerb, ids: &[String]) -> Result<Vec<String>, String> {
    if ids.is_empty() { return Err("지울 항목을 하나 이상 고르세요.".to_string()); }
    if ids.len() > MAX_REMOVE_IDS { return Err(format!("한 번에 {MAX_REMOVE_IDS}개까지만 지울 수 있습니다.")); }
    if let Some(bad) = ids.iter().find(|id| !verb.valid_id(id)) { return Err(format!("지울 항목의 형식이 올바르지 않습니다: {}", bad.chars().take(40).collect::<String>())); }
    let script = REMOVE_SCRIPT.replace("@VERB@", &verb.command_words());
    Ok(batch_args(target, format!("sh -c '{script}' sh '{}' {}", target.docker_command, ids.join(" "))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map};

    fn profile(extra: Value) -> ServerProfile {
        let Value::Object(extra) = extra else { panic!("객체여야 합니다") };
        ServerProfile { id: "g10".into(), name: "G10".into(), base_url: "http://192.168.0.10:8787".into(), token_stored: true, extra: Map::from_iter(extra) }
    }

    #[test]
    fn tunnel_profiles_require_a_local_forward_and_an_ssh_dns_name() {
        let mut settings = profile(json!({
            "sshUser": "kim", "cloudflareSshHost": "ssh.example.net", "cloudflareAgentPort": 8787
        }));
        assert!(validate_profile_fields(&settings).is_err());
        settings.base_url = "http://127.0.0.1:18788".into();
        assert_eq!(tunnel_local_port(&settings).unwrap(), Some(18788));
        assert!(target_for(&settings).is_err(), "비대화형 SSH는 Cloudflare 프로필을 사용하면 안 됩니다.");
        for bad in ["127.0.0.1", "a%h.example.net", "a;id.example.net", "-a.example.net", "https://ssh.example.net"] {
            settings.extra.insert("cloudflareSshHost".into(), json!(bad));
            assert!(validate_profile_fields(&settings).is_err(), "{bad}");
        }
    }

    #[test]
    fn tunnel_ssh_uses_only_password_and_does_not_share_sessions() {
        let output = std::process::Command::new(SSH_PROGRAM)
            .arg("-G")
            .args(tunnel_args("/opt/homebrew/bin/cloudflared", "ssh.example.net"))
            .args(["--", "kim@ssh.example.net"])
            .output().unwrap();
        assert!(output.status.success());
        let options = String::from_utf8(output.stdout).unwrap();
        for expected in [
            "proxycommand exec /opt/homebrew/bin/cloudflared access ssh --hostname ssh.example.net",
            "batchmode no", "passwordauthentication yes", "kbdinteractiveauthentication no",
            "preferredauthentications password",
        ] {
            assert!(options.lines().any(|line| line == expected), "{expected}");
        }
        for option in ["pubkeyauthentication", "controlmaster"] {
            assert!(options.lines().any(|line| line.strip_prefix(option).is_some_and(|value| matches!(value.trim(), "no" | "false"))), "{option}");
        }
        assert!(!options.contains("controlpath "));
    }

    #[test]
    fn hosts_accept_names_and_addresses_only() {
        for good in ["192.168.0.10", "g10", "g10-server.tail6e93fa.ts.net", "nas.local.", "::1", "fe80::1%en0", "2001:db8::10", "my_host.lan"] {
            assert!(valid_host(good), "{good}");
        }
        for bad in ["", "-oProxyCommand=x", "a b", "host;rm", "host$(x)", "host/../x", ".leading", "a..b", "-", "fe80::1%", "::1%bad zone", &"a".repeat(254), "user@host", "host:22"] {
            assert!(!valid_host(bad), "{bad}");
        }
    }

    #[test]
    fn users_reject_option_like_and_shell_text() {
        for good in ["kim", "ubuntu", "deploy.user", "svc_account-1", "root"] { assert!(valid_user(good), "{good}"); }
        for bad in ["", "-x", "a b", "kim;id", "kim@host", "kim\n", "$(id)", &"a".repeat(65)] { assert!(!valid_user(bad), "{bad}"); }
    }

    #[test]
    fn container_ids_are_hex() {
        assert!(valid_container_id("0123456789ab"));
        assert!(valid_container_id(&"f".repeat(64)));
        for bad in ["0123456789a", "0123456789abg", "0123456789AB", &"a".repeat(65), "abc; reboot", "../../etc/pa"] { assert!(!valid_container_id(bad), "{bad}"); }
    }

    #[test]
    fn command_lines_allow_plain_words_only() {
        for good in ["docker", "sudo docker", "sudo -n docker", "/usr/bin/podman", "sudo -n systemctl reboot"] { assert!(valid_command_line(good), "{good}"); }
        for bad in ["", " docker", "docker ", "docker  ps", "docker; id", "docker && id", "docker | tee", "docker `id`", "$(id)", "docker 'x'", "docker \"x\"", "docker\nid", "docker > f", "a b c d e f g", &"a".repeat(121)] { assert!(!valid_command_line(bad), "{bad}"); }
    }

    #[test]
    fn power_commands_must_name_a_power_action() {
        for good in ["sudo -n systemctl reboot", "sudo -n systemctl poweroff", "sudo -n /sbin/shutdown -r now", "doas reboot", "/usr/sbin/reboot", "sudo -n shutdown -h now"] { assert!(valid_power_command(good), "{good}"); }
        for bad in ["sudo -n rm -rf /", "sudo -n systemctl restart ssh", "reboot; id", "reboot && id", "", "sudo -n echo reboot-not"] { assert!(!valid_power_command(bad), "{bad}"); }
    }

    #[test]
    fn target_uses_agent_host_and_defaults() {
        let target = target_for(&profile(json!({ "sshUser": "kim" }))).unwrap();
        assert_eq!(target, SshTarget { host: "192.168.0.10".into(), port: 22, user: "kim".into(), docker_command: "docker".into() });
        assert_eq!(target.login(), "kim@192.168.0.10");
    }

    #[test]
    fn target_prefers_explicit_ssh_fields() {
        let target = target_for(&profile(json!({ "sshUser": " kim ", "sshHost": "g10.lan", "sshPort": 2222, "dockerCommand": "sudo docker" }))).unwrap();
        assert_eq!((target.host.as_str(), target.port, target.user.as_str(), target.docker_command.as_str()), ("g10.lan", 2222, "kim", "sudo docker"));
    }

    #[test]
    fn target_requires_a_user_and_valid_fields() {
        assert!(target_for(&profile(json!({}))).unwrap_err().contains("SSH 사용자"));
        assert!(target_for(&profile(json!({ "sshUser": "   " }))).is_err());
        assert!(target_for(&profile(json!({ "sshUser": "-oProxyCommand=x" }))).is_err());
        assert!(target_for(&profile(json!({ "sshUser": "kim", "sshPort": 0 }))).is_err());
        assert!(target_for(&profile(json!({ "sshUser": "kim", "sshPort": 70000 }))).is_err());
        assert!(target_for(&profile(json!({ "sshUser": "kim", "sshPort": "22" }))).is_err());
        assert!(target_for(&profile(json!({ "sshUser": "kim", "sshHost": "-bad" }))).is_err());
        assert!(target_for(&profile(json!({ "sshUser": "kim", "dockerCommand": "docker; id" }))).is_err());
    }

    #[test]
    fn target_unwraps_ipv6_agent_hosts() {
        let mut ipv6 = profile(json!({ "sshUser": "kim" }));
        ipv6.base_url = "http://[fd7a:115c:a1e0::1]:8787".into();
        assert_eq!(target_for(&ipv6).unwrap().host, "fd7a:115c:a1e0::1");
    }

    #[test]
    fn profile_validation_ignores_unset_fields() {
        assert!(validate_profile_fields(&profile(json!({}))).is_ok());
        assert!(validate_profile_fields(&profile(json!({ "sshUser": "", "sshPort": null }))).is_ok());
        assert!(validate_profile_fields(&profile(json!({ "sshUser": "kim", "sshPort": 22, "dockerCommand": "sudo docker" }))).is_ok());
        assert!(validate_profile_fields(&profile(json!({ "sshUser": "k m" }))).is_err());
        assert!(validate_profile_fields(&profile(json!({ "sshPort": 99999 }))).is_err());
        assert!(validate_profile_fields(&profile(json!({ "sshHost": "bad host" }))).is_err());
    }

    fn sample() -> SshTarget { SshTarget { host: "192.168.0.10".into(), port: 2200, user: "kim".into(), docker_command: "sudo docker".into() } }

    #[test]
    fn host_shell_has_no_remote_command_and_ends_options() {
        let args = host_shell_args(&sample());
        assert_eq!(&args[args.len() - 2..], ["--", "kim@192.168.0.10"]);
        assert!(args.windows(2).any(|pair| pair == ["-p", "2200"]));
        assert!(!args.contains(&"-t".to_string()));
    }

    #[test]
    fn container_shell_quotes_only_the_fixed_snippet() {
        let args = container_shell_args(&sample(), "0123456789ab").unwrap();
        let last = args.last().unwrap();
        assert_eq!(last, "sudo docker exec -it 0123456789ab sh -c 'command -v bash >/dev/null 2>&1 && exec bash || exec sh'");
        assert!(args.contains(&"-t".to_string()));
        assert_eq!(args[args.len() - 3..args.len() - 1], ["--", "kim@192.168.0.10"]);
        assert!(container_shell_args(&sample(), "abc; reboot").is_err());
    }

    #[test]
    fn ports_command_is_a_read_only_docker_ps_in_batch_mode() {
        let args = ports_args(&sample());
        assert!(args.windows(2).any(|pair| pair == ["-o", "BatchMode=yes"]));
        assert!(args.contains(&"-T".to_string()));
        assert_eq!(args[args.len() - 3..args.len() - 1], ["--", "kim@192.168.0.10"]);
        assert_eq!(args.last().unwrap(), "sudo docker ps -a --no-trunc --format '{{.ID}}|{{.Networks}}|{{.Ports}}'");
    }

    #[test]
    fn power_command_is_batch_mode_and_validated() {
        let args = power_args(&sample(), "sudo -n systemctl reboot").unwrap();
        assert!(args.windows(2).any(|pair| pair == ["-o", "BatchMode=yes"]));
        assert!(args.contains(&"-T".to_string()));
        assert_eq!(args.last().unwrap(), "sudo -n systemctl reboot");
        assert!(power_args(&sample(), "reboot; rm -rf /").is_err());
        assert!(power_args(&sample(), "sudo -n ls").is_err());
    }

    #[test]
    fn image_ids_and_volume_names_have_strict_shapes() {
        for good in ["sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "0123456789ab", &"f".repeat(64)] { assert!(valid_image_id(good), "{good}"); }
        for bad in ["", "sha256:", "sha256:xyz", "0123456789a", "0123456789AB", "nginx:latest", "sha256:0123456789ab; reboot", "../x", &format!("sha256:{}", "a".repeat(65))] { assert!(!valid_image_id(bad), "{bad}"); }
        for good in ["pgdata", "my_vol-1.x", "a", &"b".repeat(64), &"c".repeat(255)] { assert!(valid_volume_name(good), "{good}"); }
        for bad in ["", "-x", "_x", ".x", "a b", "a;b", "a/b", "a$b", "a'b", &"d".repeat(256)] { assert!(!valid_volume_name(bad), "{bad}"); }
    }

    #[test]
    fn inventory_command_is_a_fixed_read_only_script() {
        let args = cleanup_inventory_args(&sample());
        assert!(args.windows(2).any(|pair| pair == ["-o", "BatchMode=yes"]));
        assert!(args.contains(&"-T".to_string()));
        assert_eq!(args[args.len() - 3..args.len() - 1], ["--", "kim@192.168.0.10"]);
        let script = args.last().unwrap();
        assert!(script.starts_with("D='sudo docker'; echo '#C' && $D ps -a --no-trunc --format '{{.ID}}|{{.Names}}|{{.Image}}|{{.State}}|{{.Status}}|{{.Mounts}}'"), "{script}");
        assert!(script.contains("$D images --no-trunc --format '{{.ID}}|{{.Repository}}|{{.Tag}}|{{.Size}}|{{.CreatedSince}}'"));
        assert!(script.contains("$D volume ls -f dangling=true --format '{{.Name}}'"));
        assert!(script.ends_with("r=$?; echo '#D'; $D system df -v 2>/dev/null; exit $r"));
        for forbidden in [" rm ", " rmi ", "prune", "kill", "stop", "reboot", "systemctl"] { assert!(!script.contains(forbidden), "{forbidden}"); }
    }

    #[test]
    fn remove_commands_pass_only_validated_ids() {
        let id = "0123456789ab".to_string();
        let args = cleanup_remove_args(&sample(), RemoveVerb::Container { force: false, volumes: false }, std::slice::from_ref(&id)).unwrap();
        assert!(args.windows(2).any(|pair| pair == ["-o", "BatchMode=yes"]));
        let command = args.last().unwrap();
        assert!(command.starts_with("sh -c 'D=\"$1\"; shift; for x in \"$@\"; do if o=$($D rm \"$x\" 2>&1);"), "{command}");
        assert!(command.ends_with("' sh 'sudo docker' 0123456789ab"), "{command}");
        assert!(!command.contains("@VERB@"));
        // 옵션은 고정 문자열로만 들어갑니다.
        let forced = cleanup_remove_args(&sample(), RemoveVerb::Container { force: true, volumes: true }, std::slice::from_ref(&id)).unwrap();
        assert!(forced.last().unwrap().contains("$($D rm -f -v \"$x\" 2>&1)"));
        let image = cleanup_remove_args(&sample(), RemoveVerb::Image, &["sha256:0123456789abcdef".to_string()]).unwrap();
        assert!(image.last().unwrap().contains("$($D rmi \"$x\" 2>&1)") && !image.last().unwrap().contains(" rmi -f"));
        let volume = cleanup_remove_args(&sample(), RemoveVerb::Volume, &["pgdata".to_string(), "my_vol-1".to_string()]).unwrap();
        assert!(volume.last().unwrap().contains("$($D volume rm \"$x\" 2>&1)") && volume.last().unwrap().ends_with("' sh 'sudo docker' pgdata my_vol-1"));
    }

    #[test]
    fn remove_commands_refuse_bad_or_too_many_ids() {
        let container = RemoveVerb::Container { force: false, volumes: false };
        assert!(cleanup_remove_args(&sample(), container, &[]).is_err());
        for bad in ["abc; reboot", "0123456789ab; id", "$(id)", "0123456789a", "x y", "../../etc", "-f", "0123456789ab\n0123456789ab"] {
            assert!(cleanup_remove_args(&sample(), container, &[bad.to_string()]).is_err(), "{bad}");
        }
        assert!(cleanup_remove_args(&sample(), RemoveVerb::Volume, &["ok".to_string(), "bad name".to_string()]).is_err());
        assert!(cleanup_remove_args(&sample(), RemoveVerb::Image, &["nginx:latest".to_string()]).is_err(), "이미지는 이름이 아니라 ID로만 지웁니다");
        let many: Vec<String> = (0..=MAX_REMOVE_IDS).map(|index| format!("{index:012x}")).collect();
        assert!(cleanup_remove_args(&sample(), container, &many).unwrap_err().contains("100개"));
        assert!(cleanup_remove_args(&sample(), container, &many[..MAX_REMOVE_IDS]).is_ok());
    }
}
