//! 관리 대상과 별도로 고른 게스트의 식별 정보만 보관한다. 수치는 매번 현재 인벤토리에서 구한다.
use super::*;
use crate::dashboard::console::ToolLabel;
use crate::dashboard::node_page::{estimated_vcpu, guest_speed, vcpu_text};

const LIMIT: usize = 3;
pub(super) struct Comparison {
    client: std::sync::Weak<Client>,
    guests: Vec<Guest>,
    baseline: Option<Guest>,
    pub(super) viewing: bool,
}

fn same(left: &Guest, right: &Guest) -> bool {
    left.vmid == right.vmid
        && left.kind == right.kind
        && left.name == right.name
        && left.node == right.node
}

fn tag(guest: &Guest) -> String {
    format!(
        "{} {}",
        if guest.kind == "qemu" { "VM" } else { "LXC" },
        guest.vmid
    )
}

fn inventory_status(item: Option<&Item>, previous: bool) -> (String, u32) {
    match item {
        None => ("목록에 없음".into(), ORANGE),
        Some(item) if item.lock.is_some() && previous => ("조회 시 잠금".into(), MUTED),
        Some(item) if item.lock.is_some() => ("잠금".into(), ORANGE),
        Some(item) => guest_page::power_status(&item.guest.status, previous),
    }
}

impl Comparison {
    pub(super) fn same_server(&self, m: &Monitor) -> bool {
        m.pve.active
            && m.pve
                .client
                .as_ref()
                .is_some_and(|c| self.client.ptr_eq(&Arc::downgrade(c)))
    }

    pub(super) fn contains(&self, guest: &Guest) -> bool {
        self.guests.iter().any(|g| same(g, guest))
    }

    pub(super) fn full(&self) -> bool {
        self.guests.len() >= LIMIT
    }

    pub(super) fn toggle(&mut self, guest: &Guest) {
        if let Some(index) = self.guests.iter().position(|g| same(g, guest)) {
            if self.is_baseline(guest) {
                self.baseline = None;
            }
            self.guests.remove(index);
        } else if !self.full() {
            self.guests.push(guest.clone());
        }
    }

    fn is_baseline(&self, guest: &Guest) -> bool {
        self.baseline.as_ref().is_some_and(|g| same(g, guest))
    }

    fn choose_baseline(&mut self, guest: &Guest) {
        if self.contains(guest) {
            self.baseline = (!self.is_baseline(guest)).then(|| guest.clone());
        }
    }

