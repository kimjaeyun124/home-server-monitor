//! Cloudflare는 ingress 전체를 교체한다. 화면에서 확인한 버전과 원문을 다시 대조한다.
use super::*;

#[derive(Clone)]
pub struct Route {
    pub host: String,
    pub service: String,
    pub mode: Mode,
}
#[derive(Clone)]
pub enum Mode {
    Publish { require_access: bool },
    Edit,
    Remove,
    Repair { require_access: bool },
}
pub fn hostname(z: &Zone, label: &str) -> Result<String> {
    let name = label.trim().trim_end_matches('.').to_ascii_lowercase();
    let host = if name == "@" {
        z.name.clone()
    } else if z.contains(&name) {
        name
    } else if !name.contains('.') {
        format!("{name}.{}", z.name)
    } else {
        return Err("선택한 도메인의 하위 이름이나 전체 호스트 이름을 입력하세요.");
    };
    if host.contains('_') || !crate::dns::domain(&host) || !z.contains(&host) {
        return Err("도메인 이름을 확인하세요.");
    }
    Ok(host)
}
pub fn origin(s: &str) -> Result<String> {
    let bad =
        "내부 서비스의 HTTP 또는 HTTPS 주소와 포트를 확인하세요. 경로, 인증 정보는 제외하세요.";
    if !s.is_ascii()
        || s.contains(['\\', '@', '?', '#'])
        || s.bytes().any(|c| !c.is_ascii_graphic())
    {
        return Err(bad);
    }
    let u = url::Url::parse(s).map_err(|_| bad)?;
    if !matches!(u.scheme(), "http" | "https")
        || u.path() != "/"
        || u.port() == Some(0)
        || !u.has_host()
    {
        return Err(bad);
    }
    Ok(u.as_str().trim_end_matches('/').to_owned())
}
pub fn editable(z: &Zone, row: &Value) -> bool {
    row["hostname"]
        .as_str()
        .is_some_and(|host| hostname(z, host).as_deref() == Ok(host))
        && row["path"].as_str().is_none_or(str::is_empty)
        && row["service"].as_str().is_some_and(|s| origin(s).is_ok())
}
fn prepare(z: &Zone, snapshot: &Value, route: &Route) -> Result<Value> {
    let mut config = snapshot["config"].clone();
    let rows = config["ingress"].as_array_mut().ok_or(INVALID)?;
    let host = &route.host;
    if hostname(z, host)?.as_str() != host
        || rows.is_empty()
        || !rows
            .last()
            .is_some_and(|r| r["hostname"].is_null() && r["path"].is_null())
    {
        return Err("도메인과 기본 응답 경로를 확인하세요.");
    }
    let mut index = None;
    for (i, row) in rows[..rows.len() - 1].iter().enumerate() {
        let h = row["hostname"]
            .as_str()
            .ok_or("공통 규칙이 포함된 경로는 콘솔에서 확인하세요.")?
            .to_ascii_lowercase();
        if h == *host {
            if index.is_some() || !editable(z, row) {
                return Err("같은 이름의 복합 경로는 콘솔에서 관리하세요.");
            }
            index = Some(i);
        } else if h == "*"
            || h.strip_prefix('*')
                .is_some_and(|suffix| host.ends_with(suffix))
        {
            return Err("와일드카드 경로와 겹칩니다. 콘솔에서 우선순위를 확인하세요.");
        }
    }
    match &route.mode {
        Mode::Publish { .. } => {
            if index.is_some() {
                return Err("이미 사용하는 호스트입니다. 기존 경로를 선택하세요.");
            }
            rows.insert(
                rows.len() - 1,
                json!({"hostname":host,"service":origin(&route.service)?}),
            );
        }
        Mode::Edit => rows[index.ok_or(CHANGED)?]["service"] = origin(&route.service)?.into(),
        Mode::Remove => {
            rows.remove(index.ok_or(CHANGED)?);
        }
        Mode::Repair { .. } => {
            if rows[index.ok_or(CHANGED)?]["service"] != route.service {
                return Err(CHANGED);
            }
        }
    }
    Ok(config)
}
impl Client {
    pub(super) fn records_at(&self, z: &Zone, host: &str) -> Result<Vec<Value>> {
        if !valid_id(&z.id) || hostname(z, host)? != host {
            return Err(INVALID);
        }
        self.cf_all(&format!("/zones/{}/dns_records?name.exact={host}", z.id))
    }
    pub fn change_route(&self, z: &Zone, id: &str, snapshot: &Value, route: &Route) -> Result<()> {
        if !self.writable {
            return Err("조회 전용 연결입니다.");
        }
        let base = tunnel_path(z, id)?;
        let config = prepare(z, snapshot, route)?;
        let host = &route.host;
        let target = format!("{id}.cfargotunnel.com");
        let dns = format!("/zones/{}/dns_records", z.id);
        let records = self.records_at(z, host)?;
        let cname = match records.as_slice() {
            [] => None,
            [r] if r["type"] == "CNAME"
                && r["name"] == *host
                && r["content"] == target
                && r["proxied"] == true =>
            {
                Some(r)
            }
            _ => {
                return Err(
                    "같은 이름의 다른 DNS 레코드가 있습니다. 기존 레코드는 변경하지 않습니다.",
                );
            }
        };
        match route.mode {
            Mode::Publish { require_access } | Mode::Repair { require_access } => {
                if cname.is_some() {
                    return Err("DNS 레코드가 이미 존재합니다.");
                }
                if require_access {
                    self.require_access(z, host)?;
                }
            }
            Mode::Edit if cname.is_none() => return Err("연결된 CNAME을 먼저 복구하세요."),
            _ => (),
        }
        let current = self.config(&base)?;
        if current["config"] != snapshot["config"] || current["version"] != snapshot["version"] {
            return Err(CHANGED);
        }
        let path = format!("{base}/configurations");
        if matches!(route.mode, Mode::Remove) {
            // 먼저 도메인을 끊어 규칙 삭제 시 다른 기본 서비스로 전환되지 않게 한다.
            if let Some(record) = cname {
                let rid = record["id"]
                    .as_str()
                    .filter(|s| valid_id(s))
                    .ok_or(INVALID)?;
                let url = format!("{dns}/{rid}");
                if self.cf_result(&url, Verb::Get)? != *record {
                    return Err(CHANGED);
                }
                self.cf_json(&url, Verb::Delete)?;
                let failure =
                    "CNAME은 삭제됐지만 경로 삭제를 확인하지 못했습니다. 설정을 새로고침하세요.";
                let next = self.config(&base).map_err(|_| failure)?;
                if next["config"] != current["config"] || next["version"] != current["version"] {
                    return Err(failure);
                }
                self.cf_result(&path, Verb::Put(&json!({"config":config})))
                    .map_err(|_| failure)?;
                return Ok(());
            }
        }
        if !matches!(route.mode, Mode::Repair { .. }) {
            self.cf_result(&path, Verb::Put(&json!({"config":config})))?;
        }
        if matches!(route.mode, Mode::Publish { .. } | Mode::Repair { .. }) {
            let fail = "터널 경로를 확인하세요. DNS 연결 결과가 불확실합니다. 레코드 확인 후 없으면 DNS 복구를 선택하세요.";
            let next = self.config(&base).map_err(|_| fail)?;
            if !next["config"]["ingress"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|r| r["hostname"] == *host && r["service"] == route.service)
            }) {
                return Err(fail);
            }
            self.cf_result(
                &dns,
                Verb::Post(
                    &json!({"type":"CNAME","name":host,"content":target,"ttl":1,"proxied":true}),
                ),
            )
            .map_err(|_| fail)?;
        }
        Ok(())
    }
}
