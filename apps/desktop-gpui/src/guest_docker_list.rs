//! 게스트에서 받은 목록은 그대로 두고, 필터와 단위를 적용한 표시 행만 만든다.
use super::{Container, Docker};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Scope {
    #[default]
    All,
    Running,
    Stopped,
    Restarting,
    Other,
}

impl Scope {
    pub const OPTIONS: [(Self, &'static str); 5] = [
        (Self::All, "전체"),
        (Self::Running, "실행 중"),
        (Self::Stopped, "정지"),
        (Self::Restarting, "재시작 중"),
        (Self::Other, "기타"),
    ];

    fn of(c: &Container) -> Self {
        match c.state.as_str() {
            "running" => Self::Running,
            "exited" | "dead" | "stopped" => Self::Stopped,
            "restarting" => Self::Restarting,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Order {
    #[default]
    Default,
    Cpu,
    Memory,
    Name,
}

impl Order {
    pub const OPTIONS: [(Self, &'static str); 4] = [
        (Self::Default, "기본"),
        (Self::Cpu, "CPU ↓"),
        (Self::Memory, "메모리 ↓"),
        (Self::Name, "이름 ↑"),
    ];
}

fn nonnegative(s: &str) -> Option<f64> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
}

fn bytes(s: &str) -> Option<f64> {
    let s = s.trim();
    let split = s.find(|ch: char| ch.is_ascii_alphabetic())?;
    let (size, unit) = s.split_at(split);
    let factor = match unit {
        "B" => 1.,
        "KiB" => 1024.,
        "MiB" => 1024_f64.powi(2),
        "GiB" => 1024_f64.powi(3),
        "TiB" => 1024_f64.powi(4),
        "PiB" => 1024_f64.powi(5),
        "EiB" => 1024_f64.powi(6),
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    let size = nonnegative(size)? * factor;
    size.is_finite().then_some(size)
}

pub(super) struct Row<'a> {
    pub item: &'a Container,
    pub cpu: Option<(&'a str, f64)>,
    pub memory: Option<(&'a str, f64)>,
}

impl Row<'_> {
    fn usage(&self, order: Order) -> Option<f64> {
        match order {
            Order::Cpu => self.cpu,
            Order::Memory => self.memory,
            _ => None,
        }
        .map(|(_, value)| value)
    }
}

#[derive(Default)]
pub(super) struct List {
    pub scope: Scope,
    pub order: Order,
}

impl List {
    pub fn select<'a>(&self, docker: &'a Docker, query: &str) -> Vec<Row<'a>> {
        let words: Vec<_> = query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        let mut rows = Vec::new();
        for item in &docker.items {
            if self.scope != Scope::All && self.scope != Scope::of(item) {
                continue;
            }
            if !words.is_empty() {
                let fields = [
                    item.name.as_str(),
                    item.image.as_str(),
                    item.project.as_deref().unwrap_or_default(),
                ]
                .map(str::to_ascii_lowercase);
                if !words.iter().all(|word| {
                    fields.iter().any(|v| v.contains(word))
                        || (word.len() >= 4
                            && item
                                .identifier()
                                .get(..word.len())
                                .is_some_and(|v| v.eq_ignore_ascii_case(word)))
                }) {
                    continue;
                }
            }
            let measured = docker
                .usage
                .get(item.identifier())
                .filter(|_| item.running());
            let cpu = measured
                .and_then(|(s, _)| Some((s.as_str(), nonnegative(s.trim().strip_suffix('%')?)?)));
            let memory = measured.and_then(|(_, s)| Some((s.as_str(), bytes(s)?)));
            rows.push(Row { item, cpu, memory });
        }
        // 기본 목록에는 실행 중인 컨테이너가 먼저 온다. 미측정은 실제 0보다 뒤에 둔다.
        if self.order != Order::Default {
            rows.sort_unstable_by(|a, b| {
                b.usage(self.order)
                    .partial_cmp(&a.usage(self.order))
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.item.name.cmp(&b.item.name))
                    .then_with(|| a.item.identifier().cmp(b.item.identifier()))
            });
        }
        rows
    }
}