    pub(super) fn picker(&self, cx: &Context<Dashboard>) -> Div {
        let mut bar = row().min_h(px(30.)).gap(px(6.)).flex_wrap().child(label(
            format!("{} / {LIMIT}대", self.guests.len()),
            12.,
            MUTED,
        ));
        if self.guests.is_empty() {
            return bar.child(label(
                "행을 눌러 비교할 게스트 2~3대를 선택하세요. 현재 관리 대상은 유지됩니다.",
                12.,
                MUTED,
            ));
        }
        for g in &self.guests {
            let target = g.clone();
            let tip = g.label();
            bar = bar.child(
                row()
                    .id(format!("remove-guest-{tip}"))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{tip} 비교 대상에서 제외"))
                    .cursor_pointer()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(BLUE_BG))
                    .child(label(format!("{}   ×", tag(g)), 12., CPU))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into())
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        // 연속 클릭 중 같은 자리로 이동한 다음 게스트는 유지한다.
                        if event.click_count() == 1
                            && let Some(c) = &mut this.pve.compare
                            && !c.viewing
                            && c.contains(&target)
                        {
                            c.toggle(&target);
                            cx.notify();
                        }
                    })),
            );
        }
        if self.guests.len() < 2 {
            return bar.child(label("한 대 더 선택하세요.", 12., MUTED));
        }
        bar.child(
            button("show-comparison", "비교 보기  ↵", true)
                .ml_auto()
                .on_click(cx.listener(|this, _, w, cx| this.show_comparison(w, cx))),
        )
    }

    pub(super) fn summary(&self, m: &Monitor, cx: &Context<Dashboard>) -> Div {
        let previous = m.pve.previous_inventory(m.paused);
        let items = self
            .guests
            .iter()
            .map(|g| m.pve.items.iter().find(|item| same(g, &item.guest)))
            .collect::<Vec<_>>();
        let baseline = items
            .iter()
            .copied()
            .flatten()
            .find(|i| self.is_baseline(&i.guest));
        let mut panel = card().p(px(16.)).gap(px(12.)).child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(bold("게스트 자원 비교", 16.))
                .child(label(
                    if previous {
                        format!("이전 기록  ·  {}대", items.len())
                    } else {
                        format!("{}대", items.len())
                    },
                    12.,
                    MUTED,
                ))
                .child(
                    button("compare-edit", "대상 수정", false)
                        .ml_auto()
                        .on_click(cx.listener(|this, _, w, cx| this.back_from_comparison(w, cx))),
                )
                .child(
                    button("compare-close", "비교 종료", true).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.finish_comparison(cx);
                            this.pve.list_scroll.set_offset(Default::default());
                            w.focus(&this.focus, cx);
                            cx.notify();
                        },
                    )),
                ),
        );
        let mut names = row()
            .gap(px(10.))
            .child(label("대상", 12., MUTED).w(px(96.)));
        for (i, guest) in self.guests.iter().enumerate() {
            let tip = guest.label();
            let chosen = self.is_baseline(guest);
            let target = guest.clone();
            let (status, color) = inventory_status(items[i], previous);
            let name = if guest.name.is_empty() {
                tag(guest)
            } else {
                guest.name.clone()
            };
            names = names.child(
                col()
                    .id(("compare-name", i))
                    .gap(px(5.))
                    .min_w_0()
                    .flex_1()
                    .child(bold(name, 14.).truncate())
                    .child(label(format!("{} · {}", tag(guest), guest.node), 12., MUTED).truncate())
                    .child(
                        row()
                            .gap(px(6.))
                            .flex_wrap()
                            .child(
                                row()
                                    .gap(px(6.))
                                    .max_w_full()
                                    .min_w_0()
                                    .child(dot(color).flex_shrink_0())
                                    .child(label(status, 12., color).min_w_0().truncate()),
                            )
                            .when(items[i].is_some() || chosen, |r| {
                                r.child(
                                    button(
                                        ("compare-baseline", i),
                                        if chosen {
                                            "기준  ×"
                                        } else {
                                            "기준 선택"
                                        },
                                        chosen,
                                    )
                                    .h(px(25.))
                                    .px(px(7.))
                                    .flex_shrink_0()
                                    .border_1()
                                    .border_color(rgb(if chosen { CPU } else { LINE }))
                                    .aria_label(format!(
                                        "{} 비교 기준 {}",
                                        tag(guest),
                                        if chosen { "해제" } else { "선택" }
                                    ))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            if let Some(c) = &mut this.pve.compare
                                                && c.viewing
                                            {
                                                c.choose_baseline(&target);
                                                cx.notify();
                                            }
                                        },
                                    )),
                                )
                            }),
                    )
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into()),
            );
        }
        panel = panel.child(names);
        if self.baseline.is_some() && baseline.is_none() {
            panel = panel.child(label(
                "기준 게스트가 목록에 없습니다. 다른 기준을 선택하세요.",
                12.,
                ORANGE,
            ));
        }
        let has_root = items
            .iter()
            .flatten()
            .any(|item| guest_list::root(item).is_some());
        for (metric, title) in Metric::ALL {
            if !has_root && matches!(metric, Metric::Root | Metric::Free) {
                continue;
            }
            let mut line = row()
                .gap(px(10.))
                .border_t_1()
                .border_color(rgb(LINE))
                .pt(px(11.))
                .child(label(title, 12., MUTED).w(px(96.)));
            for item in &items {
                let value = item.and_then(|item| metric.value(item));
                let delta = baseline
                    .zip(*item)
                    .filter(|(base, current)| !same(&base.guest, &current.guest))
                    .and_then(|(base, current)| metric.difference(current, base));
                let mut cell = col().min_w_0().flex_1().gap(px(6.)).child(
                    row()
                        .gap(px(6.))
                        .flex_wrap()
                        .child(bold(value.unwrap_or_else(|| "—".to_owned()), 13.).truncate())
                        .when_some(delta, |r, d| {
                            r.child(
                                label(d, 12., 0x485976)
                                    .px(px(5.))
                                    .rounded(px(5.))
                                    .bg(rgb(0xf1f5fa)),
                            )
                        }),
                );
                if matches!(metric, Metric::Cpu | Metric::Ram | Metric::Root) {
                    let ratio = item.and_then(|item| metric.ratio(item));
                    cell = cell.child(div().h(px(4.)).rounded_full().when_some(ratio, |r, v| {
                        r.bg(rgb(LINE)).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(v.clamp(0., 1.) as f32))
                                .bg(rgb(match metric {
                                    _ if previous => MUTED,
                                    Metric::Ram => MEMORY,
                                    Metric::Root if guest_list::displayed_percent(v) >= 85. => {
                                        ORANGE
                                    }
                                    Metric::Root => GREEN,
                                    _ => CPU,
                                })),
                        )
                    }));
                }
                line = line.child(cell);
            }
            panel = panel.child(line);
        }
        panel = panel.child(label(
            "추정 vCPU 사용량 = CPU 사용률 × 할당 vCPU 수",
            12.,
            MUTED,
        ));
        if has_root {
            panel = panel.child(label(
                "루트는 측정값이 있는 실행 중 LXC만 표시합니다. 한도 초과 시 여유 공간 차이는 생략합니다.",
                12.,
                MUTED,
            ));
        }
        if let Some(base) = baseline {
            panel = panel.child(label(
                format!(
                    "{} 기준  ·  사용률 차이의 단위는 %p입니다. 기준보다 크면 +, 작으면 −로 표시합니다.",
                    tag(&base.guest)
                ),
                12.,
                MUTED,
            ));
        }
        panel.child(label(
            "속도는 연속 측정한 구간의 평균입니다. 정지했거나 측정값이 없는 항목은 — 로 표시합니다.",
            12.,
            MUTED,
        ))
    }
}

