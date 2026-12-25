//! 계정 ID는 선택한 Zone에서만 가져온다. 사용자 입력을 API 경로에 넣지 않는다.
#[cfg(not(test))]
use super::API;
use super::{Client, Zone, valid_id};
#[cfg(test)]
#[path = "tunnel_tests.rs"]
mod tests;
use crate::lab::Result;
use serde::Deserialize;
use serde_json::{Value, json};
#[path = "tunnel_routes.rs"]
mod routes;
pub use routes::*;
#[path = "tunnel_access.rs"]
mod access;
pub use access::*;

pub const INVALID: &str = "Cloudflare 응답을 확인할 수 없습니다. 적용 전 상태를 다시 조회하세요.";
const DENIED: &str = "Cloudflare 토큰의 계정별 Tunnel, Access 및 도메인별 DNS 권한을 확인하세요.";
pub const CHANGED: &str = "대상 또는 설정이 변경됐습니다. 새로고침한 뒤 다시 선택하세요.";
pub const UNKNOWN: &str =
    "요청 결과를 확인하지 못했습니다. 다시 실행하기 전에 원격 상태를 확인하세요.";

pub fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}
pub fn account(z: &Zone) -> Result<&str> {
    z.account
        .as_ref()
        .and_then(|a| a.id.as_deref())
        .filter(|id| valid_id(id) && valid_id(&z.id))
        .ok_or("도메인의 Cloudflare 계정 ID를 확인할 수 없습니다.")
}

