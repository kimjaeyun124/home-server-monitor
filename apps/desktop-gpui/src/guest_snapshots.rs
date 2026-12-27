//! 관리용 토큰으로만 읽는 게스트 구성과 디스크 스냅샷. 전체 설정을 창에 전달하지 않는다.
use super::{Client, Guest, INVALID, Item, Result, decode};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    sync::Weak,
    time::{Duration, Instant},
};

pub struct Configuration {
    pub startup: String,
    pub disks: Vec<(String, String)>,
    pub networks: Vec<(String, String)>,
    pub options: BTreeMap<String, Vec<&'static str>>,
    revision: Option<String>,
    locked: bool,
}

pub struct Point {
    pub name: String,
    pub parent: Option<String>,
    pub time: Option<i64>,
    pub description: String,
    pub ram: bool,
    pub state: Option<String>,
}

pub struct Tree {
    pub points: Vec<Point>,
    pub parent: Option<String>,
    revision: Option<String>,
    running: Option<bool>,
}

pub struct Details {
    pub config: Result<Configuration>,
    pub snapshots: Result<Tree>,
}

pub struct Create {
    pub name: String,
    pub description: String,
    revision: String,
}

fn flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(v) => Some(*v),
        _ if *v == 1 || *v == "1" => Some(true),
        _ if *v == 0 || *v == "0" => Some(false),
        _ => None,
    }
}

fn field(s: &str, key: &str) -> Option<String> {
    s.split(',').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k == key && !v.is_empty() && v.len() <= 128 && !v.chars().any(char::is_control))
            .then(|| v.to_owned())
    })
}

fn numbered<'a>(key: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|p| {
        key.strip_prefix(p)
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

fn device(key: &str, spec: &str) -> String {
    let mut parts = Vec::new();
    if let Some((storage, _)) = spec.split(',').next().and_then(|s| s.split_once(':'))
        && super::valid_label(storage.trim_start_matches("file="))
    {
        parts.push(storage.trim_start_matches("file=").to_owned());
    }
    if key == "rootfs" {
        parts.push("/".into());
    }
    for k in ["mp", "size", "media"] {
        if let Some(value) = field(spec, k) {
            parts.push(value);
        }
    }
    if parts.is_empty() {
        "용량 정보 없음".into()
    } else {
        parts.join("  ·  ")
    }
}

fn network(index: &str, spec: &str, data: &Value) -> String {
    let mut parts = Vec::new();
    for (key, prefix) in [
        ("name", ""),
        ("bridge", ""),
        ("tag", "VLAN "),
        ("mtu", "MTU "),
    ] {
        if let Some(v) = field(spec, key) {
            parts.push(format!("{prefix}{v}"));
        }
    }
    let ip_config = data[format!("ipconfig{index}")].as_str().unwrap_or(spec);
    for k in ["ip", "ip6"] {
        if let Some(addr) = field(ip_config, k) {
            parts.push(addr);
        }
    }
    if parts.is_empty() {
        "주소 설정 정보 없음".into()
    } else {
        parts.join("  ·  ")
    }
}

// 장치 설명이나 마운트 경로에 같은 단어가 있어도 실제 옵션으로 취급하지 않는다.
fn device_options(spec: &str, network: bool) -> Vec<&'static str> {
    let mut out = Vec::new();
    if network {
        if field(spec, "link_down").as_deref() == Some("1") {
            out.push("연결 해제");
        }
    } else {
        if field(spec, "ro").as_deref() == Some("1") {
            out.push("읽기 전용");
        }
        if field(spec, "backup").as_deref() == Some("0") {
            out.push("백업 제외");
        }
    }
    out
}

fn device_order(key: &str) -> (bool, &str, usize, &str) {
    let prefix = key.trim_end_matches(|c: char| c.is_ascii_digit());
    let index = &key[prefix.len()..];
    (key != "rootfs", prefix, index.len(), index)
}

fn revision(data: &Value) -> Option<String> {
    data["digest"]
        .as_str()
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|v| v.is_ascii_hexdigit()))
        .map(str::to_owned)
}

