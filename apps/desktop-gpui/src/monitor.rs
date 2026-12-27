//! 실서버 조회 세션은 데모 표본 및 조작 가능한 Lab과 별도로 보관한다.
//! 한 번의 갱신으로 메뉴 막대와 대시보드가 같은 표본을 사용한다.
use crate::lab::{Lab, Result};
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};

pub const HISTORY: usize = 300;
pub const RAM_GIB: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub second: u64,
    pub cpu: f32,
    pub temperature: f32,
    pub ram: f32,
    pub rx: f32,
    pub tx: f32,
}

impl Sample {
    fn demo(second: u64, id: u32, elapsed: i64) -> Self {
        let x = (elapsed + i64::from(id - 1) * 53) as f32;
        let burst = (x * 0.091).sin().max(0.0).powi(8);
        let cpu = 19.0 + 6.0 * (x * 0.16).sin() + 3.0 * (x * 0.77).cos() + 26.0 * burst;
        Self {
            second,
            cpu,
            temperature: 45.0 + cpu * 0.37 + (x * 0.08).sin(),
            ram: 9.1 + 0.55 * (x * 0.049).sin() + 0.14 * (x * 0.25).cos(),
            rx: 8.0 + 3.8 * (x * 0.3).sin() + 2.3 * (x * 0.85).cos() + 12.0 * burst,
            tx: 1.9 + 1.2 * (x * 0.38).sin() + 1.7 * burst,
        }
    }

    fn for_host(second: u64, id: u32) -> Self {
        Self::demo(second, id, second as i64)
    }
    pub fn ram_percent(self) -> f32 {
        self.ram / RAM_GIB * 100.0
    }
}

// 긴 범위는 현재 시각에 정렬한 고정 간격 표본만 생성한다.
// 하루치 1초 표본을 보관하지 않고도 고정된 지점은 같은 값을 유지한다.
#[derive(Clone, Copy)]
pub struct Timeline {
    pub last: u64,
    pub count: usize,
    pub step: u64,
}

impl Timeline {
    const PREVIEW_SECONDS: u64 = 86_400;
    pub fn new(seconds: usize, now: u64) -> Self {
        let step = seconds.div_ceil(HISTORY) as u64;
        let last = (now + Self::PREVIEW_SECONDS) / step;
        Self {
            last,
            step,
            count: seconds.min(HISTORY),
        }
    }
    pub fn points(self, m: &Monitor) -> Vec<Sample> {
        if self.step == 1 {
            return m
                .samples
                .range(m.samples.len() - self.count..)
                .copied()
                .collect();
        }
        (self.last + 1 - self.count as u64..=self.last)
            .map(|slot| {
                let elapsed = (slot * self.step) as i64 - Self::PREVIEW_SECONDS as i64;
                Sample::demo(slot * self.step, m.lab.active, elapsed)
            })
            .collect()
    }
}

pub struct Reading {
    pub name: &'static str,
    pub value: f32,
    pub limit: u32,
    pub unit: &'static str,
}

impl Reading {
    pub fn high(&self) -> bool {
        self.value >= self.limit as f32
    }

    pub fn detail(&self) -> String {
        format!(
            "{} {:.1}{} (기준 {}{})",
            self.name, self.value, self.unit, self.limit, self.unit
        )
    }
}

const REARM_SAMPLES: u8 = 5;

pub const NODE_INDICATORS: [&str; 6] = ["CPU", "온도", "메모리", "수신", "송신", "게스트"];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NodeBar {
    pub visible: [bool; 6],
    pub show_names: bool,
    pub short_host: bool,
}

impl Default for NodeBar {
    fn default() -> Self {
        Self {
            visible: [true, true, true, false, false, false],
            show_names: false,
            short_host: false,
        }
    }
}

pub struct Monitor {
    pub node_bar: NodeBar,
    pub pve: crate::proxmox::State,
    pub live: Option<crate::ubuntu::Live>,
    pub samples: VecDeque<Sample>,
    pub paused: bool,
    pub lab: Lab,
    pub indicators: [bool; 6],
    pub show_names: bool,
    pub interval: u64,
    pub temperature_alert: u32,
    pub cpu_alert: u32,
    pub memory_alert: u32,
    pub disk_alert: u32,
    pub alerts_enabled: bool,
    // 서버를 다시 선택해도 이미 경고한 항목은 정상 표본을 연속으로 확인한 후에만 재알림한다.
    recovery: HashMap<u32, [u8; 5]>,
    pub dns: crate::dns::Zone,
}

