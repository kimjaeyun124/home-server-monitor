//! 전체 개요는 선택한 게스트의 할당량과 분리해 본체에서 측정한 값만 표시한다.
use super::proxmox_page::{guest_root, guest_root_line, memory, ram_caption};
use super::*;
use crate::proxmox_targets::management::Item;
use crate::tray_panel::guest_usage_percent;
use crate::{
    ssh::node::{Overview, Snapshot, Space},
    ubuntu::value,
};

#[path = "node_allocation.rs"]
mod node_allocation;
#[path = "node_capacity.rs"]
mod node_capacity;
#[path = "node_trend.rs"]
mod node_trend;
use node_trend::Signal;
pub(super) use node_trend::Trend;

fn speed(n: f64) -> String {
    if n >= 1_000_000. {
        format!("{:.1} MB/s", n / 1_000_000.)
    } else if n >= 1000. {
        format!("{:.1} KB/s", n / 1000.)
    } else {
        format!("{n:.0} B/s")
    }
}

pub(super) fn guest_speed(n: f64) -> String {
    if n > 0. && n < 1. {
        "1 B/s 미만".into()
    } else {
        speed(n)
    }
}

fn guest_traffic_line(item: &Item, selected: Metric) -> Div {
    row().gap(px(14.)).flex_wrap().children(
        [(Metric::Receive, "수신"), (Metric::Send, "송신")]
            .into_iter()
            .map(|(metric, title)| {
                let value = match metric.read(item) {
                    None => "—".into(),
                    Some(n) => guest_speed(n),
                };
                let text = format!("{title} {value}");
                if metric == selected {
                    bold(text, 13.).text_color(rgb(CPU))
                } else {
                    label(text, 13., MUTED)
                }
            }),
    )
}

fn title(path: &str, text: &'static str) -> Div {
    row()
        .gap(px(6.))
        .child(icon(path, CPU, 16.))
        .child(label(text, 13., MUTED))
}

fn metrics(s: &Snapshot, summary: &Overview, trend: &Trend, cx: &Context<Dashboard>) -> Div {
    let used = memory(s.ram - s.available);
    let specs = [
        (CHIP, Signal::Cpu, format!("논리 코어 {}개", s.cores), 30.),
        (
            TEMP,
            Signal::Temperature,
            if s.temperature.is_some() {
                "CPU 센서"
            } else {
                "센서 정보 없음"
            }
            .into(),
            18.,
        ),
        (
            MEMORY_ICON,
            Signal::Memory,
            format!("{used} / {}", memory(s.ram)),
            20.,
        ),
    ];
    let [rx, tx] = summary
        .traffic()
        .map(|pair| pair.map(guest_speed))
        .unwrap_or_else(|| ["—".into(), "—".into()]);
    row()
        .items_stretch()
        .gap(px(10.))
        .flex_shrink_0()
        .children(specs.into_iter().zip(&summary.series).map(
            |((path, signal, detail, span), samples)| {
                let active = trend.signal == Some(signal);
                card()
                    .id(("node-trend", signal as usize))
                    .role(gpui::Role::Button)
                    .aria_label(format!(
                        "{} 추이 {}",
                        signal.name(),
                        if active { "접기" } else { "보기" }
                    ))
                    .cursor_pointer()
                    .hover(|v| v.bg(rgb(0xf5f8ff)))
                    .when(active, |v| v.border_color(rgb(CPU)).bg(rgb(0xf5f8ff)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.node_trend.choose(signal);
                        cx.notify();
                    }))
                    .p(px(14.))
                    .gap(px(6.))
                    .flex_1()
                    .min_w_0()
                    .child(title(path, signal.name()).child(div().ml_auto().child(icon(
                        if active {
                            "M6 15l6-6 6 6"
                        } else {
                            "M6 9l6 6 6-6"
                        },
                        MUTED,
                        14.,
                    ))))
                    .child(bold(value(samples.back().copied(), signal.unit()), 22.))
                    .child(label(detail, 12., MUTED).truncate())
                    .child(crate::tray_panel::sparkline(
                        samples.iter().copied().collect(),
                        span,
                        CPU,
                    ))
            },
        ))
        .child(
            card()
                .p(px(14.))
                .flex_1()
                .min_w_0()
                .justify_between()
                .child(title(TRAFFIC, "네트워크"))
                .child(bold(format!("↓  {rx}"), 17.))
                .child(bold(format!("↑  {tx}"), 17.)),
        )
}

