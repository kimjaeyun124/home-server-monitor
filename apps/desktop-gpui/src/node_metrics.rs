//! 노드 개요에는 고정된 읽기 명령만 허용한다. 게스트의 셸이나 파일 전송 대상으로 쓰지 않는다.
use super::{OPTIONS, Result, query_args};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, VecDeque},
    net::{Ipv4Addr, ToSocketAddrs},
    time::Instant,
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
    pub traffic: Option<Transfer>,
}

#[derive(Clone, Copy)]
pub struct Transfer {
    pub elapsed: f64,
    pub bytes: [u64; 2],
}

impl Transfer {
    pub fn speed(&self) -> [f64; 2] {
        self.bytes.map(|bytes| bytes as f64 / self.elapsed)
    }
}

// 메뉴 막대와 전체 개요가 동일한 시점과 카운터 차이를 사용한다.
#[derive(Default)]
pub struct Overview {
    pub latest: Option<Box<Snapshot>>,
    last: Option<Instant>,
    pub updated: Option<String>,
    pub error: Option<&'static str>,
    pub traffic_history: VecDeque<Transfer>,
    pub series: [VecDeque<f32>; 3],
}

impl Overview {
    pub fn expired(&self) -> bool {
        self.last.is_some_and(|at| at.elapsed().as_secs() >= 15)
    }

    pub fn metrics(&self) -> Option<[Option<f32>; 3]> {
        self.latest.as_ref()?;
        Some(self.series.each_ref().map(|s| s.back().copied()))
    }

    pub fn traffic(&self) -> Option<[f64; 2]> {
        self.traffic_history.back().map(Transfer::speed)
    }

    pub fn traffic_total(&self, limit: usize) -> Option<Transfer> {
        // 최초 SSH 표본은 구간이 짧다. 속도를 반올림하거나 고정 주기를 곱하지 않는다.
        let mut recent = self.traffic_history.iter().rev().take(limit);
        let mut total = *recent.next()?;
        for sample in recent {
            total.elapsed += sample.elapsed;
            for (bytes, delta) in total.bytes.iter_mut().zip(sample.bytes) {
                *bytes = bytes.checked_add(delta)?;
            }
        }
        Some(total)
    }

    pub fn accept(&mut self, sample: Snapshot) {
        fn record<T>(history: &mut VecDeque<T>, reading: Option<T>, reset: bool) {
            if reset || reading.is_none() {
                history.clear();
            }
            if let Some(v) = reading {
                if history.len() >= 60 {
                    history.pop_front();
                }
                history.push_back(v);
            }
        }
        let reset = self.should_reset_series(&sample);
        // 새 구간에서는 이번 조회가 직접 읽은 두 카운터로만 차이를 계산한다.
        let previous = self.latest.as_deref().filter(|_| !reset);
        let Rates { cpu, traffic } = sample.rates(previous);
        let ram = (sample.ram - sample.available) as f32 / sample.ram as f32 * 100.;
        for (history, reading) in self
            .series
            .iter_mut()
            .zip([cpu, sample.temperature, Some(ram)])
        {
            record(history, reading, reset);
        }
        record(
            &mut self.traffic_history,
            traffic,
            reset || sample.initial.is_some(),
        );
        self.latest = Some(Box::new(sample));
        self.last = Some(Instant::now());
        self.updated = Some(crate::ubuntu::clock(time::OffsetDateTime::now_utc()));
        self.error = None;
    }

    fn should_reset_series(&self, sample: &Snapshot) -> bool {
        self.error.is_some()
            || self.expired()
            || self
                .latest
                .as_ref()
                .is_some_and(|s| s.node != sample.node || s.uptime > sample.uptime)
    }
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
                .try_fold([0_u64; 2], |mut total, (name, pair)| {
                    let prev = old.network.get(name)?;
                    for i in 0..2 {
                        total[i] = total[i].checked_add(pair[i].checked_sub(prev[i])?)?;
                    }
                    Some(total)
                })
                .map(|bytes| Transfer { elapsed, bytes })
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn counters(at: f64, ticks: u64, idle: u64, bytes: [u64; 2]) -> Counters {
        Counters {
            at,
            ticks,
            idle,
            network: BTreeMap::from([("eth0".to_owned(), bytes)]),
        }
    }

    fn network_sample(at: u64, bytes: [u64; 2]) -> Snapshot {
        serde_json::from_value(json!({
            "node":"pve", "uptime": at, "cores": 2, "load":[0,0,0],
            "ram":1024, "available":512, "swap":0, "swap_free":0,
            "disks":[], "filesystems":[], "stores":[],
            "counters":{"at":at, "ticks":at*10, "idle":at, "network":{"eth0":bytes}}
        }))
        .unwrap()
    }