impl Monitor {
    pub fn demo() -> Self {
        Self {
            pve: Default::default(),
            node_bar: NodeBar::default(),
            live: None,
            samples: (0..HISTORY as u64)
                .map(|t| Sample::for_host(t, 1))
                .collect(),
            paused: false,
            lab: Lab::demo(),
            indicators: [true, true, true, false, false, false],
            show_names: false,
            interval: 5,
            temperature_alert: 80,
            cpu_alert: 90,
            memory_alert: 90,
            disk_alert: 85,
            alerts_enabled: false,
            recovery: HashMap::new(),
            dns: Default::default(),
        }
    }

    pub fn select(&mut self, id: u32) -> Result<()> {
        let target = self.lab.host(id)?;
        if !target.running {
            return Err("먼저 게스트를 시작하세요.");
        }
        if self.lab.active != id {
            self.recovery.retain(|id, _| self.lab.host(*id).is_ok());
            self.lab.active = id;
            for point in &mut self.samples {
                *point = Sample::for_host(point.second, id);
            }
        }
        Ok(())
    }
    pub fn current(&self) -> Sample {
        *self.samples.back().expect("데모 표본 초기화")
    }

    pub fn advance(&mut self) {
        if !self.paused {
            let next = Sample::for_host(self.current().second + 1, self.lab.active);
            self.samples.pop_front();
            self.samples.push_back(next);
        }
    }

    pub fn readings(&self) -> [Reading; 5] {
        let sample = self.current();
        let [system, data] = self.disks();
        let percent = |name, value, limit| Reading {
            name,
            value,
            limit,
            unit: "%",
        };
        let disk =
            |name, d: Disk| percent(name, d.used as f32 * 100. / d.total as f32, self.disk_alert);
        [
            Reading {
                name: "CPU 온도",
                value: sample.temperature,
                limit: self.temperature_alert,
                unit: "°C",
            },
            percent("CPU 사용률", sample.cpu, self.cpu_alert),
            percent("메모리", sample.ram_percent(), self.memory_alert),
            disk("시스템 디스크", system),
            disk("데이터 디스크", data),
        ]
    }

    pub fn toggle_alerts(&mut self) {
        self.alerts_enabled = !self.alerts_enabled;
        self.recovery.clear();
    }

    pub fn check_alerts(&mut self) -> Option<String> {
        if !self.alerts_enabled || self.paused {
            return None;
        }
        let readings = self.readings();
        let recovery = self.recovery.entry(self.lab.active).or_insert([0; 5]);
        let mut warnings = Vec::new();
        for (reading, remaining) in readings.into_iter().zip(recovery) {
            if reading.high() {
                if *remaining == 0 {
                    warnings.push(reading.detail());
                }
                *remaining = REARM_SAMPLES;
            } else {
                *remaining = remaining.saturating_sub(1);
            }
        }
        if warnings.is_empty() {
            return None;
        }
        let body = warnings.join(" · ");
        self.lab.log(
            self.lab.current().name.clone(),
            format!("자원 경고 · {body}"),
            None,
        );
        Some(body)
    }
}

#[derive(PartialEq, Clone, Copy)]
pub enum Status {
    Running,
    Restarting,
    Stopped,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "실행 중",
            Self::Restarting => "재시작 중",
            Self::Stopped => "정지",
        }
    }
}

#[derive(Clone)]
pub struct Container {
    pub name: Cow<'static, str>,
    pub image: Cow<'static, str>,
    pub port: Cow<'static, str>,
    pub status: Status,
    pub deployment: Option<Box<crate::deploy::Deployment>>,
    pub memory_mib: u32,
    pub share: f32,
}

impl Container {
    pub fn cpu(&self, sample: Sample) -> f32 {
        if self.status == Status::Running {
            self.share * sample.cpu / 23.0
        } else {
            0.0
        }
    }
}

