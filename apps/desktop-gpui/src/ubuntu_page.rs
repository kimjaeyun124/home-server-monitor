//! 실측 화면에서는 Lab의 관리 동작과 데모 수치를 렌더링하지 않는다.
use super::*;
use crate::ubuntu::{Live, Snapshot, value};

impl Dashboard {
    pub(super) fn ubuntu_connection(&self, cx: &Context<Self>) -> Div {
        let view = card()
            .p(px(16.))
            .gap(px(6.))
            .child(bold("Ubuntu · 실시간 조회", 15.));
        let Some(profile) = &cx.global::<crate::Session>().ubuntu else {
            return view.child(label("기존 Home Server Monitor에서 G10의 Tailscale HTTPS 주소와 저장된 토큰을 확인한 뒤 미리보기를 다시 여세요.", 12., MUTED));
        };
        view.child(
            row()
                .gap(px(10.))
                .child(dot(CPU))
                .child(bold("G10", 14.))
                .child(
                    label(profile.origin.clone(), 12., MUTED)
                        .flex_1()
                        .truncate(),
                )
                .child(
                    button("ubuntu-connect", "읽기 전용 연결", true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.navigate(Page::Overview, cx);
                            crate::connect_ubuntu(cx);
                        },
                    )),
                ),
        )
        .child(label(
            "이 Mac의 키체인에서 등록된 토큰을 읽어 위 주소의 상태만 조회합니다.",
            12.,
            MUTED,
        ))
    }

    pub(super) fn live_dashboard(
        &self,
        m: &Monitor,
        live: &Live,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let settings = self.page == Page::Settings;
        let narrow = window.viewport_size().width < px(850.);
        let color = if m.paused || live.error.is_some() {
            ORANGE
        } else if live.latest.is_some() {
            GREEN
        } else {
            CPU
        };
        let header = row()
            .gap(px(10.))
            .flex_shrink_0()
            .child(
                row()
                    .bg(rgb(BLUE_BG))
                    .rounded(px(10.))
                    .size(px(40.))
                    .justify_center()
                    .child(icon(DRIVE, CPU, 21.)),
            )
            .child(
                col()
                    .gap(px(3.))
                    .min_w_0()
                    .flex_1()
                    .child(
                        row()
                            .gap(px(9.))
                            .child(bold("G10", 20.))
                            .child(dot(color))
                            .child(label(live.status(m.paused), 12., color))
                            .child(
                                label("읽기 전용", 11., CPU)
                                    .px(px(6.))
                                    .py(px(2.))
                                    .bg(rgb(BLUE_BG))
                                    .rounded(px(4.)),
                            ),
                    )
                    .child(
                        label(
                            live.latest.as_ref().map_or_else(
                                || "Ubuntu · Tailscale HTTPS".to_owned(),
                                |s| {
                                    format!(
                                        "{}  ·  {}",
                                        s.system.operating_system, s.system.hostname
                                    )
                                },
                            ),
                            12.,
                            MUTED,
                        )
                        .truncate(),
                    ),
            )
            .child(
                button("real-ssh", "G10 SSH", true)
                    .on_click(cx.listener(|this, _, w, cx| this.open_ssh(None, w, cx))),
            )
            .child(
                button(
                    "live-pause",
                    if m.paused {
                        "갱신 재개"
                    } else {
                        "일시 정지"
                    },
                    m.paused,
                )
                .border_1()
                .border_color(rgb(LINE))
                .on_click(|_, _, cx| run_command(Command::Pause, cx)),
            )
            .child(
                button(
                    "live-settings",
                    if settings { "개요" } else { "설정" },
                    settings,
                )
                .border_1()
                .border_color(rgb(LINE))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.navigate(
                        if settings {
                            Page::Overview
                        } else {
                            Page::Settings
                        },
                        cx,
                    );
                })),
            )
            .child(
                button("live-demo", "데모 전환", false)
                    .border_1()
                    .border_color(rgb(LINE))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.monitor.update(cx, |m, c| {
                            m.live = None;
                            m.paused = false;
                            c.notify();
                        });
                        this.navigate(Page::Hosts, cx);
                    })),
            );
        let mut body = col()
            .id(if settings {
                "live-preferences"
            } else {
                "live-overview"
            })
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .gap(px(14.))
            .pb(px(8.));
        if settings {
            body = body.child(self.preferences(m, cx)).child(label(
                "G10은 5초 간격으로 조회합니다. 데모로 전환하면 홈서버 조회가 중단됩니다.",
                12.,
                MUTED,
            ));
        } else if let Some(s) = &live.latest {
            let uptime = s
                .system
                .uptime_seconds
                .map(|u| format!("가동 {}일 {}시간", u / 86400, u / 3600 % 24));
            let time = s
                .collected_at
                .to_offset(time::UtcOffset::from_hms(9, 0, 0).unwrap());
            body = body
                .child(
                    row()
                        .gap(px(8.))
                        .flex_shrink_0()
                        .child(icon(TIMER, MUTED, 15.))
                        .child(label(
                            format!(
                                "마지막 측정  {} {:02}:{:02}:{:02}",
                                time.date(),
                                time.hour(),
                                time.minute(),
                                time.second()
                            ),
                            12.,
                            MUTED,
                        ))
                        .child(label("KST", 11., MUTED))
                        .when_some(uptime, |r, u| r.child(label(u, 12., MUTED).ml_auto())),
                )
                .child(live_metrics(live, s, narrow))
                .child(live_storage(s, m.disk_alert))
                .child(live_docker(s, narrow, cx));
        } else {
            body = body.child(
                card()
                    .p(px(28.))
                    .gap(px(12.))
                    .items_center()
                    .child(icon(PULSE, color, 26.))
                    .child(bold(live.status(m.paused), 17.))
                    .child(label(
                        live.error.map_or(
                            if m.paused {
                                "갱신을 재개하면 다시 조회합니다."
                            } else {
                                "G10의 키체인 인증과 첫 측정값을 기다리고 있습니다."
                            },
                            |e| e.message(),
                        ),
                        13.,
                        MUTED,
                    ))
                    .when_some(live.error, |r, e| {
                        if e.retry() {
                            r.child(label("잠시 후 자동으로 다시 연결합니다.", 12., MUTED))
                        } else {
                            r.child(
                                button("live-retry", "다시 연결", true)
                                    .on_click(|_, _, cx| crate::connect_ubuntu(cx)),
                            )
                        }
                    }),
            );
        }
        col()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xf6f8fc))
            .text_size(px(13.))
            .text_color(rgb(INK))
            .p(px(if narrow { 16. } else { 24. }))
            .gap(px(18.))
            .child(header)
            .child(body)
    }
}

