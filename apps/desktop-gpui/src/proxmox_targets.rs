//! Tunnel의 원본 서비스 선택 전용. 토큰은 DNS 창의 세션에 귀속되며 GET만 사용한다.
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