pub const CONTAINERS: [Container; 8] = [
    Container {
        name: Cow::Borrowed("screenbridge-api"),
        image: Cow::Borrowed("screenbridge-api:latest"),
        port: Cow::Borrowed("8443"),
        deployment: None,
        status: Status::Running,
        memory_mib: 420,
        share: 7.4,
    },
    Container {
        name: Cow::Borrowed("postgres"),
        image: Cow::Borrowed("postgres:16"),
        port: Cow::Borrowed("5432"),
        deployment: None,
        status: Status::Running,
        memory_mib: 3277,
        share: 5.2,
    },
    Container {
        name: Cow::Borrowed("remotesleep-server"),
        image: Cow::Borrowed("remotesleep-server:latest"),
        port: Cow::Borrowed("8080"),
        deployment: None,
        status: Status::Running,
        memory_mib: 640,
        share: 3.1,
    },
    Container {
        name: Cow::Borrowed("nginx"),
        image: Cow::Borrowed("nginx:alpine"),
        port: Cow::Borrowed("80, 443"),
        deployment: None,
        status: Status::Running,
        memory_mib: 96,
        share: 1.6,
    },
    Container {
        name: Cow::Borrowed("redis"),
        image: Cow::Borrowed("redis:7-alpine"),
        port: Cow::Borrowed("6379"),
        deployment: None,
        status: Status::Running,
        memory_mib: 720,
        share: 0.9,
    },
    Container {
        name: Cow::Borrowed("pihole"),
        image: Cow::Borrowed("pihole/pihole:latest"),
        port: Cow::Borrowed("53"),
        deployment: None,
        status: Status::Running,
        memory_mib: 88,
        share: 0.4,
    },
    Container {
        name: Cow::Borrowed("vaultwarden"),
        image: Cow::Borrowed("vaultwarden/server:latest"),
        port: Cow::Borrowed("8081"),
        deployment: None,
        status: Status::Restarting,
        memory_mib: 0,
        share: 0.0,
    },
    Container {
        name: Cow::Borrowed("backup-cron"),
        image: Cow::Borrowed("alpine:3.20"),
        port: Cow::Borrowed("—"),
        deployment: None,
        status: Status::Stopped,
        memory_mib: 0,
        share: 0.0,
    },
];

pub struct Disk {
    pub name: &'static str,
    pub mount: &'static str,
    pub used: u32,
    pub total: u32,
}

pub const DISKS: [Disk; 2] = [
    Disk {
        name: "시스템",
        mount: "/",
        used: 412,
        total: 1000,
    },
    Disk {
        name: "데이터",
        mount: "/mnt/data",
        used: 1720,
        total: 2000,
    },
];

