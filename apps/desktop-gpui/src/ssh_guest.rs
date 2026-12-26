//! 게스트의 실행 경로를 세션에 고정한다. Proxmox API 비밀 값은 SSH에 전달하지 않는다.
use super::{CHECK, HOST, OPTIONS, Result, SSH};
use crate::proxmox_targets::{
    Guest,
    management::{Client, Item},
};
use std::{
    net::{Ipv4Addr, ToSocketAddrs},
    sync::Weak,
};

const CHANGED: &str = "게스트가 바뀌었거나 실행 중이 아닙니다. 서버에서 다시 선택하세요.";
const INVALID: &str = "VM SSH 주소를 사용자@IPv4 또는 사용자@IPv4:포트 형식으로 입력하세요.";

#[derive(Clone)]
pub struct Vm {
    user: String,
    ip: Ipv4Addr,
    port: u16,
}
impl Vm {
    pub fn parse(address: &str) -> Result<Self> {
        let (user, host) = address.trim().split_once('@').ok_or(INVALID)?;
        let (ip, port) = host.split_once(':').unwrap_or((host, "22"));
        let ip = ip.parse::<Ipv4Addr>().map_err(|_| INVALID)?;
        let port = port.parse::<u16>().map_err(|_| INVALID)?;
        if port == 0
            || ip.is_loopback()
            || ip.is_link_local()
            || ip.is_multicast()
            || ip.is_broadcast()
            || ip.is_unspecified()
            || user.is_empty()
            || user.len() > 64
            || user.starts_with('-')
            || !user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        {
            return Err(INVALID);
        }
        Ok(Self {
            user: user.into(),
            ip,
            port,
        })
    }
    pub fn address(&self) -> String {
        format!("{}@{}:{}", self.user, self.ip, self.port)
    }
}

#[derive(Clone)]
pub struct GuestRoute {
    pub client: Weak<Client>,
    pub guest: Guest,
    pub session: Weak<()>,
    pub vm: Option<Vm>,
}
fn short(name: &str) -> Result<&str> {
    let part = name.split('.').next().unwrap_or_default();
    if part.is_empty()
        || part.len() > 63
        || !part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    {
        return Err("호스트 이름이 올바른 게스트를 선택하세요.");
    }
    Ok(part)
}

impl GuestRoute {
    fn check(&self, items: &[Item]) -> Result<()> {
        if self.session.upgrade().is_none()
            || self.guest.status != "running"
            || !items
                .iter()
                .any(|i| i.guest == self.guest && i.lock.is_none())
        {
            return Err(CHANGED);
        }
        Ok(())
    }

    // 새 채널을 열 때마다 서버의 최신 목록을 대조한다. 정지·교체된 게스트로 재접속하지 않는다.
    fn prepare(&self, tty: bool, command: &str) -> Result<Vec<String>> {
        let client = self.client.upgrade().ok_or(CHANGED)?;
        if self.session.upgrade().is_none() {
            return Err(CHANGED);
        }
        let host = &client.host;
        let jump = (host.as_str(), 22)
            .to_socket_addrs()
            .ok()
            .and_then(|mut addrs| {
                addrs.find_map(|a| match a.ip() {
                    std::net::IpAddr::V4(ip) => Some(ip),
                    _ => None,
                })
            })
            .ok_or("Proxmox의 SSH 주소를 찾지 못했습니다. 네트워크를 확인하세요.")?;
        if host.parse::<Ipv4Addr>().is_err() && short(host)? != short(&self.guest.node)? {
            return Err("이 게스트는 연결된 Proxmox 노드에 있지 않습니다.");
        }
        self.check(&client.list()?)?;
        self.args(jump, tty, command)
    }

    fn args(&self, jump: Ipv4Addr, tty: bool, command: &str) -> Result<Vec<String>> {
        let g = &self.guest;
        let node = short(&g.node)?;
        let name = short(&g.name)?;
        if node == name || g.vmid == 0 {
            return Err(CHANGED);
        }
        let mut args: Vec<_> = ["-F", "/dev/null"]
            .iter()
            .chain(OPTIONS)
            .map(|v| v.to_string())
            .collect();
        let mode = if tty { "-tt" } else { "-T" };
        // 셸 환경의 원격 Docker 컨텍스트가 다른 머신을 가리켜도 로컬 엔진만 사용한다.
        let inside = format!(
            r#"test "$(hostname -s)" = '{name}' || exit 79; unset DOCKER_HOST DOCKER_CONTEXT; export DOCKER_CONTEXT=default; {command}"#
        );
        match (&self.vm, g.kind.as_str()) {
            (None, "lxc") => {
                // 게스트 명령 전체가 pct exec의 인수다. 실패해도 노드 셸에서 뒷부분을 실행하지 않는다.
                let quoted = inside.replace('\'', "'\\''");
                args.extend([mode.into(),"--".into(),format!("root@{jump}"),
                    format!(r#"test "$(hostname -s)" = '{node}' || exit 79; exec /usr/sbin/pct exec {} -- /bin/sh -c '{quoted}'"#,g.vmid)]);
            }
            (Some(vm), "qemu") if vm.ip != jump => {
                // 두 호스트 키를 Mac에서 각각 확인한다. 점프 호스트로 개인 키나 에이전트를 전달하지 않는다.
                let proxy = format!(
                    "-oProxyCommand={SSH} -F /dev/null {} -T -W %h:%p -- root@{jump}",
                    OPTIONS.join(" ")
                );
                args.extend([
                    proxy,
                    "-p".into(),
                    vm.port.to_string(),
                    mode.into(),
                    "--".into(),
                    format!("{}@{}", vm.user, vm.ip),
                    inside,
                ]);
            }
            _ => return Err(CHANGED),
        }
        Ok(args)
    }
}

#[derive(Clone)]
pub enum Destination {
    Ubuntu,
    Guest(GuestRoute),
}
impl Destination {
    pub fn label(&self) -> String {
        match self {
            Self::Ubuntu => "G10".into(),
            Self::Guest(r) => format!(
                "{} {}",
                if r.guest.kind == "qemu" { "VM" } else { "LXC" },
                r.guest.vmid
            ),
        }
    }
    pub(super) fn args(&self, tty: bool, cmd: &str) -> Result<Vec<String>> {
        match self {
            Self::Ubuntu => {
                let mut args: Vec<_> = OPTIONS.iter().map(|v| v.to_string()).collect();
                args.extend([
                    if tty { "-tt" } else { "-T" }.into(),
                    "--".into(),
                    HOST.into(),
                    format!("{CHECK}{cmd}"),
                ]);
                Ok(args)
            }
            Self::Guest(route) => route.prepare(tty, cmd),
        }
    }
}
