//! 전용 이메일 정책과 단일 호스트 앱만 관리한다. 공유 정책이나 외부 규칙은 덮어쓰지 않는다.
use super::*;

#[derive(Clone)]
pub struct Protection {
    pub host: String,
    pub app: String,
    pub policy: String,
    pub emails: String,
}
pub fn addresses(raw: &str) -> Result<Vec<String>> {
    let mut list = Vec::new();
    for part in raw.split(',') {
        let email = part.trim().to_ascii_lowercase();
        let (user, domain) = email.split_once('@').ok_or("이메일은 쉼표로 구분하세요.")?;
        if email.len() > 254
            || user.is_empty()
            || !user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
            || !domain.contains('.')
            || !crate::dns::domain(domain)
            || domain.contains('_')
        {
            return Err("허용할 개별 이메일 주소를 확인하세요.");
        }
        if !list.contains(&email) {
            list.push(email)
        }
    }
    if list.is_empty() || list.len() > 30 {
        return Err("이메일 주소는 1~30개까지 지정하세요.");
    }
    list.sort();
    Ok(list)
}
fn id(v: &Value) -> Result<&str> {
    v["id"].as_str().filter(|s| uuid(s)).ok_or(INVALID)
}
fn title(host: &str) -> String {
    format!("Home Server · {host}")
}
fn policy_body(host: &str, emails: &str) -> Result<Value> {
    let rules = addresses(emails)?
        .iter()
        .map(|s| json!({"email":{"email":s}}))
        .collect::<Vec<_>>();
    Ok(json!({"name":title(host),"decision":"allow","include":rules,"exclude":[],"require":[]}))
}

fn covers(app: &Value, host: &str) -> bool {
    let matches = |s: &str| {
        let pattern = s
            .split('/')
            .next()
            .unwrap_or("")
            .trim_end_matches('.')
            .to_ascii_lowercase();
        pattern == host
            || pattern
                .strip_prefix('*')
                .is_some_and(|suffix| host.ends_with(suffix))
    };
    app["domain"].as_str().is_some_and(matches)
        || app["destinations"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["uri"].as_str().is_some_and(matches))
        || app["self_hosted_domains"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r.as_str().is_some_and(matches))
}
fn policy_id<'a>(app: &'a Value, host: &str) -> Result<&'a str> {
    let conflict = "기존 Access 앱 또는 경로 규칙이 겹칩니다. 콘솔에서 확인하세요.";
    if app["type"] != "self_hosted"
        || app["domain"] != host
        || app["name"] != title(host)
        || app["options_preflight_bypass"] == true
        || app["destinations"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["uri"] != host || r["overrides"].as_array().is_some_and(|v| !v.is_empty()))
        || app["self_hosted_domains"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|d| d != host)
    {
        return Err(conflict);
    }
    let [p] = app["policies"].as_array().ok_or(conflict)?.as_slice() else {
        return Err(conflict);
    };
    id(p)
}
fn emails(policy: &Value, host: &str) -> Result<String> {
    let conflict = "공유되거나 외부에서 바뀐 정책입니다. Access 콘솔에서 관리하세요.";
    if policy["name"] != title(host)
        || policy["decision"] != "allow"
        || policy["app_count"] != 1
        || ["require", "exclude"]
            .iter()
            .any(|key| policy[key].as_array().is_some_and(|v| !v.is_empty()))
        || policy["approval_required"] == true
        || policy["purpose_justification_required"] == true
    {
        return Err(conflict);
    }
    let entries = policy["include"]
        .as_array()
        .ok_or(conflict)?
        .iter()
        .map(|rule| rule["email"]["email"].as_str().ok_or(conflict))
        .collect::<Result<Vec<_>>>()?;
    Ok(addresses(&entries.join(","))?.join(", "))
}
impl Client {
    pub fn access_apps(&self, z: &Zone) -> Result<Vec<Value>> {
        self.cf_all(&format!("/accounts/{}/access/apps", account(z)?))
    }
    pub fn protection(&self, z: &Zone, host: &str) -> Result<Protection> {
        if hostname(z, host)? != host {
            return Err(INVALID);
        }
        let apps = self.access_apps(z)?;
        let mut matched = apps.iter().filter(|a| covers(a, host));
        let app = matched
            .next()
            .ok_or("먼저 Access에서 이 호스트에 이메일 인증을 설정하세요.")?;
        if matched.next().is_some() {
            return Err("겹치는 Access 정책을 콘솔에서 확인하세요.");
        }
        let root = format!("/accounts/{}/access", account(z)?);
        let aid = id(app)?;
        let details = self.cf_result(&format!("{root}/apps/{aid}"), Verb::Get)?;
        let pid = policy_id(&details, host)?;
        let rules = self.cf_result(&format!("{root}/policies/{pid}"), Verb::Get)?;
        if id(&details)? != aid || id(&rules)? != pid {
            return Err(CHANGED);
        }
        Ok(Protection {
            host: host.into(),
            app: aid.into(),
            policy: pid.into(),
            emails: emails(&rules, host)?,
        })
    }
    pub(super) fn require_access(&self, z: &Zone, host: &str) -> Result<()> {
        self.protection(z, host).map(|_| ())
    }
    pub fn protect(&self, z: &Zone, host: &str, allowed: &str) -> Result<()> {
        if !self.writable || hostname(z, host)? != host {
            return Err(INVALID);
        }
        let root = format!("/accounts/{}/access", account(z)?);
        if self.access_apps(z)?.iter().any(|app| covers(app, host)) {
            return Err("이미 적용 중인 Access 설정을 확인하세요.");
        }
        let policy = self.cf_result(
            &format!("{root}/policies"),
            Verb::Post(&policy_body(host, allowed)?),
        )?;
        let pid = id(&policy)?;
        // 생성 응답이 끊겨도 보호 정책을 삭제하거나 도메인을 공개하지 않는다.
        let app = json!({"name":title(host),"type":"self_hosted","domain":host,"session_duration":"24h","policies":[{"id":pid,"precedence":1}]});
        let fail = "정책을 생성했습니다. Access 앱 연결을 확인하지 못했습니다. 콘솔에서 앱과 정책을 확인하세요.";
        self.cf_result(&format!("{root}/apps"), Verb::Post(&app))
            .map_err(|_| fail)?;
        if self.protection(z, host).map_err(|_| fail)?.policy != pid {
            return Err(fail);
        }
        Ok(())
    }
    pub fn access_update(&self, z: &Zone, before: &Protection, next: Option<&str>) -> Result<()> {
        if !self.writable {
            return Err(DENIED);
        }
        let current = self.protection(z, &before.host)?;
        if current.app != before.app
            || current.policy != before.policy
            || current.emails != before.emails
        {
            return Err(CHANGED);
        }
        let root = format!("/accounts/{}/access", account(z)?);
        let policies = format!("{root}/policies/{}", current.policy);
        if let Some(next) = next {
            self.cf_result(&policies, Verb::Put(&policy_body(&current.host, next)?))?;
        } else {
            if !self.records_at(z, &current.host)?.is_empty() {
                return Err("서비스 공개를 막기 위해 DNS 연결을 먼저 해제하세요.");
            }
            self.cf_json(&format!("{root}/apps/{}", current.app), Verb::Delete)?;
            let failure = "Access 앱은 삭제됐습니다. 남은 정책은 콘솔에서 확인하세요.";
            if self.cf_result(&policies, Verb::Get).map_err(|_| failure)?["app_count"] != 0 {
                return Err(failure);
            }
            self.cf_json(&policies, Verb::Delete).map_err(|_| failure)?;
        }
        Ok(())
    }
}
