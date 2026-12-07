//! Docker 컨테이너가 게시한 웹 포트를 브라우저로 여는 링크.
//!
//! - 링크 주소는 **Tailscale 주소가 기본**입니다. 우선순위: 서버별 설정(`linkHost`) → 에이전트 주소가 Tailscale 주소이면 그 주소 →
//!   SSH 호스트가 Tailscale 주소이면 그 주소 → 에이전트 주소. 프런트엔드(`src/lib/links.ts`의 `resolveLinkHost`)도 같은 규칙으로 화면에 보여 줍니다.
//! - 브라우저는 `/usr/bin/open <URL>`로 엽니다(셸을 거치지 않음). 화면이 넘기는 것은 서버 ID · 포트 · http/https와, 특정 IP에 게시된 포트일 때의 그 IP뿐이고,
//!   URL은 여기서 저장된 설정으로 만들어 다시 검증합니다. http · https 외의 주소나 `localhost`류 바인드 주소는 열지 않습니다.

use std::{
    net::IpAddr,
    process::{Command, Stdio},
};

use serde::Serialize;
use tauri::AppHandle;
use url::Url;

use crate::{read_config, ssh, ServerProfile};

pub const OPEN_PROGRAM: &str = "/usr/bin/open";

/// 링크 주소를 어디서 골랐는지
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// 서버별 설정의 ‘링크 주소’
    Setting,
    /// 에이전트 주소(서버 주소)가 Tailscale 주소
    AgentAddress,
    /// SSH 호스트가 Tailscale 주소
    SshHost,
    /// Tailscale 주소를 찾지 못해 에이전트 주소를 그대로 씀
    ServerAddress,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkHost {
    pub host: String,
    pub source: Source,
    pub tailscale: bool,
}

/// `*.ts.net`(MagicDNS) · 100.64.0.0/10(CGNAT, Tailscale IPv4) · fd7a:115c:a1e0::/48(Tailscale IPv6)
pub fn is_tailscale_host(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']').trim_end_matches('.').to_ascii_lowercase();
    if host.ends_with(".ts.net") { return true; }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => { let octets = ip.octets(); octets[0] == 100 && (64..=127).contains(&octets[1]) }
        Ok(IpAddr::V6(ip)) => { let segments = ip.segments(); segments[0] == 0xfd7a && segments[1] == 0x115c && segments[2] == 0xa1e0 }
        Err(_) => false,
    }
}

/// 호스트 이름이나 IP 주소만(스킴 · 포트 · 경로 없이, IPv6 zone 없이)
pub fn valid_link_host(host: &str) -> bool {
    ssh::valid_host(host) && !host.contains('%')
}

/// 설정 저장 시 ‘링크 주소’가 올바른지 확인합니다(비어 있으면 자동으로 보고 통과).
pub fn validate_profile_fields(profile: &ServerProfile) -> Result<(), String> {
    if let Some(host) = ssh::text(profile, "linkHost") && !valid_link_host(host) {
        return Err("링크 주소는 호스트 이름이나 IP 주소여야 합니다(http://, 포트, 경로 없이).".to_string());
    }
    Ok(())
}

/// 이 서버의 컨테이너 링크가 향할 주소를 정합니다.
pub fn resolve(profile: &ServerProfile) -> Result<LinkHost, String> {
    let candidate = |host: &str, source: Source| LinkHost { host: host.to_string(), source, tailscale: is_tailscale_host(host) };
    if let Some(host) = ssh::text(profile, "linkHost") {
        if !valid_link_host(host) { return Err("링크 주소는 호스트 이름이나 IP 주소여야 합니다(http://, 포트, 경로 없이).".to_string()); }
        return Ok(candidate(host, Source::Setting));
    }
    let agent = ssh::agent_host(profile);
    if let Some(host) = agent.as_deref().filter(|host| is_tailscale_host(host) && valid_link_host(host)) { return Ok(candidate(host, Source::AgentAddress)); }
    if let Some(host) = ssh::text(profile, "sshHost").filter(|host| is_tailscale_host(host) && valid_link_host(host)) { return Ok(candidate(host, Source::SshHost)); }
    let host = agent.ok_or_else(|| "서버 주소에서 호스트를 찾지 못했습니다.".to_string())?;
    if !valid_link_host(&host) { return Err("서버 주소의 호스트로 링크를 만들 수 없습니다. 설정 → 서버에서 링크 주소를 입력해 주세요.".to_string()); }
    Ok(candidate(&host, Source::ServerAddress))
}

