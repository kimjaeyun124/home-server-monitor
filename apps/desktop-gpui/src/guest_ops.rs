//! 게스트에서만 실행할 수 있는 고정 작업. Docker가 지정한 전체 ID로만 제어한다.
use super::{
    Container, Destination, INVALID, LIST, Result, guest::GuestRoute, parse_list, read_docker,
    run_query, valid_id,
};
use std::collections::HashMap;

#[path = "guest_memory.rs"]
pub mod memory;

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Start,
    Stop,
    Restart,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "시작",
            Self::Stop => "중지",
            Self::Restart => "재시작",
        }
    }
    pub fn allowed(self, c: &Container) -> bool {
        match self {
            Self::Start => matches!(c.state.as_str(), "exited" | "created"),
            _ => c.running(),
        }
    }
    fn command(self, c: &Container) -> Result<String> {
        if !self.allowed(c)
            || !valid_id(&c.id)
            || c.name.is_empty()
            || !c
                .name
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || b"-_.".contains(&v))
        {
            return Err(INVALID);
        }
        let op = match self {
            Self::Start => "start",
            Self::Stop => "stop",
            Self::Restart => "restart",
        };
        let id = &c.id;
        let expected = format!("{id}|{}|/{}", c.state, c.name);
        Ok(format!(
            r#"test "$(timeout 4 docker inspect --type container --format '{{{{.Id}}}}|{{{{.State.Status}}}}|{{{{.Name}}}}' {id})" = '{expected}' || exit 77; exec timeout 16 docker {op} {id}"#
        ))
    }
}

pub fn control(route: GuestRoute, c: &Container, action: Action) -> Result<()> {
    run_query(&Destination::Guest(route), &action.command(c)?).map(|_| ())
}

#[derive(Default)]
pub struct Docker {
    pub items: Vec<Container>,
    pub usage: HashMap<String, (String, String)>,
}

pub fn containers(route: GuestRoute) -> Result<Docker> {
    // 일부 환경은 stats 권한만 제한한다. 이 경우에도 목록과 로그 접근은 유지한다.
    let command = format!(
        r#"{LIST} || exit $?
printf '\036'
docker_read 5 stats --no-stream --no-trunc --format '{{{{.ID}}}}|{{{{.CPUPerc}}}}|{{{{.MemUsage}}}}' 2>/dev/null || :"#,
    );
    let data = read_docker(&Destination::Guest(route), &command)?;
    parse_docker(&data)
}
fn parse_docker(data: &[u8]) -> Result<Docker> {
    let mut pieces = data.splitn(2, |b| *b == 0x1e);
    let items = parse_list(pieces.next().ok_or(INVALID)?)?;
    let mut usage = HashMap::new();
    for line in std::str::from_utf8(pieces.next().ok_or(INVALID)?)
        .map_err(|_| INVALID)?
        .lines()
    {
        let mut fields = line.split('|');
        if let (Some(id), Some(cpu), Some(mem)) = (fields.next(), fields.next(), fields.next())
            && valid_id(id)
            && line.len() < 220
            && !line.chars().any(char::is_control)
        {
            // MemUsage의 분모도 보존한다. 사용량과 한도는 같은 ID의 같은 표본이어야 한다.
            usage.insert(id.into(), (cpu.to_owned(), mem.trim().to_owned()));
        }
    }
    Ok(Docker { items, usage })
}

pub(crate) const VOLUME_LIMIT: usize = 64;

