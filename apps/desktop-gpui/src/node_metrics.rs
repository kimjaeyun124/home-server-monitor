//! 노드 개요에는 고정된 읽기 명령만 허용한다. 게스트의 셸이나 파일 전송 대상으로 쓰지 않는다.
use super::{OPTIONS, Result, query_args};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    net::{Ipv4Addr, ToSocketAddrs},
};

const INVALID: &str = "본체 측정값을 읽지 못했습니다. Proxmox와 Python 3 상태를 확인하세요.";

#[derive(Deserialize)]
pub struct Space {
    pub name: String,
    pub total: u64,
    pub used: u64,
}

#[derive(Deserialize)]
struct Counters {
    at: f64,
    ticks: u64,
    idle: u64,
    network: BTreeMap<String, [u64; 2]>,
}

#[derive(Deserialize)]
pub struct Snapshot {
    pub node: String,
    pub uptime: u64,
    pub cores: u32,
    pub load: [f32; 3],
    pub temperature: Option<f32>,
    pub ram: u64,
    pub available: u64,
    pub swap: u64,
    pub swap_free: u64,
    pub disks: Vec<u64>,
    pub stores: Vec<Space>,
    pub filesystems: Vec<Space>,
    initial: Option<Counters>,
    counters: Counters,
}

#[derive(Default)]
pub struct Rates {
    pub cpu: Option<f32>,
    pub traffic: Option<[f64; 2]>,
}

impl Counters {
    fn since(&self, old: &Self) -> Rates {
        let elapsed = self.at - old.at;
        if !(0.05..=20.).contains(&elapsed) {
            return Rates::default();
        }
        let cpu = self
            .ticks
            .checked_sub(old.ticks)
            .filter(|&t| t > 0)
            .and_then(|t| {
                let idle = self.idle.checked_sub(old.idle)?;
                Some(t.checked_sub(idle)? as f32 * 100. / t as f32)
            });
        // 장치 교체나 카운터 초기화가 전송량 급증으로 보이지 않게 한다.
        let traffic = if self.network.is_empty() || self.network.len() != old.network.len() {
            None
        } else {
            self.network
                .iter()
                .try_fold([0.; 2], |mut total, (name, pair)| {
                    let prev = old.network.get(name)?;
                    for i in 0..2 {
                        total[i] += pair[i].checked_sub(prev[i])? as f64 / elapsed;
                    }
                    Some(total)
                })
        };
        Rates { cpu, traffic }
    }
}

impl Snapshot {
    pub fn rates(&self, previous: Option<&Self>) -> Rates {
        self.initial
            .as_ref()
            .or_else(|| {
                previous
                    .filter(|s| s.node == self.node && s.uptime <= self.uptime)
                    .map(|s| &s.counters)
            })
            .map_or_else(Rates::default, |old| self.counters.since(old))
    }

    fn decode(data: &[u8], host: &str) -> Result<Self> {
        let sample: Self = serde_json::from_slice(data).map_err(|_| INVALID)?;
        if sample.node.is_empty()
            || !sample
                .node
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
            || (host.parse::<Ipv4Addr>().is_err()
                && host.split('.').next() != Some(sample.node.as_str()))
        {
            return Err("Proxmox와 SSH의 본체 이름이 다릅니다. 서버 주소를 확인하세요.");
        }
        if sample.ram == 0
            || sample.available > sample.ram
            || sample.swap_free > sample.swap
            || sample.cores == 0
            || sample
                .disks
                .iter()
                .try_fold(0u64, |n, d| n.checked_add(*d))
                .is_none()
            || sample.stores.iter().chain(&sample.filesystems).any(|s| {
                s.name.is_empty()
                    || s.name.chars().any(char::is_control)
                    || s.total == 0
                    || s.used > s.total
            })
        {
            return Err(INVALID);
        }
        Ok(sample)
    }
}

pub fn read(host: &str, first: bool) -> Result<Snapshot> {
    let ip = (host, 22)
        .to_socket_addrs()
        .ok()
        .and_then(|mut addrs| addrs.find(|a| a.is_ipv4()))
        .ok_or("Proxmox 본체의 SSH 주소를 찾지 못했습니다.")?
        .ip();
    let source = include_str!("node_metrics.py").replace('\'', "'\\''");
    let sample = if first { "initial" } else { "" };
    let mut args: Vec<_> = ["-F", "/dev/null"]
        .iter()
        .chain(OPTIONS)
        .map(|s| s.to_string())
        .collect();
    args.extend([
        "-T".into(),
        "--".into(),
        format!("root@{ip}"),
        format!("exec /usr/bin/timeout 5 /usr/bin/python3 -IB -c '{source}' {sample}"),
    ]);
    Snapshot::decode(&query_args(args, INVALID)?, host)
}