/// 특정 IP에 게시된 포트의 그 IP. 이 Mac에서 열 수 없는 주소(loopback · 미지정 · 멀티캐스트 · 링크 로컬)는 거절합니다.
fn parse_bind_ip(text: &str) -> Result<IpAddr, String> {
    let ip: IpAddr = text.parse().map_err(|_| "포트가 열려 있는 주소 형식이 올바르지 않습니다.".to_string())?;
    let link_local = match ip { IpAddr::V4(v4) => v4.is_link_local(), IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80 };
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || link_local {
        return Err("이 주소로는 링크를 열 수 없습니다.".to_string());
    }
    Ok(ip)
}

/// `scheme://host[:port]/` — 기본 포트(http 80 · https 443)는 생략하고 IPv6는 대괄호로 감쌉니다.
pub fn build_url(scheme: &str, host: &str, port: u16) -> Result<String, String> {
    if !matches!(scheme, "http" | "https") { return Err("링크는 http 또는 https만 열 수 있습니다.".to_string()); }
    if port == 0 { return Err("포트는 1–65535 사이여야 합니다.".to_string()); }
    if !valid_link_host(host) { return Err("링크 주소 형식이 올바르지 않습니다.".to_string()); }
    let invalid = || "링크 주소 형식이 올바르지 않습니다.".to_string();
    let mut url = Url::parse(&format!("{scheme}://placeholder/")).map_err(|_| invalid())?;
    match host.parse::<IpAddr>() {
        Ok(ip) => url.set_ip_host(ip).map_err(|_| invalid())?,
        Err(_) => url.set_host(Some(host)).map_err(|_| invalid())?,
    }
    url.set_port(Some(port)).map_err(|_| invalid())?;
    Ok(url.to_string())
}

/// 열 URL을 만듭니다. `bind_ip`가 있으면(그 IP에만 게시된 포트) 그 IP로, 없으면 링크 주소 설정으로 엽니다.
pub fn link_url(profile: &ServerProfile, scheme: &str, port: u16, bind_ip: Option<&str>) -> Result<String, String> {
    let host = match bind_ip.map(str::trim).filter(|ip| !ip.is_empty()) {
        Some(ip) => parse_bind_ip(ip)?.to_string(),
        None => resolve(profile)?.host,
    };
    build_url(scheme, &host, port)
}

/// `open <URL>`을 실행합니다(셸 없음). 기본 브라우저가 열립니다.
fn run_open(program: &str, url: &str) -> Result<(), String> {
    let status = Command::new(program).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status()
        .map_err(|_| "브라우저를 열지 못했습니다.".to_string())?;
    if status.success() { Ok(()) } else { Err("브라우저를 열지 못했습니다. 기본 브라우저 설정을 확인해 주세요.".to_string()) }
}