    #[test]
    fn network_totals_use_elapsed_time_and_exact_deltas_in_the_selected_window() {
        let mut overview = Overview::default();
        assert!(overview.traffic_total(12).is_none());
        let mut first = network_sample(1, [101, 310]);
        first.initial = Some(counters(0.7, 5, 0, [100, 300]));
        overview.accept(first);
        overview.accept(network_sample(3, [121, 310]));
        overview.accept(network_sample(10, [122, 341]));
        let whole = overview.traffic_total(60).unwrap();
        assert!((whole.elapsed - 9.3).abs() < 1e-9);
        assert_eq!(whole.bytes, [22, 41]);
        let recent = overview.traffic_total(2).unwrap();
        assert_eq!(recent.elapsed, 9.);
        assert_eq!(recent.bytes, [21, 31]);
        assert!(overview.traffic_total(0).is_none());
        overview.accept(network_sample(11, [0, 350]));
        assert!(overview.traffic_total(60).is_none());
        overview.accept(network_sample(13, [0, 350]));
        assert_eq!(overview.traffic_total(60).unwrap().bytes, [0, 0]);
    }

    #[test]
    fn network_totals_do_not_wrap_across_devices_or_intervals() {
        let mut first = counters(1., 2, 1, [0, 0]);
        let mut last = counters(3., 4, 2, [0, u64::MAX]);
        first.network.insert("eth1".into(), [0, 0]);
        last.network.insert("eth1".into(), [0, 1]);
        assert!(last.since(&first).traffic.is_none());

        let mut overview = Overview::default();
        overview
            .traffic_history
            .extend([[u64::MAX, 0], [1, 0]].map(|bytes| Transfer { elapsed: 1., bytes }));
        assert!(overview.traffic_total(2).is_none());
        assert_eq!(overview.traffic_total(1).unwrap().bytes, [1, 0]);
        assert_eq!(overview.traffic(), Some([1., 0.]));
    }

    #[test]
    fn overview_keeps_whole_rate_pairs_and_discards_the_oldest_only() {
        let mut overview = Overview::default();
        for t in 0..=62 {
            let bytes = t * (t + 1) / 2;
            overview.accept(network_sample(t, [bytes, bytes * 2]));
        }
        assert_eq!(overview.traffic_history.len(), 60);
        assert_eq!(
            overview.traffic_history.front().map(Transfer::speed),
            Some([3., 6.])
        );
        assert_eq!(overview.traffic(), Some([62., 124.]));
        overview.accept(network_sample(63, [1953, 3906]));
        assert_eq!(overview.traffic(), Some([0., 0.]));
    }

    #[test]
    fn a_network_counter_gap_resets_both_lines_without_erasing_memory_readings() {
        let mut overview = Overview::default();
        overview.accept(network_sample(1, [12, 0]));
        overview.accept(network_sample(2, [15, 3]));
        overview.accept(network_sample(3, [1, 8]));
        assert_eq!(overview.traffic(), None);
        assert_eq!(overview.series[2].len(), 3);
        overview.accept(network_sample(5, [2, 12]));
        assert_eq!(overview.traffic_history.len(), 1);
        assert_eq!(overview.traffic(), Some([0.5, 2.]));
        let mut replaced = network_sample(6, [3, 13]);
        replaced.counters.network = BTreeMap::from([("eth1".into(), [10, 22])]);
        overview.accept(replaced);
        assert!(overview.traffic_history.is_empty());
    }

    #[test]
    fn expired_cpu_requires_a_new_interval_but_not_an_extra_poll_for_paired_counters() {
        for paired in [false, true] {
            let mut view = Overview::default();
            view.accept(network_sample(1, [10, 21]));
            view.last = Some(Instant::now() - std::time::Duration::from_secs(16));
            assert!(view.expired());

            let mut next = network_sample(17, [170, 300]);
            next.temperature = Some(51.);
            if paired {
                next.initial = Some(counters(16., 160, 12, [167, 295]));
            }
            view.accept(next);
            assert_eq!(
                view.metrics(),
                Some([paired.then_some(50.), Some(51.), Some(50.)])
            );
            assert_eq!(view.traffic(), paired.then_some([3., 5.]));

            view.accept(network_sample(22, [180, 320]));
            assert_eq!(view.metrics().unwrap()[0], Some(90.));
            assert_eq!(view.traffic(), Some([2., 4.]));
        }
    }

