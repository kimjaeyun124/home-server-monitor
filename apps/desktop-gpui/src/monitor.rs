//! 서버 연결 없이 기존 Mac 데모와 같은 8개 컨테이너를 표시한다.
//! 한 번의 갱신으로 메뉴 막대와 대시보드가 같은 표본을 사용한다.
use std::collections::VecDeque;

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
    fn demo(second: u64) -> Self {
        let x = second as f32;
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

    pub fn ram_percent(self) -> f32 {
        self.ram / RAM_GIB * 100.0
    }
}

pub struct Monitor {
    pub samples: VecDeque<Sample>,
    pub paused: bool,
}

impl Monitor {
    pub fn demo() -> Self {
        Self {
            samples: (0..HISTORY as u64).map(Sample::demo).collect(),
            paused: false,
        }
    }

    pub fn current(&self) -> Sample {
        *self.samples.back().expect("데모 표본 초기화")
    }

    pub fn advance(&mut self) {
        if !self.paused {
            let next = Sample::demo(self.current().second + 1);
            self.samples.pop_front();
            self.samples.push_back(next);
        }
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

pub struct Container {
    pub name: &'static str,
    pub image: &'static str,
    pub port: &'static str,
    pub status: Status,
    pub memory_mib: u32,
    share: f32,
}

impl Container {
    pub fn cpu(&self, sample: Sample) -> f32 {
        self.share * sample.cpu / 23.0
    }
}

pub const CONTAINERS: [Container; 8] = [
    Container {
        name: "screenbridge-api",
        image: "screenbridge-api:latest",
        port: "8443",
        status: Status::Running,
        memory_mib: 420,
        share: 7.4,
    },
    Container {
        name: "postgres",
        image: "postgres:16",
        port: "5432",
        status: Status::Running,
        memory_mib: 3277,
        share: 5.2,
    },
    Container {
        name: "remotesleep-server",
        image: "remotesleep-server:latest",
        port: "8080",
        status: Status::Running,
        memory_mib: 640,
        share: 3.1,
    },
    Container {
        name: "nginx",
        image: "nginx:alpine",
        port: "80, 443",
        status: Status::Running,
        memory_mib: 96,
        share: 1.6,
    },
    Container {
        name: "redis",
        image: "redis:7-alpine",
        port: "6379",
        status: Status::Running,
        memory_mib: 720,
        share: 0.9,
    },
    Container {
        name: "pihole",
        image: "pihole/pihole:latest",
        port: "53",
        status: Status::Running,
        memory_mib: 88,
        share: 0.4,
    },
    Container {
        name: "vaultwarden",
        image: "vaultwarden/server:latest",
        port: "8081",
        status: Status::Restarting,
        memory_mib: 0,
        share: 0.0,
    },
    Container {
        name: "backup-cron",
        image: "alpine:3.20",
        port: "—",
        status: Status::Stopped,
        memory_mib: 0,
        share: 0.0,
    },
];

pub fn running_count() -> usize {
    CONTAINERS
        .iter()
        .filter(|c| c.status == Status::Running)
        .count()
}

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
