//! 전체 개요는 선택한 게스트의 할당량과 분리해 본체에서 측정한 값만 표시한다.
use super::proxmox_page::memory;
use super::*;
use crate::{
    proxmox_targets::management::Client,
    ssh::node::{Rates, Snapshot, Space},
    ubuntu::{clock, value},
};
use std::{collections::VecDeque, sync::Weak, time::Instant};

#[derive(Default)]
pub(super) struct Overview {
    client: Option<Weak<Client>>,
    pub(super) session: Arc<()>,
    latest: Option<Box<Snapshot>>,
    last: Option<Instant>,
    pub(super) updated: Option<String>,
    pub(super) error: Option<&'static str>,
    traffic: Option<[f64; 2]>,
    series: [VecDeque<f32>; 3],
}

impl Overview {
    pub(super) fn belongs_to(&self, m: &Monitor) -> bool {
        self.client.as_ref().is_none_or(|client| {
            m.pve.active
                && m.pve
                    .client
                    .as_ref()
                    .is_some_and(|c| client.ptr_eq(&Arc::downgrade(c)))
        })
    }

    pub(super) fn begin(&mut self, client: &Arc<Client>) -> bool {
        self.client = Some(Arc::downgrade(client));
        self.last.is_none_or(|at| at.elapsed().as_secs() >= 15) || self.error.is_some()
    }