fn live_metrics(live: &Live, s: &Snapshot, narrow: bool) -> Div {
    let sys = &s.system;
    let specs = [
        (
            CHIP,
            "CPU",
            "%",
            sys.cpu
                .logical_cores
                .map_or_else(|| "사용률".into(), |v| format!("논리 코어 {v}개")),
            45.,
        ),
        (TEMP, "온도", "°C", "CPU 센서".into(), 22.),
        (MEMORY_ICON, "메모리", "%", sys.memory.size(), 20.),
    ];
    let [rx, tx] = s.traffic();
    row()
        .items_stretch()
        .gap(px(10.))
        .flex_shrink_0()
        .children(
            specs
                .into_iter()
                .enumerate()
                .map(|(i, (path, title, unit, detail, span))| {
                    card()
                        .flex_1()
                        .min_w_0()
                        .p(px(if narrow { 11. } else { 15. }))
                        .gap(px(6.))
                        .child(
                            row()
                                .gap(px(6.))
                                .child(icon(path, CPU, 16.))
                                .child(label(title, 13., MUTED)),
                        )
                        .child(bold(value(s.metrics()[i], unit), 22.))
                        .child(label(detail, 12., MUTED).truncate())
                        .child(crate::tray_panel::sparkline(live.series(i), span, CPU))
                }),
        )
        .child(
            card()
                .flex_1()
                .min_w_0()
                .p(px(if narrow { 11. } else { 15. }))
                .gap(px(9.))
                .justify_between()
                .child(
                    row()
                        .gap(px(6.))
                        .child(icon(TRAFFIC, CPU, 16.))
                        .child(label("네트워크", 13., MUTED)),
                )
                .child(bold(format!("↓  {rx}"), if narrow { 15. } else { 18. }))
                .child(bold(format!("↑  {tx}"), if narrow { 15. } else { 18. })),
        )
}

