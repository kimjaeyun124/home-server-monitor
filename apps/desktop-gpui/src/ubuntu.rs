//! 기존 Mac 앱의 G10 프로필은 변경하지 않는다. 데모 Lab과 자격 증명을 공유하지 않는다.
use security_framework::os::macos::{
    keychain::{SecKeychain, SecPreferencesDomain},
    passwords::find_generic_password,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    ffi::{CString, c_char},
    fs,
    sync::{Arc, Weak},
    time::Duration,
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use url::Url;

const SERVICE: &str = "com.homeservermonitor.desktop";
pub const INTERVAL: u64 = 5;
const PROFILE_PIN: Option<&str> = option_env!("HSM_G10_PROFILE_SHA256");

unsafe extern "C" {
    fn hsm_read_g10(
        requirement: *const c_char,
        account: *const c_char,
        origin: *const c_char,
        output: *mut u8,
        capacity: usize,
    ) -> usize;
}

#[derive(Clone, PartialEq)]
pub struct Profile {
    id: String,
    pub origin: String,
}

impl Profile {
    pub fn load() -> Option<Self> {
        let path = std::env::home_dir()?
            .join("Library/Application Support")
            .join(SERVICE)
            .join("config.json");
        Self::parse(&fs::read(path).ok()?, PROFILE_PIN)
    }

    fn parse(bytes: &[u8], pin: Option<&str>) -> Option<Self> {
        let config: serde_json::Value = serde_json::from_slice(bytes).ok()?;
        let id = config["activeServerId"].as_str()?;
        let mut matches = config["servers"]
            .as_array()?
            .iter()
            .filter(|s| s["id"] == id);
        let server = matches.next()?;
        let address = server["baseUrl"].as_str()?;
        let url = Url::parse(address).ok()?;
        let origin = url.origin().ascii_serialization();
        let host = url.domain()?;
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
            || matches.next().is_some()
            || server["name"] != "G10"
            || server["tokenStored"] != true
            || server["cloudflareSshHost"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
            || url.scheme() != "https"
            || url.port().is_some()
            || !host.ends_with(".ts.net")
            || host.split('.').count() != 4
            || host.split('.').any(|s| s.is_empty())
            || (address != origin && address != format!("{origin}/"))
        {
            return None;
        }
        // 자동 연결은 빌드 때 확인한 프로필과 HTTPS 원본이 모두 일치할 때만 허용한다.
        if let Some(pin) = pin {
            let digest = Sha256::digest(format!("{id}\n{origin}"));
            let mut expected = String::with_capacity(64);
            for byte in digest {
                use std::fmt::Write;
                write!(&mut expected, "{byte:02x}").ok()?;
            }
            if expected != pin {
                return None;
            }
        }
        Some(Self {
            id: id.into(),
            origin,
        })
    }

    pub fn auto_connect() -> bool {
        PROFILE_PIN.is_some()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(deserialize_with = "measurement_time")]
    pub collected_at: OffsetDateTime,
    pub system: System,
    pub docker: Option<Docker>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct System {
    #[serde(deserialize_with = "host_field")]
    pub hostname: String,
    #[serde(deserialize_with = "host_field")]
    pub operating_system: String,
    pub uptime_seconds: Option<u64>,
    pub cpu: Cpu,
    pub memory: Usage,
    pub disks: Option<Vec<Disk>>,
    networks: Option<Vec<Network>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cpu {
    pub usage_percent: Option<f32>,
    pub temperature_celsius: Option<f32>,
    pub logical_cores: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub usage_percent: Option<f32>,
    used_bytes: Option<u64>,
    total_bytes: Option<u64>,
}

impl Usage {
    pub fn size(&self) -> String {
        match (self.used_bytes, self.total_bytes) {
            (Some(used), Some(total)) if total > 0 => {
                format!("{:.1} / {:.1} GiB", gib(used), gib(total))
            }
            _ => "—".into(),
        }
    }
}

fn gib(bytes: u64) -> f64 {
    bytes as f64 / 1073741824.
}

#[derive(Deserialize)]
pub struct Disk {
    pub mountpoint: String,
    #[serde(flatten)]
    pub usage: Usage,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Network {
    receive_bytes_per_second: Option<f64>,
    send_bytes_per_second: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Docker {
    available: bool,
    #[serde(default)]
    pub control_enabled: bool,
    pub total_containers: usize,
    pub running_containers: usize,
    pub containers: Option<Vec<Container>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Container {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: Option<String>,
    pub ports: Option<Vec<Port>>,
    pub restart_count: Option<u64>,
    pub health: Option<String>,
    pub started_at: Option<String>,
    pub cpu_percent: Option<f32>,
    pub memory_bytes: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Port {
    pub host_port: u16,
    pub container_port: u16,
    pub protocol: String,
}

impl Container {
    pub fn ports_label(&self) -> String {
        let mut ports: Vec<_> = self
            .ports
            .iter()
            .flatten()
            .filter(|p| p.host_port != 0)
            .map(|p| format!("{} → {}/{}", p.host_port, p.container_port, p.protocol))
            .collect();
        ports.sort();
        ports.dedup();
        if ports.is_empty() {
            "—".to_owned()
        } else {
            ports.join(", ")
        }
    }

    pub fn state_label(&self) -> &str {
        match self.state.as_str() {
            "running" => "실행 중",
            "exited" | "stopped" => "정지",
            "restarting" => "재시작 중",
            "paused" => "일시 정지",
            "created" => "생성됨",
            "dead" => "종료됨",
            other => other,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DockerAction {
    Start,
    Stop,
    Restart,
}

impl DockerAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "시작",
            Self::Stop => "중지",
            Self::Restart => "재시작",
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        }
    }

    pub fn allowed(self, c: &Container) -> bool {
        match self {
            Self::Start => matches!(c.state.as_str(), "exited" | "stopped" | "created"),
            Self::Stop | Self::Restart => c.state == "running",
        }
    }
}

// 확인을 기다리는 사이 같은 이름의 컨테이너가 교체되거나 재시작될 수 있다.
#[derive(Clone, PartialEq, Eq)]
pub struct ControlRequest {
    pub id: String,
    pub name: String,
    pub action: DockerAction,
    state: String,
    started_at: Option<String>,
}

impl ControlRequest {
    pub fn new(c: &Container, action: DockerAction) -> Self {
        Self {
            id: c.id.clone(),
            name: c.name.clone(),
            action,
            state: c.state.clone(),
            started_at: c.started_at.clone(),
        }
    }

    pub fn matches(&self, s: &Snapshot) -> bool {
        if !s.control_enabled()
            || !crate::ssh::valid_id(&self.id)
            || (OffsetDateTime::now_utc() - s.collected_at)
                .whole_seconds()
                .unsigned_abs()
                > 45
        {
            return false;
        }
        let mut matches = s.containers().iter().filter(|c| c.id == self.id);
        matches.next().is_some_and(|c| {
            c.name == self.name
                && c.state == self.state
                && c.started_at == self.started_at
                && self.action.allowed(c)
        }) && matches.next().is_none()
    }
}

pub fn value(number: Option<f32>, unit: &str) -> String {
    number.map_or_else(|| "—".into(), |n| format!("{n:.1}{unit}"))
}

pub fn clock(t: OffsetDateTime) -> String {
    let t = t.to_offset(time::UtcOffset::from_hms(9, 0, 0).unwrap());
    format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())
}

fn measurement_time<'de, D: serde::Deserializer<'de>>(d: D) -> Result<OffsetDateTime, D::Error> {
    OffsetDateTime::parse(&String::deserialize(d)?, &Rfc3339).map_err(serde::de::Error::custom)
}

// 에이전트가 첫 수집 전 보내는 null도 아래의 호스트 확인을 통과할 수 없다.
fn host_field<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

impl Snapshot {
    fn parse(bytes: &[u8], now: OffsetDateTime) -> Result<Self, Failure> {
        let snap: Self = serde_json::from_slice(bytes).map_err(|err| {
            if err.is_eof() {
                Failure::Interrupted
            } else {
                Failure::Invalid
            }
        })?;
        if snap.system.operating_system.trim().is_empty() || snap.system.hostname.trim().is_empty()
        {
            return Err(Failure::NotReady);
        }
        if !snap
            .system
            .operating_system
            .to_ascii_lowercase()
            .contains("ubuntu")
        {
            return Err(Failure::Invalid);
        }
        if (now - snap.collected_at).whole_seconds().unsigned_abs() > 45 {
            return Err(Failure::Stale);
        }
        Ok(snap)
    }

    pub fn metrics(&self) -> [Option<f32>; 3] {
        [
            self.system.cpu.usage_percent,
            self.system.cpu.temperature_celsius,
            self.system.memory.usage_percent,
        ]
    }

    pub fn traffic(&self) -> [String; 2] {
        let speed = |get: fn(&Network) -> Option<f64>| {
            let sum = self
                .system
                .networks
                .iter()
                .flatten()
                .filter_map(get)
                .reduce(|a, b| a + b);
            match sum {
                Some(n) if n >= 1_000_000. => format!("{:.1} MB/s", n / 1_000_000.),
                Some(n) if n >= 1000. => format!("{:.1} KB/s", n / 1000.),
                Some(n) => format!("{n:.0} B/s"),
                None => "—".into(),
            }
        };
        [
            speed(|n| n.receive_bytes_per_second),
            speed(|n| n.send_bytes_per_second),
        ]
    }

    pub fn disks(&self) -> &[Disk] {
        self.system.disks.as_deref().unwrap_or_default()
    }
    pub fn docker(&self) -> Option<&Docker> {
        self.docker.as_ref().filter(|d| d.available)
    }
    pub fn control_enabled(&self) -> bool {
        self.system.hostname == "g10-server" && self.docker().is_some_and(|d| d.control_enabled)
    }
    pub fn containers(&self) -> &[Container] {
        self.docker()
            .and_then(|d| d.containers.as_deref())
            .unwrap_or_default()
    }
    pub fn docker_label(&self) -> String {
        self.docker().map_or_else(
            || "조회 불가".into(),
            |d| {
                format!(
                    "{}개 중 {}개 실행 중",
                    d.total_containers, d.running_containers
                )
            },
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Failure {
    Profile,
    Keychain,
    Auth,
    Offline,
    Interrupted,
    NotReady,
    UnexpectedStatus(u16),
    Oversize,
    Invalid,
    Stale,
}

impl Failure {
    pub fn message(self) -> &'static str {
        match self {
            Self::Profile => "G10 등록 정보가 변경되었습니다. 기존 앱의 활성 서버를 확인하세요.",
            Self::Keychain if Profile::auto_connect() => {
                "Home Server Keychain Helper의 키체인 접근 권한과 G10 토큰을 확인한 뒤 다시 연결하세요."
            }
            Self::Keychain => "키체인 열기 실패 · G10 토큰과 접근 허용 여부를 확인하세요.",
            Self::Auth => "인증 거부 · 기존 앱에서 G10 토큰을 확인하세요.",
            Self::Offline => "G10에 연결할 수 없습니다. Tailscale과 서버 상태를 확인하세요.",
            Self::Interrupted => "G10에서 측정값을 끝까지 받지 못했습니다.",
            Self::NotReady => "G10 에이전트에서 서버 정보를 기다리고 있습니다.",
            Self::UnexpectedStatus(_) => "G10 측정 API의 응답 상태를 확인하세요.",
            Self::Oversize => "G10 측정값이 앱의 수신 한도(2 MiB)를 초과했습니다.",
            Self::Invalid => "G10 응답이 Ubuntu 에이전트의 측정값 형식과 일치하지 않습니다.",
            Self::Stale => "측정 시각이 현재와 다릅니다. 서버의 시계와 수집 상태를 확인하세요.",
        }
    }
    pub fn retry(self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Stale | Self::Interrupted | Self::NotReady
        )
    }
}

pub struct Client {
    profile: Profile,
    agent: ureq::Agent,
    auth: ureq::http::HeaderValue,
}

fn authorization(profile: &Profile) -> Result<ureq::http::HeaderValue, Failure> {
    let mut bytes = b"Bearer ".to_vec();
    let offset = bytes.len();
    if Profile::auto_connect() {
        // 개인용 앱은 빌드 때 서명을 검증한 보조 프로그램의 응답만 사용한다.
        // 오류가 나도 메인 앱에서 키체인 접근을 다시 요청하지 않는다.
        let hash = option_env!("HSM_G10_HELPER_CDHASH").ok_or(Failure::Keychain)?;
        if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Failure::Keychain);
        }
        let requirement =
            CString::new(format!("cdhash H\"{hash}\"")).map_err(|_| Failure::Keychain)?;
        let id = CString::new(profile.id.as_str()).map_err(|_| Failure::Profile)?;
        let origin = CString::new(profile.origin.as_str()).map_err(|_| Failure::Profile)?;
        bytes.resize(offset + 8192, 0);
        let output = &mut bytes[offset..];
        // SAFETY: 문자열과 버퍼는 호출 동안 유효하며 응답은 용량 안에서 동기 복사된다.
        let count = unsafe {
            hsm_read_g10(
                requirement.as_ptr(),
                id.as_ptr(),
                origin.as_ptr(),
                output.as_mut_ptr(),
                output.len(),
            )
        };
        bytes.truncate(offset + count);
    } else {
        let login = SecKeychain::default_for_domain(SecPreferencesDomain::User)
            .map_err(|_| Failure::Keychain)?;
        let (key, _) = find_generic_password(Some(&[login]), SERVICE, &profile.id)
            .map_err(|_| Failure::Keychain)?;
        bytes.extend_from_slice(&key);
    }
    let result = if bytes.len() > offset && bytes[offset..].iter().all(u8::is_ascii_graphic) {
        ureq::http::HeaderValue::from_bytes(&bytes).map_err(|_| Failure::Keychain)
    } else {
        Err(Failure::Keychain)
    };
    bytes.fill(0);
    let mut auth = result?;
    auth.set_sensitive(true);
    Ok(auth)
}

impl Client {
    pub fn open(profile: Profile) -> Result<Self, Failure> {
        if Profile::load().as_ref() != Some(&profile) {
            return Err(Failure::Profile);
        }
        let auth = authorization(&profile)?;
        if Profile::load().as_ref() != Some(&profile) {
            return Err(Failure::Profile);
        }
        let agent = ureq::Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .provider(TlsProvider::NativeTls)
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .timeout_global(Some(Duration::from_secs(10)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self {
            profile,
            agent,
            auth,
        })
    }

    pub fn snapshot(&self) -> Result<Snapshot, Failure> {
        if Profile::load().as_ref() != Some(&self.profile) {
            return Err(Failure::Profile);
        }
        let mut response = self
            .agent
            .get(format!("{}/api/v1/system/snapshot", self.profile.origin))
            .header("Authorization", self.auth.clone())
            .header("Accept", "application/json")
            .call()
            .map_err(|_| Failure::Offline)?;
        match response.status().as_u16() {
            200 => {}
            204 => return Err(Failure::NotReady),
            401 | 403 => return Err(Failure::Auth),
            408 | 429 | 500..=599 => return Err(Failure::Offline),
            code => return Err(Failure::UnexpectedStatus(code)),
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_to_vec()
            .map_err(|err| match err {
                ureq::Error::BodyExceedsLimit(_) => Failure::Oversize,
                _ => Failure::Interrupted,
            })?;
        Snapshot::parse(&bytes, OffsetDateTime::now_utc())
    }

    pub fn control(
        &self,
        request: &ControlRequest,
        session: &Weak<()>,
    ) -> Result<(), &'static str> {
        const UNKNOWN: &str =
            "결과를 확인할 수 없습니다. 다시 실행하기 전에 상태와 로그를 확인하세요.";
        let current = self.snapshot().map_err(|err| err.message())?;
        if !request.matches(&current) {
            return Err("대상이나 제어 권한이 변경되어 요청을 취소했습니다.");
        }
        if session.upgrade().is_none() || Profile::load().as_ref() != Some(&self.profile) {
            return Err("G10 연결이 변경되어 요청을 취소했습니다.");
        }
        let action = request.action.path();
        // 에이전트 종료 유예 시간은 최대 140초다. 응답이 유실돼도 POST를 재전송하지 않는다.
        let mut response = self
            .agent
            .post(format!(
                "{}/api/v1/docker/containers/{}/{action}",
                self.profile.origin, request.id
            ))
            .config()
            .timeout_global(Some(Duration::from_secs(150)))
            .build()
            .header("Authorization", self.auth.clone())
            .header("Accept", "application/json")
            .send_empty()
            .map_err(|_| UNKNOWN)?;
        match response.status().as_u16() {
            200 => {}
            401 => return Err(Failure::Auth.message()),
            403 => return Err("G10 에이전트 또는 Docker 프록시에서 제어를 허용하지 않습니다."),
            404 => return Err("G10에서 해당 컨테이너를 찾을 수 없습니다."),
            409 => return Err("다른 작업이 진행 중이거나 컨테이너 상태가 변경되었습니다."),
            429 => return Err("요청이 많습니다. 잠시 후 다시 시도하세요."),
            _ => return Err(UNKNOWN),
        }
        let bytes = response
            .body_mut()
            .with_config()
            .limit(8192)
            .read_to_vec()
            .map_err(|_| UNKNOWN)?;
        let result: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| UNKNOWN)?;
        if result["ok"] != true
            || result["id"].as_str() != Some(request.id.as_str())
            || result["action"] != action
        {
            return Err(UNKNOWN);
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Live {
    pub session: Arc<()>,
    pub client: Weak<Client>,
    pub control_running: bool,
    pub control_notice: Option<String>,
    control_sample: Option<OffsetDateTime>,
    pub latest: Option<Snapshot>,
    pub tailscale_hint: Option<&'static str>,
    pub tailscale_recovery: crate::tailscale::Recovery,
    pub error: Option<Failure>,
    pub events: VecDeque<(OffsetDateTime, String)>,
    history: VecDeque<[Option<f32>; 3]>,
}

impl Live {
    pub fn recovery_due(&self, personal: bool, now: std::time::Instant) -> Option<Weak<()>> {
        if personal && matches!(self.error, Some(Failure::Offline | Failure::Interrupted)) {
            return self.tailscale_recovery.due(now);
        }
        None
    }

    pub fn note_tailscale(&mut self, vpn: crate::tailscale::Startup, initial: bool) {
        use crate::tailscale::Startup;
        if !initial || vpn != Startup::Running {
            self.tailscale_recovery.checked(std::time::Instant::now());
        }
        let hint = vpn.hint();
        if initial || vpn == Startup::Started || hint.is_some() && hint != self.tailscale_hint {
            self.record(vpn.message().into());
        }
        self.tailscale_hint = hint;
    }

    pub fn control_blocker(&self) -> Option<&'static str> {
        if self.control_running {
            return Some("G10에서 Docker 작업을 처리하고 있습니다.");
        }
        let Some(s) = &self.latest else {
            return Some("G10 연결 상태를 확인하세요.");
        };
        if !s.control_enabled() {
            return Some("G10 에이전트에서 Docker 제어를 허용하지 않습니다.");
        }
        if self
            .control_sample
            .is_some_and(|last| s.collected_at <= last)
        {
            return Some("작업 후 새 측정값을 기다리고 있습니다.");
        }
        None
    }

    pub fn finish_control(&mut self, request: &ControlRequest, result: Result<(), &'static str>) {
        self.control_running = false;
        self.control_sample = self.latest.as_ref().map(|s| s.collected_at);
        let description = match result {
            Ok(()) => "완료",
            Err(reason) => reason,
        };
        let text = format!(
            "G10 · {} · {}  {}",
            request.name,
            request.action.label(),
            description
        );
        self.record(text.clone());
        self.control_notice = Some(text);
    }

    pub fn record(&mut self, text: String) {
        self.events.push_front((OffsetDateTime::now_utc(), text));
        self.events.truncate(100);
    }

    pub fn can_reconnect(&self) -> bool {
        !self.control_running && self.error.is_some_and(|err| !err.retry())
    }

    pub fn status(&self, paused: bool) -> &'static str {
        if paused {
            return "일시 정지";
        }
        match self.error {
            Some(Failure::NotReady) => "수집 대기",
            Some(Failure::Interrupted) => "재시도 중",
            Some(Failure::UnexpectedStatus(_) | Failure::Oversize | Failure::Invalid) => {
                "응답 오류"
            }
            Some(_) => "연결 끊김",
            None if self.latest.is_some() => "연결됨",
            None => "연결 중",
        }
    }

    pub fn accept(&mut self, result: Result<Snapshot, Failure>) {
        match result {
            Ok(s) => {
                self.tailscale_hint = None;
                if self.latest.is_none() {
                    self.tailscale_recovery = Default::default();
                    eprintln!("G10 · Ubuntu 실측 연결됨");
                    self.record("G10 실시간 조회 연결됨".into());
                } else if let Some(previous) = &self.latest
                    && previous.docker().is_some()
                    && s.docker().is_some()
                    && previous.collected_at != s.collected_at
                {
                    let before: std::collections::HashMap<_, _> = previous
                        .containers()
                        .iter()
                        .filter(|c| !c.id.is_empty())
                        .map(|c| (c.id.as_str(), c))
                        .collect();
                    let changes: Vec<_> = s
                        .containers()
                        .iter()
                        .filter_map(|c| {
                            let old = before.get(c.id.as_str())?;
                            if old.state != c.state {
                                Some(format!(
                                    "{}  ·  {} → {}",
                                    c.name,
                                    old.state_label(),
                                    c.state_label()
                                ))
                            } else if c.started_at.is_some() && old.started_at != c.started_at {
                                Some(format!("{}  ·  재시작 감지", c.name))
                            } else {
                                None
                            }
                        })
                        .collect();
                    for change in changes {
                        self.record(change);
                    }
                }
                if self
                    .latest
                    .as_ref()
                    .is_none_or(|prev| prev.collected_at != s.collected_at)
                {
                    if self.history.len() >= 60 / INTERVAL as usize {
                        self.history.pop_front();
                    }
                    self.history.push_back(s.metrics());
                }
                self.latest = Some(s);
                self.error = None;
            }
            Err(err) => {
                if self.error != Some(err) {
                    eprintln!("G10 · {}", err.message());
                    self.record(err.message().into());
                }
                self.latest = None;
                self.history.clear();
                self.error = Some(err);
            }
        }
    }

    pub fn series(&self, index: usize) -> Vec<f32> {
        self.history
            .iter()
            .filter_map(|point| point[index])
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "11111111-2222-3333-4444-555555555555";
    const ORIGIN: &str = "https://demo.example.ts.net";
    const PIN: &str = "eedfa7b9891c5034c41e7530fc8c379ff31fb8d497350c5606f4529476395e26";

    fn config(address: &str) -> serde_json::Value {
        json!({"activeServerId": ID, "servers":[{"id":ID,"name":"G10","tokenStored":true,"baseUrl":address}]})
    }

    #[test]
    fn requires_active_unique_profile_and_matching_origin_before_keychain() {
        let parse = |v: serde_json::Value| Profile::parse(v.to_string().as_bytes(), Some(PIN));
        assert_eq!(parse(config(&format!("{ORIGIN}/"))).unwrap().origin, ORIGIN);
        assert!(parse(config("https://elsewhere.example.ts.net")).is_none());
        let mut changed = config(ORIGIN);
        changed["servers"][0]["id"] = json!("22222222-2222-3333-4444-555555555555");
        changed["activeServerId"] = changed["servers"][0]["id"].clone();
        assert!(parse(changed).is_none());
        let mut duplicate = config(ORIGIN);
        let copy = duplicate["servers"][0].clone();
        duplicate["servers"].as_array_mut().unwrap().push(copy);
        assert!(parse(duplicate).is_none());
        for (key, value) in [
            ("tokenStored", json!(false)),
            ("name", json!("other")),
            ("cloudflareSshHost", json!("tunnel")),
        ] {
            let mut v = config(ORIGIN);
            v["servers"][0][key] = value;
            assert!(parse(v).is_none());
        }
    }

    #[test]
    fn rejects_ambiguous_and_non_tailnet_destinations_even_on_manual_connect() {
        for url in [
            "http://demo.example.ts.net",
            "https://user@demo.example.ts.net",
            "https://demo.example.ts.net:8888",
            "https://demo.example.ts.net/path",
            "https://demo.example.ts.net?query",
            "https://demo.example.ts.net/#secret",
            "https://demo.example.ts.net.bad.example",
            "https://demo.ts.net",
            "https://127.0.0.1",
        ] {
            assert!(
                Profile::parse(config(url).to_string().as_bytes(), None).is_none(),
                "{url}"
            );
        }
    }

    fn snapshot(second: u8) -> serde_json::Value {
        json!({
            "collectedAt":format!("2026-01-01T00:00:{second:02}.123456789Z"),
            "system":{"hostname":"demo","operatingSystem":"Ubuntu 24.04 LTS",
                "cpu":{"usagePercent":second,"temperatureCelsius":null},"memory":{"usedBytes":1073741824,"totalBytes":4294967296_u64,"usagePercent":25},
                "networks":[{"receiveBytesPerSecond":2000},{"receiveBytesPerSecond":3500}],"disks":null},
            "docker":{"available":false,"totalContainers":0,"runningContainers":0,"containers":null}
        })
    }

    fn parse(v: serde_json::Value) -> Result<Snapshot, Failure> {
        Snapshot::parse(
            v.to_string().as_bytes(),
            OffsetDateTime::parse("2026-01-01T00:00:20Z", &Rfc3339).unwrap(),
        )
    }

    #[test]
    fn no_demo_values_for_missing_sensors_or_docker() {
        let s = parse(snapshot(15)).unwrap();
        assert_eq!(s.metrics(), [Some(15.), None, Some(25.)]);
        assert_eq!(s.system.memory.size(), "1.0 / 4.0 GiB");
        assert_eq!(s.traffic(), ["5.5 KB/s", "—"]);
        assert!(s.disks().is_empty());
        assert_eq!(s.docker_label(), "조회 불가");
        assert!(s.containers().is_empty());
    }

    #[test]
    fn rejects_stale_samples_invalid_json_and_non_ubuntu_responses() {
        let mut old = snapshot(1);
        old["collectedAt"] = json!("2025-12-31T23:55:00Z");
        assert!(matches!(parse(old), Err(Failure::Stale)));
        let mut wrong = snapshot(1);
        wrong["system"]["operatingSystem"] = json!("Proxmox");
        assert!(matches!(parse(wrong), Err(Failure::Invalid)));
        assert!(matches!(parse(json!({})), Err(Failure::Invalid)));
        assert!(Failure::Offline.retry() && Failure::Stale.retry());
        assert!(!Failure::Keychain.retry() && !Failure::Profile.retry() && !Failure::Auth.retry());
    }

    #[test]
    fn only_personal_transport_failures_schedule_tailscale_recovery() {
        let mut live = Live::default();
        let now = std::time::Instant::now();
        assert!(live.recovery_due(true, now).is_none());
        for error in [
            Failure::Profile,
            Failure::Keychain,
            Failure::Auth,
            Failure::NotReady,
            Failure::UnexpectedStatus(404),
            Failure::Oversize,
            Failure::Invalid,
            Failure::Stale,
        ] {
            live.accept(Err(error));
            assert!(live.recovery_due(true, now).is_none());
        }
        for error in [Failure::Offline, Failure::Interrupted] {
            live.accept(Err(error));
            assert!(live.recovery_due(false, now).is_none());
            assert!(live.recovery_due(true, now).is_some());
        }
    }

    #[test]
    fn new_measurement_rearms_recovery_without_replacing_the_session() {
        use crate::tailscale::Startup;
        let mut live = Live::default();
        let session = Arc::downgrade(&live.session);
        live.accept(parse(snapshot(1)));
        live.accept(Err(Failure::Offline));
        let now = std::time::Instant::now();
        let owner = live.recovery_due(true, now).unwrap();
        live.note_tailscale(Startup::Starting, false);
        let events = live.events.len();
        live.note_tailscale(Startup::Starting, false);
        assert_eq!(live.events.len(), events);
        assert!(live.recovery_due(true, now).is_none());
        assert!(live.latest.is_none());
        live.accept(parse(snapshot(2)));
        assert_eq!(live.status(false), "연결됨");
        assert!(live.tailscale_hint.is_none() && owner.upgrade().is_none());
        assert!(session.upgrade().is_some());
        live.accept(Err(Failure::Offline));
        assert!(live.recovery_due(true, now).is_some());
    }

    #[test]
    fn first_measurement_clears_the_startup_hint_for_future_outages() {
        let mut live = Live {
            tailscale_hint: Some("Tailscale 로그인 필요"),
            ..Live::default()
        };
        live.accept(Err(Failure::Offline));
        assert!(live.tailscale_hint.is_some());
        live.accept(parse(snapshot(1)));
        assert!(live.latest.is_some());
        live.accept(Err(Failure::Offline));
        assert!(live.tailscale_hint.is_none());
    }

    #[test]
    fn limited_live_history_is_cleared_on_errors_and_cannot_cross_sessions() {
        let mut live = Live::default();
        let previous = Arc::downgrade(&live.session);
        for second in 0..24 {
            live.accept(parse(snapshot(second)));
            live.accept(parse(snapshot(second)));
        }
        assert_eq!(
            live.series(0),
            (12..24).map(|n| n as f32).collect::<Vec<_>>()
        );
        assert_eq!(live.status(true), "일시 정지");
        live.accept(Err(Failure::Offline));
        assert!(live.latest.is_none() && live.series(0).is_empty());
        assert_eq!(live.status(false), "연결 끊김");
        live.accept(parse(snapshot(25)));
        assert_eq!(live.series(0), vec![25.]);
        live = Live::default();
        assert!(previous.upgrade().is_none());
        assert_eq!(live.status(false), "연결 중");
    }
}
