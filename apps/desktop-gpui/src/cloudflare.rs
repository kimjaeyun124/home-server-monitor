//! Cloudflare DNS 및 Tunnel 클라이언트. G10 인증 정보와 사용자 지정 주소를 받지 않는다.
use crate::{dns::domain, lab::Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::time::Duration;
use ureq::{
    http::HeaderValue,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

#[path = "cloudflare_keychain.rs"]
pub mod keychain;
#[path = "tunnel.rs"]
pub mod tunnel;

const API: &str = "https://api.cloudflare.com/client/v4";
const PAGE_SIZE: u32 = 20;
const INVALID: &str = "Cloudflare 응답을 확인할 수 없습니다. 목록을 새로고침하세요.";
const UNCERTAIN: &str = "변경 결과가 불확실합니다. 다시 제출하기 전에 레코드 목록을 확인하세요.";
pub const TYPES: [&str; 5] = ["A", "AAAA", "CNAME", "TXT", "MX"];

#[derive(Clone, Deserialize)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub status: String,
    pub account: Option<Account>,
}

impl Zone {
    fn contains(&self, name: &str) -> bool {
        name == self.name
            || name
                .strip_suffix(&self.name)
                .is_some_and(|prefix| prefix.ends_with('.'))
    }
}

#[derive(Clone, Deserialize)]
pub struct Account {
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
pub struct Fields {
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub content: String,
    pub ttl: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxied: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<u16>,
}

#[derive(Clone, Deserialize, PartialEq)]
pub struct Record {
    pub id: String,
    pub modified_on: Option<String>,
    #[serde(flatten)]
    pub fields: Fields,
}

impl Record {
    pub fn editable(&self) -> bool {
        TYPES.contains(&self.fields.kind.as_str())
            && self.fields.content.len() <= 768
            && !self.fields.content.is_empty()
            && (self.fields.kind != "MX" || self.fields.priority.is_some())
    }
}

impl Fields {
    pub fn prepare(mut self, zone: &Zone) -> Result<Self> {
        let name = self.name.trim().to_ascii_lowercase();
        let host = name.strip_suffix('.').unwrap_or(&name);
        let suffix = format!(".{}", zone.name);
        self.name = if name == "@" || host == zone.name {
            zone.name.clone()
        } else if host.ends_with(&suffix) {
            host.to_owned()
        } else if name.ends_with('.') {
            return Err("다른 도메인의 전체 주소입니다. 선택한 도메인을 확인하세요.");
        } else {
            format!("{name}{suffix}")
        };
        if self.name.len() > 253 || !domain(self.name.strip_prefix("*.").unwrap_or(&self.name)) {
            return Err("이름에 @, 하위 도메인 또는 선택한 도메인의 전체 주소를 입력하세요.");
        }
        if self.kind != "TXT" {
            self.content = self.content.trim().to_owned();
        }
        let value = &self.content;
        match self.kind.as_str() {
            "A" if value.parse::<std::net::Ipv4Addr>().is_ok() => {}
            "AAAA" if value.parse::<std::net::Ipv6Addr>().is_ok() => {}
            "CNAME" | "MX"
                if domain(value.strip_suffix('.').unwrap_or(value))
                    && value.parse::<std::net::IpAddr>().is_err() =>
            {
                if self.kind == "MX" && self.priority.is_none() {
                    return Err("MX 우선순위는 0~65535 사이의 정수입니다.");
                }
            }
            "TXT" if !value.trim().is_empty() => {
                if value.starts_with('"') {
                    if value.len() < 2 || !value.ends_with('"') {
                        return Err("TXT 값의 닫는 따옴표를 확인하세요.");
                    }
                } else {
                    self.content =
                        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""));
                }
            }
            _ => return Err("레코드 유형과 값을 확인하세요. A는 IPv4, AAAA는 IPv6 주소입니다."),
        }
        if self.kind != "MX" {
            self.priority = None;
        }
        if matches!(self.kind.as_str(), "TXT" | "MX") {
            self.proxied = None;
        }
        if self.proxied == Some(true) {
            self.ttl = 1;
        }
        if self.ttl != 1 && !(60..=86400).contains(&self.ttl) {
            return Err("TTL은 자동(1) 또는 60~86400초로 입력하세요.");
        }
        Ok(self)
    }

    pub fn route(&self) -> String {
        let ttl = if self.ttl == 1 {
            "자동".into()
        } else {
            format!("{}초", self.ttl)
        };
        if self.proxied == Some(true) {
            "프록시 · TTL 자동".into()
        } else if let Some(priority) = self.priority {
            format!("우선순위 {priority} · TTL {ttl}")
        } else {
            format!("DNS 전용 · TTL {ttl}")
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "{}  {}\n{}\n{}",
            self.kind,
            self.name,
            self.content,
            self.route()
        )
    }
}

#[derive(Clone)]
pub struct Change {
    pub zone: Zone,
    pub before: Option<Record>,
    pub after: Option<Fields>,
}