pub const METRIC_NAMES: [&str; 6] = ["CPU", "온도", "메모리", "수신", "디스크", "Docker"];
impl Monitor {
    pub fn disks(&self) -> [Disk; 2] {
        let mut disks = DISKS;
        disks[1].used = self.lab.current().used;
        disks[1].total = self.lab.current().capacity;
        disks
    }
    pub fn menu_title(&self) -> String {
        let h = self.lab.current();
        let s = self.current();
        let mut items = Vec::new();
        for (i, enabled) in self.indicators.iter().enumerate() {
            if !enabled {
                continue;
            }
            let value = match i {
                0 => format!("{:.0}%", s.cpu),
                1 => format!("{:.0}°", s.temperature),
                2 => format!("{:.0}%", s.ram_percent()),
                3 => format!("↓{:.1}M", s.rx),
                4 => format!(
                    "{}%",
                    self.disks()
                        .iter()
                        .map(|d| d.used * 100 / d.total)
                        .max()
                        .unwrap_or(0)
                ),
                _ if h.docker => format!("{}/{}", h.running_count(), h.containers.len()),
                _ => "—".into(),
            };
            items.push(if self.show_names {
                format!("{} {value}", METRIC_NAMES[i])
            } else {
                value
            });
        }
        format!(
            "데모 {}{}",
            if self.paused { "Ⅱ " } else { "" },
            items.join(" · ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alerts_require_opt_in_and_running_measurements() {
        let mut m = Monitor::demo();
        let before = m.lab.events.len();
        assert!(m.check_alerts().is_none());
        m.toggle_alerts();
        m.paused = true;
        assert!(m.check_alerts().is_none());
        assert_eq!(m.lab.events.len(), before);
        m.paused = false;
        assert!(m.check_alerts().unwrap().contains("데이터 디스크 86.0%"));
        m.toggle_alerts();
        assert!(m.check_alerts().is_none());
        m.toggle_alerts();
        assert!(m.check_alerts().is_some());
    }

    #[test]
    fn simultaneous_thresholds_emit_one_alert_and_one_event() {
        let mut m = Monitor::demo();
        m.toggle_alerts();
        m.disk_alert = 86;
        m.memory_alert = 75;
        let sample = m.samples.back_mut().unwrap();
        sample.temperature = 80.;
        sample.cpu = 90.;
        sample.ram = 12.;
        let before = m.lab.events.len();
        let body = m.check_alerts().unwrap();
        for value in [
            "CPU 온도 80.0°C",
            "CPU 사용률 90.0%",
            "메모리 75.0%",
            "데이터 디스크 86.0%",
        ] {
            assert!(body.contains(value), "{body}");
        }
        assert!(!body.contains("시스템 디스크"));
        assert!(m.check_alerts().is_none());
        assert_eq!(m.lab.events.len(), before + 1);
        let event = &m.lab.events[0];
        assert_eq!(event.target, "G10");
        assert!(event.detail.contains(&body));
    }

    #[test]
    fn brief_recovery_or_pausing_does_not_rearm_alerts() {
        let mut m = Monitor::demo();
        m.toggle_alerts();
        m.disk_alert = 95;
        let cpu = |m: &mut Monitor, value| {
            m.advance();
            m.samples.back_mut().unwrap().cpu = value;
            m.check_alerts()
        };
        assert!(cpu(&mut m, 89.9).is_none());
        assert!(cpu(&mut m, 92.).is_some());
        for _ in 1..REARM_SAMPLES {
            assert!(cpu(&mut m, 89.).is_none());
        }
        m.paused = true;
        assert!(m.check_alerts().is_none());
        m.paused = false;
        assert!(cpu(&mut m, 91.).is_none());
        for _ in 0..REARM_SAMPLES {
            assert!(cpu(&mut m, 89.).is_none());
        }
        assert!(cpu(&mut m, 91.).is_some());
    }

    #[test]
    fn disks_and_hosts_have_independent_alerts() {
        let mut m = Monitor::demo();
        m.toggle_alerts();
        assert!(m.check_alerts().unwrap().contains("데이터 디스크"));
        m.disk_alert = 40;
        let new = m.check_alerts().unwrap();
        assert!(new.contains("시스템 디스크"));
        assert!(!new.contains("데이터 디스크"));
        m.select(3).unwrap();
        assert!(m.check_alerts().unwrap().contains("시스템 디스크"));
        assert_eq!(m.lab.events[0].target, "pve-01");
        m.select(1).unwrap();
        assert!(m.check_alerts().is_none());
    }

    #[test]
    fn samples_remain_bounded_and_in_order() {
        let mut monitor = Monitor::demo();
        let capacity = monitor.samples.capacity();
        for _ in 0..(HISTORY * 12) {
            monitor.advance();
            let point = monitor.current();
            assert!((0.0..=100.0).contains(&point.cpu));
            assert!((0.0..=100.0).contains(&point.ram_percent()));
            assert!(point.rx >= 0.0 && point.tx >= 0.0);
        }
        assert_eq!(monitor.samples.capacity(), capacity);
        assert_eq!(monitor.samples.len(), HISTORY);
        let start = monitor.samples.front().unwrap().second;
        assert_eq!(start, (HISTORY * 12) as u64);
        for (i, point) in monitor.samples.iter().enumerate() {
            assert_eq!(point.second, start + i as u64);
        }
    }

    #[test]
    fn pausing_stops_the_demo_clock_and_resumes_from_the_same_sample() {
        let mut monitor = Monitor::demo();
        let current = monitor.current();
        monitor.paused = true;
        for _ in 0..10 {
            monitor.advance();
        }
        assert_eq!(monitor.current(), current);
        monitor.paused = false;
        monitor.advance();
        assert_eq!(monitor.current().second, current.second + 1);
    }

    #[test]
    fn switching_regenerates_samples_and_stopped_targets_leave_selection_alone() {
        let mut m = Monitor::demo();
        let g10 = m.current();
        m.select(101).unwrap();
        let guest = m.current();
        assert_ne!(g10.cpu, guest.cpu);
        assert_eq!(g10.second, guest.second);
        m.lab
            .change_state(103, crate::lab::Operation::Stop)
            .unwrap();
        assert!(m.select(103).is_err());
        assert_eq!(m.lab.active, 101);
        assert_eq!(m.current(), guest);
        m.select(1).unwrap();
        assert_eq!(m.current(), g10);
    }

    #[test]
    fn long_charts_preserve_values_at_the_same_slot_without_extending_history() {
        for range in [60, 300, 3600, 21600, 86400] {
            let mut m = Monitor::demo();
            let t = Timeline::new(range, m.current().second);
            let original = t.points(&m);
            assert!(original.len() <= HISTORY);
            assert_eq!(original.len() as u64 * t.step, range as u64);
            for _ in 0..t.step {
                m.advance();
            }
            let next = Timeline::new(range, m.current().second);
            assert_eq!(next.last, t.last + 1);
            assert_eq!(original[1..], next.points(&m)[..t.count - 1]);
            assert_eq!(m.samples.len(), HISTORY);
        }
    }

    #[test]
    fn menu_tracks_disk_and_docker_changes_without_advancing_clock() {
        let mut m = Monitor::demo();
        m.paused = true;
        m.indicators = [false, false, false, false, true, true];
        m.show_names = true;
        let title = m.menu_title();
        assert!(title.contains("디스크 86%") && title.contains("Docker 6/8"));
        let h = m.lab.current_mut();
        h.cleanup = true;
        h.clean(&["backup_old"]).unwrap();
        h.control("postgres", crate::lab::Operation::Stop).unwrap();
        let title = m.menu_title();
        assert!(title.contains("디스크 85%") && title.contains("Docker 5/8"));
        m.select(3).unwrap();
        assert!(m.menu_title().contains("Docker —"));
    }
}
