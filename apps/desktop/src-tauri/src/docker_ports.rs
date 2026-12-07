//! 에이전트가 포트 정보를 보내지 않는 구버전 서버에서, SSH로 서버의 `docker ps`를 읽어 컨테이너 포트를 가져옵니다.
//!
//! - 읽기 전용입니다. 실행하는 명령은 `<docker> ps -a --no-trunc --format '{{.ID}}|{{.Networks}}|{{.Ports}}'` 하나이고, 형식 문자열은 고정이며
//!   `<docker>`는 서버별 설정에서 검증된 값(`docker`, `sudo -n docker` 등)입니다. 접속 대상은 저장된 서버 설정에서 읽습니다.
//! - 비밀번호를 묻지 않는 BatchMode(`ssh -o BatchMode=yes`)로 한 번 실행하고, 출력은 크기 · 줄 수를 제한해 엄격하게 해석합니다.
//! - 결과는 에이전트가 보내는 `ports` · `networkMode`와 같은 모양(IPv4 · IPv6 같은 매핑 합치기, 게시된 포트 먼저)으로 돌려줍니다.

use std::{
    io::Read,
    net::IpAddr,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Serialize;
use tauri::AppHandle;

use crate::{read_config, ssh};

const MAX_OUTPUT: u64 = 1 << 20;
const MAX_ERROR: u64 = 8 * 1024;
const MAX_LINES: usize = 1000;
const MAX_LINE: usize = 8 * 1024;
/// 한 항목(범위)에서 펼치는 포트 수의 상한
const MAX_RANGE: u32 = 128;
const TIME_LIMIT: Duration = Duration::from_secs(25);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortMapping {
    /// 호스트에 게시하지 않았으면 빈 문자열
    pub host_ip: String,
    /// 호스트에 게시하지 않았으면 0
    pub host_port: u16,
    pub container_port: u16,
    pub protocol: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerPorts {
    pub id: String,
    pub network_mode: Option<String>,
    pub ports: Vec<PortMapping>,
}

fn parse_port(text: &str) -> Option<u16> {
    let value: u16 = text.trim().parse().ok()?;
    (value > 0).then_some(value)
}

/// `8000` 또는 `8000-8010`
fn parse_range(text: &str) -> Option<(u16, u16)> {
    let (start, end) = match text.split_once('-') {
        Some((start, end)) => (parse_port(start)?, parse_port(end)?),
        None => { let port = parse_port(text)?; (port, port) }
    };
    (start <= end && u32::from(end - start) < MAX_RANGE).then_some((start, end))
}

fn valid_protocol(protocol: &str) -> bool { matches!(protocol, "tcp" | "udp" | "sctp") }

/// `docker ps`의 Ports 열(`0.0.0.0:8080->80/tcp, :::8080->80/tcp, 443/tcp` 등)을 매핑 목록으로 해석합니다.
/// IPv4 · IPv6 와일드카드로 나뉜 같은 매핑은 하나로 합치고(IPv4 주소를 남김), 게시된 포트를 호스트 포트 순으로 앞에 둡니다.
pub fn parse_ports(text: &str) -> Vec<PortMapping> {
    let mut result: Vec<PortMapping> = Vec::new();
    // 같은 매핑 식별: (범위(와일드카드는 *), 호스트 포트, 컨테이너 포트, 프로토콜) → result 안의 위치
    let mut seen: Vec<((String, u16, u16, String), usize)> = Vec::new();
    for item in text.split(',').map(str::trim).filter(|item| !item.is_empty()) {
        let (host, container) = match item.split_once("->") { Some((host, container)) => (Some(host), container), None => (None, item) };
        let (container_range, protocol) = container.rsplit_once('/').unwrap_or((container, "tcp"));
        let protocol = protocol.trim().to_ascii_lowercase();
        if !valid_protocol(&protocol) { continue; }
        let Some((container_start, container_end)) = parse_range(container_range.trim()) else { continue };
        let (address, host_start) = match host {
            // 게시하지 않고 노출만 한 포트
            None => (String::new(), 0u16),
            Some(host) => {
                let Some((ip, port_range)) = host.trim().rsplit_once(':') else { continue };
                let ip = ip.trim().trim_start_matches('[').trim_end_matches(']').to_string();
                // 구버전 Docker는 IPv6 와일드카드를 `:::8080`으로 적습니다(rsplit으로 `::`가 남음).
                if ip.parse::<IpAddr>().is_err() { continue; }
                let Some((host_start, host_end)) = parse_range(port_range.trim()) else { continue };
                if host_end - host_start != container_end - container_start { continue; }
                (ip, host_start)
            }
        };
        for offset in 0..=(container_end - container_start) {
            let (host_port, container_port) = (if host_start == 0 { 0 } else { host_start + offset }, container_start + offset);
            let parsed_ip = address.parse::<IpAddr>().ok();
            let wildcard = parsed_ip.is_some_and(|ip| ip.is_unspecified());
            let scope = if wildcard { "*".to_string() } else { address.clone() };
            let identity = (scope, host_port, container_port, protocol.clone());
            if let Some((_, index)) = seen.iter().find(|(known, _)| *known == identity) {
                if wildcard && parsed_ip.is_some_and(|ip| ip.is_ipv4()) { result[*index].host_ip = address.clone(); }
                continue;
            }
            seen.push((identity, result.len()));
            result.push(PortMapping { host_ip: address.clone(), host_port, container_port, protocol: protocol.clone() });
        }
    }
    result.sort_by(|left, right| {
        (left.host_port == 0).cmp(&(right.host_port == 0))
            .then(left.host_port.cmp(&right.host_port))
            .then(left.container_port.cmp(&right.container_port))
            .then(left.protocol.cmp(&right.protocol))
    });
    result
}

/// `{{.Networks}}` 열(쉼표로 이어진 네트워크 이름)을 앱이 보여 주는 네트워크 방식으로 바꿉니다.
fn network_mode(networks: &str) -> Option<String> {
    let names: Vec<&str> = networks.split(',').map(str::trim).filter(|name| !name.is_empty()).collect();
    match names.as_slice() {
        [] => None,
        ["host"] => Some("host".to_string()),
        ["none"] => Some("none".to_string()),
        names => Some(names.join(", ")),
    }
}

/// `id|networks|ports` 줄들을 컨테이너별 포트로 해석합니다. 형식이 맞지 않는 줄은 건너뜁니다.
pub fn parse_listing(output: &str) -> Vec<ContainerPorts> {
    output.lines()
        .take(MAX_LINES)
        .filter(|line| line.len() <= MAX_LINE)
        .filter_map(|line| {
            let mut columns = line.splitn(3, '|');
            let id = columns.next()?.trim();
            let networks = columns.next()?;
            let ports = columns.next()?;
            ssh::valid_container_id(id).then(|| ContainerPorts { id: id.to_string(), network_mode: network_mode(networks), ports: parse_ports(ports) })
        })
        .collect()
}

/// ssh의 종료 코드 · 오류 출력을 사용자가 할 수 있는 조치가 담긴 한국어 안내로 바꿉니다.
pub fn classify(exit_code: Option<i32>, stderr: &str, user: &str) -> Result<(), String> {
    classify_with(exit_code, stderr, user, "docker ps")
}

/// `classify`와 같지만 마지막 안내 문구에 실행한 작업 이름(`what`)을 넣습니다(Docker 정리도 같은 안내를 씁니다).
pub(crate) fn classify_with(exit_code: Option<i32>, stderr: &str, user: &str, what: &str) -> Result<(), String> {
    if exit_code == Some(0) { return Ok(()); }
    if let Some(message) = known_failure(exit_code, stderr, user) { return Err(message); }
    let line = stderr.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("");
    Err(match exit_code {
        Some(code) if !line.is_empty() => format!("서버에서 {what}이(가) 실패했습니다 (코드 {code}): {line}"),
        Some(code) => format!("서버에서 {what}이(가) 실패했습니다 (코드 {code})."),
        None => format!("서버에서 {what}이(가) 중단되었습니다."),
    })
}

/// 알려진 SSH · docker 접근 오류를 무엇을 하면 되는지와 함께 풀어 줍니다. 모르는 오류면 `None`(종료 코드가 0이어도 `None`).
pub(crate) fn known_failure(exit_code: Option<i32>, stderr: &str, user: &str) -> Option<String> {
    let text = stderr.to_lowercase();
    let has = |needle: &str| text.contains(needle);
    if exit_code == Some(0) { return None; }
    if has("remote host identification has changed") { return Some("서버의 SSH 호스트 키가 바뀌었습니다. 안전한 변경인지 확인한 뒤 known_hosts를 정리해 주세요.".to_string()); }
    if has("host key verification failed") { return Some("이 서버의 SSH 호스트 키가 아직 등록되지 않았습니다. 터미널을 한 번 열어 지문을 확인(yes)한 뒤 다시 시도해 주세요.".to_string()); }
    if has("sudo: a password is required") || has("sudo: a terminal is required") || has("no tty present") {
        return Some("docker를 sudo로 실행하려면 비밀번호 없는 sudo 규칙이 필요합니다. 설정 → 서버의 Docker 명령을 `sudo -n docker`로 바꾸고 sudoers에 허용하거나, SSH 사용자를 docker 그룹에 추가해 주세요.".to_string());
    }
    if has("permission denied") && (has("publickey") || has("password") || has("keyboard-interactive")) {
        return Some("SSH 인증에 실패했습니다. 이 Mac의 SSH 키(ssh-agent)로 서버에 로그인할 수 있는지 확인해 주세요. 키에 암호가 있으면 터미널로 한 번 접속해 키를 ssh-agent에 올려 주세요.".to_string());
    }
    if has("permission denied while trying to connect to the docker") || has("got permission denied") {
        return Some(format!("SSH 사용자({user})가 docker를 실행할 권한이 없습니다. 서버에서 `sudo usermod -aG docker {user}`로 docker 그룹에 추가한 뒤 다시 로그인하거나, 설정 → 서버의 Docker 명령을 `sudo -n docker`로 바꿔 주세요."));
    }
    if has("could not resolve") || has("connection refused") || has("timed out") || has("no route to host") || has("network is unreachable") || (has("connection closed by") && has(" port ")) {
        return Some("SSH로 서버에 연결하지 못했습니다. 주소와 SSH 포트를 확인해 주세요.".to_string());
    }
    if has("cannot connect to the docker daemon") { return Some("서버의 Docker 엔진에 연결하지 못했습니다. Docker가 실행 중인지 확인해 주세요.".to_string()); }
    if has("command not found") || exit_code == Some(127) { return Some("서버에서 docker 명령을 찾지 못했습니다. 설정 → 서버의 Docker 명령을 확인해 주세요.".to_string()); }
    None
}

/// 스트림을 `limit` 바이트까지만 읽습니다. 한도를 넘는 출력이 더 있었다면 둘째 값이 true입니다.
fn read_limited(stream: Option<impl Read>, limit: u64) -> (String, bool) {
    let mut bytes = Vec::new();
    if let Some(stream) = stream { let _ = stream.take(limit + 1).read_to_end(&mut bytes); }
    let truncated = bytes.len() as u64 > limit;
    bytes.truncate(limit as usize);
    (String::from_utf8_lossy(&bytes).to_string(), truncated)
}

/// ssh를 실행하고 (종료 코드, 표준 출력, 오류 출력)을 돌려줍니다. 시간 안에 끝나지 않으면 프로세스를 끝내고 오류를 돌려줍니다.
pub(crate) fn run(program: &str, args: &[String], limit: Duration) -> Result<(Option<i32>, String, String), String> {
    let mut child = Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|_| "ssh를 실행하지 못했습니다.".to_string())?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let output = thread::spawn(move || read_limited(stdout, MAX_OUTPUT));
    let errors = thread::spawn(move || read_limited(stderr, MAX_ERROR));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("서버가 제때 응답하지 않았습니다. 주소와 SSH 포트를 확인해 주세요.".to_string());
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(_) => return Err("ssh를 기다리지 못했습니다.".to_string()),
        }
    };
    let (stdout, too_big) = output.join().unwrap_or_default();
    if too_big { return Err("서버가 보낸 목록이 너무 커서 읽지 못했습니다.".to_string()); }
    let (stderr, _) = errors.join().unwrap_or_default();
    Ok((status.code(), stdout, stderr))
}