#[derive(Clone, Copy)]
enum Metric {
    Cpu,
    Vcpu,
    Ram,
    Root,
    Free,
    Cores,
    Used,
    Allocated,
    Disk,
    ReceiveRate,
    SendRate,
    Rx,
    Tx,
    Uptime,
}

fn vcpu_difference(current: &Item, base: &Item) -> Option<String> {
    let a = estimated_vcpu(current)?;
    let b = estimated_vcpu(base)?;
    let mut gap = (a - b).abs();
    // 할당량을 곱한 뒤 생기는 오차가 동률과 0.01 vCPU 경계를 바꾸지 않게 한다.
    let tolerance = 2. * f64::EPSILON * a.max(b);
    if gap <= tolerance {
        return Some("동일".into());
    }
    if gap < 0.01 && gap + tolerance >= 0.01 {
        gap = 0.01;
    }
    let sign = if a > b { "+" } else { "−" };
    Some(format!("{sign}{}", vcpu_text(gap)))
}

impl Metric {
    const ALL: [(Self, &'static str); 14] = [
        (Self::Cpu, "CPU 사용률"),
        (Self::Vcpu, "추정 vCPU 사용량"),
        (Self::Ram, "메모리 사용률"),
        (Self::Root, "LXC 루트 사용률"),
        (Self::Free, "LXC 루트 여유"),
        (Self::Cores, "가상 CPU"),
        (Self::Used, "메모리 사용"),
        (Self::Allocated, "메모리 할당"),
        (Self::Disk, "디스크 할당"),
        (Self::ReceiveRate, "수신 속도"),
        (Self::SendRate, "송신 속도"),
        (Self::Rx, "수신 누적"),
        (Self::Tx, "송신 누적"),
        (Self::Uptime, "가동 시간"),
    ];

    fn ratio(self, i: &Item) -> Option<f64> {
        match self {
            Self::Cpu => guest_list::cpu(i),
            Self::Ram => guest_list::ram_ratio(i),
            Self::Root => guest_list::root(i).map(|(used, total)| used as f64 / total as f64),
            _ => None,
        }
    }

    fn rate(self, i: &Item) -> Option<f64> {
        if i.guest.status != "running" {
            return None;
        }
        match self {
            Self::ReceiveRate => i.receive_rate,
            Self::SendRate => i.send_rate,
            _ => None,
        }
        .filter(|n| n.is_finite() && *n >= 0.)
    }

    fn difference(self, current: &Item, base: &Item) -> Option<String> {
        // 가동 시간이 다른 게스트의 누적 전송량 차이는 현재 부하를 나타내지 않는다.
        let (a, b) = match self {
            Self::Cpu | Self::Ram | Self::Root => {
                let (order, gap, below_tenth) = if matches!(self, Self::Cpu) {
                    let (a, b) = (guest_list::cpu(current)?, guest_list::cpu(base)?);
                    let gap = (a - b).abs();
                    // 0.1%p 경계에서 두 실수의 뺄셈 오차만 허용한다.
                    let tolerance = a.max(b) * f64::EPSILON;
                    (a.partial_cmp(&b)?, gap, gap + tolerance < 0.001)
                } else {
                    let usage = |item: &Item| match self {
                        Self::Ram => guest_list::ram(item).zip(item.maxmem.filter(|&n| n > 0)),
                        _ => guest_list::root(item),
                    };
                    let (au, at) = usage(current)?;
                    let (bu, bt) = usage(base)?;
                    // 큰 용량에서 1바이트 차이도 보존하고 경계 판정 시 곱셈 오버플로를 피한다.
                    let a = u128::from(au) * u128::from(bt);
                    let b = u128::from(bu) * u128::from(at);
                    let delta = a.abs_diff(b);
                    let total = u128::from(at) * u128::from(bt);
                    (
                        a.cmp(&b),
                        delta as f64 / total as f64,
                        delta < total.div_ceil(1000),
                    )
                };
                return Some(if order.is_eq() {
                    "동일".into()
                } else {
                    let sign = if order.is_gt() { "+" } else { "−" };
                    if below_tenth {
                        format!("{sign}0.1%p 미만")
                    } else {
                        format!("{sign}{:.1}%p", guest_list::displayed_percent(gap))
                    }
                });
            }
            Self::Cores => (u64::from(current.maxcpu?), u64::from(base.maxcpu?)),
            Self::Used => (guest_list::ram(current)?, guest_list::ram(base)?),
            Self::Allocated => (current.maxmem?, base.maxmem?),
            Self::Disk => (current.maxdisk?, base.maxdisk?),
            Self::Free => {
                let (au, at) = guest_list::root(current)?;
                let (bu, bt) = guest_list::root(base)?;
                (at.checked_sub(au)?, bt.checked_sub(bu)?)
            }
            Self::Vcpu => return vcpu_difference(current, base),
            Self::ReceiveRate | Self::SendRate => {
                // 두 열은 같은 목록에서 얻는다. 화면 표시 단위로 반올림하기 전에 비교한다.
                let delta = self.rate(current)? - self.rate(base)?;
                if delta == 0. {
                    return Some("동일".into());
                }
                let sign = if delta > 0. { "+" } else { "−" };
                return Some(format!("{sign}{}", guest_speed(delta.abs())));
            }
            Self::Rx | Self::Tx | Self::Uptime => return None,
        };
        if !matches!(self, Self::Used | Self::Free) && (a == 0 || b == 0) {
            return None;
        }
        if a == b {
            return Some("동일".into());
        }
        let sign = if a > b { "+" } else { "−" };
        let d = a.abs_diff(b);
        let value = match self {
            Self::Cores => format!("{d}개"),
            Self::Free => guest_page::quantity(d),
            _ if d < 1024 => format!("{d} B"),
            _ if d < 1 << 20 => format!("{:.1} KiB", d as f64 / 1024.),
            _ => guest_size(d),
        };
        Some(format!("{sign}{value}"))
    }

    fn value(self, i: &Item) -> Option<String> {
        match self {
            Self::Vcpu => estimated_vcpu(i).map(vcpu_text),
            Self::Cpu | Self::Ram | Self::Root => self.ratio(i).map(|r| {
                let shown = guest_list::displayed_percent(r);
                if r > 0. && shown == 0. {
                    "<0.1%".into()
                } else {
                    format!("{shown:.1}%")
                }
            }),
            Self::Cores => i.maxcpu.filter(|n| *n > 0).map(|n| format!("{n}개")),
            Self::Allocated => i.maxmem.filter(|n| *n > 0).map(guest_size),
            Self::Disk => i.maxdisk.filter(|n| *n > 0).map(memory),
            Self::Used => guest_list::ram(i).map(guest_size),
            Self::ReceiveRate | Self::SendRate => self.rate(i).map(guest_speed),
            Self::Free => {
                guest_list::root(i).map(|(used, total)| guest_page::headroom(used, total))
            }
            _ if i.guest.status != "running" => None,
            Self::Rx | Self::Tx => {
                let n = if matches!(self, Self::Rx) {
                    i.netin?
                } else {
                    i.netout?
                };
                Some(match n {
                    0..1024 => format!("{n} B"),
                    1024..1048576 => format!("{:.1} KiB", n as f64 / 1024.),
                    _ => memory(n),
                })
            }
            Self::Uptime => i
                .uptime
                .map(|s| format!("{}일 {}시간 {}분", s / 86400, s / 3600 % 24, s / 60 % 60)),
        }
    }
}

impl Dashboard {
    fn finish_comparison(&mut self, cx: &Context<Self>) {
        let Some(comparison) = self.pve.compare.take() else {
            return;
        };
        let m = self.monitor.read(cx);
        let search = self.pve.search.read(cx);
        // 종료 시점에만 강조를 복원한다. 조회 복구로 새로 등장한 대상을 선택하지 않는다.
        self.pve.list.cursor = None;
        if comparison.same_server(m)
            && m.pve.current_inventory(m.paused)
            && !search.composing()
            && !search.text.trim().is_empty()
            && let [only] = self.pve.list.select(&m.pve.items, &search.text).as_slice()
        {
            self.pve.list.page = 0;
            self.pve.list.cursor = Some(only.guest.clone());
        }
    }

