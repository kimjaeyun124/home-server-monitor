//! 이 프로세스에만 존재하는 서버와 게스트. ID는 삭제해도 재사용하지 않는다.
use crate::monitor::{CONTAINERS, Container, Status};
use std::collections::VecDeque;

pub type Result<T> = std::result::Result<T, &'static str>;
pub const PVE: &str = "Proxmox VE";
pub const SYSTEMS: [&str; 6] = [
    "Ubuntu Server",
    "Ubuntu Desktop",
    "Debian",
    "Fedora",
    "Linux",
    PVE,
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Operation {
    Start,
    Stop,
    Restart,
    Delete,
}

impl Operation {
    pub fn title(self) -> &'static str {
        match self {
            Self::Start => "시작",
            Self::Stop => "중지",
            Self::Restart => "재시작",
            Self::Delete => "삭제",
        }
    }
    pub fn available(self, status: Status) -> bool {
        match self {
            Self::Start | Self::Delete => status == Status::Stopped,
            Self::Stop | Self::Restart => status != Status::Stopped,
        }
    }
}

#[derive(Clone)]
pub struct Host {
    pub id: u32,
    pub name: String,
    pub kind: &'static str,
    pub parent: Option<u32>,
    pub running: bool,
    pub cores: u32,
    pub ram: u32,
    pub address: String,
    pub connection: &'static str,
    pub gateway: String,
    pub docker: bool,
    pub containers: Vec<Container>,
    pub unused: Vec<(&'static str, &'static str, u32)>,
    pub cleanup: bool,
    pub bridge: String,
    pub firewall: bool,
    pub policy: &'static str,
    pub storage: String,
    pub capacity: u32,
    pub used: u32,
}

impl Host {
    fn new(id: u32, name: &str, kind: &'static str, parent: Option<u32>) -> Self {
        let node = kind == PVE;
        let docker = !node;
        let mut containers = Vec::new();
        if docker {
            let presets: &[(&str, &str, &str)] = match id {
                101 => &[
                    (
                        "homeassistant",
                        "ghcr.io/home-assistant/home-assistant:stable",
                        "8123",
                    ),
                    ("hassio_supervisor", "hassio/supervisor:stable", "—"),
                    ("hassio_dns", "hassio/dns:latest", "—"),
                ],
                102 => &[
                    (
                        "immich-server",
                        "ghcr.io/immich-app/immich-server:release",
                        "2283",
                    ),
                    ("postgres", "postgres:16", "5432"),
                    ("redis", "redis:7-alpine", "6379"),
                ],
                103 => &[("jellyfin", "jellyfin/jellyfin:latest", "8096")],
                _ => &[],
            };
            if presets.is_empty() {
                containers.extend_from_slice(&CONTAINERS[..if id == 1 { 8 } else { 2 }]);
            } else {
                for (i, &(name, image, port)) in presets.iter().enumerate() {
                    containers.push(Container {
                        name,
                        image,
                        port,
                        memory_mib: [520, 120, 32][i],
                        ..CONTAINERS[i].clone()
                    });
                }
            }
        }
        Self {
            id,
            name: name.into(),
            kind,
            parent,
            running: true,
            cores: if node { 12 } else { 8 },
            ram: if node { 32 } else { 16 },
            address: format!("{name}.local"),
            connection: "로컬",
            gateway: "192.0.2.1".into(),
            docker,
            containers,
            cleanup: false,
            unused: vec![
                ("이미지", "nginx:1.24", 1),
                ("이미지", "postgres:14", 2),
                ("볼륨", "backup_old", 9),
            ],
            bridge: "vmbr0".into(),
            firewall: true,
            policy: "DROP",
            storage: "local-lvm".into(),
            capacity: if id == 1 { 2000 } else { 1000 },
            used: if id == 1 { 1720 } else { 360 },
        }
    }

    pub fn running_count(&self) -> usize {
        self.containers
            .iter()
            .filter(|c| c.status == Status::Running)
            .count()
    }

    pub fn control(&mut self, name: &str, op: Operation) -> Result<()> {
        if !self.running || !self.docker {
            return Err("Docker를 사용할 수 없는 대상입니다.");
        }
        let index = self
            .containers
            .iter()
            .position(|c| c.name == name)
            .ok_or("컨테이너가 없습니다.")?;
        let item = &mut self.containers[index];
        if !op.available(item.status) {
            return Err("현재 컨테이너 상태에서 실행할 수 없습니다.");
        }
        match op {
            Operation::Delete if !self.cleanup => {
                return Err("이 서버의 설정에서 Docker 정리를 허용하세요.");
            }
            Operation::Delete => {
                self.containers.remove(index);
            }
            Operation::Stop => item.status = Status::Stopped,
            Operation::Start | Operation::Restart => {
                item.status = Status::Running;
                if item.memory_mib == 0 {
                    item.memory_mib = 96;
                    item.share = 0.7;
                }
            }
        }
        Ok(())
    }

