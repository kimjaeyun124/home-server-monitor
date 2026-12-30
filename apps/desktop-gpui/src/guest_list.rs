//! 원본 인벤토리와 선택 상태를 유지하고 표시할 행만 필터링한다.
use super::{Guest, Item};
use std::cmp::Ordering;

#[derive(Copy, Clone, Default, PartialEq)]
pub(super) enum StatusFilter {
    #[default]
    All,
    Running,
    Stopped,
    Locked,
}
impl StatusFilter {
    pub const OPTIONS: [(Self, &'static str); 4] = [
        (Self::All, "모든 상태"),
        (Self::Running, "실행 중"),
        (Self::Stopped, "정지"),
        (Self::Locked, "잠금"),
    ];

    fn matches(self, i: &Item) -> bool {
        match self {
            Self::All => true,
            Self::Running => i.guest.status == "running",
            Self::Stopped => i.guest.status == "stopped",
            Self::Locked => i.lock.is_some(),
        }
    }
}

#[derive(Copy, Clone, Default, PartialEq)]
pub(super) enum Order {
    #[default]
    Id,
    Cpu,
    Memory,
    Ratio,
    Root,
    Receive,
    Send,
}
impl Order {
    pub const OPTIONS: [(Self, &'static str); 7] = [
        (Self::Root, "LXC 루트 ↓"),
        (Self::Id, "번호 ↑"),
        (Self::Cpu, "CPU ↓"),
        (Self::Memory, "메모리 사용량 ↓"),
        (Self::Ratio, "메모리 사용률 ↓"),
        (Self::Receive, "수신 ↓"),
        (Self::Send, "송신 ↓"),
    ];

    pub fn rate(self, item: &Item, previous: bool) -> Option<f64> {
        if previous || item.guest.status != "running" {
            return None;
        }
        match self {
            Self::Receive => item.receive_rate,
            Self::Send => item.send_rate,
            _ => None,
        }
        .filter(|n| n.is_finite() && *n >= 0.)
    }
}

pub(super) fn cpu(i: &Item) -> Option<f64> {
    i.cpu
        .filter(|v| i.guest.status == "running" && v.is_finite() && *v >= 0.)
}

pub(super) fn ram(i: &Item) -> Option<u64> {
    i.mem.filter(|_| i.guest.status == "running")
}

pub(super) fn ram_ratio(i: &Item) -> Option<f64> {
    Some(ram(i)? as f64 / i.maxmem.filter(|v| *v > 0)? as f64)
}

// QEMU의 disk=0은 빈 디스크로 볼 수 없다. 루트 사용률 비교에는 LXC 상한도 필요하다.
pub(super) fn root(item: &Item) -> Option<(u64, u64)> {
    if item.guest.kind != "lxc" || item.guest.status != "running" {
        return None;
    }
    item.disk.zip(item.maxdisk.filter(|&n| n > 0))
}

// 필터의 경계와 화면에 보이는 소수 첫째 자리가 서로 다르지 않게 한다.
pub(super) fn displayed_percent(ratio: f64) -> f64 {
    (ratio * 1000.).round_ties_even() / 10.
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Resource {
    Either,
    Cpu,
    Memory,
    Both,
    Root,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct UsageFilter {
    pub resource: Resource,
    pub percent: u8,
}

impl UsageFilter {
    pub const INITIAL: Self = Self {
        resource: Resource::Either,
        percent: 80,
    };

    fn matches(self, item: &Item) -> bool {
        let limit = f64::from(self.percent);
        let high_cpu = cpu(item).is_some_and(|v| displayed_percent(v) >= limit);
        let high_ram = ram_ratio(item).is_some_and(|v| displayed_percent(v) >= limit);
        match self.resource {
            Resource::Either => high_cpu || high_ram,
            Resource::Cpu => high_cpu,
            Resource::Memory => high_ram,
            Resource::Both => high_cpu && high_ram,
            Resource::Root => root(item).is_some_and(|(used, total)| {
                displayed_percent(used as f64 / total as f64) >= limit
            }),
        }
    }
}

pub(super) const PAGE_SIZE: usize = 20;

#[derive(Default)]
pub(super) struct GuestList {
    pub kind: &'static str,
    pub state: StatusFilter,
    pub order: Order,
    pub usage: Option<UsageFilter>,
    pub page: usize,
    pub cursor: Option<Guest>,
}

pub(super) struct Neighbors<'a> {
    pub number: usize,
    pub total: usize,
    pub previous: Option<&'a Guest>,
    pub next: Option<&'a Guest>,
}

// 페이지와 키보드 커서는 개요에서 이동할 순서에 영향을 주지 않는다.
#[derive(Clone)]
pub(super) struct Browse {
    pub query: String,
    kind: &'static str,
    state: StatusFilter,
    order: Order,
    usage: Option<UsageFilter>,
    previous: bool,
}

impl Browse {
    pub fn matches(
        &self,
        list: &GuestList,
        items: &[Item],
        source: &Guest,
        target: &Guest,
    ) -> bool {
        self.kind == list.kind
            && self.state == list.state
            && self.order == list.order
            && self.usage == list.usage
            && list
                .neighbors(items, &self.query, source)
                .is_some_and(|n| (if self.previous { n.previous } else { n.next }) == Some(target))
    }
}

fn matches(item: &Item, terms: &[&str]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let guest = &item.guest;
    let label = guest.label().to_lowercase();
    let tags = item.tags.as_deref().unwrap_or_default().to_lowercase();
    terms.iter().copied().all(|term| {
        if let Some(id) = term.strip_prefix('#') {
            return id.bytes().all(|c| c.is_ascii_digit())
                && id.parse::<u32>().ok() == Some(guest.vmid);
        }
        if let Some(node) = term.strip_prefix("node:") {
            return !node.is_empty() && node.eq_ignore_ascii_case(&guest.node);
        }
        if let Some(tag) = term.strip_prefix("tag:") {
            return !tag.is_empty() && tags.split(';').any(|t| t.trim() == tag);
        }
        label.contains(term) || tags.contains(term)
    })
}

impl GuestList {
    pub fn browse(&self, query: &str, previous: bool) -> Browse {
        Browse {
            query: query.to_owned(),
            kind: self.kind,
            state: self.state,
            order: self.order,
            usage: self.usage,
            previous,
        }
    }

    pub fn neighbors<'a>(
        &self,
        items: &'a [Item],
        query: &str,
        guest: &Guest,
    ) -> Option<Neighbors<'a>> {
        let rows = self.select_inventory(items, query, false);
        let index = rows.iter().position(|row| &row.guest == guest)?;
        Some(Neighbors {
            number: index + 1,
            total: rows.len(),
            previous: index.checked_sub(1).map(|i| &rows[i].guest),
            next: rows.get(index + 1).map(|row| &row.guest),
        })
    }

