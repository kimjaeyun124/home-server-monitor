//! Tunnel용 읽기 전용 클라이언트와 Proxmox 게스트의 공통 형식.
#[path = "proxmox_client.rs"]
pub mod management;
use crate::lab::Result;
use serde::Deserialize;
use serde_json::Value;
use std::{net::IpAddr, time::Duration};
use ureq::{
    http::HeaderValue,
    tls::{RootCerts, TlsConfig, TlsProvider},
};
use url::Url;

pub struct ReadOnly {
    origin: String,
    auth: HeaderValue,
    agent: ureq::Agent,
}
#[derive(Clone, Deserialize, PartialEq)]
pub struct Guest {
    #[serde(rename = "type")]
    pub kind: String,
    pub node: String,
    pub vmid: u32,
    #[serde(default)]
    pub name: String,
    pub status: String,
    #[serde(default)]
    template: u8,
}
impl Guest {
    pub fn label(&self) -> String {
        format!(
            "{}  {}  ·  {}  /  {}",
            if self.kind == "qemu" { "VM" } else { "LXC" },
            self.vmid,
            self.node,
            self.name
        )
    }
}
const INVALID: &str = "Proxmox의 응답 형식을 확인할 수 없습니다.";
fn valid_label(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        && s != "."
        && s != ".."
}
impl ReadOnly {
    pub fn new(address: &str, identifier: &str, secret: &str) -> Result<Self> {
        let bad = "신뢰할 수 있는 Proxmox HTTPS 주소와 포트만 입력하세요.";
        let url = Url::parse(address).map_err(|_| bad)?;
        if url.scheme() != "https"
            || !url.has_host()
            || url.path() != "/"
            || url.port() == Some(0)
            || address.contains(['\\', '@', '?', '#'])
            || address.chars().any(char::is_whitespace)
        {
            return Err(bad);
        }
        let invalid = "토큰 ID(user@realm!name)와 비밀 값을 확인하세요.";
        let (user, tok) = identifier.split_once('!').ok_or(invalid)?;
        let (login, realm) = user.split_once('@').ok_or(invalid)?;
        if ![login, realm, tok].iter().all(|v| valid_label(v))
            || !crate::cloudflare::tunnel::uuid(secret)
        {
            return Err(invalid);
        }
        let mut auth = HeaderValue::from_str(&format!("PVEAPIToken={identifier}={secret}"))
            .map_err(|_| invalid)?;
        auth.set_sensitive(true);
        let agent = ureq::Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .proxy(None)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(12)))
            .build()
            .into();
        Ok(Self {
            origin: url.origin().ascii_serialization(),
            auth,
            agent,
        })
    }
    fn get(&self, path: &str) -> Result<Value> {
        let bytes = self
            .agent
            .get(format!("{}/api2/json/{path}", self.origin))
            .header("Authorization", self.auth.clone())
            .call()
            .map_err(|_| "Proxmox 연결, 인증서, 조회 권한 및 게스트 에이전트를 확인하세요.")?
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_vec()
            .map_err(|_| INVALID)?;
        let mut data: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        data.get_mut("data").map(Value::take).ok_or(INVALID)
    }
    pub fn guests(&self) -> Result<Vec<Guest>> {
        let mut list: Vec<Guest> =
            serde_json::from_value(self.get("cluster/resources?type=vm")?).map_err(|_| INVALID)?;
        list.retain(|g| {
            g.template == 0
                && g.vmid > 0
                && matches!(g.kind.as_str(), "qemu" | "lxc")
                && valid_label(&g.node)
        });
        list.sort_by_key(|g| g.vmid);
        Ok(list)
    }
    pub fn addresses(&self, g: &Guest) -> Result<Vec<IpAddr>> {
        if g.status != "running" || !self.guests()?.contains(g) {
            return Err("게스트 상태가 변경됐습니다. 다시 조회하세요.");
        }
        let endpoint = if g.kind == "lxc" {
            "interfaces"
        } else {
            "agent/network-get-interfaces"
        };
        let info = self.get(&format!(
            "nodes/{}/{}/{}/{}",
            g.node, g.kind, g.vmid, endpoint
        ))?;
        addresses(if g.kind == "qemu" {
            &info["result"]
        } else {
            &info
        })
    }
}
fn addresses(rows: &Value) -> Result<Vec<IpAddr>> {
    let mut list = vec![];
    for row in rows.as_array().ok_or(INVALID)? {
        let agent = row["ip-addresses"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| &a["ip-address"]);
        for val in agent.chain([&row["inet"], &row["inet6"]]) {
            let Some(ip) = val
                .as_str()
                .and_then(|s| s.split('/').next())
                .and_then(|s| s.parse::<IpAddr>().ok())
            else {
                continue;
            };
            if !ip.is_loopback()
                && !ip.is_unspecified()
                && !ip.is_multicast()
                && !match ip {
                    IpAddr::V4(v) => v.is_link_local() || v.is_broadcast(),
                    IpAddr::V6(v) => v.is_unicast_link_local(),
                }
                && !list.contains(&ip)
            {
                list.push(ip)
            }
        }
    }
    if list.is_empty() {
        return Err(
            "게스트에서 연결 가능한 IP를 찾지 못했습니다. 에이전트 또는 네트워크 설정을 확인하세요.",
        );
    }
    list.sort();
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    const SECRET: &str = "acde070d-8c4c-4f0d-9c18-90ce0f12ff11";
    #[test]
    fn pve_cannot_send_credentials_to_plaintext_or_userinfo() {
        for address in [
            "http://node:8006",
            "https://name@node:8006",
            "https://node:8006/path",
            "https://node:8006/?x=y",
        ] {
            assert!(ReadOnly::new(address, "test@pve!read", SECRET).is_err());
        }
        assert!(ReadOnly::new("https://node:8006", "test@pve!bad\nid", SECRET).is_err());
    }
    #[test]
    fn read_only_inventory_rechecks_nodes_and_filters_link_local_addresses() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut api = ReadOnly::new("https://example.test:8006", "test@pve!read", SECRET).unwrap();
        api.origin = format!("http://{}", listener.local_addr().unwrap());
        let inventory = json!([
            {"type":"qemu","node":"pve","vmid":101,"name":"web","status":"running"},
            {"type":"lxc","node":"pve","vmid":102,"status":"running"},
            {"type":"qemu","node":"pve","vmid":103,"template":1,"status":"stopped"}
        ]);
        let worker = thread::spawn(move || {
            let cluster = "/cluster/resources?type=vm";
            for (path, data) in [
                (cluster, inventory.clone()),
                (cluster, inventory.clone()),
                (
                    "/nodes/pve/qemu/101/agent/network-get-interfaces",
                    json!({"result":[{"ip-addresses":[{"ip-address":"127.0.0.1"},{"ip-address":"10.0.0.3"}]}]}),
                ),
                (cluster, inventory),
                (
                    "/nodes/pve/lxc/102/interfaces",
                    json!([{"inet":"192.168.10.2/24","inet6":"fe80::1/64"}]),
                ),
                (cluster, json!([])),
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut req = Vec::new();
                while !req.ends_with(b"\r\n\r\n") {
                    let mut buf = [0; 2048];
                    let count = socket.read(&mut buf).unwrap();
                    assert!(count > 0);
                    req.extend_from_slice(&buf[..count]);
                }
                let request = String::from_utf8(req).unwrap();
                assert!(request.starts_with(&format!("GET /api2/json{path} ")));
                assert!(request.contains("PVEAPIToken=test@pve!read="));
                let body = json!({"data":data}).to_string();
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let rows = api.guests().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(api.addresses(&rows[0]).unwrap()[0].to_string(), "10.0.0.3");
        assert_eq!(
            api.addresses(&rows[1]).unwrap()[0].to_string(),
            "192.168.10.2"
        );
        assert!(api.addresses(&rows[0]).is_err());
        worker.join().unwrap();
    }
}