    pub fn clean(&mut self, names: &[&str]) -> Result<u32> {
        if !self.running || !self.docker || !self.cleanup {
            return Err("이 서버의 Docker 정리가 꺼져 있습니다.");
        }
        if names.is_empty()
            || names
                .iter()
                .any(|n| !self.unused.iter().any(|(_, key, _)| n == key))
        {
            return Err("사용하지 않는 항목을 선택하세요.");
        }
        let before = self.used;
        self.unused.retain(|(_, n, gb)| {
            if names.contains(n) {
                self.used = self.used.saturating_sub(*gb);
                false
            } else {
                true
            }
        });
        Ok(before - self.used)
    }

    pub fn resources(&mut self, cores: u32, ram: u32) -> Result<()> {
        if !(1..=64).contains(&cores) || !(1..=256).contains(&ram) {
            return Err("CPU는 1~64코어, 메모리는 1~256 GiB로 입력하세요.");
        }
        if self.parent.is_some() {
            // 작은 게스트에서도 예시 컨테이너의 합이 게스트 메모리를 넘지 않게 한다.
            let limit = ram * 512 / self.containers.len().max(1) as u32;
            for c in &mut self.containers {
                c.memory_mib = c.memory_mib.min(limit);
            }
        }
        self.cores = cores;
        self.ram = ram;
        Ok(())
    }
}

#[derive(Clone)]
pub struct CopyPoint {
    pub id: u32,
    pub label: String,
    pub backup: bool,
    pub source: u32,
    pub state: Host,
}