fn system(s: &Snapshot) -> Div {
    let t = s.uptime;
    let [a, b, c] = s.load;
    let swap = if s.swap == 0 {
        "사용 안 함".into()
    } else {
        format!("{} / {}", memory(s.swap - s.swap_free), memory(s.swap))
    };
    card().px(px(16.)).py(px(12.)).child(
        row().justify_between().gap(px(10.)).children(
            [
                (
                    "가동 시간",
                    format!("{}일 {}시간 {}분", t / 86400, t / 3600 % 24, t / 60 % 60),
                ),
                (
                    "평균 부하  ·  1 / 5 / 15분",
                    format!("{a:.2}   /   {b:.2}   /   {c:.2}"),
                ),
                ("스왑", swap),
            ]
            .into_iter()
            .map(|(caption, text)| {
                col()
                    .gap(px(3.))
                    .child(label(caption, 12., MUTED))
                    .child(bold(text, 14.))
            }),
        ),
    )
}

fn volumes(caption: &'static str, list: &[Space]) -> Div {
    let mut group = col().gap(px(10.)).child(
        row()
            .child(label(caption, 12., MUTED))
            .child(
                label("사용량 / 전체", 12., MUTED)
                    .ml_auto()
                    .w(px(171.))
                    .text_right(),
            )
            .child(label("남은 공간", 12., MUTED).w(px(99.)).text_right()),
    );
    if list.is_empty() {
        return group.child(label("최근 사용량을 확인할 수 없습니다.", 13., MUTED));
    }
    for (index, s) in list.iter().enumerate() {
        let ratio = s.used as f32 / s.total as f32;
        let color = if s.used as u128 * 100 >= s.total as u128 * 85 {
            ORANGE
        } else {
            CPU
        };
        let name = s.name.clone();
        group = group.child(
            row()
                .child(
                    bold(s.name.clone(), 13.)
                        .w(px(132.))
                        .truncate()
                        .id((caption, index))
                        .tooltip(move |_, cx| {
                            cx.new(|_| console::ToolLabel(name.clone().into())).into()
                        }),
                )
                .child(
                    div().flex_1().h(px(5.)).bg(rgb(LINE)).rounded_full().child(
                        div()
                            .w(relative(ratio))
                            .h_full()
                            .bg(rgb(color))
                            .rounded_full(),
                    ),
                )
                .child(
                    label(node_capacity::percent(s.used, s.total), 13., color)
                        .w(px(65.))
                        .text_right(),
                )
                .child(
                    label(
                        format!(
                            "{} / {}",
                            node_capacity::size_text(s.used),
                            node_capacity::size_text(s.total)
                        ),
                        13.,
                        INK,
                    )
                    .w(px(171.))
                    .text_right(),
                )
                .child(
                    label(node_capacity::size_text(s.total - s.used), 13., MUTED)
                        .w(px(99.))
                        .text_right(),
                ),
        );
    }
    group
}

fn storage(s: &Snapshot, dashboard: &Dashboard, cx: &Context<Dashboard>) -> Div {
    let total = if s.disks.is_empty() {
        "물리 디스크 용량 미확인".into()
    } else {
        format!(
            "물리 디스크 {}개  ·  총 {}",
            s.disks.len(),
            memory(s.disks.iter().sum())
        )
    };
    let anchor = gpui::ScrollAnchor::for_handle(dashboard.node_scroll.clone());
    let open = dashboard.node_capacity.is_some();
    let mut panel = card().p(px(16.)).gap(px(13.)).child(
        row()
            .gap(px(8.))
            .id("storage-summary")
            .anchor_scroll(Some(anchor.clone()))
            .child(icon(DRIVE, CPU, 17.))
            .child(bold("저장 공간", 15.))
            .child(label(total, 13., MUTED).min_w_0().truncate())
            .when(
                open || !s.stores.is_empty() || !s.filesystems.is_empty(),
                |r| {
                    r.child(
                        button(
                            "capacity-toggle",
                            if open {
                                "계산 닫기"
                            } else {
                                "공간 계산"
                            },
                            open,
                        )
                        .ml_auto()
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.toggle_capacity(&anchor, w, cx);
                        })),
                    )
                },
            ),
    );
    if let Some(field) = &dashboard.node_capacity {
        let (form, extra) = node_capacity::controls(field, dashboard.node_usage_goal, cx);
        panel = panel
            .min_h(dashboard.node_scroll.bounds().size.height)
            .child(form);
        if let Some(extra) = extra {
            let goal_only = dashboard.node_goal_only;
            return panel
                .child(node_capacity::result_filter(goal_only, cx))
                .child(node_capacity::estimates(
                    "Proxmox 저장소",
                    &s.stores,
                    extra,
                    dashboard.node_usage_goal,
                    goal_only,
                ))
                .child(node_capacity::estimates(
                    "파일시스템",
                    &s.filesystems,
                    extra,
                    dashboard.node_usage_goal,
                    goal_only,
                ));
        }
    }
    panel
        .child(volumes("Proxmox 저장소", &s.stores))
        .child(div().h(px(1.)).bg(rgb(LINE)))
        .child(volumes("파일시스템", &s.filesystems))
}