/// 컨테이너가 게시한 웹 포트를 기본 브라우저로 엽니다. 연 URL을 돌려줍니다.
#[tauri::command(async)]
pub fn open_container_link(app: AppHandle, server_id: String, port: u16, scheme: String, bind_ip: Option<String>) -> Result<String, String> {
    let config = read_config(&app)?;
    let profile = config.servers.iter().find(|server| server.id == server_id).ok_or_else(|| "서버를 찾지 못했습니다.".to_string())?;
    let url = link_url(profile, &scheme, port, bind_ip.as_deref())?;
    run_open(OPEN_PROGRAM, &url)?;
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Map, Value};
    use std::os::unix::fs::PermissionsExt;

    fn profile(base_url: &str, extra: Value) -> ServerProfile {
        let Value::Object(extra) = extra else { panic!("객체여야 합니다") };
        ServerProfile { id: "g10".into(), name: "G10".into(), base_url: base_url.into(), token_stored: true, extra: Map::from_iter(extra) }
    }

    #[test]
    fn tailscale_addresses_are_recognised() {
        for yes in ["g10-server.tail6e93fa.ts.net", "G10.TAIL1.TS.NET.", "100.64.0.1", "100.104.247.18", "100.127.255.254", "fd7a:115c:a1e0::1", "fd7a:115c:a1e0:ab12:4843:cd96:624e:6e1c", "[fd7a:115c:a1e0::1]"] {
            assert!(is_tailscale_host(yes), "{yes}");
        }
        for no in ["192.168.0.10", "100.63.255.255", "100.128.0.1", "10.0.0.5", "g10.local", "nas", "ts.net", "example.ts.net.evil.com", "fd7a:115c:a1e1::1", "fd00::1", "localhost", ""] {
            assert!(!is_tailscale_host(no), "{no}");
        }
    }

    #[test]
    fn tailscale_is_the_default_link_host() {
        // 사용자의 실제 구성: 서버 주소가 MagicDNS 이름, SSH 호스트가 Tailscale IP
        let real = profile("https://g10-server.tail6e93fa.ts.net", json!({ "sshHost": "100.104.247.18", "sshUser": "host" }));
        assert_eq!(resolve(&real).unwrap(), LinkHost { host: "g10-server.tail6e93fa.ts.net".into(), source: Source::AgentAddress, tailscale: true });
        // 서버 주소가 LAN이어도 SSH 호스트가 Tailscale이면 그쪽을 씁니다.
        let lan_with_ssh = profile("http://192.168.0.10:8787", json!({ "sshHost": "100.104.247.18" }));
        assert_eq!(resolve(&lan_with_ssh).unwrap(), LinkHost { host: "100.104.247.18".into(), source: Source::SshHost, tailscale: true });
        // Tailscale 주소를 알 수 없으면 서버 주소를 그대로(Tailscale 아님으로 표시)
        let lan = profile("http://192.168.0.10:8787", json!({}));
        assert_eq!(resolve(&lan).unwrap(), LinkHost { host: "192.168.0.10".into(), source: Source::ServerAddress, tailscale: false });
        let lan_ssh_host = profile("http://192.168.0.10:8787", json!({ "sshHost": "nas.local" }));
        assert_eq!(resolve(&lan_ssh_host).unwrap().host, "192.168.0.10");
        // 설정값이 항상 우선
        let explicit = profile("https://g10-server.tail6e93fa.ts.net", json!({ "linkHost": " nas.local ", "sshHost": "100.104.247.18" }));
        assert_eq!(resolve(&explicit).unwrap(), LinkHost { host: "nas.local".into(), source: Source::Setting, tailscale: false });
        let explicit_ts = profile("http://192.168.0.10:8787", json!({ "linkHost": "100.64.0.9" }));
        assert_eq!(resolve(&explicit_ts).unwrap(), LinkHost { host: "100.64.0.9".into(), source: Source::Setting, tailscale: true });
        // 빈 문자열은 설정 안 함
        assert_eq!(resolve(&profile("https://g10.ts.net", json!({ "linkHost": "  " }))).unwrap().source, Source::AgentAddress);
        // IPv6 · CGNAT 바깥 100.x
        assert_eq!(resolve(&profile("http://[fd7a:115c:a1e0::1]:8787", json!({}))).unwrap(), LinkHost { host: "fd7a:115c:a1e0::1".into(), source: Source::AgentAddress, tailscale: true });
        assert!(!resolve(&profile("http://100.128.0.1:8787", json!({}))).unwrap().tailscale);
        // 에이전트 주소의 대소문자는 URL 해석이 소문자로 맞춥니다.
        assert_eq!(resolve(&profile("https://G10.TAIL1.TS.NET", json!({}))).unwrap().host, "g10.tail1.ts.net");
    }

    #[test]
    fn link_host_setting_is_validated() {
        for bad in ["http://nas", "nas:8080", "nas/path", "nas host", "-oProxy", "a@b", "fe80::1%en0", "nas?x=1"] {
            let p = profile("http://192.168.0.10:8787", json!({ "linkHost": bad }));
            assert!(validate_profile_fields(&p).is_err(), "{bad}");
            assert!(resolve(&p).is_err(), "{bad}");
        }
        for good in ["nas", "nas.local", "g10-server.tail6e93fa.ts.net", "100.104.247.18", "fd7a:115c:a1e0::1", "192.168.0.10"] {
            assert!(validate_profile_fields(&profile("http://192.168.0.10:8787", json!({ "linkHost": good }))).is_ok(), "{good}");
        }
        assert!(validate_profile_fields(&profile("http://192.168.0.10:8787", json!({}))).is_ok());
        assert!(validate_profile_fields(&profile("http://192.168.0.10:8787", json!({ "linkHost": "" }))).is_ok());
    }

    #[test]
    fn urls_are_built_from_validated_parts() {
        assert_eq!(build_url("http", "g10-server.tail6e93fa.ts.net", 8081).unwrap(), "http://g10-server.tail6e93fa.ts.net:8081/");
        assert_eq!(build_url("http", "g10.ts.net", 80).unwrap(), "http://g10.ts.net/", "기본 포트는 생략");
        assert_eq!(build_url("https", "g10.ts.net", 443).unwrap(), "https://g10.ts.net/");
        assert_eq!(build_url("https", "g10.ts.net", 80).unwrap(), "https://g10.ts.net:80/");
        assert_eq!(build_url("http", "100.104.247.18", 9000).unwrap(), "http://100.104.247.18:9000/");
        assert_eq!(build_url("http", "fd7a:115c:a1e0::1", 8080).unwrap(), "http://[fd7a:115c:a1e0::1]:8080/");
        assert_eq!(build_url("http", "G10.TS.NET", 8080).unwrap(), "http://g10.ts.net:8080/");
        for scheme in ["ftp", "file", "javascript", "", "HTTP", "http://", "ssh"] {
            assert!(build_url(scheme, "g10.ts.net", 80).is_err(), "{scheme}");
        }
        assert!(build_url("http", "g10.ts.net", 0).is_err());
        for host in ["", "a b", "a/b", "a@b", "a#b", "a?b", "evil.com/x", "a:80", "-x", "fe80::1%en0", "http://x"] {
            assert!(build_url("http", host, 80).is_err(), "{host}");
        }
    }

    #[test]
    fn bind_addresses_must_be_reachable_unicast_ips() {
        let p = profile("https://g10-server.tail6e93fa.ts.net", json!({}));
        assert_eq!(link_url(&p, "http", 8080, Some("100.104.247.18")).unwrap(), "http://100.104.247.18:8080/");
        assert_eq!(link_url(&p, "http", 8080, Some("192.168.0.5")).unwrap(), "http://192.168.0.5:8080/");
        assert_eq!(link_url(&p, "http", 8080, Some("fd7a:115c:a1e0::5")).unwrap(), "http://[fd7a:115c:a1e0::5]:8080/");
        assert_eq!(link_url(&p, "http", 8080, None).unwrap(), "http://g10-server.tail6e93fa.ts.net:8080/");
        assert_eq!(link_url(&p, "http", 8080, Some("")).unwrap(), "http://g10-server.tail6e93fa.ts.net:8080/", "빈 값은 없는 것으로");
        for bad in ["127.0.0.1", "127.1.2.3", "0.0.0.0", "::", "::1", "224.0.0.1", "169.254.1.1", "fe80::1", "evil.com", "100.64.0.1/8", "1.2.3", "1.2.3.4:80"] {
            assert!(link_url(&p, "http", 8080, Some(bad)).is_err(), "{bad}");
        }
        assert!(link_url(&p, "ftp", 8080, None).is_err());
        assert!(link_url(&p, "http", 0, None).is_err());
    }

    #[test]
    fn the_url_is_handed_to_open_as_one_argument_without_a_shell() {
        let directory = std::env::temp_dir().join(format!("hsm-links-test-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let record = directory.join("args.txt");
        let program = directory.join("fake-open");
        std::fs::write(&program, format!("#!/bin/sh\nprintf '%s\\n' \"$#\" \"$1\" > '{}'\n", record.display())).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let url = build_url("http", "g10-server.tail6e93fa.ts.net", 8081).unwrap();
        run_open(program.to_str().unwrap(), &url).unwrap();
        assert_eq!(std::fs::read_to_string(&record).unwrap(), "1\nhttp://g10-server.tail6e93fa.ts.net:8081/\n");
        // 실패하면 안내 문구
        let failing = directory.join("failing-open");
        std::fs::write(&failing, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&failing, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(run_open(failing.to_str().unwrap(), &url).unwrap_err().contains("브라우저를 열지 못했습니다"));
        assert!(run_open("/nonexistent/open", &url).is_err());
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// 수동 확인용: 실제 `/usr/bin/open`이 기본 브라우저로 이 앱이 만든 URL을 여는지, 이 Mac의 임시 로컬 서버에 요청이 도착하는지 봅니다.
    /// 브라우저 탭이 백그라운드로 하나 열립니다(`open -g`). `cargo test real_open -- --ignored --nocapture`
    #[test]
    #[ignore = "실제 기본 브라우저를 엽니다"]
    fn real_open_reaches_a_local_server_through_the_default_browser() {
        use std::io::{ErrorKind, Read, Write};
        use std::time::{Duration, Instant};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let directory = std::env::temp_dir().join(format!("hsm-links-real-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let wrapper = directory.join("open-in-background");
        std::fs::write(&wrapper, "#!/bin/sh\nexec /usr/bin/open -g \"$1\"\n").unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let url = build_url("http", "127.0.0.1", port).unwrap();
        println!("열 URL: {url}");
        run_open(wrapper.to_str().unwrap(), &url).unwrap();
        let deadline = Instant::now() + Duration::from_secs(25);
        let request = loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream.set_nonblocking(false).unwrap();
                    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                    let mut buffer = [0u8; 8192];
                    let length = stream.read(&mut buffer).unwrap_or(0);
                    // 브라우저가 미리 연결만 해 두는 소켓은 건너뜁니다.
                    if length == 0 { continue; }
                    let request = String::from_utf8_lossy(&buffer[..length]).to_string();
                    let body = "<!doctype html><meta charset=utf-8><title>Home Server Monitor</title><p>링크 열기 시험: 정상</p>";
                    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body);
                    break request;
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "25초 안에 브라우저가 {url}에 접속하지 않았습니다");
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => panic!("{error}"),
            }
        };
        let user_agent = request.lines().find(|line| line.to_ascii_lowercase().starts_with("user-agent:")).unwrap_or("(User-Agent 없음)");
        println!("도착한 요청: {} / {}", request.lines().next().unwrap_or(""), user_agent);
        assert!(request.starts_with("GET / HTTP/1.1"), "{request}");
        assert!(request.contains(&format!("Host: 127.0.0.1:{port}")), "{request}");
        let _ = std::fs::remove_dir_all(&directory);
    }
}
