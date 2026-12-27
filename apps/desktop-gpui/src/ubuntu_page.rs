//! 실측 화면에서는 Lab의 관리 동작과 데모 수치를 렌더링하지 않는다.
use super::*;
use crate::ubuntu::{Live, Snapshot, clock, value};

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
                        .min_w_0()
                        .truncate(),
                )
                .child(
                    button("ubuntu-ssh", "G10 SSH", false)
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(cx.listener(|this, _, w, cx| this.open_ssh(None, w, cx))),
                )
                .child(
                    button("ubuntu-connect", "G10 연결", true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.navigate(Page::Hosts, cx);
                            crate::connect_ubuntu(cx);
                        },
                    )),
                ),
        )
        .child(label(
            "이 Mac의 키체인으로 연결합니다. Docker 제어는 서버에서 허용한 경우에만 가능합니다.",
            12.,
            MUTED,
        ))
    }

    pub(super) fn live_navigate(&mut self, page: Page, w: &mut Window, cx: &mut Context<Self>) {
        if page == Page::Terminal {
            self.live_ssh(None, w, cx);
            return;
        }
        self.navigate(page, cx);
        if page == Page::Chat {
            self.focus_chat(w, cx);
        } else {
            w.focus(&self.focus, cx);
        }
    }

    pub(super) fn live_dashboard(
        &self,
        m: &Monitor,
        live: &Live,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let compact = window.viewport_size().width < px(970.);
        let narrow = window.viewport_size().width < px(if compact { 850. } else { 1047. });
        let terminal = self.page == Page::Terminal;
        let colors = terminal_theme::colors(window, cx);
        let mut content = col()
            .flex_1()
            .min_w_0()
            .h_full()
            .when(!terminal, |r| r.p(px(18.)).gap(px(12.)));
        if compact {
            content = content.child(
                self.navigation(true, colors, cx)
                    .when(terminal, |v| v.p(px(8.)).bg(rgb(colors.bar))),
            );
        }
        if terminal {
            if let Some(space) = &self.ssh {
                content = content.child(div().flex_1().min_h_0().child(space.clone()));
            }
        } else if self.page == Page::Dns {
            content = content.child(bold("도메인 · DNS", 21.)).child(
                col()
                    .id("live-dns")
                    .track_scroll(&self.cloud.scroll)
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .pb(px(8.))
                    .child(self.dns_page(m, cx)),
            );
        } else if self.page == Page::Chat {
            content = content
                .child(
                    row()
                        .gap(px(10.))
                        .child(bold("AI", 21.))
                        .child(self.codex_button(cx))
                        .when(self.chat.connection().is_some(), |r| {
                            r.child(label(
                                "추가한 봇의 대화는 이 창에서만 유지됩니다.",
                                12.,
                                MUTED,
                            ))
                            .child(self.add_ai_button(cx).ml_auto())
                        }),
                )
                .child(self.chat_panel(cx));
        } else {
            let title = match self.page {
                Page::Hosts => "서버",
                Page::Docker => "Docker",
                Page::Storage => "저장 공간",
                Page::Settings => "설정",
                Page::Activity => "활동",
                Page::Deployments => "배포 관리",
                _ => "개요",
            };
            let state = live.status(m.paused);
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
                .child(bold(title, 21.))
                .child(label("G10", 13., MUTED))
                .child(dot(color))
                .child(label(state, 12., color))
                .child(
                    row()
                        .gap(px(6.))
                        .ml_auto()
                        .child(icon(TIMER, MUTED, 14.))
                        .child(label(
                            if m.paused {
                                "일시 정지됨".to_owned()
                            } else if let Some(s) = &live.latest {
                                format!("{} 갱신", clock(s.collected_at))
                            } else {
                                "5초마다 갱신".to_owned()
                            },
                            12.,
                            MUTED,
                        )),
                )
                .when(self.page == Page::Overview && live.latest.is_some(), |r| {
                    r.child(self.analysis_button(cx))
                })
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
                    button("live-terminal", "터미널", false)
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(cx.listener(|this, _, w, cx| this.live_ssh(None, w, cx))),
                );
            content = content.child(header);
            let mut body = col()
                .id(("live-body", self.page as usize))
                .overflow_y_scroll()
                .when(self.page == Page::Deployments, |v| {
                    v.track_scroll(&self.projects.scroll)
                })
                .when(self.page == Page::Storage, |v| {
                    v.track_scroll(&self.files.scroll)
                })
                .when(self.page == Page::Settings, |v| {
                    v.track_scroll(&self.settings_scroll)
                })
                .min_h_0()
                .flex_1()
                .gap(px(14.))
                .pb(px(8.));
            if self.page == Page::Hosts {
                body = body
                    .child(self.pve_entry(cx))
                    .child(self.live_hosts(live, m.paused, cx));
            }
            if self.page == Page::Settings {
                body = body.child(self.preferences(m, cx)).child(label(
                    "G10은 5초마다 갱신합니다. 일시 정지는 SSH 세션에 영향을 주지 않습니다.",
                    12.,
                    MUTED,
                ));
            } else if self.page == Page::Activity {
                body = body.child(
                    card()
                        .p(px(17.))
                        .gap(px(12.))
                        .child(bold("G10 활동", 15.))
                        .child(label(
                            "앱을 실행한 동안 확인한 연결과 컨테이너 상태 변경",
                            12.,
                            MUTED,
                        ))
                        .when(live.events.is_empty(), |r| {
                            r.child(label("아직 기록된 활동이 없습니다.", 13., MUTED))
                        })
                        .children(live.events.iter().map(|(time, text)| {
                            row()
                                .gap(px(12.))
                                .pt(px(10.))
                                .border_t_1()
                                .border_color(rgb(LINE))
                                .child(label(clock(*time), 12., MUTED))
                                .child(label(text.clone(), 13., INK).flex_1().min_w_0().truncate())
                        })),
                );
            } else if let Some(s) = &live.latest {
                body = match self.page {
                    Page::Docker => body.child(self.live_docker(s, narrow, cx)),
                    Page::Deployments => body.child(self.live_projects(Some(s), window, cx)),
                    Page::Storage => body
                        .child(live_storage(s, m.disk_alert))
                        .child(self.storage_files(cx)),
                    Page::Hosts => body,
                    _ => body
                        .child(live_metrics(live, s, narrow))
                        .child(live_storage(s, m.disk_alert))
                        .child(self.live_docker(s, narrow, cx)),
                };
            } else {
                body = body.child(
                    card()
                        .p(px(26.))
                        .gap(px(10.))
                        .items_center()
                        .child(icon(PULSE, color, 24.))
                        .child(bold(state, 17.))
                        .child(label(
                            match live.error {
                                None if m.paused => "갱신을 재개하면 다시 조회합니다.",
                                None => live
                                    .tailscale_hint
                                    .unwrap_or("G10에서 첫 측정값을 기다리고 있습니다."),
                                Some(e @ crate::ubuntu::Failure::Offline) => {
                                    live.tailscale_hint.unwrap_or(e.message())
                                }
                                Some(e) => e.message(),
                            },
                            13.,
                            MUTED,
                        ))
                        .when_some(live.error, |r, e| {
                            let r = if let crate::ubuntu::Failure::UnexpectedStatus(code) = e {
                                r.child(label(format!("HTTP {code}"), 12., MUTED))
                            } else {
                                r
                            };
                            if m.paused {
                                r.child(label("갱신을 재개하세요.", 12., MUTED))
                            } else if e.retry() {
                                r.child(label("잠시 후 자동으로 다시 연결합니다.", 12., MUTED))
                            } else if live.can_reconnect()
                                && cx.global::<crate::Session>().ubuntu.is_some()
                            {
                                r.child(
                                    button("live-retry", "다시 연결", true)
                                        .on_click(|_, _, cx| crate::connect_ubuntu(cx)),
                                )
                            } else {
                                r
                            }
                        }),
                );
            }
            content = content.child(body);
        }
        row()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(if terminal { colors.surface } else { 0xfafbfd }))
            .text_size(px(13.))
            .text_color(rgb(INK))
            .when(!terminal, |r| r.on_key_down(cx.listener(Self::handle_key)))
            .when(!compact, |r| r.child(self.sidebar(colors, cx)))
            .child(content)
            .when_some(self.live_selected.as_ref(), |r, id| {
                r.child(self.live_drawer(id, live, cx))
            })
            .when_some(self.form.as_ref(), |r, d| r.child(self.dialog(d, cx)))
    }

    fn live_hosts(&self, live: &Live, paused: bool, cx: &Context<Self>) -> Div {
        let origin = cx
            .global::<crate::Session>()
            .ubuntu
            .as_ref()
            .map_or("등록 정보 확인 필요", |p| p.origin.as_str());
        let status = live.status(paused);
        let color = if paused || live.error.is_some() {
            ORANGE
        } else if live.latest.is_some() {
            GREEN
        } else {
            CPU
        };
        let info = live
            .latest
            .as_ref()
            .map(|s| format!("{}  ·  {}", s.system.operating_system, s.system.hostname))
            .unwrap_or_else(|| "Ubuntu Server".to_owned());
        col()
            .gap(px(14.))
            .flex_shrink_0()
            .child(
                card()
                    .p(px(16.))
                    .gap(px(10.))
                    .child(bold("Ubuntu · 실시간 조회", 15.))
                    .child(
                        row()
                            .gap(px(9.))
                            .child(dot(color))
                            .child(bold("G10", 14.))
                            .child(
                                label(origin.to_owned(), 12., MUTED)
                                    .flex_1()
                                    .min_w_0()
                                    .truncate(),
                            )
                            .child(button("g10-overview", "개요", true).on_click(cx.listener(
                                |this, _, w, cx| this.live_navigate(Page::Overview, w, cx),
                            ))),
                    )
                    .child(label(
                        if let Some(s) = &live.latest {
                            let uptime = s.system.uptime_seconds.map_or(String::new(), |t| {
                                format!("  ·  가동 {}일 {}시간", t / 86400, t % 86400 / 3600)
                            });
                            format!(
                                "마지막 측정  {} KST{}  ·  {}",
                                clock(s.collected_at),
                                uptime,
                                s.docker_label()
                            )
                        } else {
                            status.to_string()
                        },
                        12.,
                        MUTED,
                    )),
            )
            .child(
                card()
                    .p(px(16.))
                    .gap(px(14.))
                    .child(bold("서버 관리", 15.))
                    .child(
                        row()
                            .gap(px(10.))
                            .border_t_1()
                            .border_color(rgb(LINE))
                            .pt(px(14.))
                            .child(dot(color))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(bold("G10", 14.))
                                    .child(label(info, 12., MUTED).truncate()),
                            )
                            .child(label(status, 12., color))
                            .child(
                                button("g10-docker", "Docker", false)
                                    .border_1()
                                    .border_color(rgb(LINE))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.live_navigate(Page::Docker, w, cx)
                                    })),
                            )
                            .child(
                                button("g10-shell", "SSH 터미널", true).on_click(cx.listener(
                                    |this, _, w, cx| {
                                        this.live_ssh(Some(crate::ssh::Target::Host), w, cx)
                                    },
                                )),
                            ),
                    ),
            )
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