impl Dashboard {
    pub(super) fn node_overview(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let summary = &m.pve.node;
        let body = col().gap(px(12.)).flex_shrink_0();
        if let Some(message) = summary.error {
            return body.child(
                card()
                    .p(px(16.))
                    .gap(px(6.))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon(CHIP, ORANGE, 17.))
                            .child(bold("본체 SSH 조회 실패", 15.)),
                    )
                    .child(label(message, 13., 0x954807))
                    .child(label(
                        "목록을 갱신할 때 본체도 다시 조회합니다.",
                        12.,
                        MUTED,
                    ))
                    .when_some(m.pve.updated.as_ref(), |v, at| {
                        v.child(
                            row()
                                .pt(px(9.))
                                .mt(px(5.))
                                .border_t_1()
                                .border_color(rgb(LINE))
                                .flex_wrap()
                                .gap(px(8.))
                                .child(dot(GREEN))
                                .child(label(format!("게스트 목록  ·  {at} 갱신"), 13., GREEN))
                                .child(label(m.pve.summary(), 12., MUTED))
                                .child(
                                    button("ssh-failed-list", "서버 목록 보기", true)
                                        .ml_auto()
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.guest_navigate(Page::Hosts, w, cx)
                                        })),
                                ),
                        )
                    }),
            );
        }
        let Some(s) = summary.latest.as_ref() else {
            let message = if m.pve.updated.is_none() {
                "게스트 목록을 받으면 본체 사용량을 조회합니다."
            } else {
                "SSH로 본체 사용량을 조회하고 있습니다…"
            };
            return body.child(card().p(px(16.)).child(label(message, 13., MUTED)));
        };
        body.child(metrics(s, summary, &self.node_trend, cx))
            .when_some(self.node_trend.signal, |body, signal| {
                body.child(self.node_trend.view(signal, summary, cx))
            })
            .child(system(s))
            .child(self.node_guest_card(&m.pve.items, m.pve.updated.as_deref(), s, cx))
            .child(storage(s, self, cx))
    }

    fn node_guest_card(
        &self,
        items: &[Item],
        updated: Option<&str>,
        node: &Snapshot,
        cx: &Context<Self>,
    ) -> Div {
        let ranking = &self.node_guests;
        let display = ranking.display(items, &node.node);
        let root = ranking.metric == Metric::Root;
        let vcpu = ranking.metric == Metric::Vcpu;
        let traffic = matches!(ranking.metric, Metric::Receive | Metric::Send);
        let anchor = gpui::ScrollAnchor::for_handle(self.node_scroll.clone());
        let mut panel = card().p(px(16.)).gap(px(10.)).child(
            row()
                .id("node-guest-ranking")
                .anchor_scroll(Some(anchor.clone()))
                .gap(px(9.))
                .flex_wrap()
                .child(icon(BOX, CPU, 17.))
                .child(bold("실행 중인 게스트", 15.))
                .child(label(display.caption, 12., MUTED))
                .when_some(updated, |row, at| {
                    row.child(label(format!("목록 {at} 갱신"), 12., MUTED))
                })
                .child(
                    button(
                        "node-allocation",
                        if ranking.allocation.is_some() {
                            "할당 닫기"
                        } else {
                            "할당 비교"
                        },
                        ranking.allocation.is_some(),
                    )
                    .ml_auto()
                    .on_click(cx.listener(
                        move |this, event: &ClickEvent, w, cx| {
                            if this.node_guests.allocation.take().is_none() {
                                this.node_guests.allocation =
                                    node_allocation::Preview::open(this.monitor.read(cx));
                            }
                            if this.node_guests.allocation.is_some()
                                && this.node_scroll.bounds().bottom() - event.position().y
                                    < px(470.)
                            {
                                anchor.scroll_to(w, cx);
                            }
                            cx.notify();
                        },
                    )),
                )
                .child(
                    button("node-guests", "서버 목록", false)
                        .on_click(cx.listener(|this, _, w, cx| this.find_node_guest(None, w, cx))),
                ),
        );
        if let Some(preview) = &ranking.allocation {
            panel = panel.child(node_allocation::view(items, node, preview, cx));
        }
        panel =
            panel.child(
                row()
                    .gap(px(5.))
                    .flex_wrap()
                    .children(
                        [
                            (Metric::Cpu, "CPU 사용률"),
                            (Metric::Memory, "메모리 사용량"),
                            (Metric::Ratio, "메모리 사용률"),
                            (Metric::Root, "LXC 루트 사용률"),
                            (Metric::Vcpu, "vCPU 환산 사용량"),
                            (Metric::Receive, "수신"),
                            (Metric::Send, "송신"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (metric, title))| {
                            button(("rank-by", i), title, ranking.metric == metric)
                                .child(div().w(px(10.)).when(ranking.metric == metric, |r| {
                                    r.child(label("↓", 12., CPU))
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.node_guests.metric = metric;
                                    cx.notify();
                                }))
                        }),
                    )
                    .when_some(display.toggle, |r, text| {
                        r.child(
                            button("node-expand", text, false)
                                .ml_auto()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.node_guests.expanded = !this.node_guests.expanded;
                                    cx.notify();
                                })),
                        )
                    }),
            );
        if traffic {
            panel = panel.child(label(
                "Proxmox API의 두 목록 사이 게스트별 평균 속도입니다. 본체의 물리 인터페이스와 집계 범위가 다릅니다.",
                12.,
                MUTED,
            ));
        }
        if let Some(message) = display.empty_message {
            return panel.child(label(message, 13., MUTED));
        }
        for item in display.rows {
            let guest = item.guest.clone();
            let kind = if guest.kind == "qemu" { "VM" } else { "LXC" };
            let name = if guest.name.is_empty() {
                format!("{kind} {}", guest.vmid)
            } else {
                guest.name.clone()
            };
            let cpu = Metric::Cpu.read(item);
            let ratio = Metric::Ratio.read(item);
            let cpu_text = cpu.map_or_else(|| "미측정".into(), guest_usage_percent);
            let detail = if traffic {
                Some(guest_traffic_line(item, ranking.metric))
            } else if root {
                Some(guest_root_line(item))
            } else if vcpu
                && let (Some(used), Some(allocated)) = (Metric::Vcpu.read(item), item.maxcpu)
            {
                Some(
                    row()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(bold(format!("추정 {}", vcpu_text(used)), 13.))
                        .child(label(
                            format!("CPU {cpu_text} × 할당 {allocated} vCPU"),
                            12.,
                            MUTED,
                        )),
                )
            } else {
                None
            };
            let mut ram = ram_caption(item);
            if let Some(r) = ratio {
                ram.push_str(&format!("  ·  {}", guest_usage_percent(r)));
            }
            let gauges = row()
                .gap(px(14.))
                .child(gauge("CPU", cpu_text, cpu, CPU).w(px(112.)))
                .child(gauge("메모리", ram, ratio, MEMORY).w(px(242.)));
            let full = guest.label();
            panel =
                panel.child(
                    row()
                        .id(("node-resource", guest.vmid))
                        .w_full()
                        .gap(px(14.))
                        .p(px(9.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(|r| r.bg(rgb(0xf2f6fc)))
                        .tooltip(move |_, cx| {
                            cx.new(|_| console::ToolLabel(full.clone().into())).into()
                        })
                        .child(icon(
                            if guest.kind == "qemu" { DRIVE } else { BOX },
                            MUTED,
                            17.,
                        ))
                        .child(
                            col()
                                .gap(px(2.))
                                .flex_1()
                                .min_w_0()
                                .child(bold(name, 13.).truncate())
                                .child(label(format!("{kind}  {}", guest.vmid), 11., MUTED)),
                        )
                        .child(if let Some(detail) = detail {
                            col().gap(px(5.)).child(detail).child(gauges)
                        } else {
                            gauges
                        })
                        .child(label("찾기  ›", 12., CPU).flex_shrink_0())
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.find_node_guest(Some(&guest), w, cx)
                        })),
                );
        }
        panel.child(label(
            "사용률은 게스트에 할당한 자원 기준입니다. 행을 누르면 서버 목록에서 찾습니다.",
            12.,
            MUTED,
        ))
    }
}

