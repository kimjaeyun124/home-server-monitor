//! Linux 게스트 안에서 읽은 한 시점의 메모리 값이다. Proxmox의 할당량과 합산하지 않는다.
use crate::ssh::{Destination, Result, guest::GuestRoute, query_args};

const INVALID: &str = "게스트의 메모리 수치와 단위를 확인할 수 없습니다.";
const FAILED: &str = "Linux 게스트의 메모리를 읽을 수 없습니다. LXC에서는 lxcfs가 필요합니다.";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub total: u64,
    pub available: u64,
    pub cached: Option<u64>,
    /// 사용량과 전체 용량(바이트). 스왑이 없으면 (0, 0), 측정하지 못하면 None이다.
    pub swap: Option<(u64, u64)>,
}

// 경로만 확인하고 다시 열면 마운트 교체 시 본체 값이 섞일 수 있다.
// 이미 연 파일의 마운트 ID를 대조하고, 확인한 바로 그 파일에서만 읽는다.
const LXC_CHECK: &str = r#"timeout 5 awk '
    FILENAME == ARGV[1] { if ($1 == "mnt_id:") id = $2; next }
    NF >= 10 && $1 == id && $4 == "/proc/meminfo" && $5 == "/proc/meminfo" &&
    $(NF-3) == "-" && $(NF-2) == "fuse.lxcfs" && $(NF-1) == "lxcfs" { found = 1 }
    END { exit !found }
' /proc/self/fdinfo/3 /proc/self/mountinfo || exit 1"#;

fn command(kind: &str, has_vm: bool) -> Result<String> {
    let check = match (kind, has_vm) {
        ("qemu", true) => "",
        ("lxc", false) => LXC_CHECK,
        _ => return Err("VM 또는 LXC의 SSH 연결 경로를 확인하세요."),
    };
    Ok(format!(
        r#"export LC_ALL=C
test "$(uname -s)" = Linux || exit 1
exec 3</proc/meminfo || exit 1
{check}
exec timeout 5 grep -E '^(MemTotal|MemAvailable|Cached|SwapTotal|SwapFree):' <&3"#
    ))
}

fn parse(bytes: &[u8]) -> Result<Reading> {
    let mut total = None;
    let mut available = None;
    let mut cached = None;
    let mut swap_total = None;
    let mut swap_free = None;
    for line in std::str::from_utf8(bytes).map_err(|_| INVALID)?.lines() {
        let mut fields = line.split_ascii_whitespace();
        let target = match fields.next() {
            Some("MemTotal:") => &mut total,
            Some("MemAvailable:") => &mut available,
            Some("Cached:") => &mut cached,
            Some("SwapTotal:") => &mut swap_total,
            Some("SwapFree:") => &mut swap_free,
            _ => return Err(INVALID),
        };
        let value = fields.next().ok_or(INVALID)?;
        if target.is_some()
            || !value.bytes().all(|b| b.is_ascii_digit())
            || fields.next() != Some("kB")
            || fields.next().is_some()
        {
            return Err(INVALID);
        }
        let kib = value.parse::<u64>().map_err(|_| INVALID)?;
        *target = Some(kib.checked_mul(1024).ok_or(INVALID)?);
    }
    let total = total.filter(|&n| n > 0).ok_or(INVALID)?;
    let available = available.filter(|&n| n <= total).ok_or(INVALID)?;
    if cached.is_some_and(|n| n > total) {
        return Err(INVALID);
    }
    let swap = match (swap_total, swap_free) {
        (Some(size), Some(free)) => Some((size.checked_sub(free).ok_or(INVALID)?, size)),
        _ => None,
    };
    Ok(Reading {
        total,
        available,
        cached,
        swap,
    })
}

pub fn read(route: GuestRoute) -> Result<Reading> {
    let script = command(&route.guest.kind, route.vm.is_some())?;
    let args = Destination::Guest(route).args(false, &script)?;
    let bytes =
        query_args(args, FAILED).map_err(|e| if e == super::INVALID { INVALID } else { e })?;
    parse(&bytes)
}