    pub(super) fn accept(&mut self, sample: Box<Snapshot>) {
        let Rates { cpu, traffic } = sample.rates(self.latest.as_deref());
        let ram = (sample.ram - sample.available) as f32 / sample.ram as f32 * 100.;
        let reset = self.should_reset_series(&sample);
        for (history, reading) in self
            .series
            .iter_mut()
            .zip([cpu, sample.temperature, Some(ram)])
        {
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
        self.latest = Some(sample);
        self.traffic = traffic;
        self.last = Some(Instant::now());
        self.updated = Some(clock(time::OffsetDateTime::now_utc()));
        self.error = None;
    }

    fn should_reset_series(&self, sample: &Snapshot) -> bool {
        self.error.is_some()
            || self.last.is_some_and(|at| at.elapsed().as_secs() >= 15)
            || self
                .latest
                .as_ref()
                .is_some_and(|s| s.node != sample.node || s.uptime > sample.uptime)
    }
}

fn speed(n: f64) -> String {
    if n >= 1_000_000. {
        format!("{:.1} MB/s", n / 1_000_000.)
    } else if n >= 1000. {
        format!("{:.1} KB/s", n / 1000.)
    } else {
        format!("{n:.0} B/s")
    }
}

fn title(path: &str, text: &'static str) -> Div {
    row()
        .gap(px(6.))
        .child(icon(path, CPU, 16.))
        .child(label(text, 13., MUTED))
}

fn metrics(s: &Snapshot, summary: &Overview) -> Div {
    let used = memory(s.ram - s.available);
    let specs = [
        (CHIP, "CPU", "%", format!("논리 코어 {}개", s.cores), 30.),
        (
            TEMP,
            "CPU 온도",
            "°C",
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
            "메모리",
            "%",
            format!("{used} / {}", memory(s.ram)),
            20.,
        ),
    ];
    let [rx, tx] = summary
        .traffic
        .map(|pair| pair.map(speed))
        .unwrap_or_else(|| ["—".into(), "—".into()]);
    row()
        .items_stretch()
        .gap(px(10.))
        .flex_shrink_0()
        .children(specs.into_iter().zip(&summary.series).map(
            |((path, name, unit, detail, span), samples)| {
                card()
                    .p(px(14.))
                    .gap(px(6.))
                    .flex_1()
                    .min_w_0()
                    .child(title(path, name))
                    .child(bold(value(samples.back().copied(), unit), 22.))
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
    for s in list {
        let ratio = s.used as f32 / s.total as f32;
        let color = if ratio >= 0.85 { ORANGE } else { CPU };
        group = group.child(
            row()
                .child(bold(s.name.clone(), 13.).w(px(132.)).truncate())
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
                    label(format!("{:.1}%", ratio * 100.), 13., color)
                        .w(px(65.))
                        .text_right(),
                )
                .child(
                    label(
                        format!("{} / {}", memory(s.used), memory(s.total)),
                        13.,
                        INK,
                    )
                    .w(px(171.))
                    .text_right(),
                )
                .child(
                    label(memory(s.total - s.used), 13., MUTED)
                        .w(px(99.))
                        .text_right(),
                ),
        );
    }
    group
}

fn storage(s: &Snapshot) -> Div {
    let total = if s.disks.is_empty() {
        "물리 디스크 용량 미확인".into()
    } else {
        format!(
            "물리 디스크 {}개  ·  총 {}",
            s.disks.len(),
            memory(s.disks.iter().sum())
        )
    };
    card()
        .p(px(16.))
        .gap(px(13.))
        .child(
            row()
                .gap(px(8.))
                .child(icon(DRIVE, CPU, 17.))
                .child(bold("저장 공간", 15.))
                .child(label(total, 13., MUTED).ml_auto()),
        )
        .child(volumes("Proxmox 저장소", &s.stores))
        .child(div().h(px(1.)).bg(rgb(LINE)))
        .child(volumes("파일시스템", &s.filesystems))
}

impl Dashboard {
    pub(super) fn node_overview(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let summary = &self.guest_tools.node;
        let mut body = col().gap(px(12.)).flex_shrink_0();
        if let Some(message) = summary.error {
            return body.child(
                card()
                    .p(px(16.))
                    .gap(px(6.))
                    .child(bold("본체 SSH 조회 실패", 15.))
                    .child(label(message, 13., ORANGE)),
            );
        }
        let Some(s) = summary.latest.as_ref() else {
            let message = if m.paused {
                "갱신을 재개하면 본체 사용량을 조회합니다."
            } else if m.pve.error.is_some() {
                "연결이 복구되면 본체 사용량을 조회합니다."
            } else {
                "SSH로 본체 사용량을 조회하고 있습니다…"
            };
            return body.child(card().p(px(16.)).child(label(message, 13., MUTED)));
        };
        body = body
            .child(metrics(s, summary))
            .child(system(s))
            .child(storage(s));
        let mut items: Vec<_> = m
            .pve
            .items
            .iter()
            .filter(|i| i.guest.status == "running" && i.guest.node == s.node)
            .collect();
        let detail = match items.len() {
            0 => "실행 중인 게스트가 없습니다.".to_string(),
            n @ 1..=3 => format!("{n}대  ·  CPU 사용률 순"),
            n => format!("{n}대 중 CPU 사용률 상위 3대"),
        };
        let mut guests = card().p(px(16.)).gap(px(10.)).child(
            row()
                .gap(px(9.))
                .child(icon(BOX, CPU, 17.))
                .child(bold("실행 중인 게스트", 15.))
                .child(label(detail, 12., MUTED))
                .child(button("node-guests", "전체 보기", true).ml_auto().on_click(
                    cx.listener(|this, _, w, cx| this.guest_navigate(Page::Hosts, w, cx)),
                )),
        );
        items.sort_by(|a, b| {
            b.cpu
                .unwrap_or(-1.)
                .total_cmp(&a.cpu.unwrap_or(-1.))
                .then_with(|| b.mem.cmp(&a.mem))
        });
        for item in items.iter().take(3) {
            let guest = &item.guest;
            let kind = if guest.kind == "qemu" { "VM" } else { "LXC" };
            let cpu = value(item.cpu.map(|v| v as f32 * 100.), "%");
            let ram = item.mem.map(memory).unwrap_or_else(|| "—".into());
            guests = guests.child(
                row()
                    .gap(px(10.))
                    .child(dot(GREEN))
                    .child(label(format!("{kind} {}", guest.vmid), 12., MUTED).w(px(65.)))
                    .child(bold(guest.name.clone(), 13.).flex_1().min_w_0().truncate())
                    .child(
                        label(format!("CPU  {cpu}"), 13., INK)
                            .w(px(111.))
                            .text_right(),
                    )
                    .child(
                        label(format!("메모리  {ram}"), 13., INK)
                            .w(px(155.))
                            .text_right(),
                    ),
            );
        }
        body.child(guests)
    }
}