pub(super) fn estimated_vcpu(item: &Item) -> Option<f64> {
    if item.guest.status != "running" {
        return None;
    }
    Metric::Vcpu.read(item)
}

pub(super) fn vcpu_text(used: f64) -> String {
    if used > 0. && used < 0.01 {
        "0.01 vCPU 미만".into()
    } else if used >= 1e10 {
        format!("{used:.2e} vCPU")
    } else {
        format!("{:.2} vCPU", used.abs())
    }
}

fn gauge(title: &'static str, text: String, ratio: Option<f64>, color: u32) -> Div {
    col()
        .gap(px(5.))
        .child(
            row()
                .justify_between()
                .gap(px(5.))
                .child(label(title, 11., MUTED).flex_shrink_0())
                .child(label(text, 12., INK).min_w_0().text_right()),
        )
        .when_some(ratio, |gauge, r| {
            gauge.child(
                div().h(px(4.)).w_full().rounded_full().bg(rgb(LINE)).child(
                    div()
                        .w(relative(r.clamp(0., 1.) as f32))
                        .h_full()
                        .rounded_full()
                        .bg(rgb(color)),
                ),
            )
        })
}

#[derive(Clone, Copy, PartialEq, Default)]
enum Metric {
    #[default]
    Cpu,
    Memory,
    Ratio,
    Root,
    Vcpu,
    Receive,
    Send,
}