pub struct Event {
    at: std::time::Instant,
    pub target: String,
    pub detail: String,
    container: Option<(u32, &'static str)>,
}

impl Event {
    pub fn age(&self) -> String {
        match self.at.elapsed().as_secs() {
            0..=4 => "방금".into(),
            s @ 5..=59 => format!("{s}초 전"),
            s @ 60..=3599 => format!("{}분 전", s / 60),
            s => format!("{}시간 전", s / 3600),
        }
    }
}

pub struct Lab {
    pub hosts: Vec<Host>,
    pub active: u32,
    next: u32,
    pub copies: Vec<CopyPoint>,
    pub events: VecDeque<Event>,
}

impl Lab {
    pub fn demo() -> Self {
        let mut hosts = vec![
            Host::new(1, "G10", SYSTEMS[0], None),
            Host::new(2, "ubuntu-home", SYSTEMS[1], None),
            Host::new(3, "pve-01", PVE, None),
            Host::new(4, "pve-02", PVE, None),
        ];
        for (id, name, kind, node, ram) in [
            (101, "home-assistant", "VM", 3, 4),
            (102, "ubuntu-services", "VM", 4, 8),
            (103, "media", "LXC", 3, 4),
        ] {
            let mut host = Host::new(id, name, kind, Some(node));
            host.resources(2, ram).unwrap();
            hosts.push(host);
        }
        let mut lab = Self {
            hosts,
            active: 1,
            next: 104,
            copies: Vec::new(),
            events: VecDeque::new(),
        };
        lab.copy(101, false, "설치 직후").unwrap();
        lab.copy(102, true, "야간 백업").unwrap();
        lab.log("G10", "데모 시작", None);
        lab
    }
    fn allocate(&mut self) -> u32 {
        let id = self.next;
        self.next += 1;
        id
    }
    pub fn current(&self) -> &Host {
        self.host(self.active).expect("선택된 서버")
    }
    pub fn current_mut(&mut self) -> &mut Host {
        self.get_mut(self.active).expect("선택된 서버")
    }
    pub fn host(&self, id: u32) -> Result<&Host> {
        self.hosts
            .iter()
            .find(|h| h.id == id)
            .ok_or("대상을 찾을 수 없습니다.")
    }
    pub fn via_tunnel(&self, id: u32) -> Result<bool> {
        let host = self.host(id)?;
        let endpoint = match host.parent {
            Some(node) => self.host(node)?,
            None => host,
        };
        Ok(endpoint.connection == "Cloudflare Tunnel")
    }
    pub fn get_mut(&mut self, id: u32) -> Result<&mut Host> {
        self.hosts
            .iter_mut()
            .find(|h| h.id == id)
            .ok_or("대상을 찾을 수 없습니다.")
    }
    pub fn logs(&self, name: &'static str) -> impl Iterator<Item = &Event> {
        self.events
            .iter()
            .filter(move |e| e.container == Some((self.active, name)))
    }
    pub fn log(
        &mut self,
        target: impl Into<String>,
        detail: impl Into<String>,
        container: Option<(u32, &'static str)>,
    ) {
        self.events.push_front(Event {
            at: std::time::Instant::now(),
            target: target.into(),
            detail: detail.into(),
            container,
        });
        self.events.truncate(100);
    }
    pub fn validate_name(&self, id: u32, name: &str) -> Result<()> {
        if name.is_empty()
            || name.chars().count() > 32
            || !name
                .chars()
                .all(|ch| ch.is_alphanumeric() || "._-".contains(ch))
        {
            return Err("이름은 문자·숫자·점·하이픈·밑줄로 1~32자까지 입력하세요.");
        }
        if self
            .hosts
            .iter()
            .any(|h| h.id != id && h.name.eq_ignore_ascii_case(name))
        {
            return Err("이미 사용 중인 이름입니다.");
        }
        Ok(())
    }
    pub fn add(
        &mut self,
        name: &str,
        kind: &'static str,
        node: Option<u32>,
        cores: u32,
        ram: u32,
    ) -> Result<u32> {
        self.validate_name(0, name)?;
        if self.hosts.len() >= 64 {
            return Err("데모에서는 최대 64대까지 만들 수 있습니다.");
        }
        if let Some(parent) = node {
            let host = self.host(parent)?;
            if host.kind != PVE || !matches!(kind, "VM" | "LXC") {
                return Err("Proxmox 노드에서 VM 또는 LXC를 선택하세요.");
            }
            if cores > host.cores || ram > host.ram {
                return Err("노드가 제공하는 자원을 초과합니다.");
            }
        } else if !SYSTEMS.contains(&kind) {
            return Err("서버 유형을 선택하세요.");
        }
        let mut host = Host::new(self.next, name, kind, node);
        host.resources(cores, ram)?;
        host.running = node.is_none();
        let id = self.allocate();
        self.hosts.push(host);
        Ok(id)
    }
    pub fn change_state(&mut self, id: u32, op: Operation) -> Result<()> {
        let host = self.host(id)?;
        if op == Operation::Delete {
            if id == 1 || self.active == id {
                return Err("기본 서버 또는 현재 대상은 삭제할 수 없습니다.");
            }
            if self.hosts.iter().any(|h| h.parent == Some(id)) {
                return Err("하위 게스트가 있는 노드는 삭제할 수 없습니다.");
            }
            if host.parent.is_some() && host.running {
                return Err("게스트를 먼저 중지하세요.");
            }
            self.hosts.retain(|h| h.id != id);
            self.copies.retain(|p| p.source != id);
            return Ok(());
        }
        if host.parent.is_none() || id == self.active {
            return Err("다른 대상에서 게스트를 선택하세요.");
        }
        if !op.available(if host.running {
            Status::Running
        } else {
            Status::Stopped
        }) {
            return Err("게스트 상태를 다시 확인하세요.");
        }
        self.get_mut(id)?.running = op != Operation::Stop;
        Ok(())
    }
    pub fn copy(&mut self, id: u32, backup: bool, label: &str) -> Result<()> {
        let state = self.host(id)?.clone();
        if state.parent.is_none() || label.is_empty() || label.chars().count() > 36 {
            return Err("게스트와 1~36자 기록 이름을 확인하세요.");
        }
        if self.copies.len() >= 100 {
            return Err("저장된 복사본이 100개입니다. 기존 항목을 정리하세요.");
        }
        let key = self.allocate();
        self.copies.push(CopyPoint {
            id: key,
            label: label.to_string(),
            backup,
            source: id,
            state,
        });
        Ok(())
    }
    pub fn restore(&mut self, key: u32, new_name: &str) -> Result<u32> {
        let copy = self
            .copies
            .iter()
            .find(|p| p.id == key)
            .ok_or("복사본이 없습니다.")?;
        let mut state = copy.state.clone();
        let original = self.host(copy.source)?;
        state.running = false;
        state.cleanup = false;
        if copy.backup {
            if self.hosts.len() >= 64 {
                return Err("먼저 사용하지 않는 대상을 정리하세요.");
            }
            self.validate_name(0, new_name)?;
            state.id = self.allocate();
            state.name = new_name.into();
            state.address = format!("{new_name}.local");
            let id = state.id;
            self.hosts.push(state);
            Ok(id)
        } else {
            if original.running {
                return Err("스냅샷으로 복원하려면 게스트를 먼저 중지하세요.");
            }
            self.validate_name(state.id, &state.name)?;
            let id = state.id;
            *self.get_mut(id)? = state;
            Ok(id)
        }
    }
}