#[derive(Clone, Deserialize)]
pub struct Tunnel {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(default)]
    pub config_src: Option<String>,
    #[serde(default)]
    pub remote_config: bool,
    pub deleted_at: Option<String>,
}
impl Tunnel {
    pub fn remote(&self) -> bool {
        self.config_src
            .as_deref()
            .map_or(self.remote_config, |s| s == "cloudflare")
    }
    pub fn state(&self) -> &'static str {
        match self.status.as_str() {
            "healthy" => "정상",
            "degraded" => "일부 장애",
            "inactive" => "실행 전",
            "down" => "연결 끊김",
            _ => "상태 미확인",
        }
    }
}
#[derive(Deserialize)]
pub struct Connector {
    pub id: String,
    pub version: Option<String>,
}
pub struct Detail {
    pub tunnel: Tunnel,
    pub connectors: Vec<Connector>,
    pub config: Option<Value>,
}
pub enum Verb<'a> {
    Get,
    Post(&'a Value),
    Put(&'a Value),
    Delete,
}

impl Client {
    // Tunnel과 Access의 응답은 result_info 생략, null result 등 DNS와 형식이 다르다.
    fn cf_json(&self, path: &str, method: Verb<'_>) -> Result<Value> {
        #[cfg(not(test))]
        let base = API;
        #[cfg(test)]
        let base = &tests::endpoint();
        let url = format!("{base}{path}");
        let write = !matches!(method, Verb::Get);
        if write && !self.writable {
            return Err("조회 전용 연결입니다.");
        }
        let auth = self.authorization.clone();
        let mut response = match method {
            Verb::Get => self.agent.get(url).header("Authorization", auth).call(),
            Verb::Delete => self.agent.delete(url).header("Authorization", auth).call(),
            Verb::Post(body) | Verb::Put(body) => {
                let req = if matches!(method, Verb::Post(_)) {
                    self.agent.post(url)
                } else {
                    self.agent.put(url)
                };
                req.header("Authorization", auth)
                    .header("Content-Type", "application/json")
                    .send(body.to_string().as_bytes())
            }
        }
        .map_err(|_| UNKNOWN)?;
        match response.status().as_u16() {
            200..=299 => (),
            401 | 403 => return Err(DENIED),
            404 => return Err("Cloudflare에서 대상을 찾지 못했습니다. 계정과 설정을 확인하세요."),
            400 | 409 | 422 => {
                return Err("Cloudflare에서 요청을 거절했습니다. 중복 이름과 설정을 확인하세요.");
            }
            429 => return Err("요청 한도에 도달했습니다. 잠시 후 다시 조회하세요."),
            _ => return Err(UNKNOWN),
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(4 * 1024 * 1024)
            .read_to_vec()
            .map_err(|_| UNKNOWN)?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if body["success"] != true {
            return Err(if write { UNKNOWN } else { INVALID });
        }
        Ok(body)
    }

    fn cf_result(&self, path: &str, method: Verb<'_>) -> Result<Value> {
        self.cf_json(path, method)?
            .get_mut("result")
            .map(Value::take)
            .ok_or(INVALID)
    }
    fn cf_all(&self, path: &str) -> Result<Vec<Value>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let mut rows = vec![];
        for page in 1..=100 {
            let mut answer =
                self.cf_json(&format!("{path}{sep}page={page}&per_page=50"), Verb::Get)?;
            let batch = answer["result"].as_array_mut().ok_or(INVALID)?;
            let count = batch.len() as u64;
            rows.append(batch);
            let info = &answer["result_info"];
            let done = if let Some(total) = info["total_count"].as_u64() {
                rows.len() as u64 >= total
            } else if let Some(pages) = info["total_pages"].as_u64() {
                page >= pages
            } else {
                count < info["per_page"].as_u64().unwrap_or(50)
            };
            if done {
                return Ok(rows);
            }
            if count == 0 {
                return Err(INVALID);
            }
        }
        Err("조회 범위가 너무 큽니다. Cloudflare 관리 콘솔에서 확인하세요.")
    }
    pub fn tunnels(&self, z: &Zone) -> Result<Vec<Tunnel>> {
        let path = format!("/accounts/{}/cfd_tunnel?is_deleted=false", account(z)?);
        let mut list = self
            .cf_all(&path)?
            .into_iter()
            .map(|row| {
                let t: Tunnel = serde_json::from_value(row).map_err(|_| INVALID)?;
                if !uuid(&t.id) || t.deleted_at.is_some() {
                    return Err(INVALID);
                }
                Ok(t)
            })
            .collect::<Result<Vec<_>>>()?;
        list.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(list)
    }
    pub fn tunnel_info(&self, z: &Zone, id: &str) -> Result<Detail> {
        let base = tunnel_path(z, id)?;
        let tunnel: Tunnel =
            serde_json::from_value(self.cf_result(&base, Verb::Get)?).map_err(|_| INVALID)?;
        if tunnel.id != id || tunnel.deleted_at.is_some() {
            return Err(CHANGED);
        }
        let connectors =
            serde_json::from_value(self.cf_result(&format!("{base}/connections"), Verb::Get)?)
                .map_err(|_| INVALID)?;
        let config = if tunnel.remote() {
            Some(self.config(&base)?)
        } else {
            None
        };
        Ok(Detail {
            tunnel,
            connectors,
            config,
        })
    }
    fn config(&self, base: &str) -> Result<Value> {
        let value = self.cf_result(&format!("{base}/configurations"), Verb::Get)?;
        if !value["config"].is_object() {
            return Err(INVALID);
        }
        Ok(value)
    }
    pub fn tunnel_create(&self, z: &Zone, name: &str) -> Result<String> {
        if !valid_name(name) {
            return Err("터널 이름은 1~64자의 영문, 숫자, 점, 밑줄, 하이픈을 사용하세요.");
        }
        let created = self.cf_result(
            &format!("/accounts/{}/cfd_tunnel", account(z)?),
            Verb::Post(&json!({"name":name,"config_src":"cloudflare"})),
        )?;
        let id = created["id"].as_str().filter(|s| uuid(s)).ok_or(UNKNOWN)?;
        let path = tunnel_path(z, id)?;
        // 새 터널은 명시적으로 추가한 호스트만 서비스하도록 기본 응답을 고정한다.
        self.cf_result(&format!("{path}/configurations"),Verb::Put(&json!({"config":{"ingress":[{"service":"http_status:404"}]}})))
            .map_err(|_|"터널은 생성됐지만 기본 경로 초기화를 확인하지 못했습니다. 콘솔에서 설정을 확인하세요.")?;
        Ok(id.to_owned())
    }
    pub fn tunnel_delete(&self, z: &Zone, id: &str, name: &str) -> Result<()> {
        let detail = self.tunnel_info(z, id)?;
        if detail.tunnel.name != name
            || !detail.connectors.is_empty()
            || !matches!(detail.tunnel.status.as_str(), "inactive" | "down")
            || !detail.config.as_ref().is_some_and(empty_config)
        {
            return Err(
                "연결된 커넥터와 서비스가 없는 기본 설정의 원격 터널만 삭제할 수 있습니다.",
            );
        }
        self.cf_json(&tunnel_path(z, id)?, Verb::Delete)?;
        Ok(())
    }
    pub fn connector_token(&self, z: &Zone, id: &str) -> Result<String> {
        if !self.writable {
            return Err(DENIED);
        }
        let path = tunnel_path(z, id)?;
        let value = self.cf_result(&format!("{path}/token"), Verb::Get)?;
        value
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 8192)
            .map(str::to_owned)
            .ok_or(INVALID)
    }
}
fn tunnel_path(z: &Zone, id: &str) -> Result<String> {
    if !uuid(id) {
        return Err(INVALID);
    }
    Ok(format!("/accounts/{}/cfd_tunnel/{id}", account(z)?))
}
pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}
pub fn empty_config(snapshot: &Value) -> bool {
    let c = &snapshot["config"];
    c["ingress"] == json!([{"service":"http_status:404"}])
        && c.as_object().is_some_and(|obj| {
            obj.iter().all(|(key, v)| {
                key == "ingress"
                    || v.is_null()
                    || *v == json!({})
                    || key == "warp-routing" && *v == json!({"enabled":false})
            })
        })
}