pub struct Volume {
    pub mount: String,
    pub used: u64,
    pub total: u64,
    pub available: Option<u64>,
}
fn volumes(bytes: &[u8]) -> Result<Vec<Volume>> {
    let mut rows = vec![];
    for line in std::str::from_utf8(bytes)
        .map_err(|_| INVALID)?
        .lines()
        .skip(1)
    {
        // df의 앞 다섯 열만 분리해 마운트 경로 안과 끝의 공백을 보존한다.
        let mut rest = line.trim_start_matches([' ', '\t']);
        let mut field = || {
            let (value, tail) = rest.split_once([' ', '\t'])?;
            rest = tail.trim_start_matches([' ', '\t']);
            Some(value)
        };
        let Some(fs) = field() else { continue };
        let mut size = || field()?.parse::<u64>().ok()?.checked_mul(1024);
        let (Some(total), Some(used)) = (size(), size()) else {
            continue;
        };
        // 시스템 예약분 때문에 사용자에게 남은 용량은 전체에서 사용량을 뺀 값과 다를 수 있다.
        let available = size().filter(|n| *n <= total.saturating_sub(used));
        let Some(_percent) = field() else { continue };
        let mount = rest;
        if total == 0
            || !mount.starts_with('/')
            || mount.chars().any(char::is_control)
            || (mount != "/" && !fs.starts_with("/dev/"))
        {
            continue;
        }
        rows.push(Volume {
            mount: mount.to_owned(),
            used,
            total,
            available,
        });
        if rows.len() == VOLUME_LIMIT {
            break;
        }
    }
    if rows.is_empty() {
        return Err("조회할 수 있는 파일시스템이 없습니다.");
    }
    Ok(rows)
}
pub fn storage(route: GuestRoute) -> Result<Vec<Volume>> {
    volumes(&run_query(
        &Destination::Guest(route),
        "LC_ALL=C timeout 8 df -Pk -l || exit 76",
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn joins_stats_by_exact_id_and_keeps_missing_stats() {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let data = format!(
            "{a}|api|running|demo|null\n{b}|db|exited|demo|null\n\x1e{a}|2.0%|21MiB / 1GiB\n"
        );
        let docker = parse_docker(data.as_bytes()).unwrap();
        assert_eq!(docker.items.len(), 2);
        assert_eq!(
            docker.usage[&a],
            ("2.0%".to_string(), "21MiB / 1GiB".to_string())
        );
        assert!(!docker.usage.contains_key(&b));
        assert!(parse_docker(b"").is_err());
    }
    #[test]
    fn docker_control_only_after_matching_identity_and_state() {
        let id = "a".repeat(64);
        let mut c = parse_list(format!("{id}|web|running").as_bytes())
            .unwrap()
            .pop()
            .unwrap();
        assert!(Action::Start.command(&c).is_err());
        for op in [Action::Stop, Action::Restart] {
            let cmd = op.command(&c).unwrap();
            for (name, state, allow) in [
                ("web", "running", true),
                ("db", "running", false),
                ("web", "exited", false),
            ] {
                let script = format!(
                    "timeout() {{ echo '{id}|{state}|/{name}'; }}; {}",
                    cmd.replace("exec timeout 16 docker ", "echo ")
                );
                let out = std::process::Command::new("/bin/sh")
                    .args(["-c", &script])
                    .output()
                    .unwrap();
                assert_eq!(out.status.success(), allow);
                assert_eq!(out.stdout.is_empty(), !allow);
            }
        }
        c.state = "exited".into();
        assert!(Action::Start.command(&c).is_ok());
        assert!(Action::Restart.command(&c).is_err());
        c.name = "api;id".into();
        assert!(Action::Start.command(&c).is_err());
    }
    #[test]
    fn available_blocks_exclude_reservations_and_keep_zero_distinct_from_unknown() {
        let list = volumes(
            b"fs blocks used available percent mount\n\
            root 8192 1024 6000 12% /\n\
            /dev/a 500 490 0 100% /var/data\n\
            /dev/b 2048 2048 -16 100% /var/cache\n\
            /dev/c 8192 2048 - 22% /var/data mirror\n\
            /dev/d 2048 512 2048 25% /mnt/bad\n\
            /dev/e 4096 3000 18446744073709551615 75% /mnt/big\n",
        )
        .unwrap();
        assert_eq!(list.len(), 6);
        assert_eq!(list[0].available, Some(6000 * 1024));
        assert_eq!(list[1].available, Some(0));
        assert!(list[2..].iter().all(|v| v.available.is_none()));
        assert_eq!(list[3].mount, "/var/data mirror");
    }

    #[test]
    fn retains_distinct_mount_names_and_discards_invalid_paths() {
        let list = volumes(
            b"fs blocks used available percent mount\n\
            /dev/a    512\t100   400  20%   /mnt/Media Disk\n\
            /dev/b\t512 100\t400  20%\t/mnt/Media  Disk\n\
            /dev/c 512 100 400 20% /mnt/Media Disk  \n\
            /dev/d 512 100 400 20% /mnt/Media\tDisk\n\
            /dev/e 512 100 400 20% /mnt/Media\x1bDisk\n\
            /dev/f 512 100 400 20%    \n\
            /dev/g 512 100 400 20% relative\n\
            tmpfs 512 100 400 20% /dev/shm\n",
        )
        .unwrap();
        let paths = list.iter().map(|v| v.mount.as_str()).collect::<Vec<_>>();
        assert_eq!(
            paths,
            ["/mnt/Media Disk", "/mnt/Media  Disk", "/mnt/Media Disk  "]
        );
        assert!(list.iter().all(|v| v.available == Some(400 * 1024)));
    }

    #[test]
    fn reads_root_and_disks_in_kib_but_not_tmpfs() {
        let list=volumes(b"Filesystem blocks used avail percent mount\nrootfs 8192 1024 7168 12% /\ntmpfs 1024 0 1024 0% /tmp\n/dev/vdb 256 4 252 2% /media/My Disk\n").unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].total, list[0].used), (8192 * 1024, 1024 * 1024));
        assert_eq!(list[1].mount, "/media/My Disk");
        assert!(volumes(b"fs\n/dev/a 0 1 1 1% /").is_err());
    }

    #[test]
    fn guest_volume_limit_applies_to_accepted_paths_only() {
        for n in [63, 64, 65] {
            let mut input = String::from("fs blocks used available percent mount\n");
            for i in 0..n {
                input.push_str("tmpfs 1024 64 960 6% /tmp\n");
                input.push_str(&format!("/dev/data 1024 64 960 6% /data/{i}\n"));
            }
            let listed = volumes(input.as_bytes()).unwrap();
            assert_eq!(listed.len(), n.min(64));
            assert_eq!(
                listed.last().unwrap().mount,
                format!("/data/{}", n.min(64) - 1)
            );
        }
    }
}