impl Metric {
    fn read(self, item: &Item) -> Option<f64> {
        match self {
            Self::Cpu => item.cpu.filter(|n| n.is_finite() && *n >= 0.),
            Self::Memory => item.mem.map(|m| m as f64),
            Self::Receive => item.receive_rate,
            Self::Send => item.send_rate,
            Self::Ratio => Some(item.mem? as f64 / item.maxmem.filter(|m| *m > 0)? as f64),
            Self::Root => {
                let (used, total) = guest_root(item)?;
                Some(used as f64 / total as f64)
            }
            Self::Vcpu => {
                let allocated = item.maxcpu.filter(|n| *n > 0)?;
                let used = Self::Cpu.read(item)? * f64::from(allocated);
                used.is_finite().then_some(used)
            }
        }
    }
}

fn running_on(item: &Item, node: &str) -> bool {
    item.guest.status == "running" && item.guest.node == node
}

#[derive(Default)]
pub(super) struct Ranking {
    metric: Metric,
    expanded: bool,
    allocation: Option<node_allocation::Preview>,
}

struct RankingDisplay<'a> {
    rows: Vec<&'a Item>,
    caption: String,
    toggle: Option<&'static str>,
    empty_message: Option<&'static str>,
}

impl Ranking {
    pub(super) fn sync_allocation(&mut self, m: &Monitor) {
        if let Some(preview) = &mut self.allocation
            && !preview.refresh(m)
        {
            self.allocation = None;
        }
    }