    pub(super) fn compare_button(&self, picking: bool, cx: &Context<Self>) -> Stateful<Div> {
        button(
            "compare-mode",
            if picking {
                "선택 취소"
            } else {
                "자원 비교"
            },
            picking,
        )
        .on_click(cx.listener(move |this, _, w, cx| {
            if picking {
                this.finish_comparison(cx);
            } else if let Some(client) = &this.monitor.read(cx).pve.client {
                this.pve.compare = Some(Comparison {
                    client: Arc::downgrade(client),
                    guests: vec![],
                    baseline: None,
                    viewing: false,
                });
            }
            this.pve.list_scroll.set_offset(Default::default());
            w.focus(&this.focus, cx);
            cx.notify();
        }))
    }

    pub(super) fn show_comparison(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.pve.compare
            && c.guests.len() >= 2
            && !c.viewing
        {
            c.viewing = true;
            self.pve.list_scroll.set_offset(Default::default());
            w.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(super) fn back_from_comparison(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &mut self.pve.compare
            && c.viewing
        {
            c.viewing = false;
        } else {
            self.finish_comparison(cx);
        }
        self.pve.list_scroll.set_offset(Default::default());
        w.focus(&self.focus, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(id: u32) -> Item {
        serde_json::from_value(json!({"vmid":id,"type":"lxc","node":"west","name":"archive","status":"running","maxcpu":2,"cpu":0.42,"maxmem":2097152,"mem":1048576,"maxdisk":4294967296_u64,"netin":123,"netout":131072,"uptime":90060})).unwrap()
    }

    #[test]
    fn guest_rates_compare_each_direction_before_display_rounding() {
        let mut base = item(100);
        let mut other = item(101);
        base.receive_rate = Some(2_000.);
        base.send_rate = Some(0.);
        other.receive_rate = Some(2_000.25);
        other.send_rate = Some(1_500_000.);
        let rx = Metric::ReceiveRate;
        let tx = Metric::SendRate;
        assert_eq!(rx.value(&base), rx.value(&other));
        assert_eq!(rx.difference(&other, &base).as_deref(), Some("+1 B/s 미만"));
        assert_eq!(rx.difference(&base, &other).as_deref(), Some("−1 B/s 미만"));
        assert_eq!(tx.value(&base).as_deref(), Some("0 B/s"));
        assert_eq!(tx.value(&other).as_deref(), Some("1.5 MB/s"));
        assert_eq!(tx.difference(&other, &base).as_deref(), Some("+1.5 MB/s"));
        other.send_rate = Some(0.);
        assert_eq!(tx.difference(&other, &base).as_deref(), Some("동일"));
        for cumulative in [Metric::Rx, Metric::Tx] {
            assert!(cumulative.difference(&other, &base).is_none());
        }
    }

    #[test]
    fn missing_rates_do_not_hide_the_other_direction_or_reuse_counters() {
        let mut base = item(100);
        let mut other = item(101);
        let rx = Metric::ReceiveRate;
        let tx = Metric::SendRate;
        base.send_rate = Some(0.2);
        other.send_rate = Some(1200.2);
        other.receive_rate = Some(0.);
        for missing in [None, Some(f64::INFINITY), Some(f64::NAN), Some(-1.)] {
            base.receive_rate = missing;
            assert!(rx.value(&base).is_none());
            assert!(rx.difference(&base, &other).is_none());
            assert!(rx.difference(&other, &base).is_none());
            assert_eq!(tx.value(&base).as_deref(), Some("1 B/s 미만"));
            assert_eq!(tx.difference(&base, &other).as_deref(), Some("−1.2 KB/s"));
        }
        base.guest.status = "stopped".into();
        assert!(tx.value(&base).is_none());
        assert!(tx.difference(&other, &base).is_none());
        assert!(tx.difference(&base, &other).is_none());
    }

    #[test]
    fn last_inventory_keeps_guest_values_but_loses_live_state_until_refresh() {
        let mut pve = crate::proxmox::State::default();
        pve.set_test_inventory_time("14:21:02");
        for kind in ["qemu", "lxc"] {
            let mut i = item(110);
            i.guest.kind = kind.into();
            for (paused, error, expected) in [
                (false, None, ("실행 중", GREEN)),
                (true, None, ("조회 시 실행", MUTED)),
                (false, Some("목록 조회 실패"), ("조회 시 실행", MUTED)),
                (false, None, ("실행 중", GREEN)),
            ] {
                pve.error = error;
                let previous = pve.previous_inventory(paused);
                let status = (expected.0.to_owned(), expected.1);
                assert_eq!(inventory_status(Some(&i), previous), status);
                assert_eq!(guest_page::power_status(&i.guest.status, previous), status);
                assert_eq!(Metric::Uptime.value(&i).as_deref(), Some("1일 1시간 1분"));
            }
        }
    }

    #[test]
    fn last_inventory_never_calls_a_missing_or_locked_guest_running() {
        let mut i = item(110);
        i.guest.status = "stopped".into();
        assert_eq!(inventory_status(Some(&i), false), ("정지".into(), MUTED));
        assert_eq!(
            inventory_status(Some(&i), true),
            ("조회 시 정지".into(), MUTED)
        );
        i.guest.status = "running".into();
        i.lock = Some("backup".into());
        assert_eq!(
            inventory_status(Some(&i), true),
            ("조회 시 잠금".into(), MUTED)
        );
        assert_eq!(inventory_status(Some(&i), false), ("잠금".into(), ORANGE));
        for previous in [false, true] {
            assert_eq!(
                inventory_status(None, previous),
                ("목록에 없음".into(), ORANGE)
            );
        }
    }

    #[test]
    fn vcpu_differences_use_allocations_not_percentage_points() {
        let mut base = item(410);
        let mut other = item(411);
        base.guest.kind = "qemu".into();
        base.cpu = Some(0.60);
        base.maxcpu = Some(8);
        other.cpu = Some(0.90);
        assert_eq!(
            Metric::Cpu.difference(&other, &base).as_deref(),
            Some("+30.0%p")
        );
        assert_eq!(Metric::Vcpu.value(&base).as_deref(), Some("4.80 vCPU"));
        assert_eq!(Metric::Vcpu.value(&other).as_deref(), Some("1.80 vCPU"));
        assert_eq!(
            Metric::Vcpu.difference(&other, &base).as_deref(),
            Some("−3.00 vCPU")
        );
        assert_eq!(
            Metric::Vcpu.difference(&base, &other).as_deref(),
            Some("+3.00 vCPU")
        );
        for (a, n, b, m, expected) in [
            (0.1, 3, 0.3, 1, "동일"),
            (0.29, 1, 0.28, 1, "+0.01 vCPU"),
            (0.28, 1, 0.29, 1, "−0.01 vCPU"),
            (0.0, 5, 0.001, 2, "−0.01 vCPU 미만"),
            (0.0002, 3, 0., 1, "+0.01 vCPU 미만"),
            (0., 4, 0., 2, "동일"),
        ] {
            base.cpu = Some(a);
            base.maxcpu = Some(n);
            other.cpu = Some(b);
            other.maxcpu = Some(m);
            assert_eq!(
                Metric::Vcpu.difference(&base, &other).as_deref(),
                Some(expected)
            );
        }
    }

    #[test]
    fn vcpu_comparison_distinguishes_stopped_or_unmeasured_guests_from_zero() {
        let healthy = item(410);
        let mut guest = item(411);
        guest.cpu = Some(0.);
        assert_eq!(Metric::Vcpu.value(&guest).as_deref(), Some("0.00 vCPU"));
        for (status, allocation, ratio) in [
            ("stopped", Some(4), Some(0.9)),
            ("running", None, Some(0.35)),
            ("running", Some(0), Some(0.1)),
            ("running", Some(2), Some(f64::MAX)),
            ("running", Some(2), Some(-0.1)),
            ("running", Some(1), None),
            ("running", Some(2), Some(f64::NAN)),
        ] {
            guest.guest.status = status.to_string();
            guest.maxcpu = allocation;
            guest.cpu = ratio;
            assert_eq!(Metric::Vcpu.value(&guest), None);
            assert_eq!(Metric::Vcpu.difference(&guest, &healthy), None);
            assert_eq!(Metric::Vcpu.difference(&healthy, &guest), None);
        }
    }

    #[test]
    fn status_changes_follow_the_same_guest_but_reused_numbers_do_not() {
        let a = item(410).guest;
        let mut b = a.clone();
        b.status = "stopped".into();
        assert!(same(&a, &b));
        for (node, kind, name) in [
            ("east", "lxc", "archive"),
            ("west", "qemu", "archive"),
            ("west", "lxc", "replacement"),
        ] {
            b.node = node.into();
            b.kind = kind.into();
            b.name = name.into();
            assert!(!same(&a, &b));
        }
    }

    #[test]
    fn caps_the_selection_and_keeps_column_order_when_replacing_a_guest() {
        let mut c = Comparison {
            client: std::sync::Weak::new(),
            guests: vec![],
            baseline: None,
            viewing: false,
        };
        for id in [12, 3, 4, 1] {
            c.toggle(&item(id).guest)
        }
        assert!(c.full());
        assert!(!c.contains(&item(1).guest));
        c.toggle(&item(3).guest);
        c.toggle(&item(1).guest);
        assert_eq!(
            c.guests.iter().map(|g| g.vmid).collect::<Vec<_>>(),
            [12, 4, 1]
        );
    }

    #[test]
    fn baseline_tracks_identity_across_column_changes_but_not_removal_or_reuse() {
        let a = item(12).guest;
        let b = item(26).guest;
        let mut c = Comparison {
            client: std::sync::Weak::new(),
            guests: vec![a.clone(), b.clone()],
            baseline: None,
            viewing: true,
        };
        c.choose_baseline(&b);
        c.toggle(&a);
        assert!(c.is_baseline(&b));
        let mut replaced = b.clone();
        replaced.name = "reused".into();
        c.choose_baseline(&replaced);
        assert!(!c.is_baseline(&replaced));
        assert!(c.is_baseline(&b));
        c.toggle(&b);
        c.toggle(&b);
        assert!(c.baseline.is_none());
        c.choose_baseline(&b);
        c.choose_baseline(&b);
        assert!(c.baseline.is_none());
    }

    #[test]
    fn compares_raw_usage_across_a_rounding_boundary() {
        let mut a = item(1);
        let mut b = item(2);
        a.cpu = Some(0.50049);
        b.cpu = Some(0.50051);
        a.maxmem = Some(100_000);
        b.maxmem = a.maxmem;
        a.mem = Some(50_049);
        b.mem = Some(50_051);
        a.maxdisk = a.maxmem;
        b.maxdisk = b.maxmem;
        a.disk = a.mem;
        b.disk = b.mem;
        for metric in [Metric::Cpu, Metric::Ram, Metric::Root] {
            assert_eq!(metric.difference(&b, &a).as_deref(), Some("+0.1%p 미만"));
            assert_eq!(metric.difference(&a, &b).as_deref(), Some("−0.1%p 미만"));
            assert_eq!(metric.difference(&a, &a).as_deref(), Some("동일"));
        }
        for (base, next) in [(0.101, 0.102), (0.29, 0.291)] {
            a.cpu = Some(base);
            b.cpu = Some(next);
            assert_eq!(Metric::Cpu.difference(&b, &a).as_deref(), Some("+0.1%p"));
            assert_eq!(Metric::Cpu.difference(&a, &b).as_deref(), Some("−0.1%p"));
        }
        a.cpu = Some(0.50049);
        b.cpu = Some(0.50251);
        assert_eq!(Metric::Cpu.difference(&b, &a).as_deref(), Some("+0.2%p"));
        b.guest.status = "stopped".into();
        for metric in [Metric::Cpu, Metric::Ram, Metric::Root] {
            assert!(metric.difference(&b, &a).is_none());
        }
    }

    #[test]
    fn compares_large_allocations_without_losing_one_byte_or_the_threshold() {
        let mut a = item(1);
        let mut b = item(2);
        a.maxmem = Some(u64::MAX);
        b.maxmem = a.maxmem;
        a.maxdisk = a.maxmem;
        b.maxdisk = b.maxmem;
        for (base, used, expected) in [
            (u64::MAX - 1, u64::MAX, "+0.1%p 미만"),
            (0, u64::MAX / 1000, "+0.1%p 미만"),
            (0, u64::MAX / 1000 + 1, "+0.1%p"),
        ] {
            a.mem = Some(base);
            b.mem = Some(used);
            a.disk = a.mem;
            b.disk = b.mem;
            for metric in [Metric::Ram, Metric::Root] {
                assert_eq!(metric.difference(&b, &a).as_deref(), Some(expected));
            }
        }
        a.maxmem = Some(4);
        a.mem = Some(1);
        b.maxmem = Some(8);
        b.mem = Some(2);
        assert_eq!(Metric::Ram.difference(&b, &a).as_deref(), Some("동일"));
        b.maxmem = Some(0);
        assert!(Metric::Ram.difference(&b, &a).is_none());
    }

    #[test]
    fn compares_percentage_points_and_keeps_the_direction_of_small_differences() {
        let a = item(12);
        let mut b = item(26);
        b.cpu = Some(0.635);
        b.mem = Some(0);
        assert_eq!(Metric::Cpu.difference(&b, &a).as_deref(), Some("+21.5%p"));
        assert_eq!(Metric::Ram.difference(&b, &a).as_deref(), Some("−50.0%p"));
        b.cpu = Some(0.4201);
        assert_eq!(
            Metric::Cpu.difference(&b, &a).as_deref(),
            Some("+0.1%p 미만")
        );
        b.cpu = Some(0.0001);
        assert_eq!(Metric::Cpu.value(&b).as_deref(), Some("<0.1%"));
        b.mem = Some(3 << 20);
        assert_eq!(Metric::Ram.difference(&b, &a).as_deref(), Some("+100.0%p"));
    }

    #[test]
    fn subtracts_unsigned_capacity_in_bytes_before_formatting() {
        let mut a = item(12);
        let mut b = item(26);
        a.maxdisk = Some(u64::MAX);
        b.maxdisk = Some(u64::MAX - 1);
        b.maxmem = Some(4 << 30);
        b.mem = Some((1 << 20) + (3 << 10));
        assert_eq!(Metric::Disk.difference(&b, &a).as_deref(), Some("−1 B"));
        assert_eq!(Metric::Used.difference(&b, &a).as_deref(), Some("+3.0 KiB"));
        assert_eq!(
            Metric::Allocated.difference(&a, &b).as_deref(),
            Some("−4 GiB")
        );
        assert_eq!(Metric::Cores.difference(&b, &a).as_deref(), Some("동일"));
        b.maxcpu = Some(1);
        assert_eq!(Metric::Cores.difference(&a, &b).as_deref(), Some("+1개"));
    }

    #[test]
    fn compares_only_known_allocations_after_the_baseline_stops() {
        let mut a = item(12);
        let b = item(26);
        for m in [Metric::Rx, Metric::Tx, Metric::Uptime] {
            assert!(m.difference(&b, &a).is_none());
        }
        a.guest.status = "stopped".into();
        for m in [Metric::Cpu, Metric::Used, Metric::Ram] {
            assert!(m.difference(&b, &a).is_none());
            assert!(m.difference(&a, &b).is_none());
        }
        assert_eq!(
            Metric::Allocated.difference(&b, &a).as_deref(),
            Some("동일")
        );
        a.maxcpu = Some(0);
        a.maxmem = None;
        a.maxdisk = Some(0);
        for m in [Metric::Cores, Metric::Allocated, Metric::Disk] {
            assert!(m.difference(&b, &a).is_none());
        }
    }

    #[test]
    fn stopped_guests_keep_allocations_but_hide_stale_runtime_counters() {
        let mut i = item(21);
        assert_eq!(Metric::Cpu.value(&i).as_deref(), Some("42.0%"));
        assert_eq!(Metric::Ram.value(&i).as_deref(), Some("50.0%"));
        assert_eq!(Metric::Rx.value(&i).as_deref(), Some("123 B"));
        assert_eq!(Metric::Tx.value(&i).as_deref(), Some("128.0 KiB"));
        assert_eq!(Metric::Uptime.value(&i).as_deref(), Some("1일 1시간 1분"));
        i.guest.status = "stopped".into();
        for m in [
            Metric::Cpu,
            Metric::Ram,
            Metric::Used,
            Metric::Rx,
            Metric::Tx,
            Metric::Uptime,
        ] {
            assert_eq!(m.value(&i), None);
        }
        assert_eq!(Metric::Disk.value(&i).as_deref(), Some("4.0 GiB"));
        assert_eq!(Metric::Allocated.value(&i).as_deref(), Some("2 MiB"));
        assert_eq!(Metric::Cores.value(&i).as_deref(), Some("2개"));
    }

    #[test]
    fn missing_limits_do_not_turn_zero_usage_into_a_percentage() {
        let mut i = item(22);
        i.mem = Some(0);
        i.cpu = Some(0.);
        assert_eq!(Metric::Ram.ratio(&i), Some(0.));
        assert_eq!(Metric::Cpu.ratio(&i), Some(0.));
        i.maxmem = Some(0);
        i.cpu = Some(f64::NAN);
        assert_eq!(Metric::Ram.value(&i), None);
        assert_eq!(Metric::Used.value(&i).as_deref(), Some("0 MiB"));
        assert_eq!(Metric::Cpu.value(&i), None);
    }

    #[test]
    fn root_comparison_requires_two_measured_running_containers() {
        let mut first = item(1);
        first.maxdisk = Some(200);
        first.disk = Some(180);
        let mut other = item(2);
        other.maxdisk = Some(100);
        other.disk = Some(70);
        assert_eq!(
            Metric::Root.difference(&first, &other).as_deref(),
            Some("+20.0%p")
        );
        assert_eq!(
            Metric::Free.difference(&first, &other).as_deref(),
            Some("−10 B")
        );
        for status in ["stopped", "paused"] {
            other.guest.status = status.into();
            for m in [Metric::Root, Metric::Free] {
                assert!(m.value(&other).is_none());
                assert!(m.difference(&first, &other).is_none());
            }
        }
        other.guest.status = "running".into();
        other.guest.kind = "qemu".into();
        other.disk = Some(0);
        for m in [Metric::Root, Metric::Free] {
            assert!(m.value(&other).is_none());
            assert!(m.difference(&other, &first).is_none());
        }
    }

    #[test]
    fn shows_full_and_overflowing_roots_without_unsigned_wrap_or_fake_headroom() {
        let mut first = item(1);
        first.maxdisk = Some(200);
        first.disk = Some(200);
        let mut other = first.clone();
        other.disk = Some(0);
        assert_eq!(Metric::Root.value(&other).as_deref(), Some("0.0%"));
        assert_eq!(Metric::Free.value(&first).as_deref(), Some("여유 없음"));
        assert_eq!(
            Metric::Free.difference(&other, &first).as_deref(),
            Some("+200 B")
        );
        first.disk = Some(203);
        assert_eq!(Metric::Free.value(&first).as_deref(), Some("3 B 초과"));
        assert!(Metric::Free.difference(&other, &first).is_none());
        assert_eq!(Metric::Root.value(&first).as_deref(), Some("101.5%"));
        first.maxdisk = Some(u64::MAX);
        first.disk = Some(u64::MAX);
        other.maxdisk = Some(u64::MAX);
        other.disk = Some(u64::MAX - 1);
        assert_eq!(
            Metric::Root.difference(&first, &other).as_deref(),
            Some("+0.1%p 미만")
        );
        assert_eq!(
            Metric::Free.difference(&first, &other).as_deref(),
            Some("−1 B")
        );
    }
}