    #[test]
    fn gaps_never_reuse_previous_bytes_but_fresh_paired_counters_can_restart() {
        for cause in ["error", "expired", "reboot", "node"] {
            let mut overview = Overview::default();
            overview.accept(network_sample(1, [20, 10]));
            overview.accept(network_sample(2, [25, 20]));
            let mut next = network_sample(3, [30, 30]);
            match cause {
                "error" => overview.error = Some("측정 실패"),
                "expired" => {
                    overview.last = Some(Instant::now() - std::time::Duration::from_secs(16))
                }
                "reboot" => next.uptime = 1,
                "node" => next.node = "other".into(),
                _ => unreachable!(),
            }
            overview.accept(next);
            assert!(overview.traffic_history.is_empty(), "{cause}");
            let mut fresh = network_sample(5, [102, 105]);
            fresh.initial = Some(counters(4., 40, 4, [100, 100]));
            overview.accept(fresh);
            assert_eq!(overview.traffic_history.len(), 1);
            assert_eq!(overview.traffic(), Some([2., 5.]));
        }
    }

    #[test]
    fn cpu_and_network_use_actual_elapsed_time_across_devices() {
        let mut a = counters(10., 500, 100, [500, 400]);
        let mut b = counters(14., 900, 400, [900, 1600]);
        a.network.insert("eth1".into(), [0, 100]);
        b.network.insert("eth1".into(), [100, 300]);
        let r = b.since(&a);
        assert_eq!(r.cpu, Some(25.));
        assert_eq!(r.traffic.unwrap().speed(), [125., 350.]);
    }

    #[test]
    fn missing_intervals_device_changes_and_restarts_do_not_spike() {
        let a = counters(10., 500, 100, [500, 400]);
        for at in [1., 10., 80.] {
            let r = counters(at, 600, 140, [600, 500]).since(&a);
            assert!(r.cpu.is_none() && r.traffic.is_none());
        }
        let r = counters(15., 7, 2, [5, 6]).since(&a);
        assert!(r.cpu.is_none() && r.traffic.is_none());
        let mut b = counters(15., 600, 140, [600, 500]);
        b.network = BTreeMap::from([("eth2".to_owned(), [900, 800])]);
        assert!(b.since(&a).traffic.is_none());
        assert_eq!(b.since(&a).cpu, Some(60.));
    }

    #[test]
    fn invalid_host_or_capacity_is_rejected_but_missing_sensor_is_allowed() {
        let counter = json!({"at":1.0,"ticks":50,"idle":40,"network":{}});
        let mut raw = json!({"node":"pve", "uptime":120, "cores":4, "load":[1,2,1],
          "ram":1024, "available":512, "swap":0, "swap_free":0, "counters":counter,
          "disks":[8000], "filesystems":[{"name":"/","total":3000,"used":500}],
          "stores":[{"name":"local","total":3000,"used":500}]});
        let decode =
            |v: &serde_json::Value, host| Snapshot::decode(&serde_json::to_vec(v).unwrap(), host);
        let s = decode(&raw, "pve.local").unwrap();
        assert!(s.temperature.is_none());
        assert_eq!(s.disks.iter().sum::<u64>(), 8000);
        assert!(decode(&raw, "other").is_err());
        raw["stores"][0]["used"] = json!(3001);
        assert!(decode(&raw, "pve").is_err());
        raw["stores"] = json!([]);
        raw["available"] = json!(1025);
        assert!(decode(&raw, "pve").is_err());
    }

    #[test]
    fn collector_scopes_stores_and_skips_stale_and_virtual_devices() {
        let checks = r#"
from unittest.mock import patch
def fixture(p):
    return {
        '/etc/pve/.rrd': 'pve-storage-9.0/a/local:995:1024:250\npve-storage-9.0/b/other:990:1000:200\npve-storage-9.0/a/stale:870:999:200\npve-storage-9.0/a/bad:x::',
        '/sys/class/net/nic0/statistics/rx_bytes': '5',
        '/sys/class/net/nic0/statistics/tx_bytes': '7',
        '/sys/class/net/vmbr0/statistics/rx_bytes': '10',
        '/sys/class/net/vmbr0/statistics/tx_bytes': '20',
        '/sys/block/nvme0n1/size': '20', '/sys/block/dm-0/size': '10',
    }.get(str(p),'')
read = fixture
time.time = lambda: 1000
assert storage('a') == [dict(name='local',total=1024,used=250)]
def devices(p):
    return [p / n for n in (['nic0','vmbr0'] if p.name=='net' else ['nvme0n1','dm-0'])]
with patch.object(Path,'iterdir',devices), patch.object(Path,'exists',lambda p: p.parent.name in ('nic0','nvme0n1')):
    assert physical_network() == {'nic0':[5,7]}
    assert physical_disks() == [10240]
"#;
        let source = include_str!("node_metrics.py")
            .split_once("if __name__")
            .unwrap()
            .0;
        let result = std::process::Command::new("python3")
            .args(["-IB", "-c", &format!("{source}\n{checks}")])
            .status()
            .unwrap();
        assert!(result.success());
    }
}