    pub fn search_changed(&mut self, items: &[Item], query: &str) {
        self.page = 0;
        self.cursor = None;
        if !query.trim().is_empty()
            && let [only] = self.select(items, query).as_slice()
        {
            self.cursor = Some(only.guest.clone());
        }
    }

    // 갱신으로 순위가 바뀌어도 같은 행 번호에 들어온 다른 게스트를 열지 않는다.
    pub fn pointed(&self, shown: &[&Item]) -> Option<usize> {
        let cursor = self.cursor.as_ref()?;
        self.range(shown.len()).find(|&i| &shown[i].guest == cursor)
    }

    pub fn step(&mut self, shown: &[&Item], up: bool) {
        if shown.is_empty() {
            self.cursor = None;
            return;
        }
        let page = self.range(shown.len());
        let index = match (self.pointed(shown), up) {
            (None, true) => page.end - 1,
            (None, false) => page.start,
            (Some(i), true) => i.saturating_sub(1),
            (Some(i), false) => (i + 1).min(shown.len() - 1),
        };
        self.page = index / PAGE_SIZE;
        self.cursor = Some(shown[index].guest.clone());
    }

    // 조회 중 목록이 줄어들어도 비어 있는 마지막 페이지에 머물지 않는다.
    pub fn range(&self, count: usize) -> std::ops::Range<usize> {
        let start = self.page.min(count.saturating_sub(1) / PAGE_SIZE) * PAGE_SIZE;
        start..count.min(start.saturating_add(PAGE_SIZE))
    }

