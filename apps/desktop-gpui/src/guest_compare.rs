//! 관리 대상과 별도로 고른 게스트의 식별 정보만 보관한다. 수치는 매번 현재 인벤토리에서 구한다.
use super::*;
use crate::dashboard::console::ToolLabel;

const LIMIT: usize = 3;
pub(super) struct Comparison {
    client: std::sync::Weak<Client>,
    guests: Vec<Guest>,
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
            self.guests.remove(index);
        } else if !self.full() {
            self.guests.push(guest.clone());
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
        for (i, g) in self.guests.iter().enumerate() {
            let target = g.clone();
            let tip = g.label();
            bar = bar.child(
                row()
                    .id(("remove-guest", i))
                    .cursor_pointer()
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(BLUE_BG))
                    .child(label(format!("{}   ×", tag(g)), 12., CPU))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(c) = &mut this.pve.compare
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
        let items = self
            .guests
            .iter()
            .map(|g| m.pve.items.iter().find(|item| same(g, &item.guest)))
            .collect::<Vec<_>>();
        let mut panel = card().p(px(16.)).gap(px(12.)).child(
            row()
                .gap(px(8.))
                .child(bold("게스트 자원 비교", 16.))
                .child(label(format!("{}대", items.len()), 12., MUTED))
                .child(
                    button("compare-edit", "대상 수정", false)
                        .ml_auto()
                        .on_click(cx.listener(|this, _, w, cx| this.back_from_comparison(w, cx))),
                )
                .child(
                    button("compare-close", "비교 종료", true).on_click(cx.listener(
                        |this, _, w, cx| {
                            this.pve.compare = None;
                            this.pve.list_scroll.set_offset(Default::default());
                            w.focus(&this.focus, cx);
                            cx.notify();
                        },
                    )),
                ),
        );
        if m.paused || m.pve.error.is_some() {
            panel = panel.child(label(
                "갱신이 멈춰 있습니다. 마지막으로 받은 목록을 표시합니다.",
                12.,
                ORANGE,
            ));
        }
        let mut names = row()
            .gap(px(10.))
            .child(label("대상", 12., MUTED).w(px(96.)));
        for (i, guest) in self.guests.iter().enumerate() {
            let tip = guest.label();
            let (status, color) = match items[i] {
                None => ("목록에 없음", ORANGE),
                Some(item) if item.lock.is_some() => ("잠금", ORANGE),
                Some(item) if item.guest.status == "running" => ("실행 중", GREEN),
                Some(item) if item.guest.status == "stopped" => ("정지", MUTED),
                Some(item) => (item.guest.status.as_str(), MUTED),
            };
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
                            .child(dot(color))
                            .child(label(status.to_owned(), 12., color).truncate()),
                    )
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into()),
            );
        }
        panel = panel.child(names);
        for (metric, title) in Metric::ALL {
            let mut line = row()
                .gap(px(10.))
                .border_t_1()
                .border_color(rgb(LINE))
                .pt(px(11.))
                .child(label(title, 12., MUTED).w(px(96.)));
            for item in &items {
                let value = item.and_then(|item| metric.value(item));
                let mut cell = col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(6.))
                    .child(bold(value.unwrap_or_else(|| "—".to_owned()), 13.).truncate());
                if matches!(metric, Metric::Cpu | Metric::Ram) {
                    let ratio = item.and_then(|item| metric.ratio(item));
                    cell = cell.child(div().h(px(4.)).rounded_full().when_some(ratio, |r, v| {
                        r.bg(rgb(LINE)).child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative(v.clamp(0., 1.) as f32))
                                .bg(rgb(CPU)),
                        )
                    }));
                }
                line = line.child(cell);
            }
            panel = panel.child(line);
        }
        panel.child(label(
            "네트워크는 누적 전송량입니다. 정지했거나 측정값이 없는 항목은 — 로 표시합니다.",
            12.,
            MUTED,
        ))
    }
}

#[derive(Clone, Copy)]
enum Metric {
    Cpu,
    Ram,
    Cores,
    Used,
    Allocated,
    Disk,
    Rx,
    Tx,
    Uptime,
}

impl Metric {
    const ALL: [(Self, &'static str); 9] = [
        (Self::Cpu, "CPU 사용률"),
        (Self::Ram, "메모리 사용률"),
        (Self::Cores, "가상 CPU"),
        (Self::Used, "메모리 사용"),
        (Self::Allocated, "메모리 할당"),
        (Self::Disk, "디스크 할당"),
        (Self::Rx, "수신 누적"),
        (Self::Tx, "송신 누적"),
        (Self::Uptime, "가동 시간"),
    ];

    fn ratio(self, i: &Item) -> Option<f64> {
        match self {
            Self::Cpu => guest_list::cpu(i),
            Self::Ram => Some(guest_list::ram(i)? as f64 / i.maxmem.filter(|n| *n > 0)? as f64),
            _ => None,
        }
    }

    fn value(self, i: &Item) -> Option<String> {
        match self {
            Self::Cpu | Self::Ram => self.ratio(i).map(|r| format!("{:.1}%", r * 100.)),
            Self::Cores => i.maxcpu.filter(|n| *n > 0).map(|n| format!("{n}개")),
            Self::Allocated => i.maxmem.filter(|n| *n > 0).map(memory),
            Self::Disk => i.maxdisk.filter(|n| *n > 0).map(memory),
            Self::Used => guest_list::ram(i).map(memory),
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
                this.pve.compare = None;
            } else if let Some(client) = &this.monitor.read(cx).pve.client {
                this.pve.compare = Some(Comparison {
                    client: Arc::downgrade(client),
                    guests: vec![],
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
            self.pve.compare = None;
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
}