fn configuration(data: Value) -> Result<Configuration> {
    let obj = data.as_object().filter(|o| !o.is_empty()).ok_or(INVALID)?;
    let mut disks = Vec::new();
    let mut networks = Vec::new();
    let mut options = BTreeMap::new();
    for (k, v) in obj {
        let Some(spec) = v.as_str() else { continue };
        let flags = if k == "rootfs"
            || numbered(
                k,
                &["mp", "virtio", "sata", "scsi", "ide", "efidisk", "tpmstate"],
            )
            .is_some()
        {
            disks.push((k.clone(), device(k, spec)));
            device_options(spec, false)
        } else if let Some(n) = numbered(k, &["net"]) {
            networks.push((k.clone(), network(n, spec, &data)));
            device_options(spec, true)
        } else {
            continue;
        };
        if !flags.is_empty() {
            options.insert(k.clone(), flags);
        }
    }
    for devices in [&mut disks, &mut networks] {
        devices.sort_by(|a, b| device_order(&a.0).cmp(&device_order(&b.0)));
    }
    let mut startup = if flag(&data["onboot"]) == Some(true) {
        "자동 시작 켜짐"
    } else {
        "자동 시작 꺼짐"
    }
    .to_owned();
    if let Some(s) = data["startup"].as_str()
        && let Some(order) = field(s, "order")
    {
        startup.push_str(&format!("  ·  순서 {order}"));
    }
    Ok(Configuration {
        startup,
        disks,
        networks,
        options,
        revision: revision(&data),
        locked: !data["lock"].is_null(),
    })
}

fn tree(data: Value) -> Result<Tree> {
    let mut points = Vec::new();
    let mut current = None;
    let mut seen = HashSet::new();
    for item in data.as_array().ok_or(INVALID)? {
        let name = item["name"]
            .as_str()
            .filter(|s| super::valid_label(s))
            .ok_or(INVALID)?;
        if !seen.insert(name) {
            return Err(INVALID);
        }
        if name == "current" {
            current = Some(item);
            continue;
        }
        points.push(Point {
            name: name.into(),
            time: item["snaptime"].as_i64().filter(|s| *s > 0),
            description: item["description"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(240)
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect(),
            parent: item["parent"]
                .as_str()
                .filter(|s| super::valid_label(s))
                .map(str::to_owned),
            ram: flag(&item["vmstate"]) == Some(true),
            state: item["snapstate"].as_str().map(str::to_owned),
        });
    }
    let current = current.ok_or(INVALID)?;
    points.sort_unstable_by(|a, b| b.time.cmp(&a.time).then_with(|| a.name.cmp(&b.name)));
    Ok(Tree {
        points,
        parent: current["parent"]
            .as_str()
            .filter(|s| super::valid_label(s))
            .map(str::to_owned),
        revision: revision(current),
        running: flag(&current["running"]),
    })
}

impl Item {
    pub fn snapshot_allowed(&self) -> bool {
        self.snapshot
            && self.lock.is_none()
            && matches!(self.guest.status.as_str(), "running" | "stopped")
    }
}

impl Details {
    pub fn prepare(&self, item: &Item, name: &str, description: &str) -> Result<Create> {
        if !item.snapshot_allowed() {
            return Err("스냅샷 권한과 게스트 잠금 상태를 확인하세요.");
        }
        let config = self.config.as_ref().map_err(|e| *e)?;
        let tree = self.snapshots.as_ref().map_err(|e| *e)?;
        let revision = config
            .revision
            .as_ref()
            .filter(|r| {
                !config.locked
                    && tree.revision.as_ref() == Some(*r)
                    && tree.running == Some(item.guest.status == "running")
                    && tree.points.iter().all(|p| p.state.is_none())
            })
            .ok_or("구성이 바뀌었거나 작업 중입니다. 구성과 스냅샷을 다시 조회하세요.")?;
        let name = name.trim();
        let description = description.trim();
        if !(2..=40).contains(&name.len())
            || !name.as_bytes()[0].is_ascii_alphabetic()
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || matches!(
                name.to_ascii_lowercase().as_str(),
                "current" | "pending" | "vzdump"
            )
        {
            return Err(
                "영문으로 시작하는 2~40자의 영문·숫자·-·_를 사용하세요. 예약 이름은 제외됩니다.",
            );
        }
        if description.chars().count() > 200 || description.chars().any(char::is_control) {
            return Err("설명은 한 줄로 200자 이내로 입력하세요.");
        }
        if tree.points.iter().any(|p| p.name == name) {
            return Err("이미 있는 스냅샷 이름입니다.");
        }
        Ok(Create {
            name: name.into(),
            description: description.into(),
            revision: revision.clone(),
        })
    }
}

const CHANGED: &str = "대상, 구성 또는 권한이 변경되었습니다. 게스트를 다시 조회하세요.";
const UNCERTAIN: &str =
    "생성 결과를 확인하지 못했습니다. 재시도 전에 스냅샷과 작업 이력을 확인하세요.";

impl Client {
    pub fn guest_details(&self, guest: &Guest) -> Result<Details> {
        let item = self
            .list()?
            .into_iter()
            .find(|i| i.guest == *guest)
            .ok_or(CHANGED)?;
        Ok(self.read_details(&item))
    }

    fn read_details(&self, item: &Item) -> Details {
        let g = &item.guest;
        let path = format!("nodes/{}/{}/{}", g.node, g.kind, g.vmid);
        Details {
            config: self
                .get(&format!("{path}/config?current=1"))
                .and_then(configuration),
            snapshots: self.get(&format!("{path}/snapshot")).and_then(tree),
        }
    }

    pub fn snapshot(&self, guest: &Guest, create: &Create, selected: &Weak<()>) -> Result<()> {
        let item = self
            .list()?
            .into_iter()
            .find(|i| i.guest == *guest && i.snapshot_allowed())
            .ok_or(CHANGED)?;
        let fresh = self
            .read_details(&item)
            .prepare(&item, &create.name, &create.description)?;
        if selected.upgrade().is_none() || fresh.revision != create.revision {
            return Err(CHANGED);
        }
        let path = format!(
            "nodes/{}/{}/{}/snapshot",
            guest.node, guest.kind, guest.vmid
        );
        let response = self
            .api
            .agent
            .post(format!("{}/api2/json/{path}", self.api.origin))
            .header("Authorization", self.api.auth.clone())
            .send_form([
                ("snapname", fresh.name.as_str()),
                ("description", fresh.description.as_str()),
            ])
            .map_err(|e| match e {
                ureq::Error::StatusCode(401 | 403) => "VM.Snapshot 권한을 확인하세요.",
                ureq::Error::StatusCode(400 | 409) => {
                    "스냅샷 이름, 저장소 지원 여부와 잠금을 확인하세요."
                }
                _ => UNCERTAIN,
            })?;
        let data = decode(response).map_err(|_| UNCERTAIN)?;
        let upid = data
            .as_str()
            .filter(|s| s.len() < 512 && !s.chars().any(char::is_control))
            .ok_or(UNCERTAIN)?;
        let fields: Vec<_> = upid.split(':').collect();
        let expected = if guest.kind == "qemu" {
            "qmsnapshot"
        } else {
            "vzsnapshot"
        };
        if fields.len() < 8
            || fields[0] != "UPID"
            || fields[1] != guest.node
            || fields[5] != expected
            || fields[6] != guest.vmid.to_string()
        {
            return Err(UNCERTAIN);
        }
        let id = url::form_urlencoded::byte_serialize(upid.as_bytes()).collect::<String>();
        let path = format!("nodes/{}/tasks/{id}/status", guest.node);
        // POST는 한 번만 전송한다. 대기 시간이 지나도 서버 쪽 작업은 계속될 수 있다.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(90) {
            let status = self.get(&path).map_err(|_| UNCERTAIN)?;
            match status["status"].as_str() {
                Some("running") => std::thread::sleep(Duration::from_secs(2)),
                Some("stopped") if status["exitstatus"] == "OK" => return Ok(()),
                Some("stopped") => {
                    return Err(
                        "스냅샷 생성 실패 · 저장소 지원 여부와 Proxmox 작업 이력을 확인하세요.",
                    );
                }
                _ => return Err(UNCERTAIN),
            }
        }
        Err("서버가 요청을 접수했습니다. 작업 이력에서 완료 여부를 확인하세요.")
    }
}