    fn display<'a>(&self, items: &'a [Item], node: &str) -> RankingDisplay<'a> {
        let mut rows = self.for_node(items, node);
        let (running, measured, scope) = match self.metric {
            Metric::Root | Metric::Vcpu => {
                let running = items.iter().filter(|i| running_on(i, node)).count();
                let scope = if self.metric == Metric::Root {
                    "루트 측정 LXC"
                } else {
                    "환산 가능"
                };
                (running, rows.len(), scope)
            }
            Metric::Cpu | Metric::Memory | Metric::Ratio | Metric::Receive | Metric::Send => {
                // 내림차순 정렬에서 실제 0까지 측정값이 먼저 오고 미측정 행은 끝에 모인다.
                let measured = rows.partition_point(|item| self.metric.read(item).is_some());
                (rows.len(), measured, "측정")
            }
        };
        let collapsed = measured.min(3);
        let toggle = (rows.len() > collapsed).then_some(if !self.expanded {
            "모두 펼치기"
        } else if measured > collapsed {
            "상위 3대만"
        } else {
            "접기"
        });
        if !self.expanded {
            rows.truncate(collapsed);
        }
        let mut caption = format!("전체 {running}대  ·  {scope} {measured}대");
        if !self.expanded && measured > collapsed {
            caption.push_str(" 중 상위 3대");
        }
        let empty_message = rows.is_empty().then_some(match self.metric {
            Metric::Root => "이 노드에서 루트 사용량과 한도가 확인된 실행 중 LXC가 없습니다.",
            Metric::Vcpu => {
                "이 노드에서 CPU 사용률과 할당 vCPU 수가 확인된 실행 중인 게스트가 없습니다."
            }
            _ if running == 0 => "이 노드에서 실행 중인 게스트가 없습니다.",
            Metric::Receive | Metric::Send => {
                "선택한 방향의 속도를 계산하려면 실행 중인 게스트의 연속 측정값이 필요합니다."
            }
            _ => "선택한 항목의 측정값이 없습니다.",
        });
        RankingDisplay {
            rows,
            caption,
            toggle,
            empty_message,
        }
    }

    fn for_node<'a>(&self, items: &'a [Item], node: &str) -> Vec<&'a Item> {
        let mut rows: Vec<_> = items
            .iter()
            .filter(|i| running_on(i, node))
            .filter(|i| {
                !matches!(self.metric, Metric::Root | Metric::Vcpu) || self.metric.read(i).is_some()
            })
            .collect();
        rows.sort_unstable_by(|a, b| {
            // 서버 목록처럼 표시용 반올림이나 부동소수점 정밀도에 영향을 받지 않게 비교한다.
            let order = if self.metric == Metric::Root
                && let (Some((au, at)), Some((bu, bt))) = (guest_root(a), guest_root(b))
            {
                (u128::from(bu) * u128::from(at)).cmp(&(u128::from(au) * u128::from(bt)))
            } else {
                self.metric
                    .read(b)
                    .partial_cmp(&self.metric.read(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
            };
            order.then_with(|| a.guest.vmid.cmp(&b.guest.vmid))
        });
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> Vec<Item> {
        serde_json::from_value(serde_json::json!([
            {"type":"lxc","vmid":13,"status":"running","node":"lab","mem":90,"maxmem":100,"cpu":0.2},
            {"type":"qemu","vmid":12,"status":"running","node":"lab","mem":300,"maxmem":900,"cpu":0.2},
            {"type":"lxc","vmid":78,"status":"stopped","node":"lab","cpu":1.0,"mem":400,"maxmem":400},
            {"type":"qemu","vmid":41,"status":"running","node":"other","cpu":1.0,"mem":800,"maxmem":800},
            {"type":"lxc","vmid":8,"status":"running","node":"lab","maxmem":0},
            {"type":"qemu","vmid":14,"status":"running","node":"lab","cpu":0.,"mem":0,"maxmem":800}
        ])).unwrap()
    }

    fn displayed_ids(display: &RankingDisplay<'_>) -> Vec<u32> {
        display.rows.iter().map(|item| item.guest.vmid).collect()
    }

    #[test]
    fn guest_ram_keeps_partial_values_without_inventing_a_ratio() {
        let mut item = fixtures().remove(0);
        let gib = 1_u64 << 30;
        for (used, limit, caption, percent) in [
            (None, Some(gib), "할당 1 GiB", None),
            (None, Some(0), "측정값 없음", None),
            (Some(0), Some(gib), "0 MiB / 1 GiB", Some("0.0%")),
            (
                Some(gib - 1),
                Some(gib),
                "1 GiB · <1 MiB 남음",
                Some("100.0%"),
            ),
            (Some(gib - (1 << 19)), None, "1 GiB 사용", None),
            (Some(gib - (1 << 19) - 1), None, "1023 MiB 사용", None),
            (Some(1), Some(gib), "<1 MiB / 1 GiB", Some("<0.1%")),
            (Some(1), None, "<1 MiB 사용", None),
            (Some(gib), Some(0), "1 GiB 사용", None),
            (
                Some(gib + 1),
                Some(gib),
                "1 GiB · <1 MiB 초과",
                Some("100.0%"),
            ),
        ] {
            item.mem = used;
            item.maxmem = limit;
            assert_eq!(ram_caption(&item), caption);
            assert_eq!(
                Metric::Ratio
                    .read(&item)
                    .map(guest_usage_percent)
                    .as_deref(),
                percent
            );
        }
    }

    #[test]
    fn traffic_ranks_local_running_guests_by_direction_before_rounding() {
        let mut items = fixtures();
        let mut ranking = Ranking {
            metric: Metric::Receive,
            ..Ranking::default()
        };
        let first = ranking.display(&items, "lab");
        assert!(first.rows.is_empty());
        assert!(first.empty_message.unwrap().contains("연속 측정"));
        assert_eq!(first.toggle, Some("모두 펼치기"));

        for item in &mut items {
            (item.receive_rate, item.send_rate) = match item.guest.vmid {
                13 => (Some(10.), Some(1.2)),
                12 => (Some(10.), Some(1.1)),
                8 => (None, Some(2.)),
                14 => (Some(0.), Some(0.)),
                _ => (Some(100.), Some(100.)),
            };
        }
        let receive = ranking.display(&items, "lab");
        assert_eq!(receive.caption, "전체 4대  ·  측정 3대");
        assert_eq!(displayed_ids(&receive), [12, 13, 14]);
        ranking.expanded = true;
        assert_eq!(
            displayed_ids(&ranking.display(&items, "lab")),
            [12, 13, 14, 8]
        );

        ranking.metric = Metric::Send;
        ranking.expanded = false;
        let send = ranking.display(&items, "lab");
        assert_eq!(send.caption, "전체 4대  ·  측정 4대 중 상위 3대");
        assert_eq!(displayed_ids(&send), [8, 13, 12]);
        ranking.expanded = true;
        assert_eq!(
            displayed_ids(&ranking.display(&items, "lab")),
            [8, 13, 12, 14]
        );
    }

    #[test]
    fn three_guests_keep_zero_and_expand_missing_values_for_the_selected_metric() {
        let mut items = fixtures();
        items.remove(4);
        items[0].mem = None;
        items[1].cpu = None;
        items[1].maxmem = None;
        for (metric, measured, order) in [
            (Metric::Cpu, 2, [13, 14, 12]),
            (Metric::Memory, 2, [12, 14, 13]),
            (Metric::Ratio, 1, [14, 12, 13]),
        ] {
            let mut ranking = Ranking {
                metric,
                ..Ranking::default()
            };
            let collapsed = ranking.display(&items, "lab");
            assert_eq!(displayed_ids(&collapsed), &order[..measured]);
            assert_eq!(collapsed.caption, format!("전체 3대  ·  측정 {measured}대"));
            assert_eq!(collapsed.toggle, Some("모두 펼치기"));
            ranking.expanded = true;
            let expanded = ranking.display(&items, "lab");
            assert_eq!(displayed_ids(&expanded), order);
            assert_eq!(expanded.toggle, Some("접기"));
        }
    }

    #[test]
    fn missing_measurements_can_expand_but_an_empty_node_cannot() {
        let items = fixtures();
        let mut ranking = Ranking::default();
        let empty = ranking.display(&items, "missing");
        assert_eq!(
            empty.empty_message,
            Some("이 노드에서 실행 중인 게스트가 없습니다.")
        );
        assert_eq!(empty.toggle, None);

        let unmeasured = &items[4..5];
        let collapsed = ranking.display(unmeasured, "lab");
        assert!(collapsed.rows.is_empty());
        assert_eq!(collapsed.caption, "전체 1대  ·  측정 0대");
        assert_eq!(
            collapsed.empty_message,
            Some("선택한 항목의 측정값이 없습니다.")
        );
        assert_eq!(collapsed.toggle, Some("모두 펼치기"));
        ranking.expanded = true;
        let expanded = ranking.display(unmeasured, "lab");
        assert_eq!(displayed_ids(&expanded), [8]);
        assert_eq!(expanded.empty_message, None);
        assert_eq!(expanded.toggle, Some("접기"));
    }

    #[test]
    fn top_three_label_requires_more_than_three_measured_guests() {
        let mut items = fixtures();
        let mut ranking = Ranking::default();
        assert_eq!(
            ranking.display(&items, "lab").caption,
            "전체 4대  ·  측정 3대"
        );
        items[4].cpu = Some(0.5);
        let collapsed = ranking.display(&items, "lab");
        assert_eq!(collapsed.caption, "전체 4대  ·  측정 4대 중 상위 3대");
        assert_eq!(displayed_ids(&collapsed), [8, 12, 13]);
        ranking.expanded = true;
        let expanded = ranking.display(&items, "lab");
        assert_eq!(displayed_ids(&expanded), [8, 12, 13, 14]);
        assert_eq!(expanded.toggle, Some("상위 3대만"));
    }

    #[test]
    fn expanded_root_and_vcpu_rankings_keep_their_eligibility_filters() {
        let mut items = fixtures();
        items[0].disk = Some(0);
        items[0].maxdisk = Some(100);
        items[0].maxcpu = Some(2);
        for (metric, scope) in [(Metric::Root, "루트 측정 LXC"), (Metric::Vcpu, "환산 가능")]
        {
            let ranking = Ranking {
                metric,
                expanded: true,
                ..Ranking::default()
            };
            let display = ranking.display(&items, "lab");
            assert_eq!(displayed_ids(&display), [13]);
            assert_eq!(display.caption, format!("전체 4대  ·  {scope} 1대"));
            assert_eq!(display.toggle, None);
        }
    }

    #[test]
    fn vcpu_ranking_compares_unrounded_usage_on_the_running_node() {
        let mut items = fixtures();
        for (i, item) in items.iter_mut().enumerate() {
            item.maxcpu = Some(if i == 1 { 8 } else { 2 });
        }
        items[0].cpu = Some(0.9);
        items[1].cpu = Some(0.6);
        let ranking = Ranking {
            metric: Metric::Vcpu,
            ..Ranking::default()
        };
        let ids = |items: &[Item]| {
            ranking
                .for_node(items, "lab")
                .iter()
                .map(|v| v.guest.vmid)
                .collect::<Vec<_>>()
        };
        assert_eq!(Ranking::default().for_node(&items, "lab")[0].guest.vmid, 13);
        assert_eq!(ids(&items), [12, 13, 14]);
        assert_eq!(
            vcpu_text(Metric::Vcpu.read(&items[1]).unwrap()),
            "4.80 vCPU"
        );
        items[1].cpu = Some(0.225);
        assert_eq!(ids(&items), [12, 13, 14]);
        items[0].cpu = Some(0.900001);
        assert_eq!(ids(&items), [13, 12, 14]);
        items[1].cpu = Some(1.2);
        assert_eq!(
            vcpu_text(Metric::Vcpu.read(&items[1]).unwrap()),
            "9.60 vCPU"
        );
        assert_eq!(vcpu_text(0.), "0.00 vCPU");
        assert_eq!(vcpu_text(0.0001), "0.01 vCPU 미만");
    }

    #[test]
    fn vcpu_ranking_omits_invalid_measurements_instead_of_inventing_a_zero() {
        let mut items = fixtures();
        let ranking = Ranking {
            metric: Metric::Vcpu,
            ..Ranking::default()
        };
        assert!(ranking.for_node(&items, "lab").is_empty());
        items[0].maxcpu = Some(0);
        assert!(Metric::Vcpu.read(&items[0]).is_none());
        items[0].maxcpu = Some(2);
        for cpu in [
            None,
            Some(-0.1),
            Some(f64::NAN),
            Some(f64::INFINITY),
            Some(f64::MAX),
        ] {
            items[0].cpu = cpu;
            assert!(ranking.for_node(&items, "lab").is_empty());
        }
    }

    #[test]
    fn root_ranking_requires_a_local_running_container_and_a_measured_limit() {
        let mut items = fixtures();
        let ranking = Ranking {
            metric: Metric::Root,
            ..Ranking::default()
        };
        assert!(ranking.for_node(&items, "lab").is_empty());
        for i in &mut items {
            i.disk = Some(100);
            i.maxdisk = Some(100);
        }
        items[0].disk = Some(0);
        items[4].maxdisk = Some(0);
        let mut other = fixtures().remove(0);
        other.guest.node = "other".into();
        other.guest.vmid = 99;
        other.disk = Some(200);
        other.maxdisk = Some(100);
        items.push(other);
        let rows = ranking.for_node(&items, "lab");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].guest.vmid, 13);
        items[0].disk = None;
        assert!(ranking.for_node(&items, "lab").is_empty());
        assert_eq!(Ranking::default().for_node(&items, "lab").len(), 4);
    }

    #[test]
    fn root_ranking_orders_exact_fractions_before_breaking_ties_by_id() {
        let items = [
            (21, u64::MAX - 1, u64::MAX),
            (22, u64::MAX, u64::MAX),
            (32, 4, 8),
            (24, 1, 2),
            (33, 7, 5),
            (41, 0, 5),
        ]
        .map(|(id, used, total)| {
            let mut item = fixtures().remove(0);
            item.guest.vmid = id;
            item.disk = Some(used);
            item.maxdisk = Some(total);
            item
        });
        let ids = Ranking {
            metric: Metric::Root,
            ..Ranking::default()
        }
        .for_node(&items, "lab")
        .into_iter()
        .map(|item| item.guest.vmid)
        .collect::<Vec<_>>();
        assert_eq!(ids, [33, 22, 21, 24, 32, 41]);
    }

    #[test]
    fn compares_only_running_local_guests_and_separates_bytes_from_ratio() {
        let items = fixtures();
        let ids = |metric| {
            Ranking {
                metric,
                ..Ranking::default()
            }
            .for_node(&items, "lab")
            .iter()
            .map(|item| item.guest.vmid)
            .collect::<Vec<_>>()
        };
        assert_eq!(ids(Metric::Cpu), [12, 13, 14, 8]);
        assert_eq!(ids(Metric::Memory), [12, 13, 14, 8]);
        assert_eq!(ids(Metric::Ratio), [13, 12, 14, 8]);
        assert!(Ranking::default().for_node(&items, "missing").is_empty());
    }

    #[test]
    fn keeps_missing_measurements_distinct_from_zero_and_over_limit_usage() {
        let mut item = fixtures().remove(0);
        item.cpu = Some(f64::NAN);
        assert_eq!(Metric::Cpu.read(&item), None);
        item.maxmem = Some(0);
        assert_eq!(Metric::Ratio.read(&item), None);
        item.maxmem = Some(80);
        assert_eq!(Metric::Ratio.read(&item), Some(1.125));
        item.mem = Some(0);
        assert_eq!(Metric::Ratio.read(&item), Some(0.));
    }
}