/// 서버에 SSH로 접속해 컨테이너별 포트를 읽어 옵니다.
pub fn fetch(target: &ssh::SshTarget, program: &str, limit: Duration) -> Result<Vec<ContainerPorts>, String> {
    let (code, stdout, stderr) = run(program, &ssh::ports_args(target), limit)?;
    classify(code, &stderr, &target.user)?;
    Ok(parse_listing(&stdout))
}

/// 에이전트가 포트를 보내지 않는 서버의 컨테이너 포트를 SSH(`docker ps`)로 가져옵니다. 접속 대상은 저장된 설정에서 읽습니다.
#[tauri::command(async)]
pub fn docker_ports_via_ssh(app: AppHandle, server_id: String) -> Result<Vec<ContainerPorts>, String> {
    let config = read_config(&app)?;
    let profile = config.servers.iter().find(|server| server.id == server_id).ok_or_else(|| "서버를 찾지 못했습니다.".to_string())?;
    let target = ssh::target_for(profile)?;
    fetch(&target, ssh::SSH_PROGRAM, TIME_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mapping(host_ip: &str, host_port: u16, container_port: u16, protocol: &str) -> PortMapping {
        PortMapping { host_ip: host_ip.to_string(), host_port, container_port, protocol: protocol.to_string() }
    }

    #[test]
    fn ipv4_and_ipv6_wildcards_are_merged_into_one_mapping() {
        for text in ["0.0.0.0:8080->80/tcp, :::8080->80/tcp", "0.0.0.0:8080->80/tcp, [::]:8080->80/tcp", ":::8080->80/tcp, 0.0.0.0:8080->80/tcp"] {
            assert_eq!(parse_ports(text), [mapping("0.0.0.0", 8080, 80, "tcp")], "{text}");
        }
        assert_eq!(parse_ports("[::]:8080->80/tcp"), [mapping("::", 8080, 80, "tcp")], "IPv6로만 게시했다면 그대로 둡니다");
        assert_eq!(parse_ports(":::8080->80/tcp"), [mapping("::", 8080, 80, "tcp")]);
    }

    #[test]
    fn specific_bind_addresses_stay_separate() {
        assert_eq!(
            parse_ports("127.0.0.1:5432->5432/tcp, 192.168.0.5:5432->5432/tcp"),
            [mapping("127.0.0.1", 5432, 5432, "tcp"), mapping("192.168.0.5", 5432, 5432, "tcp")]
        );
        assert_eq!(parse_ports("[::1]:8081->80/tcp"), [mapping("::1", 8081, 80, "tcp")]);
    }

    #[test]
    fn published_ports_come_first_sorted_then_exposed_ones() {
        let ports = parse_ports("67/udp, 0.0.0.0:8080->80/tcp, 0.0.0.0:53->53/udp, 0.0.0.0:53->53/tcp, 443/tcp");
        assert_eq!(ports, [
            mapping("0.0.0.0", 53, 53, "tcp"), mapping("0.0.0.0", 53, 53, "udp"), mapping("0.0.0.0", 8080, 80, "tcp"),
            mapping("", 0, 67, "udp"), mapping("", 0, 443, "tcp"),
        ]);
    }

    #[test]
    fn port_ranges_are_expanded_when_both_sides_match() {
        assert_eq!(parse_ports("0.0.0.0:7000-7002->9000-9002/tcp"), [mapping("0.0.0.0", 7000, 9000, "tcp"), mapping("0.0.0.0", 7001, 9001, "tcp"), mapping("0.0.0.0", 7002, 9002, "tcp")]);
        assert_eq!(parse_ports("80-82/tcp"), [mapping("", 0, 80, "tcp"), mapping("", 0, 81, "tcp"), mapping("", 0, 82, "tcp")]);
        assert!(parse_ports("0.0.0.0:7000-7002->9000-9005/tcp").is_empty(), "양쪽 범위 길이가 다르면 건너뜁니다");
        assert!(parse_ports("0.0.0.0:1-60000->1-60000/tcp").is_empty(), "너무 큰 범위는 펼치지 않습니다");
    }

    #[test]
    fn malformed_items_are_ignored_without_hiding_the_good_ones() {
        assert!(parse_ports("").is_empty());
        assert!(parse_ports("abc, ->, 0.0.0.0:99999->80/tcp, 80/xyz, 0.0.0.0:80->0/tcp, not-an-ip:80->80/tcp, 0.0.0.0->80/tcp").is_empty());
        assert_eq!(parse_ports("garbage, 0.0.0.0:80->80/tcp"), [mapping("0.0.0.0", 80, 80, "tcp")]);
        assert_eq!(parse_ports("0.0.0.0:80->80/TCP"), [mapping("0.0.0.0", 80, 80, "tcp")], "프로토콜은 소문자로 맞춥니다");
        assert_eq!(parse_ports("8080"), [mapping("", 0, 8080, "tcp")], "프로토콜이 없으면 tcp");
    }

    #[test]
    fn listing_is_parsed_per_container_and_bad_lines_are_skipped() {
        let id_a = "a".repeat(64);
        let id_b = "0123456789ab";
        let output = format!("{id_a}|bridge|0.0.0.0:8080->80/tcp, :::8080->80/tcp\n{id_b}|host|\nnot-hex!|bridge|80/tcp\nshort|bridge|80/tcp\n\n{id_a}|proj_default, other|\nonly-two-columns|x\n");
        let rows = parse_listing(&output);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0], ContainerPorts { id: id_a.clone(), network_mode: Some("bridge".into()), ports: vec![mapping("0.0.0.0", 8080, 80, "tcp")] });
        assert_eq!(rows[1], ContainerPorts { id: id_b.into(), network_mode: Some("host".into()), ports: vec![] });
        assert_eq!(rows[2].network_mode.as_deref(), Some("proj_default, other"));
    }

    #[test]
    fn listing_is_bounded() {
        let many: String = (0..1500).map(|index| format!("{index:012x}|bridge|80/tcp\n")).collect();
        assert_eq!(parse_listing(&many).len(), MAX_LINES);
        let long = format!("{}|bridge|{}\n", "a".repeat(12), "x".repeat(MAX_LINE + 1));
        assert!(parse_listing(&long).is_empty());
    }

    #[test]
    fn errors_come_with_what_to_do_next() {
        let message = |code: Option<i32>, text: &str| classify(code, text, "host").unwrap_err();
        assert!(classify(Some(0), "", "host").is_ok());
        assert!(message(Some(255), "Host key verification failed.").contains("호스트 키가 아직 등록되지 않았습니다"));
        assert!(message(Some(255), "WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!").contains("바뀌었습니다"));
        assert!(message(Some(255), "host@192.168.0.10: Permission denied (publickey,password).").contains("SSH 인증에 실패"));
        assert!(message(Some(255), "ssh: connect to host g10 port 22: Connection refused").contains("연결하지 못했습니다"));
        assert!(message(Some(1), "permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock").contains("usermod -aG docker host"));
        assert!(message(Some(1), "sudo: a password is required").contains("sudo -n docker"));
        assert!(message(Some(127), "bash: docker: command not found").contains("docker 명령을 찾지 못했습니다"));
        assert!(message(Some(1), "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?").contains("Docker가 실행 중인지"));
        assert!(message(Some(2), "\nsomething odd\nmore").contains("코드 2") && message(Some(2), "something odd").contains("something odd"));
        assert!(message(None, "").contains("중단"));
    }

    #[test]
    fn a_slow_server_times_out_and_the_process_is_killed() {
        let started = Instant::now();
        let error = run("/bin/sleep", &["30".to_string()], Duration::from_millis(300)).unwrap_err();
        assert!(error.contains("제때 응답하지"));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn output_beyond_the_limit_is_refused_instead_of_cut_off() {
        let started = Instant::now();
        let error = run("/bin/sh", &["-c".to_string(), "yes aaaaaaaaaaaa | head -c 3000000".to_string()], Duration::from_secs(10)).unwrap_err();
        assert!(error.contains("너무 커서"), "{error}");
        assert!(started.elapsed() < Duration::from_secs(5));
        // 한도 안의 출력은 그대로 돌려줍니다.
        let (code, stdout, _) = run("/bin/sh", &["-c".to_string(), "printf 'ok\\n'".to_string()], Duration::from_secs(10)).unwrap();
        assert_eq!((code, stdout.as_str()), (Some(0), "ok\n"));
    }

    #[test]
    fn fetch_runs_the_program_and_parses_what_it_prints() {
        let directory = std::env::temp_dir().join(format!("hsm-ports-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let program = directory.join("fake-ssh");
        // 가짜 ssh: 인자를 확인해 `docker ps` 결과를 흉내 냅니다.
        std::fs::write(&program, "#!/bin/sh\nfor last; do :; done\ncase \"$last\" in *\"docker ps -a --no-trunc --format\"*) printf '%s\\n' 'aaaaaaaaaaaa|bridge|0.0.0.0:8080->80/tcp, :::8080->80/tcp' 'bbbbbbbbbbbb|host|';; *) echo \"unexpected: $last\" >&2; exit 9;; esac\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let target = ssh::SshTarget { host: "192.168.0.10".into(), port: 22, user: "host".into(), docker_command: "docker".into() };
        let rows = fetch(&target, program.to_str().unwrap(), Duration::from_secs(10)).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].ports, [mapping("0.0.0.0", 8080, 80, "tcp")]);
        assert_eq!(rows[1].network_mode.as_deref(), Some("host"));
        let _ = std::fs::remove_dir_all(&directory);
    }
}
