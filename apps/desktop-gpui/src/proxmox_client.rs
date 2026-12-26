//! 서버 관리용 API. Tunnel에서 사용하는 ReadOnly에는 쓰기 메서드를 노출하지 않는다.
use super::{Guest, INVALID, ReadOnly, valid_label};
use crate::{lab::Result, proxmox_keychain::Profile};
use serde::Deserialize;
use serde_json::Value;
use std::time::Duration;

#[derive(Deserialize, Clone)]
pub struct Item {
    #[serde(flatten)]
    pub guest: Guest,
    #[serde(default)]
    pub cpu: Option<f64>,
    #[serde(default)]
    pub mem: Option<u64>,
    #[serde(default)]
    pub maxmem: Option<u64>,
    #[serde(default)]
    pub maxcpu: Option<u32>,
    #[serde(default)]
    pub uptime: Option<u64>,
    #[serde(default)]
    pub lock: Option<String>,
    #[serde(skip)]
    pub power: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Power {
    Start,
    Shutdown,
    Reboot,
}
impl Power {
    pub fn title(self) -> &'static str {
        match self {
            Self::Start => "시작",
            Self::Shutdown => "정상 종료",
            Self::Reboot => "재부팅",
        }
    }
    fn path(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Shutdown => "shutdown",
            Self::Reboot => "reboot",
        }
    }
    pub fn allowed(self, item: &Item) -> bool {
        item.power
            && item.lock.is_none()
            && match self {
                Self::Start => item.guest.status == "stopped",
                Self::Shutdown | Self::Reboot => item.guest.status == "running",
            }
    }
}

pub struct Client {
    api: ReadOnly,
    pub host: String,
    pub id: String,
}

fn permitted(grant: &Value) -> bool {
    let privilege = &grant["VM.PowerMgmt"];
    privilege == true || privilege == 1
}
fn inventory(data: Value, permissions: &Value) -> Result<Vec<Item>> {
    let mut items: Vec<Item> = serde_json::from_value(data).map_err(|_| INVALID)?;
    items.retain(|i| i.guest.template == 0 && matches!(i.guest.kind.as_str(), "qemu" | "lxc"));
    items.sort_by_key(|i| i.guest.vmid);
    if items
        .windows(2)
        .any(|rows| rows[0].guest.vmid == rows[1].guest.vmid)
    {
        return Err(INVALID);
    }
    for item in &mut items {
        let g = &item.guest;
        if g.vmid == 0 || !valid_label(&g.node) {
            return Err(INVALID);
        }
        let path = format!("/vms/{}", g.vmid);
        item.power = permitted(permissions.get(&path).unwrap_or(&permissions["/vms"]));
    }
    Ok(items)
}

impl Client {
    pub fn new(profile: &Profile) -> Result<Self> {
        let api = ReadOnly::new(&profile.address, &profile.id, &profile.secret)?;
        let host = url::Url::parse(&api.origin)
            .map_err(|_| INVALID)?
            .host_str()
            .ok_or(INVALID)?
            .to_string();
        Ok(Self {
            api,
            host,
            id: profile.id.clone(),
        })
    }

    fn get(&self, path: &str) -> Result<Value> {
        let response = self
            .api
            .agent
            .get(format!("{}/api2/json/{path}", self.api.origin))
            .header("Authorization", self.api.auth.clone())
            .call()
            .map_err(|e| match e {
                ureq::Error::StatusCode(401) => {
                    "토큰이 만료되었거나 올바르지 않습니다. 설정에서 다시 등록하세요."
                }
                ureq::Error::StatusCode(403) => "Proxmox 조회 권한을 확인하세요.",
                _ => "Proxmox에 연결할 수 없습니다. 주소, 네트워크와 인증서를 확인하세요.",
            })?;
        decode(response)
    }

    pub fn list(&self) -> Result<Vec<Item>> {
        let guests = self.get("cluster/resources?type=vm")?;
        let permissions = self.get("access/permissions")?;
        inventory(guests, &permissions)
    }

    // 상태가 바뀌었거나 같은 ID가 다른 노드·종류·이름으로 재사용된 경우 전송하지 않는다.
    pub fn submit(&self, target: &Guest, power: Power) -> Result<String> {
        let current = self
            .list()?
            .into_iter()
            .find(|i| i.guest == *target && power.allowed(i))
            .ok_or("게스트의 상태 또는 권한이 바뀌었습니다. 목록에서 다시 선택하세요.")?;
        let g = &current.guest;
        let path = format!(
            "nodes/{}/{}/{}/status/{}",
            g.node,
            g.kind,
            g.vmid,
            power.path()
        );
        // 리디렉션과 재전송을 금지한다. Proxmox의 강제 종료 옵션은 사용하지 않는다.
        let response = self
            .api
            .agent
            .post(format!("{}/api2/json/{path}", self.api.origin))
            .header("Authorization", self.api.auth.clone())
            .header("Content-Type", "application/x-www-form-urlencoded")
            .send_empty()
            .map_err(|e| match e {
                ureq::Error::StatusCode(401 | 403) => "전원 관리 권한 또는 토큰을 확인하세요.",
                _ => "전원 요청 결과를 확인할 수 없습니다. 재시도 전에 서버 상태를 확인하세요.",
            })?;
        let data = decode(response)?;
        let upid = data
            .as_str()
            .filter(|id| id.starts_with(&format!("UPID:{}:", g.node)) && id.len() < 512)
            .ok_or(INVALID)?;
        Ok(format!(
            "nodes/{}/tasks/{}/status",
            g.node,
            url::form_urlencoded::byte_serialize(upid.as_bytes()).collect::<String>()
        ))
    }

    pub fn power(&self, target: &Guest, action: Power) -> Result<()> {
        let task = self.submit(target, action)?;
        // POST의 성공은 접수만 뜻한다. 해당 작업의 종료 결과만 확인한다.
        for _ in 0..65 {
            let job = self
                .get(&task)
                .map_err(|_| "전원 요청은 접수됐습니다. Proxmox에서 작업 결과를 확인하세요.")?;
            match job["status"].as_str() {
                Some("stopped") if job["exitstatus"] == "OK" => return Ok(()),
                Some("stopped") => {
                    return Err("Proxmox 작업이 실패했습니다. 서버의 작업 이력을 확인하세요.");
                }
                Some("running") => std::thread::sleep(Duration::from_secs(1)),
                _ => return Err(INVALID),
            }
        }
        Err("전원 요청이 아직 처리 중입니다. Proxmox에서 작업 이력을 확인하세요.")
    }
}
fn decode(mut response: ureq::http::Response<ureq::Body>) -> Result<Value> {
    if !response.status().is_success() {
        return Err(INVALID);
    }
    let body = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()
        .map_err(|_| INVALID)?;
    let mut value: Value = serde_json::from_slice(&body).map_err(|_| INVALID)?;
    value.get_mut("data").map(Value::take).ok_or(INVALID)
}