impl Change {
    pub fn record_counts(&self, count: u32) -> Option<(u32, u32)> {
        match (&self.before, &self.after) {
            (None, Some(_)) => Some((count, count.checked_add(1)?)),
            (Some(_), None) => Some((count, count.checked_sub(1)?)),
            _ => None,
        }
    }

    pub fn verb(&self) -> &'static str {
        if self.before.is_none() {
            "추가"
        } else if self.after.is_none() {
            "삭제"
        } else {
            "편집"
        }
    }
}

#[derive(Deserialize)]
pub struct PageInfo {
    pub page: u32,
    pub total_pages: u32,
    pub total_count: u32,
}

impl PageInfo {
    pub fn apply_record_counts(&mut self, (before, after): (u32, u32)) {
        // 변경 직후 첫 조회에서 행보다 집계가 늦을 수 있다. 다른 변경까지 반영된 총계는 유지한다.
        if self.total_count == before || self.total_count == after {
            self.total_count = after;
            self.total_pages = after.div_ceil(PAGE_SIZE).max(1);
        }
    }
}

pub struct Listing<T> {
    pub items: Vec<T>,
    pub info: PageInfo,
}

#[derive(Deserialize)]
struct Response<T> {
    success: bool,
    result: Option<T>,
    result_info: Option<PageInfo>,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

fn valid_id(value: &str) -> bool {
    value.len() == 32 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

// 일시 오류가 발생해도 재시도 대상은 목록 조회뿐이다. 변경 요청은 재전송하지 않는다.
#[derive(Clone, Copy)]
pub enum RequestError {
    Temporary(&'static str),
    Stopped(&'static str),
}

impl RequestError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Temporary(message) | Self::Stopped(message) => message,
        }
    }

    fn temporary(write: bool) -> Self {
        Self::Temporary(if write {
            UNCERTAIN
        } else {
            "Cloudflare에 연결할 수 없습니다. 잠시 후 다시 시도하세요."
        })
    }

    fn transport(error: ureq::Error, write: bool) -> Self {
        match error {
            ureq::Error::Timeout(_)
            | ureq::Error::Io(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed => Self::temporary(write),
            _ if write => Self::Stopped(UNCERTAIN),
            ureq::Error::BodyExceedsLimit(_) => Self::Stopped(INVALID),
            _ => Self::Stopped("Cloudflare에 연결할 수 없습니다. 네트워크와 인증서를 확인하세요."),
        }
    }
}

impl From<&'static str> for RequestError {
    fn from(message: &'static str) -> Self {
        Self::Stopped(message)
    }
}

type ApiResult<T> = std::result::Result<T, RequestError>;

enum Method<'a> {
    Get,
    Create(&'a Fields),
    Update(&'a Fields),
    Delete,
}

#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    authorization: HeaderValue,
    pub writable: bool,
}

impl Client {
    pub fn new(token: &str, writable: bool) -> Result<Self> {
        if token.len() > keychain::LIMIT {
            return Err("Cloudflare API 토큰이 너무 깁니다.");
        }
        if token.is_empty() || !token.bytes().all(|c| c.is_ascii_graphic()) {
            return Err("Cloudflare API 토큰을 공백 없이 입력하세요.");
        }
        let mut authorization = HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|_| "API 토큰 형식을 확인하세요.")?;
        authorization.set_sensitive(true);
        let agent = ureq::Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_connect(Some(Duration::from_secs(6)))
            .timeout_global(Some(Duration::from_secs(20)))
            .max_redirects(0)
            .proxy(None)
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self {
            agent,
            authorization,
            writable,
        })
    }

    fn request<T: DeserializeOwned>(
        &self,
        path: &str,
        method: Method<'_>,
    ) -> ApiResult<Response<T>> {
        let url = format!("{API}{path}");
        let auth = self.authorization.clone();
        let write = !matches!(method, Method::Get);
        if write && !self.writable {
            return Err("조회 전용 연결입니다.".into());
        }
        let mut response = match method {
            Method::Get => self.agent.get(url).header("Authorization", auth).call(),
            Method::Delete => self.agent.delete(url).header("Authorization", auth).call(),
            Method::Create(fields) | Method::Update(fields) => {
                let req = if matches!(method, Method::Create(_)) {
                    self.agent.post(url)
                } else {
                    self.agent.patch(url)
                };
                req.header("Authorization", auth)
                    .header("Content-Type", "application/json")
                    .send(serde_json::to_vec(fields).map_err(|_| INVALID)?.as_slice())
            }
        }
        .map_err(|error| RequestError::transport(error, write))?;
        match response.status().as_u16() {
            200..=299 => {}
            408 | 500..=599 => return Err(RequestError::temporary(write)),
            401 | 403 => {
                return Err(
                    "API 토큰의 만료 여부와 도메인별 Zone 읽기 및 DNS 권한을 확인하세요.".into(),
                );
            }
            404 => {
                return Err("도메인 또는 레코드를 찾지 못했습니다. 목록을 새로고침하세요.".into());
            }
            429 => {
                return Err("Cloudflare 요청 한도에 도달했습니다. 잠시 후 다시 시도하세요.".into());
            }
            400 | 409 | 422 if write => {
                return Err(
                    "요청이 거절됐습니다. 레코드 중복, 유형, 값과 TTL을 확인하세요.".into(),
                );
            }
            _ if write => return Err(UNCERTAIN.into()),
            _ => return Err("Cloudflare 조회에 실패했습니다. 토큰과 권한을 확인하세요.".into()),
        }
        let invalid = if write { UNCERTAIN } else { INVALID };
        let body = response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()
            .map_err(|error| RequestError::transport(error, write))?;
        let answer: Response<T> = serde_json::from_slice(&body).map_err(|_| invalid)?;
        if !answer.success || answer.result.is_none() {
            return Err(invalid.into());
        }
        Ok(answer)
    }

    fn list<T: DeserializeOwned>(&self, path: &str, page: u32) -> ApiResult<Listing<T>> {
        let answer = self.request::<Vec<T>>(
            &format!("{path}?page={page}&per_page={PAGE_SIZE}&order=name&direction=asc"),
            Method::Get,
        )?;
        let info = answer.result_info.ok_or(INVALID)?;
        if info.page != page {
            return Err(INVALID.into());
        }
        Ok(Listing {
            items: answer.result.ok_or(INVALID)?,
            info,
        })
    }

    pub fn zones(&self, page: u32) -> ApiResult<Listing<Zone>> {
        let zones = self.list::<Zone>("/zones", page)?;
        if zones
            .items
            .iter()
            .any(|z| !valid_id(&z.id) || !domain(&z.name))
        {
            return Err(INVALID.into());
        }
        Ok(zones)
    }

    pub fn records(&self, zone: &Zone, page: u32) -> ApiResult<Listing<Record>> {
        if !valid_id(&zone.id) {
            return Err(INVALID.into());
        }
        let records = self.list::<Record>(&format!("/zones/{}/dns_records", zone.id), page)?;
        if records.items.iter().any(|r| !valid_id(&r.id)) {
            return Err(INVALID.into());
        }
        Ok(records)
    }

    pub fn apply(&self, change: &Change) -> ApiResult<()> {
        if !self.writable
            || !valid_id(&change.zone.id)
            || change
                .after
                .as_ref()
                .is_some_and(|f| !change.zone.contains(&f.name))
        {
            return Err("편집 가능한 연결과 도메인을 확인하세요.".into());
        }
        let mut path = format!("/zones/{}/dns_records", change.zone.id);
        if let Some(old) = &change.before {
            if !valid_id(&old.id) || !old.editable() || !change.zone.contains(&old.fields.name) {
                return Err(INVALID.into());
            }
            path.push('/');
            path.push_str(&old.id);
            // 확인 창을 연 뒤 다른 관리자가 변경했다면 덮어쓰거나 삭제하지 않는다.
            let current = self.request::<Record>(&path, Method::Get)?;
            if current.result.as_ref() != Some(old) {
                return Err("확인 중 레코드가 변경됐습니다. 새로고침한 뒤 다시 선택하세요.".into());
            }
        }
        let method = match (&change.before, &change.after) {
            (None, Some(body)) => Method::Create(body),
            (Some(_), Some(body)) => Method::Update(body),
            (Some(_), None) => Method::Delete,
            _ => return Err(INVALID.into()),
        };
        let id = self
            .request::<Id>(&path, method)?
            .result
            .ok_or(UNCERTAIN)?
            .id;
        if !valid_id(&id) || change.before.as_ref().is_some_and(|r| r.id != id) {
            return Err(UNCERTAIN.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_create_and_delete_change_the_record_count() {
        let record: Record = serde_json::from_str(
            r#"{"id":"test","type":"TXT","name":"demo.example.org","content":"v1","ttl":60}"#,
        )
        .unwrap();
        let mut change = Change {
            zone: Zone {
                id: "zone".into(),
                name: "example.org".into(),
                status: "active".into(),
                account: None,
            },
            before: None,
            after: Some(record.fields.clone()),
        };
        assert_eq!(change.record_counts(10), Some((10, 11)));
        change.before = Some(record);
        assert_eq!(change.record_counts(11), None);
        change.after = None;
        assert_eq!(change.record_counts(11), Some((11, 10)));
        assert_eq!(change.record_counts(0), None);
    }

    #[test]
    fn first_reload_accepts_stale_or_current_totals_without_double_counting() {
        for (before, after, pages) in [
            (0, 1, 1),
            (1, 0, 1),
            (10, 11, 1),
            (11, 10, 1),
            (20, 21, 2),
            (21, 20, 1),
            (40, 41, 3),
        ] {
            for returned in [before, after] {
                let mut info = PageInfo {
                    page: 1,
                    total_count: returned,
                    total_pages: before.div_ceil(PAGE_SIZE).max(1),
                };
                info.apply_record_counts((before, after));
                assert_eq!((info.total_count, info.total_pages), (after, pages));
            }
        }
    }

    #[test]
    fn first_reload_preserves_a_different_server_total() {
        let mut info = PageInfo {
            page: 2,
            total_count: 42,
            total_pages: 3,
        };
        info.apply_record_counts((21, 20));
        assert_eq!((info.page, info.total_count, info.total_pages), (2, 42, 3));
    }
}
