//! 원본 인벤토리와 선택 상태를 유지하고 표시할 행만 필터링한다.
use super::Item;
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
}
impl Order {
    pub const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Id, "번호 ↑"),
        (Self::Cpu, "CPU ↓"),
        (Self::Memory, "메모리 ↓"),
    ];
}

pub(super) fn cpu(i: &Item) -> Option<f64> {
    i.cpu
        .filter(|v| i.guest.status == "running" && v.is_finite() && *v >= 0.)
}

pub(super) fn ram(i: &Item) -> Option<u64> {
    i.mem.filter(|_| i.guest.status == "running")
}

#[derive(Default)]
pub(super) struct GuestList {
    pub kind: &'static str,
    pub state: StatusFilter,
    pub order: Order,
}

impl GuestList {
    pub fn select<'a>(&self, items: &'a [Item], query: &str) -> Vec<&'a Item> {
        let query = query.trim().to_lowercase();
        let mut shown: Vec<_> = items
            .iter()
            .filter(|i| {
                (self.kind.is_empty() || i.guest.kind == self.kind)
                    && self.state.matches(i)
                    && (query.is_empty()
                        || i.guest.label().to_lowercase().contains(&query)
                        || i.tags
                            .as_deref()
                            .is_some_and(|tags| tags.to_lowercase().contains(&query)))
            })
            .collect();
        // 실제 0과 미측정을 구분하고, 갱신 시 동률인 행이 뒤섞이지 않도록 한다.
        shown.sort_unstable_by(|a, b| {
            match self.order {
                Order::Id => Ordering::Equal,
                Order::Cpu => cpu(b).partial_cmp(&cpu(a)).unwrap_or(Ordering::Equal),
                Order::Memory => ram(b).cmp(&ram(a)),
            }
            .then_with(|| a.guest.vmid.cmp(&b.guest.vmid))
        });
        shown
    }
}