fn live_storage(s: &Snapshot, limit: u32) -> Div {
    card()
        .p(px(16.))
        .gap(px(12.))
        .child(
            row()
                .gap(px(8.))
                .child(icon(DRIVE, MUTED, 17.))
                .child(bold("저장 공간", 15.)),
        )
        .when(s.disks().is_empty(), |r| {
            r.child(label("디스크 정보 없음", 12., MUTED))
        })
        .children(s.disks().iter().map(|d| {
            let percent = d.usage.usage_percent;
            let color = if percent.is_some_and(|p| p >= limit as f32) {
                ORANGE
            } else {
                CPU
            };
            row()
                .gap(px(12.))
                .child(bold(d.mountpoint.clone(), 13.).w(px(132.)).truncate())
                .child(
                    div()
                        .flex_1()
                        .h(px(5.))
                        .rounded_full()
                        .bg(rgb(LINE))
                        .when_some(percent, |r, n| {
                            r.child(
                                div()
                                    .w(relative(n.clamp(0., 100.) / 100.))
                                    .h_full()
                                    .rounded_full()
                                    .bg(rgb(color)),
                            )
                        }),
                )
                .child(
                    label(value(percent, "%"), 13., color)
                        .text_right()
                        .w(px(55.)),
                )
                .child(label(d.usage.size(), 12., MUTED).text_right().w(px(160.)))
        }))
}

fn live_docker(s: &Snapshot, narrow: bool, cx: &Context<Dashboard>) -> Div {
    let cell = |t: String, w: f32, color| label(t, 12., color).w(px(w)).text_right().truncate();
    card()
        .p(px(16.))
        .gap(px(12.))
        .child(
            row()
                .gap(px(8.))
                .child(icon(BOX, MUTED, 17.))
                .child(bold("Docker", 15.))
                .child(label(s.docker_label(), 12., MUTED).ml_auto()),
        )
        .when(!s.containers().is_empty(), |r| {
            r.child(
                row()
                    .gap(px(10.))
                    .child(label("컨테이너", 12., MUTED).flex_1())
                    .when(!narrow, |r| r.child(label("이미지", 12., MUTED).flex_1()))
                    .child(cell("상태".into(), 88., MUTED))
                    .child(cell("CPU".into(), 76., MUTED))
                    .child(cell("메모리".into(), 99., MUTED))
                    .child(div().w(px(58.))),
            )
        })
        .children(s.containers().iter().enumerate().map(|(i, c)| {
            let name = c.name.clone();
            let running = c.state == "running";
            let ram = c
                .memory_bytes
                .map_or_else(|| "—".into(), |b| format!("{:.1} MiB", b as f64 / 1048576.));
            row()
                .gap(px(10.))
                .pt(px(10.))
                .border_t_1()
                .border_color(rgb(LINE))
                .flex_shrink_0()
                .child(bold(c.name.clone(), 13.).flex_1().min_w_0().truncate())
                .when(!narrow, |r| {
                    r.child(
                        label(c.image.clone(), 12., MUTED)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                })
                .child(cell(
                    c.state_label().into(),
                    88.,
                    if running { GREEN } else { ORANGE },
                ))
                .child(cell(value(c.cpu_percent, "%"), 76., INK))
                .child(cell(ram, 99., INK))
                .child(
                    button(("ssh-row", i), "SSH", true)
                        .w(px(58.))
                        .justify_center()
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.open_ssh(Some(name.clone()), w, cx)
                        })),
                )
        }))
}