    fn includes(&self, i: &Item, terms: &[&str]) -> bool {
        (self.kind.is_empty() || i.guest.kind == self.kind)
            && self.state.matches(i)
            && self.usage.is_none_or(|f| f.matches(i))
            && matches(i, terms)
    }

    // 마지막 쪽이 사라진 뒤 결과가 늘어도 읽던 쪽을 유지한다. 정렬 없이 첫 행까지만 센다.
    pub fn clamp_after_refresh(&mut self, items: &[Item], query: &str) -> bool {
        if self.page == 0 {
            return false;
        }
        let query = query.trim().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let count = items
            .iter()
            .filter(|i| self.includes(i, &terms))
            .take(self.page.saturating_mul(PAGE_SIZE).saturating_add(1))
            .count();
        let page = self.range(count).start / PAGE_SIZE;
        if self.page == page {
            return false;
        }
        self.page = page;
        self.cursor = None;
        true
    }

    pub fn select<'a>(&self, items: &'a [Item], query: &str) -> Vec<&'a Item> {
        self.select_inventory(items, query, false)
    }

    pub fn select_inventory<'a>(
        &self,
        items: &'a [Item],
        query: &str,
        previous: bool,
    ) -> Vec<&'a Item> {
        let query = query.trim().to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        let mut shown: Vec<_> = items.iter().filter(|i| self.includes(i, &terms)).collect();
        // 실제 0과 미측정을 구분하고, 갱신 시 동률인 행이 뒤섞이지 않도록 한다.
        shown.sort_unstable_by(|a, b| {
            match self.order {
                Order::Id => Ordering::Equal,
                Order::Root => match (root(a), root(b)) {
                    (Some((au, at)), Some((bu, bt))) => {
                        (u128::from(bu) * u128::from(at)).cmp(&(u128::from(au) * u128::from(bt)))
                    }
                    (a, b) => b.is_some().cmp(&a.is_some()),
                },
                Order::Cpu => cpu(b).partial_cmp(&cpu(a)).unwrap_or(Ordering::Equal),
                Order::Memory => ram(b).cmp(&ram(a)),
                Order::Ratio => ram_ratio(b)
                    .partial_cmp(&ram_ratio(a))
                    .unwrap_or(Ordering::Equal),
                Order::Receive | Order::Send => self
                    .order
                    .rate(b, previous)
                    .partial_cmp(&self.order.rate(a, previous))
                    .unwrap_or(Ordering::Equal),
            }
            .then_with(|| a.guest.vmid.cmp(&b.guest.vmid))
        });
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inventory() -> Vec<Item> {
        serde_json::from_value(json!([
            {"node":"first","name":"cache","vmid":4,"type":"lxc","status":"running","tags":"prod;cache","cpu":0.6,"mem":300,"lock":"backup"},
            {"node":"first","name":"db","vmid":2,"type":"qemu","status":"running","tags":"prod","cpu":0.6,"mem":500},
            {"node":"other","name":"idle","vmid":3,"type":"qemu","status":"running","cpu":0.0,"mem":0},
            {"node":"first","name":"db","vmid":1,"type":"lxc","status":"stopped","tags":"dev","cpu":1.0,"mem":700},
            {"node":"other","name":"worker","vmid":5,"type":"lxc","status":"running"}
        ])).unwrap()
    }

    fn ids(list: &GuestList, items: &[Item], query: &str) -> Vec<u32> {
        list.select(items, query)
            .iter()
            .map(|i| i.guest.vmid)
            .collect()
    }

    #[test]
    fn neighbors_crosses_filtered_pages_without_wrapping() {
        let mut items = vec![inventory()[1].clone(); PAGE_SIZE + 3];
        for (i, item) in items.iter_mut().enumerate() {
            item.guest.vmid = 200 + i as u32;
        }
        items[0].tags = Some("preprod".into());
        items[PAGE_SIZE + 1].guest.kind = "lxc".into();
        let list = GuestList {
            kind: "qemu",
            page: 1,
            cursor: Some(items[1].guest.clone()),
            ..Default::default()
        };
        let at = |i: usize| {
            list.neighbors(&items, "DB node:first tag:prod", &items[i].guest)
                .unwrap()
        };
        assert!(at(1).previous.is_none());
        let edge = at(PAGE_SIZE);
        assert_eq!((edge.number, edge.total), (PAGE_SIZE, PAGE_SIZE + 1));
        assert!(edge.next == Some(&items[PAGE_SIZE + 2].guest));
        let last = at(PAGE_SIZE + 2);
        assert!(last.previous == Some(&items[PAGE_SIZE].guest));
        assert!(last.next.is_none());
    }

    #[test]
    fn neighbors_distinguishes_single_result_from_a_missing_source() {
        let mut items = inventory();
        let list = GuestList::default();
        let guest = items[0].guest.clone();
        let only = list.neighbors(&items, "#4", &guest).unwrap();
        assert_eq!((only.number, only.total), (1, 1));
        assert!(only.previous.is_none() && only.next.is_none());
        assert!(list.neighbors(&items, "#2", &guest).is_none());
        items[0].guest.node = "other".into();
        assert!(list.neighbors(&items, "#4", &guest).is_none());
    }

    #[test]
    fn neighbors_rechecks_rank_and_target_identity_on_refresh() {
        let mut items = inventory();
        let list = GuestList {
            order: Order::Cpu,
            ..Default::default()
        };
        let source = items[1].guest.clone();
        let target = items[0].guest.clone();
        let next = list.browse("", false);
        let previous = list.browse("", true);
        assert!(next.matches(&list, &items, &source, &target));
        assert!(previous.matches(&list, &items, &target, &source));
        items[1].cpu = Some(0.9);
        assert!(next.matches(&list, &items, &source, &target));
        items[2].cpu = Some(0.8);
        assert!(!next.matches(&list, &items, &source, &target));
        items[2].cpu = None;
        items[0].guest.name = "replacement".into();
        assert!(!next.matches(&list, &items, &source, &target));
        items.remove(0);
        assert!(!next.matches(&list, &items, &source, &target));
    }

    #[test]
    fn neighbors_requires_the_displayed_filter_even_if_the_pair_still_matches() {
        let mut items = inventory();
        let mut list = GuestList {
            usage: Some(UsageFilter {
                resource: Resource::Cpu,
                percent: 50,
            }),
            ..Default::default()
        };
        let next = list.browse("tag:prod", false);
        let source = items[1].guest.clone();
        let target = items[0].guest.clone();
        assert!(next.matches(&list, &items, &source, &target));
        list.state = StatusFilter::Running;
        assert!(!next.matches(&list, &items, &source, &target));
        list.state = StatusFilter::All;
        list.order = Order::Cpu;
        assert!(!next.matches(&list, &items, &source, &target));
        list.order = Order::Id;
        items[0].cpu = Some(0.49);
        assert!(!next.matches(&list, &items, &source, &target));
        list.usage = None;
        assert!(!next.matches(&list, &items, &source, &target));
    }

    #[test]
    fn points_to_a_unique_match_but_never_substitutes_a_different_guest_on_enter() {
        let mut list = GuestList::default();
        let mut items = inventory();
        for query in ["", "db", "missing"] {
            list.search_changed(&items, query);
            assert!(list.cursor.is_none());
        }
        list.search_changed(&items, "#2");
        assert_eq!(list.pointed(&list.select(&items, "#2")), Some(0));
        items[1].guest.name = "replacement".into();
        assert!(list.pointed(&list.select(&items, "#2")).is_none());
        list.search_changed(&items, "replacement");
        items[1].guest.status = "stopped".into();
        assert!(list.pointed(&list.select(&items, "replacement")).is_none());
    }

    #[test]
    fn arrows_cross_both_page_edges_and_clamp_at_the_last_item() {
        let mut items = vec![inventory()[1].clone(); PAGE_SIZE + 1];
        for (i, item) in items.iter_mut().enumerate() {
            item.guest.vmid = i as u32 + 200;
        }
        let mut list = GuestList::default();
        let shown = list.select(&items, "");
        list.step(&shown, true);
        assert_eq!(list.pointed(&shown), Some(PAGE_SIZE - 1));
        list.step(&shown, false);
        list.step(&shown, false);
        assert_eq!(list.page, 1);
        assert_eq!(list.pointed(&shown), Some(PAGE_SIZE));
        list.step(&shown, true);
        assert_eq!(list.page, 0);
        assert_eq!(list.pointed(&shown), Some(PAGE_SIZE - 1));
        list.step(&[], false);
        assert!(list.cursor.is_none());
    }

    #[test]
    fn keeps_the_candidate_when_only_measurements_change() {
        let mut items = inventory();
        let mut list = GuestList {
            order: Order::Cpu,
            ..Default::default()
        };
        list.step(&list.select(&items, ""), false);
        assert_eq!(list.cursor.as_ref().unwrap().vmid, 2);
        items[0].cpu = Some(0.9);
        let shown = list.select(&items, "");
        assert_eq!(list.pointed(&shown), Some(1));
        list.step(&shown, true);
        assert_eq!(list.cursor.unwrap().vmid, 4);
    }

    #[test]
    fn exact_number_does_not_match_longer_ids_or_tags() {
        let mut items = inventory();
        items[0].guest.vmid = 20;
        items[2].tags = Some("2;db".into());
        let list = GuestList::default();
        assert_eq!(ids(&list, &items, "  #2 "), [2]);
        assert_eq!(ids(&list, &items, "2"), [2, 3, 20]);
        assert!(ids(&list, &items, "#9999999999999").is_empty());
    }

    #[test]
    fn combines_type_status_tag_and_node_with_an_empty_result() {
        let mut list = GuestList::default();
        let items = inventory();
        assert_eq!(ids(&list, &items, ""), [1, 2, 3, 4, 5]);
        assert_eq!(ids(&list, &items, " PROd "), [2, 4]);
        list.kind = "lxc";
        list.state = StatusFilter::Running;
        assert_eq!(ids(&list, &items, "prod"), [4]);
        list.state = StatusFilter::Locked;
        assert_eq!(ids(&list, &items, "first"), [4]);
        assert!(ids(&list, &items, "other").is_empty());
        list.state = StatusFilter::Stopped;
        assert_eq!(ids(&list, &items, "DB"), [1]);
    }

    #[test]
    fn matches_all_terms_and_requires_exact_node_and_tag_values() {
        let list = GuestList::default();
        let mut items = inventory();
        items[1].tags = Some("preprod;Cache".into());
        items[2].guest.node = "first-west".into();
        assert_eq!(ids(&list, &items, "first cache"), [2, 4]);
        assert_eq!(ids(&list, &items, "NODE:first   TAG:prod Cache"), [4]);
        assert_eq!(ids(&list, &items, "tag:cache   db"), [2]);
        assert_eq!(ids(&list, &items, "tag:prod tag:cache #4"), [4]);
        assert_eq!(ids(&list, &items, "node:first"), [1, 2, 4]);
        assert_eq!(ids(&list, &items, "first"), [1, 2, 3, 4]);
        for bad in [
            "tag:",
            "node:",
            "#",
            "tag:prod #2",
            "node:other cache",
            "#4 #2",
        ] {
            assert!(ids(&list, &items, bad).is_empty());
        }
        assert_eq!(ids(&list, &items, " \t "), [1, 2, 3, 4, 5]);
    }

    #[test]
    fn load_fluctuations_do_not_reopen_a_lost_page_or_point_at_another_guest() {
        let mut items = vec![inventory()[0].clone(); PAGE_SIZE + 2];
        for (n, i) in items.iter_mut().enumerate() {
            i.guest.vmid = 100 + n as u32;
            i.cpu = Some(0.8);
        }
        items[0].tags = None;
        let query = "NODE:first tag:prod";
        let mut list = GuestList {
            page: 1,
            kind: "lxc",
            state: StatusFilter::Running,
            usage: Some(UsageFilter::INITIAL),
            cursor: Some(items[1 + PAGE_SIZE].guest.clone()),
            ..Default::default()
        };
        assert!(!list.clamp_after_refresh(&items, query));
        assert_eq!(list.pointed(&list.select(&items, query)), Some(PAGE_SIZE));
        items[1].cpu = Some(0.79);
        assert!(list.clamp_after_refresh(&items, query));
        assert_eq!(list.page, 0);
        assert!(list.cursor.is_none());
        items[1].cpu = Some(0.8);
        assert!(!list.clamp_after_refresh(&items, query));
        assert_eq!(list.range(list.select(&items, query).len()), 0..PAGE_SIZE);
        assert!(list.cursor.is_none());
    }

    #[test]
    fn refresh_keeps_the_nearest_surviving_page_including_an_empty_inventory() {
        let items = vec![inventory()[1].clone(); PAGE_SIZE * 2 + 1];
        let mut list = GuestList {
            page: 2,
            ..Default::default()
        };
        assert!(list.clamp_after_refresh(&items[..PAGE_SIZE * 2], ""));
        assert_eq!(list.page, 1);
        assert!(!list.clamp_after_refresh(&items, ""));
        assert_eq!(list.page, 1);
        list.page = 2;
        assert!(list.clamp_after_refresh(&[], ""));
        assert!(!list.clamp_after_refresh(&items, ""));
        assert_eq!(list.page, 0);
    }

    #[test]
    fn page_bounds_cover_each_guest_once_and_clamp_after_refresh() {
        let mut list = GuestList::default();
        assert_eq!(list.range(0), 0..0);
        assert_eq!(list.range(1), 0..1);
        let pages: Vec<_> = (0..52)
            .flat_map(|p| {
                list.page = p;
                list.range(1024)
            })
            .collect();
        assert_eq!(pages, (0..1024).collect::<Vec<_>>());
        assert_eq!(list.range(23), 20..23);
        assert_eq!(list.range(20), 0..20);
        assert_eq!(list.range(0), 0..0);
    }

    #[test]
    fn memory_pressure_is_distinct_from_used_bytes_and_unknown_limits() {
        let mut list = GuestList {
            order: Order::Ratio,
            ..Default::default()
        };
        let mut items = inventory();
        for (i, max) in [250, 1000, 500, 100, 500].into_iter().enumerate() {
            items[i].maxmem = Some(max);
        }
        assert_eq!(ids(&list, &items, ""), [4, 2, 3, 1, 5]);
        assert_eq!(ram_ratio(&items[0]), Some(1.2));
        assert_eq!(ram_ratio(&items[2]), Some(0.));
        assert_eq!(ram_ratio(&items[3]), None);
        assert_eq!(ram_ratio(&items[4]), None);
        items[0].maxmem = Some(600);
        assert_eq!(ids(&list, &items, "tag:prod"), [2, 4]);
        items[0].maxmem = None;
        items[1].maxmem = Some(0);
        assert_eq!(ids(&list, &items, ""), [3, 1, 2, 4, 5]);
        list.order = Order::Memory;
        assert_eq!(ids(&list, &items, ""), [2, 4, 3, 1, 5]);
    }

    #[test]
    fn applies_the_visible_percentage_even_at_rounding_boundaries() {
        let mut item = inventory().remove(0);
        for percent in [50, 70, 80, 90, 95] {
            let filter = UsageFilter {
                resource: Resource::Cpu,
                percent,
            };
            let ratio = f64::from(percent) / 100.;
            for (offset, visible) in [
                (-0.00051, false),
                (-0.00049, true),
                (0., true),
                (0.00051, true),
            ] {
                item.cpu = Some(ratio + offset);
                assert_eq!(filter.matches(&item), visible, "{percent}% {offset}");
            }
        }
    }

    #[test]
    fn distinguishes_unknown_measurements_and_intersects_list_filters() {
        let mut items = inventory();
        items[0].cpu = Some(0.8);
        items[0].maxmem = Some(0);
        items[1].cpu = Some(f64::NAN);
        items[1].maxmem = Some(400);
        items[2].cpu = Some(0.9);
        items[2].mem = Some(8);
        items[2].maxmem = Some(10);
        items[3].maxmem = Some(200);
        items[4].cpu = Some(f64::INFINITY);
        let mut list = GuestList::default();
        for (resource, expected) in [
            (Resource::Either, vec![2, 3, 4]),
            (Resource::Cpu, vec![3, 4]),
            (Resource::Memory, vec![2, 3]),
            (Resource::Both, vec![3]),
        ] {
            list.usage = Some(UsageFilter {
                resource,
                ..UsageFilter::INITIAL
            });
            assert_eq!(ids(&list, &items, ""), expected);
        }
        list.usage = Some(UsageFilter::INITIAL);
        list.order = Order::Cpu;
        assert_eq!(ids(&list, &items, ""), [3, 4, 2]);
        list.state = StatusFilter::Locked;
        list.kind = "lxc";
        assert_eq!(ids(&list, &items, "tag:prod node:first"), [4]);
        assert!(ids(&list, &items, "tag:dev").is_empty());
        list.state = StatusFilter::Stopped;
        assert!(ids(&list, &items, "").is_empty());
        list.usage = None;
        assert_eq!(ids(&list, &items, ""), [1]);
    }

    #[test]
    fn dropping_below_threshold_does_not_target_the_next_guest() {
        let mut items = inventory();
        items[1].cpu = Some(0.95);
        items[0].cpu = Some(0.88);
        let mut list = GuestList {
            usage: Some(UsageFilter::INITIAL),
            ..Default::default()
        };
        list.step(&list.select(&items, ""), false);
        assert_eq!(list.pointed(&list.select(&items, "")), Some(0));
        items[1].cpu = Some(0.1);
        assert_eq!(ids(&list, &items, ""), [4]);
        assert!(list.pointed(&list.select(&items, "")).is_none());
    }

    #[test]
    fn compares_only_current_measurements_and_keeps_guest_identity() {
        let mut list = GuestList {
            order: Order::Cpu,
            ..Default::default()
        };
        let mut items = inventory();
        let selected = items[0].guest.clone();
        assert_eq!(ids(&list, &items, ""), [2, 4, 3, 1, 5]);
        items[0].cpu = Some(0.8);
        assert!(list.select(&items, "")[0].guest == selected);
        items[0].cpu = Some(-1.);
        assert_eq!(ids(&list, &items, ""), [2, 3, 1, 4, 5]);
        list.order = Order::Memory;
        assert_eq!(ids(&list, &items, ""), [2, 4, 3, 1, 5]);
        assert!(items[0].guest == selected);
    }

    #[test]
    fn ranks_each_network_direction_before_rounding_and_breaks_ties_by_number() {
        let mut items = inventory();
        for item in &mut items {
            (item.receive_rate, item.send_rate) = match item.guest.vmid {
                4 => (Some(2000.25), Some(10.)),
                2 => (Some(2000.), Some(10.)),
                3 => (Some(0.), None),
                5 => (None, Some(0.)),
                _ => (Some(9000.), Some(9000.)), // 정지한 게스트
            };
        }
        for (order, expected) in [
            (Order::Receive, [4, 2, 3, 1, 5]),
            (Order::Send, [2, 4, 5, 1, 3]),
        ] {
            let list = GuestList {
                order,
                ..Default::default()
            };
            assert_eq!(ids(&list, &items, ""), expected);
            let previous: Vec<_> = list
                .select_inventory(&items, "", true)
                .iter()
                .map(|i| i.guest.vmid)
                .collect();
            assert_eq!(previous, [1, 2, 3, 4, 5]);
        }
    }

    #[test]
    fn invalid_rates_do_not_use_counters_or_the_other_direction() {
        let mut items = inventory();
        items[1].netin = Some(90_000);
        items[1].netout = Some(80_000);
        items[2].receive_rate = Some(0.);
        items[2].send_rate = Some(0.);
        for order in [Order::Receive, Order::Send] {
            let list = GuestList {
                order,
                ..Default::default()
            };
            for invalid in [None, Some(-1.), Some(f64::NAN), Some(f64::INFINITY)] {
                (items[1].receive_rate, items[1].send_rate) = if order == Order::Receive {
                    (invalid, Some(100.))
                } else {
                    (Some(100.), invalid)
                };
                assert_eq!(ids(&list, &items, ""), [3, 1, 2, 4, 5]);
            }
        }
    }

    #[test]
    fn network_refresh_tracks_the_pointed_guest_in_filtered_results() {
        let mut items = inventory();
        let mut list = GuestList {
            order: Order::Receive,
            state: StatusFilter::Running,
            ..Default::default()
        };
        let query = "tag:prod node:first";
        items[0].receive_rate = Some(20.);
        items[1].receive_rate = Some(5.);
        items[2].receive_rate = Some(90.);
        assert_eq!(ids(&list, &items, query), [4, 2]);
        list.step(&list.select(&items, query), false);
        items[1].receive_rate = Some(25.);
        let shown = list.select(&items, query);
        assert_eq!(list.pointed(&shown), Some(1));
        items[0].guest.status = "stopped".into();
        assert!(list.pointed(&list.select(&items, query)).is_none());
    }

    #[test]
    fn ranks_only_running_lxc_roots_and_keeps_actual_zero_above_unknown() {
        let mut items = inventory();
        for item in &mut items {
            item.disk = Some(90);
            item.maxdisk = Some(100);
        }
        let list = GuestList {
            order: Order::Root,
            ..Default::default()
        };
        items[0].maxdisk = Some(0);
        items[4].disk = Some(0);
        assert_eq!(ids(&list, &items, ""), [5, 1, 2, 3, 4]);
        items[0].maxdisk = Some(100);
        items[4].disk = None;
        assert_eq!(ids(&list, &items, ""), [4, 1, 2, 3, 5]);
        items[0].maxdisk = Some(u64::MAX);
        items[0].disk = Some(u64::MAX - 1);
        items[4].maxdisk = Some(u64::MAX);
        items[4].disk = Some(u64::MAX);
        assert_eq!(ids(&list, &items, ""), [5, 4, 1, 2, 3]);
        items[0].disk = Some(u64::MAX);
        assert_eq!(ids(&list, &items, ""), [4, 5, 1, 2, 3]);
    }

    #[test]
    fn root_threshold_uses_visible_precision_and_keeps_over_capacity_guests() {
        let mut items = inventory();
        for item in &mut items {
            item.disk = Some(11_000);
            item.maxdisk = Some(10_000);
        }
        let list = GuestList {
            usage: Some(UsageFilter {
                resource: Resource::Root,
                percent: 80,
            }),
            ..Default::default()
        };
        items[0].disk = Some(7994);
        assert_eq!(ids(&list, &items, ""), [5]);
        items[0].disk = Some(7995);
        assert_eq!(ids(&list, &items, ""), [4, 5]);
        assert_eq!(ids(&list, &items, "tag:prod"), [4]);
        items[0].maxdisk = None;
        assert!(list.select(&items, "tag:prod").is_empty());
    }
}