#[cfg(test)]
mod device_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn root_first_and_port_numbers_are_numeric_within_each_device_type() {
        let cfg=configuration(json!({
            "net10":"bridge=vmbr0", "net2":"bridge=vmbr1",
            "mp10":"/private,mp=/ten","mp2":"/hidden,mp=/two,ro=1,backup=0","rootfs":"pool:subvol,size=8G",
            "net3":"link_down=1","sshkeys":"skip,backup=0","lock":"backup"
        })).unwrap();
        let names =
            |entries: &[(String, String)]| entries.iter().map(|d| d.0.clone()).collect::<Vec<_>>();
        assert_eq!(names(&cfg.disks), ["rootfs", "mp2", "mp10"]);
        assert_eq!(names(&cfg.networks), ["net2", "net3", "net10"]);
        assert_eq!(cfg.disks[1].1, "/two");
        assert_eq!(cfg.options.len(), 2);
        assert_eq!(cfg.options["mp2"], ["읽기 전용", "백업 제외"]);
        assert_eq!(cfg.options["net3"], ["연결 해제"]);
        assert!(cfg.locked);
    }

    #[test]
    fn labels_and_foreign_options_are_not_flags() {
        let cfg = configuration(json!({
            "mp0":"pool:disk,mp=/백업 제외,ro=0,backup=1,link_down=1",
            "net0":"name=연결 해제,bridge=vmbr0,link_down=0,backup=0,ro=1",
            "sata0":"pool:disk,serial=backup=0",
            "unknown0":"ro=1,backup=0"
        }))
        .unwrap();
        assert!(cfg.options.is_empty());
        assert_eq!(cfg.disks.len(), 2);
        assert!(cfg.disks[0].1.contains("/백업 제외"));
    }
}
