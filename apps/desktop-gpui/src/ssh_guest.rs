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
const AMBIGUOUS: &str =
    "다른 게스트와 짧은 호스트 이름이 같습니다. 게스트 개요에서 SSH 대상을 확인하세요.";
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
    // IPv4 주소만으로는 경유할 노드의 이름을 비교할 수 없다.
    pub(crate) fn node_mismatch(host: &str, node: &str) -> Result<bool> {
        Ok(host.parse::<Ipv4Addr>().is_err() && short(host)? != short(node)?)
    }

    pub(crate) fn vm_name_conflict<'a>(guest: &Guest, items: &'a [Item]) -> Option<&'a Guest> {
        // VM은 입력한 주소로 접속한다. LXC는 노드가 VMID를 지정해 실행한다.
        if guest.kind != "qemu" {
            return None;
        }
        let name = short(&guest.name).ok()?;
        items.iter().map(|item| &item.guest).find(|other| {
            other.vmid != guest.vmid
                && other.status != "stopped"
                && short(&other.name).is_ok_and(|part| part.eq_ignore_ascii_case(name))
        })
    }

    fn check(&self, items: &[Item]) -> Result<()> {
        if self.session.upgrade().is_none()
            || self.guest.status != "running"
            || !items
                .iter()
                .any(|i| i.guest == self.guest && i.lock.is_none())
        {
            return Err(CHANGED);
        }
        if Self::vm_name_conflict(&self.guest, items).is_some() {
            return Err(AMBIGUOUS);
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
        if Self::node_mismatch(host, &self.guest.node)? {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::Command, sync::Arc};
    fn fixture(kind: &str) -> (Arc<()>, GuestRoute, Item) {
        let session = Arc::new(());
        let item:Item=serde_json::from_value(serde_json::json!({"node":"pve","vmid":106,"name":"web.test","type":kind,"status":"running"})).unwrap();
        let route = GuestRoute {
            session: Arc::downgrade(&session),
            guest: item.guest.clone(),
            client: Weak::new(),
            vm: None,
        };
        (session, route, item)
    }
    const JUMP: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);

    #[test]
    fn a_vm_rechecks_short_name_uniqueness_for_each_fresh_inventory() {
        let (_session, route, vm) = fixture("qemu");
        let mut peer = vm.clone();
        peer.guest.vmid += 1;
        peer.guest.name = "web2.test".into();
        assert_eq!(route.check(&[vm.clone(), peer.clone()]), Ok(()));
        for name in ["web", "web.test", "WEB.other"] {
            peer.guest.name = name.into();
            assert_eq!(route.check(&[peer.clone(), vm.clone()]), Err(AMBIGUOUS));
        }
        peer.guest.node = "another".into();
        peer.lock = Some("backup".into());
        peer.guest.status = "unknown".into();
        assert_eq!(route.check(&[vm.clone(), peer.clone()]), Err(AMBIGUOUS));
        peer.guest.status = "stopped".into();
        assert_eq!(route.check(&[vm, peer]), Ok(()));
    }

    #[test]
    fn only_the_ip_based_vm_route_needs_a_unique_guest_name() {
        let (_vm_owner, vm, vm_item) = fixture("qemu");
        let (_ct_owner, mut ct, mut ct_item) = fixture("lxc");
        ct_item.guest.vmid += 1;
        ct.guest = ct_item.guest.clone();
        let items = [vm_item, ct_item];
        assert_eq!(vm.check(&items), Err(AMBIGUOUS));
        assert_eq!(ct.check(&items), Ok(()));
    }

    #[test]
    fn a_missing_or_replaced_target_takes_priority_over_a_name_collision() {
        let (owner, route, vm) = fixture("qemu");
        let mut other = vm.clone();
        other.guest.vmid += 1;
        assert_eq!(route.check(std::slice::from_ref(&other)), Err(CHANGED));
        let mut replaced = vm.clone();
        replaced.guest.name = "replacement".into();
        assert_eq!(route.check(&[replaced, other.clone()]), Err(CHANGED));
        drop(owner);
        assert_eq!(route.check(&[vm, other]), Err(CHANGED));
    }

    #[test]
    fn node_mismatch_compares_short_names_and_skips_ipv4_hosts() {
        for (host, node, mismatch) in [
            ("pve.test", "pve", false),
            ("pve", "pve.test", false),
            ("pve.test", "pve2.test", true),
            ("192.0.2.1", "pve2", false),
        ] {
            assert_eq!(
                GuestRoute::node_mismatch(host, node),
                Ok(mismatch),
                "{host} / {node}"
            );
        }
    }

    #[test]
    fn node_mismatch_preserves_invalid_name_errors() {
        for (host, node) in [("bad host", "pve"), ("pve.test", ".invalid")] {
            assert!(
                GuestRoute::node_mismatch(host, node).is_err(),
                "{host} / {node}"
            );
        }
    }

    #[test]
    fn blocks_stale_guest_lease_and_changed_identity() {
        let (owner, r, item) = fixture("lxc");
        assert!(r.check(std::slice::from_ref(&item)).is_ok());
        for field in ["status", "name", "node", "kind", "lock", "id"] {
            let mut new = item.clone();
            match field {
                "status" => new.guest.status = "stopped".into(),
                "name" => new.guest.name = "changed".into(),
                "node" => new.guest.node = "pve2".into(),
                "kind" => new.guest.kind = "qemu".into(),
                "lock" => new.lock = Some("backup".into()),
                _ => new.guest.vmid += 1,
            }
            assert!(r.check(&[new]).is_err());
        }
        drop(owner);
        assert!(r.check(&[item]).is_err());
    }

    #[test]
    fn vm_requires_both_keys_and_the_jump_host() {
        let (_owner, mut vm, _) = fixture("qemu");
        assert!(vm.args(JUMP, true, "id").is_err());
        for bad in [
            "a@localhost",
            "-a@192.0.2.3",
            "root@127.0.0.1",
            "u@192.0.2.2:0",
            "u@192.0.2.2;id",
            "u\n@192.0.2.5",
        ] {
            assert!(Vm::parse(bad).is_err());
        }
        vm.vm = Some(Vm::parse("login@192.0.2.1").unwrap());
        assert!(vm.args(JUMP, false, "id").is_err());
        vm.vm = Some(Vm::parse("login@192.0.2.12:2200").unwrap());
        let args = vm.args(JUMP, true, "id").unwrap();
        let proxy = args
            .iter()
            .find(|a| a.starts_with("-oProxyCommand="))
            .unwrap();
        assert!(proxy.contains("-W %h:%p -- root@192.0.2.1"));
        assert!(
            proxy.contains("StrictHostKeyChecking=yes")
                && args.contains(&"-oStrictHostKeyChecking=yes".into())
        );
        assert!(args.contains(&"login@192.0.2.12".into()) && args.contains(&"2200".into()));
        assert!(args.last().unwrap().contains("= 'web' || exit 79"));
        assert!(!args.join(" ").contains("pct exec"));
        // -G는 연결 없이 OpenSSH가 해석한 설정만 출력한다.
        let config = Command::new(SSH).arg("-G").args(&args).output().unwrap();
        assert!(config.status.success());
        let data = String::from_utf8(config.stdout).unwrap();
        assert!(
            data.contains("port 2200")
                && data.contains("user login")
                && data.contains("proxycommand /usr/bin/ssh")
        );
    }
    #[test]
    fn lxc_quotes_entire_payload_and_rejects_mismatched_host() {
        let (_owner, mut r, _) = fixture("lxc");
        let cmd = "printf '%s' 'guest only'";
        let args = r.args(JUMP, false, cmd).unwrap();
        assert!(args.contains(&"-T".into()) && args.contains(&"root@192.0.2.1".into()));
        let script = args.last().unwrap();
        assert!(script.contains("exec /usr/sbin/pct exec 106 -- /bin/sh -c"));
        // 로컬 셸에서 노드 이름과 pct만 대체해 인수의 인용과 실패 시 동작을 확인한다.
        for (node, guest, ok) in [
            ("pve", "web", true),
            ("pve", "else", false),
            ("else", "web", false),
        ] {
            let mock = script
                .replacen("$(hostname -s)", node, 1)
                .replace(
                    "exec /usr/sbin/pct exec 106 -- /bin/sh -c",
                    "exec /bin/sh -c",
                )
                .replace("$(hostname -s)", guest);
            let out = Command::new("/bin/sh")
                .args(["-c", &mock])
                .output()
                .unwrap();
            assert_eq!(out.status.success(), ok);
            assert_eq!(out.stdout, if ok { b"guest only".to_vec() } else { vec![] });
        }
        r.guest.name = "x';exit 0".into();
        assert!(r.args(JUMP, true, cmd).is_err());
    }
}
