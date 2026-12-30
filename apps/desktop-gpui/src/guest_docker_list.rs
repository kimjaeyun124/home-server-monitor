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
    MemoryPressure,
    MemoryUnknown,
    Unhealthy,
}

impl Scope {
    pub const OPTIONS: [(Self, &'static str); 7] = [
        (Self::All, "전체"),
        (Self::Running, "실행 중"),
        (Self::Stopped, "정지"),
        (Self::Restarting, "재시작 중"),
        (Self::Other, "기타"),
        (Self::MemoryPressure, "메모리 85% 이상"),
        (Self::Unhealthy, "상태 검사 실패"),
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
    Limit,
    Name,
    Headroom,
}

impl Order {
    pub const OPTIONS: [(Self, &'static str); 6] = [
        (Self::Default, "기본"),
        (Self::Limit, "한도 대비 ↓"),
        (Self::Cpu, "CPU ↓"),
        (Self::Memory, "메모리 ↓"),
        (Self::Name, "이름 ↑"),
        (Self::Headroom, "여유 ↑"),
    ];

    pub(super) fn compare(self, a: Option<f64>, b: Option<f64>) -> std::cmp::Ordering {
        // 여유만 오름차순으로 비교하되 미측정은 정렬 방향과 관계없이 마지막에 둔다.
        match (a, b) {
            (Some(a), Some(b)) if self == Self::Headroom => a.partial_cmp(&b),
            _ => b.partial_cmp(&a),
        }
        .unwrap_or(std::cmp::Ordering::Equal)
    }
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

#[derive(Clone, Copy)]
pub(super) struct Limit<'a> {
    pub label: &'a str,
    pub percent: f64,
    pub headroom: f64,
}

impl<'a> Limit<'a> {
    fn read(used: f64, limit: &'a str) -> Option<Self> {
        let label = limit.trim();
        let denominator = bytes(label)?;
        if denominator == 0. {
            return None;
        }
        let percent = used / denominator * 100.;
        percent.is_finite().then_some(Self {
            label,
            percent,
            headroom: denominator - used,
        })
    }
}

pub(super) fn ratio_text(n: f64) -> String {
    if n > 0. && n < 0.05 {
        "<0.1%".into()
    } else {
        format!("{n:.1}%")
    }
}

pub(super) struct Row<'a> {
    pub item: &'a Container,
    pub cpu: Option<(&'a str, f64)>,
    pub memory: Option<(&'a str, f64)>,
    pub limit: Option<Limit<'a>>,
}

impl Row<'_> {
    fn usage(&self, order: Order) -> Option<f64> {
        match order {
            Order::Cpu => self.cpu,
            Order::Memory => self.memory,
            Order::Limit => return self.limit.map(|v| v.percent),
            Order::Headroom => return self.limit.map(|v| v.headroom),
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

#[derive(Default)]
pub(super) struct MemoryCounts {
    pub high: usize,
    pub below: usize,
    pub unknown: usize,
}

impl List {
    pub fn select<'a>(&self, docker: &'a Docker, query: &str) -> Vec<Row<'a>> {
        self.select_with_counts(docker, query, |_| true).0
    }

    pub fn select_with_counts<'a>(
        &self,
        docker: &'a Docker,
        query: &str,
        in_view: impl Fn(&Container) -> bool,
    ) -> (Vec<Row<'a>>, MemoryCounts) {
        let words: Vec<_> = query
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        let mut rows = Vec::new();
        let mut counts = MemoryCounts::default();
        let state = match self.scope {
            Scope::MemoryPressure | Scope::MemoryUnknown | Scope::Unhealthy => Scope::Running,
            scope => scope,
        };
        for item in &docker.items {
            if !in_view(item) || (state != Scope::All && state != Scope::of(item)) {
                continue;
            }
            if self.scope == Scope::Unhealthy && item.health != Some(crate::ssh::Health::Unhealthy)
            {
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
                    // 실행 현황에서 넘어온 전체 ID가 이름이나 이미지에 포함돼도 다른 행을 열지 않는다.
                    if let Some(id) = word.strip_prefix("id:")
                        && crate::ssh::valid_id(id)
                    {
                        return item.identifier().eq_ignore_ascii_case(id);
                    }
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
            let (used, total) =
                measured.map_or(("", ""), |(_, s)| s.split_once('/').unwrap_or((s, "")));
            let memory = bytes(used).map(|n| (used.trim(), n));
            let limit = memory.and_then(|(_, n)| Limit::read(n, total));
            if matches!(self.scope, Scope::MemoryPressure | Scope::MemoryUnknown) {
                // 집계와 표시 행을 같은 측정값으로 판정하고, 정렬에는 원래 비율을 쓴다.
                let scope = match limit {
                    None => {
                        counts.unknown += 1;
                        Scope::MemoryUnknown
                    }
                    Some(v) if (v.percent * 10.).round_ties_even() / 10. >= 85. => {
                        counts.high += 1;
                        Scope::MemoryPressure
                    }
                    Some(_) => {
                        counts.below += 1;
                        continue;
                    }
                };
                if scope != self.scope {
                    continue;
                }
            }
            rows.push(Row {
                item,
                cpu,
                memory,
                limit,
            });
        }
        // 기본 목록에는 실행 중인 컨테이너가 먼저 온다. 미측정은 실제 0보다 뒤에 둔다.
        if self.order != Order::Default {
            rows.sort_unstable_by(|a, b| {
                self.order
                    .compare(a.usage(self.order), b.usage(self.order))
                    .then_with(|| a.item.name.cmp(&b.item.name))
                    .then_with(|| a.item.identifier().cmp(b.item.identifier()))
            });
        }
        (rows, counts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inventory() -> Docker {
        let mut docker = Docker::default();
        for (id, name, state, cpu, memory) in [
            ("A", "web", "running", "9.50%", "900MiB"),
            ("b", "worker", "running", "104.75%", "1.2 GiB"),
            ("c", "cache", "running", "0.00%", "0B"),
            ("d", "web", "running", "n/a", "--"),
            ("e", "old", "exited", "210%", "99GiB"),
            ("f", "queue", "restarting", "", ""),
        ] {
            let key = id.repeat(64);
            let snapshot = serde_json::from_value(serde_json::json!({
                "id":key, "name":name, "state":state, "image":"example/store:2026"
            }))
            .unwrap();
            let mut c = Container::from_snapshot(&snapshot).unwrap();
            c.project = Some(if id == "d" { "staging" } else { "shop" }.into());
            docker.items.push(c);
            if !cpu.is_empty() {
                docker.usage.insert(key, (cpu.into(), memory.into()));
            }
        }
        docker
    }

    fn ids(rows: Vec<Row<'_>>) -> String {
        rows.iter().map(|r| &r.item.identifier()[..1]).collect()
    }

    #[test]
    fn failed_health_stays_in_running_and_filters_by_project_without_stats() {
        use crate::ssh::Health;
        let mut docker = inventory();
        docker.items[0].health = Some(Health::Unhealthy);
        docker.items[1].health = Some(Health::Starting);
        docker.items[2].health = Some(Health::Healthy);
        docker.items[3].health = Some(Health::Unhealthy);
        // 실행을 멈춘 컨테이너의 오래된 결과는 사용하지 않는다.
        docker.items[4].health = Some(Health::Unhealthy);
        let mut list = List {
            scope: Scope::Running,
            order: Order::Default,
        };
        assert_eq!(ids(list.select(&docker, "")), "Abcd");
        list.scope = Scope::Unhealthy;
        list.order = Order::Cpu;
        assert_eq!(ids(list.select(&docker, "")), "Ad");
        assert_eq!(ids(list.select(&docker, "STAGING web")), "d");
        assert_eq!(ids(list.select(&docker, "shop")), "A");
        docker.items[0].health = Some(Health::Healthy);
        assert!(list.select(&docker, "shop").is_empty());
        docker.items[3].health = None;
        assert!(list.select(&docker, "").is_empty());
    }

    #[test]
    fn headroom_sorts_by_signed_bytes_and_keeps_unknowns_last() {
        let mut docker = inventory();
        for (id, value) in [
            ("A", "1024KiB / 1MiB"),
            ("b", "998MB / 1 GB"),
            ("c", "2MiB / 1MB"),
            ("d", "0B / 0B"),
            ("e", "2GiB / 1GiB"),
            ("f", "2GiB / 1GiB"),
        ] {
            docker
                .usage
                .insert(id.repeat(64), ("0%".into(), value.into()));
        }
        let mut list = List {
            scope: Scope::All,
            order: Order::Headroom,
        };
        let rows = list.select(&docker, "");
        assert_eq!(rows[0].limit.unwrap().headroom, -1_097_152.);
        assert_eq!(rows[1].limit.unwrap().headroom, 0.);
        assert_eq!(rows[2].limit.unwrap().headroom, 2_000_000.);
        assert!(rows[3..].iter().all(|row| row.limit.is_none()));
        assert_eq!(ids(rows), "cAbefd");
        list.scope = Scope::MemoryPressure;
        assert_eq!(ids(list.select(&docker, "shop")), "cAb");
        list.scope = Scope::Running;
        assert_eq!(ids(list.select(&docker, "web")), "Ad");
    }

    #[test]
    fn pressure_uses_the_visible_ratio_and_requires_live_measurements() {
        let mut docker = inventory();
        let mut list = List {
            scope: Scope::MemoryPressure,
            order: Order::Limit,
        };
        for (id, value) in [
            ("A", "8496 B / 10kB"),
            ("b", "8494 B / 10kB"),
            ("c", "850 MiB / 1000 MiB"),
            ("d", "2GiB / 1GiB"),
            ("e", "2GiB / 1GiB"),
            ("f", "2GiB / 1GiB"),
        ] {
            docker
                .usage
                .insert(id.repeat(64), ("42%".into(), value.into()));
        }
        let rows = list.select(&docker, "");
        assert_eq!(
            ratio_text(rows.last().unwrap().limit.unwrap().percent),
            "85.0%"
        );
        assert_eq!(ids(rows), "dcA");
        assert_eq!(ids(list.select(&docker, "shop")), "cA");
        assert_eq!(ids(list.select(&docker, "web staging")), "d");
        list.order = Order::Name;
        assert_eq!(ids(list.select(&docker, "shop")), "cA");
        list.scope = Scope::Running;
        assert_eq!(list.select(&docker, "").len(), 4);
    }

    #[test]
    fn unknown_memory_counts_live_ratios_without_treating_zero_as_missing() {
        let mut docker = inventory();
        for (id, value) in [
            ("A", "8495B / 10000B"),
            ("b", "1.2 GiB"),
            ("c", "0B / 1MiB"),
            ("d", "-- / 1MiB"),
        ] {
            docker.usage.get_mut(&id.repeat(64)).unwrap().1 = value.into();
        }
        let mut list = List {
            scope: Scope::MemoryPressure,
            order: Order::Memory,
        };
        let (alerts, counts) = list.select_with_counts(&docker, "", |_| true);
        assert_eq!(ids(alerts), "A");
        assert_eq!((counts.high, counts.below, counts.unknown), (1, 1, 2));

        list.scope = Scope::MemoryUnknown;
        let (missing, counts) = list.select_with_counts(&docker, "", |_| true);
        assert_eq!((counts.high, counts.below, counts.unknown), (1, 1, 2));
        assert_eq!(missing[0].memory.unwrap().0, "1.2 GiB");
        assert!(missing[1].memory.is_none());
        assert_eq!(ids(missing), "bd");

        docker.usage.remove(&"A".repeat(64));
        docker.usage.get_mut(&"c".repeat(64)).unwrap().1 = "0B / 0B".into();
        let (missing, counts) = list.select_with_counts(&docker, "", |_| true);
        assert_eq!((counts.high, counts.below, counts.unknown), (0, 0, 4));
        assert_eq!(ids(missing), "bcAd");
    }

    #[test]
    fn pressure_does_not_guess_an_unknown_usage_or_limit() {
        let mut docker = inventory();
        let list = List {
            scope: Scope::MemoryPressure,
            order: Order::Default,
        };
        assert!(list.select(&docker, "").is_empty());
        let key = "A".repeat(64);
        for measurement in [
            "0B / 3MiB",
            "1GiB / 0B",
            "1GiB / --",
            "1GiB / 3unknown",
            "-1B / 10B",
            "-- / 1MiB",
            "NaN B / 1B",
            "3B / -1B",
            "1MiB",
            "3MiB / 5MiB",
        ] {
            docker
                .usage
                .insert(key.clone(), ("10%".into(), measurement.into()));
            assert!(list.select(&docker, "").is_empty(), "{measurement}");
        }
        for (measurement, expected) in [
            ("849499B / 1000000B", ""),
            ("8495B / 10000B", "A"),
            ("85B / 100B", "A"),
        ] {
            docker
                .usage
                .insert(key.clone(), ("--".into(), measurement.into()));
            assert_eq!(ids(list.select(&docker, "")), expected, "{measurement}");
        }
        docker
            .usage
            .insert(key.clone(), ("--".into(), "2MiB / 2MiB".into()));
        assert_eq!(ids(list.select(&docker, "")), "A");
        docker.usage.remove(&key);
        assert!(list.select(&docker, "").is_empty());
    }

    #[test]
    fn memory_sort_and_limit_sort_keep_distinct_units_and_exclude_stopped_items() {
        let mut d = inventory();
        for (id, sample) in [
            ("A", " 900MiB / 1GiB"),
            ("b", "1.2 GB / 4.0GB"),
            ("c", "0B / 512MiB"),
            ("d", "3MiB / 0B"),
            ("e", "9GiB / 1GiB"),
        ] {
            d.usage.get_mut(&id.repeat(64)).unwrap().1 = sample.into();
        }
        let mut list = List {
            order: Order::Limit,
            ..List::default()
        };
        let rows = list.select(&d, "");
        assert_eq!(rows[0].memory, Some(("900MiB", 900. * 1024. * 1024.)));
        assert_eq!(rows[0].limit.unwrap().label, "1GiB");
        assert_eq!(ratio_text(rows[0].limit.unwrap().percent), "87.9%");
        assert_eq!(rows[1].limit.unwrap().percent, 30.);
        assert_eq!(rows[2].limit.unwrap().percent, 0.);
        assert!(rows[3..].iter().all(|r| r.limit.is_none()));
        assert!(
            rows.iter()
                .find(|r| r.item.name == "old")
                .unwrap()
                .memory
                .is_none()
        );
        list.order = Order::Memory;
        assert!(ids(list.select(&d, "")).starts_with("bAdc"));
    }

    #[test]
    fn unusable_denominators_never_hide_a_valid_amount_or_produce_a_false_zero() {
        for value in ["", "0B", "NaN MB", "-1GiB", "1KB / 42MB", "5.1", "??"] {
            assert!(Limit::read(10., value).is_none());
        }
        let mut d = inventory();
        d.usage.get_mut(&"A".repeat(64)).unwrap().1 = "1KiB / ?".into();
        let rows = List::default().select(&d, "web shop");
        assert_eq!(rows[0].memory, Some(("1KiB", 1024.)));
        assert!(rows[0].limit.is_none());
        assert_eq!(
            ratio_text(Limit::read(1., "1GiB").unwrap().percent),
            "<0.1%"
        );
        assert_eq!(ratio_text(Limit::read(0., "9B").unwrap().percent), "0.0%");
        assert_eq!(
            ratio_text(Limit::read(10., "8B").unwrap().percent),
            "125.0%"
        );
    }

    #[test]
    fn full_id_search_does_not_substitute_a_renamed_or_recreated_container() {
        let id = "a".repeat(64);
        let exact = format!("id:{id}");
        let mut docker = Docker::default();
        for key in [format!("{}b", &id[..63]), id.to_uppercase()] {
            let snapshot = serde_json::from_value(serde_json::json!({
                "id":key, "name":"web", "state":"running", "image":format!("registry/{exact}")
            }))
            .unwrap();
            docker
                .items
                .push(Container::from_snapshot(&snapshot).unwrap());
        }
        let list = List::default();
        assert_eq!(
            ids(list.select(&docker, &format!("WEB {}", exact.to_uppercase()))),
            "A"
        );
        assert_eq!(ids(list.select(&docker, "registry/id:aaaa")), "aA");
        assert_eq!(ids(list.select(&docker, "id:aaaa")), "aA");
        docker.items.pop();
        assert!(list.select(&docker, &exact).is_empty());
    }

    #[test]
    fn search_matches_words_across_fields_and_disambiguates_equal_names() {
        let docker = inventory();
        let list = List::default();
        assert_eq!(ids(list.select(&docker, "  SHOP   wEb  2026 ")), "A");
        assert_eq!(ids(list.select(&docker, "store web StAgInG")), "d");
        assert_eq!(ids(list.select(&docker, "web aaaa")), "A");
        assert!(list.select(&docker, "aaa").is_empty());
        assert!(list.select(&docker, "web worker").is_empty());
        assert_eq!(ids(list.select(&docker, " ")), "Abcdef");
    }

    #[test]
    fn cpu_sort_keeps_multicore_usage_and_puts_real_zero_above_missing_data() {
        let docker = inventory();
        let list = List {
            order: Order::Cpu,
            ..List::default()
        };
        let rows = list.select(&docker, "");
        assert_eq!(rows[0].cpu.unwrap().1, 104.75);
        assert_eq!(rows[2].cpu.unwrap().1, 0.);
        assert!(
            rows[3..]
                .iter()
                .all(|r| r.cpu.is_none() && r.memory.is_none())
        );
        assert_eq!(ids(rows), "bAcefd");
        assert_eq!(docker.items[0].identifier(), "A".repeat(64));
    }

    #[test]
    fn memory_order_converts_units_and_handles_missing_and_invalid_numbers() {
        let mut docker = inventory();
        let list = List {
            order: Order::Memory,
            scope: Scope::Running,
        };
        assert_eq!(ids(list.select(&docker, "")), "bAcd");
        assert_eq!(bytes("1024 KiB"), bytes("1MiB"));
        assert_eq!(bytes("1.25MB"), Some(1_250_000.));
        for bad in ["1", "1 M", "nan", "-1MiB", "2XB", "", "InfGiB"] {
            assert!(bytes(bad).is_none());
        }
        let key = docker.items[1].identifier().to_owned();
        docker.usage.insert(key, ("NaN%".into(), "900MiB".into()));
        let tied = list.select(&docker, "");
        assert!(tied[1].cpu.is_none());
        assert_eq!(ids(tied), "Abcd");
    }

    #[test]
    fn filtering_does_not_change_control_targets_or_include_restarting_as_stopped() {
        let docker = inventory();
        for (scope, expected) in [
            (Scope::Running, "cAdb"),
            (Scope::Stopped, "e"),
            (Scope::Restarting, "f"),
            (Scope::Other, ""),
        ] {
            let list = List {
                scope,
                order: Order::Name,
            };
            let shown = list.select(&docker, "");
            for row in &shown {
                assert!(docker.items.iter().any(|item| std::ptr::eq(item, row.item)));
            }
            assert_eq!(ids(shown), expected);
        }
    }
}
