use super::*;
use crate::monitor::{METRIC_NAMES, Reading};

fn group(title: &str) -> Div {
    card()
        .p(px(16.))
        .gap(px(10.))
        .child(bold(title.to_string(), 15.))
}
fn line() -> Div {
    row()
        .w_full()
        .border_t_1()
        .border_color(rgb(LINE))
        .pt(px(10.))
        .gap(px(7.))
        .flex_shrink_0()
}
fn pair(title: impl Into<SharedString>, caption: impl Into<SharedString>) -> Div {
    col()
        .gap(px(3.))
        .min_w_0()
        .flex_1()
        .child(bold(title, 13.).truncate())
        .child(label(caption, 12., MUTED).truncate())
}

impl Dashboard {
    pub(super) fn hosts(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        group("서버 관리")
            .child(
                row()
                    .child(label(
                        "로컬 데모 · 실제 네트워크와 연결되지 않습니다.",
                        12.,
                        MUTED,
                    ))
                    .child(
                        self.act("add-host", "＋ 서버 추가", Action::Host(None), cx)
                            .ml_auto(),
                    ),
            )
            .children(m.lab.hosts.iter().filter(|h| h.parent.is_none()).map(|h| {
                let id = h.id;
                line()
                    .child(dot(if m.lab.active == id { GREEN } else { MUTED }))
                    .child(pair(
                        h.name.clone(),
                        format!("{}  ·  {}  ·  {}", h.kind, h.connection, h.address),
                    ))
                    .when(id == m.lab.active, |r| {
                        r.child(label("현재 서버", 12., GREEN))
                    })
                    .when(id != m.lab.active, |r| {
                        r.child(self.act(
                            ("pick", id as usize),
                            "전환",
                            Action::Open(
                                id,
                                if h.kind == PVE {
                                    Page::Proxmox
                                } else {
                                    Page::Overview
                                },
                            ),
                            cx,
                        ))
                    })
                    .child(self.act(("edit", id as usize), "편집", Action::Host(Some(id)), cx))
                    .when(id != 1 && id != m.lab.active, |r| {
                        r.child(self.act(
                            ("remove", id as usize),
                            "삭제",
                            Action::Power(id, Operation::Delete),
                            cx,
                        ))
                    })
            }))
    }

    pub(super) fn proxmox(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let lab = &m.lab;
        let Some(node) = lab
            .hosts
            .iter()
            .find(|h| h.id == self.node && h.kind == PVE)
            .or_else(|| lab.hosts.iter().find(|h| h.kind == PVE))
        else {
            return group("Proxmox 노드를 추가하세요.");
        };
        let id = node.id;
        let guests: Vec<_> = lab.hosts.iter().filter(|h| h.parent == Some(id)).collect();
        let selected = guests
            .iter()
            .copied()
            .find(|h| Some(h.id) == self.guest)
            .or_else(|| guests.first().copied());
        let nodes = row()
            .flex_wrap()
            .gap(px(6.))
            .children(lab.hosts.iter().filter(|h| h.kind == PVE).map(|n| {
                let key = n.id;
                button(("node", key as usize), "", id == key)
                    .child(bold(n.name.clone(), 13.).max_w(px(150.)).truncate())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.node = key;
                        this.guest = None;
                        this.notice.clear();
                        cx.notify();
                    }))
            }))
            .child(
                self.act("create-guest", "＋ VM · LXC", Action::Guest(id, None), cx)
                    .ml_auto(),
            );
        let mut page = col()
            .gap(px(14.))
            .flex_shrink_0()
            .child(
                group("데이터센터  /  home-cluster").child(nodes).child(
                    line()
                        .child(pair(
                            format!(
                                "{}  ·  {}코어 / {} GiB  ·  게스트 {}대",
                                node.name,
                                node.cores,
                                node.ram,
                                guests.len()
                            ),
                            format!(
                                "{}  ·  {}  ·  방화벽 {}  ·  {}  {} / {} GB",
                                node.bridge,
                                node.address,
                                if node.firewall { node.policy } else { "꺼짐" },
                                node.storage,
                                node.used,
                                node.capacity
                            ),
                        ))
                        .child(self.act("node-config", "노드 설정", Action::Node(id), cx))
                        .child(self.act(
                            "node-monitor",
                            "모니터링",
                            Action::Open(id, Page::Overview),
                            cx,
                        )),
                ),
            )
            .child(
                group("가상 머신 및 컨테이너")
                    .when(guests.is_empty(), |r| {
                        r.child(label(
                            "이 노드에 게스트가 없습니다. VM · LXC를 추가하세요.",
                            13.,
                            MUTED,
                        ))
                    })
                    .children(guests.iter().map(|g| {
                        let key = g.id;
                        row()
                            .id(("guest", key as usize))
                            .rounded(px(8.))
                            .px(px(10.))
                            .py(px(8.))
                            .cursor_pointer()
                            .gap(px(9.))
                            .when(selected.is_some_and(|x| x.id == key), |r| {
                                r.bg(rgb(BLUE_BG))
                            })
                            .hover(|s| s.bg(rgb(0xeff4ff)))
                            .child(icon(
                                if g.kind == "VM" {
                                    "M3 4h18v12H3z M12 16v4 M7 20h10"
                                } else {
                                    BOX
                                },
                                CPU,
                                17.,
                            ))
                            .child(pair(
                                format!("{} {}   {}", g.kind, key, g.name),
                                format!("{}코어 · {} GiB", g.cores, g.ram),
                            ))
                            .child(label(
                                if g.docker {
                                    format!(
                                        "Docker {}개  ·  배포 {}개",
                                        g.containers.len(),
                                        g.containers
                                            .iter()
                                            .filter(|c| c.deployment.is_some())
                                            .count()
                                    )
                                } else {
                                    "Docker 미설치".into()
                                },
                                12.,
                                MUTED,
                            ))
                            .child(dot(if g.running { GREEN } else { MUTED }))
                            .child(label(if g.running { "실행 중" } else { "정지" }, 12., INK))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.guest = Some(key);
                                this.notice.clear();
                                cx.notify();
                            }))
                    })),
            );
        if let Some(g) = selected {
            let key = g.id;
            let current = lab.active == key;
            let head = row()
                .gap(px(6.))
                .flex_wrap()
                .when(g.running, |r| {
                    r.child(self.act(
                        "guest-monitor",
                        "개요",
                        Action::Open(key, Page::Overview),
                        cx,
                    ))
                    .child(self.act("guest-ssh", "콘솔", Action::Open(key, Page::Terminal), cx))
                    .when(g.docker, |r| {
                        r.child(self.act(
                            "guest-docker",
                            "Docker",
                            Action::Open(key, Page::Docker),
                            cx,
                        ))
                        .child(
                            self.act(
                                "guest-deploy",
                                "배포 관리",
                                Action::Open(key, Page::Deployments),
                                cx,
                            )
                            .bg(rgb(BLUE_BG))
                            .border_color(rgb(0xcad9ff)),
                        )
                    })
                })
                .when(!g.running, |r| {
                    r.child(self.act("config", "자원 편집", Action::Guest(id, Some(key)), cx))
                })
                .when(current, |r| {
                    r.child(self.act(
                        "return-node",
                        "노드로 전환",
                        Action::Open(id, Page::Proxmox),
                        cx,
                    ))
                })
                .when(!current, |r| {
                    r.children(
                        [
                            Operation::Start,
                            Operation::Stop,
                            Operation::Restart,
                            Operation::Delete,
                        ]
                        .into_iter()
                        .filter(|op| {
                            op.available(if g.running {
                                Status::Running
                            } else {
                                Status::Stopped
                            })
                        })
                        .map(|op| self.act(op.title(), op.title(), Action::Power(key, op), cx)),
                    )
                })
                .child(self.act("snapshot", "스냅샷", Action::Copy(key, false), cx))
                .child(self.act("backup", "백업", Action::Copy(key, true), cx));
            let mut detail = group(&format!("{} {}  /  {}", g.kind, key, g.name)).child(head);
            if current {
                detail = detail.child(label(
                    "현재 모니터링 중입니다. 중지·재시작은 노드로 전환한 뒤 가능합니다.",
                    12.,
                    MUTED,
                ));
            }
            if g.docker {
                detail = detail.child(
                    line().child(pair(
                        format!(
                            "Docker  ·  {}개 실행 중",
                            if g.running { g.running_count() } else { 0 }
                        ),
                        g.containers
                            .iter()
                            .map(|c| c.name.as_ref())
                            .collect::<Vec<_>>()
                            .join("  ·  "),
                    )),
                );
            }
            detail = detail.children(lab.copies.iter().rev().filter(|p| p.source == key).map(
                |p| {
                    line()
                        .child(pair(
                            format!(
                                "{}  ·  {}",
                                if p.backup { "백업" } else { "스냅샷" },
                                p.label
                            ),
                            format!("{}코어 · {} GiB", p.state.cores, p.state.ram),
                        ))
                        .child(self.act(
                            ("restore", p.id as usize),
                            if p.backup {
                                "새 게스트로 복원"
                            } else {
                                "되돌리기"
                            },
                            Action::Restore(p.id),
                            cx,
                        ))
                        .child(self.act(
                            ("forget", p.id as usize),
                            "삭제",
                            Action::Forget(p.id),
                            cx,
                        ))
                },
            ));
            page = page.child(detail);
        }
        page
    }

    pub(super) fn demo_dns_page(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let z = &m.dns;
        group("로컬 데모 · Cloudflare")
            .child(
                row()
                    .gap(px(8.))
                    .child(pair(
                        "example.test",
                        if z.connected {
                            "모의 영역 연결됨"
                        } else {
                            "로그인 없이 DNS 레코드 관리를 연습하세요."
                        },
                    ))
                    .when(z.connected, |r| {
                        r.child(self.act("add-dns", "＋ 레코드", Action::Record(None), cx))
                    })
                    .child(self.act(
                        "zone",
                        if z.connected {
                            "연결 해제"
                        } else {
                            "데모 연결"
                        },
                        Action::Zone,
                        cx,
                    )),
            )
            .when(z.connected, |r| {
                r.children(z.records.iter().enumerate().map(|(i, a)| {
                    line()
                        .child(label(a.kind, 12., CPU).w(px(52.)))
                        .child(pair(a.name.clone(), a.value.clone()))
                        .child(label(
                            if a.proxy {
                                "프록시 · 자동".into()
                            } else {
                                format!("DNS · {}초", a.ttl)
                            },
                            12.,
                            MUTED,
                        ))
                        .child(self.act(("record", i), "편집", Action::Record(Some(i)), cx))
                        .child(self.act(("delete-dns", i), "삭제", Action::RemoveRecord(i), cx))
                }))
            })
    }

    pub(super) fn cleanup_page(&self, h: &Host, cx: &Context<Self>) -> Div {
        let mut view = group("Docker 정리");
        if !h.cleanup {
            return view.child(
                row()
                    .child(label(
                        "현재 대상에서 정리 기능이 꺼져 있습니다.",
                        13.,
                        MUTED,
                    ))
                    .child(
                        button("allow-cleanup", "설정 열기", true)
                            .ml_auto()
                            .on_click(cx.listener(|this, _, _, cx| this.settings(cx))),
                    ),
            );
        }
        let mut total = 0;
        for (i, &(kind, name, gb)) in h.unused.iter().enumerate() {
            let on = self.clean_selection.contains(&name);
            if on {
                total += gb;
            }
            view = view.child(
                line()
                    .child(pair(name, format!("사용하지 않는 {kind} · {gb} GB")))
                    .child(
                        button(("unused", i), if on { "선택됨" } else { "선택" }, on).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if on {
                                    this.clean_selection.retain(|v| *v != name);
                                } else {
                                    this.clean_selection.push(name);
                                }
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        view.child(
            line()
                .child(label(
                    if h.unused.is_empty() {
                        "정리할 항목이 없습니다.".into()
                    } else {
                        format!("선택한 항목 · {total} GB")
                    },
                    13.,
                    MUTED,
                ))
                .when(total > 0, |r| {
                    r.child(
                        self.act("clean", "선택 항목 삭제", Action::Clean, cx)
                            .ml_auto(),
                    )
                }),
        )
    }
    pub(super) fn activity(&self, m: &Monitor) -> Div {
        let h = m.lab.current();
        let mut alerts = group("확인 필요");
        let mut count = 0;
        for reading in m.readings().into_iter().filter(Reading::high) {
            alerts = alerts.child(label(
                format!("{}  ·  {}", h.name, reading.detail()),
                13.,
                ORANGE,
            ));
            count += 1;
        }
        if h.docker {
            for c in h.containers.iter().filter(|c| c.status != Status::Running) {
                alerts = alerts.child(label(
                    format!("{}  ·  {}  ·  {}", h.name, c.name, c.status.label()),
                    13.,
                    ORANGE,
                ));
                count += 1;
            }
        }
        if count == 0 {
            alerts = alerts.child(label("현재 대상에 알림이 없습니다.", 13., GREEN));
        }
        col().gap(px(14.)).flex_shrink_0().child(alerts).child(
            group("최근 작업  /  모든 서버").children(m.lab.events.iter().enumerate().map(
                |(i, event)| {
                    line()
                        .child(label(format!("{:02}", i + 1), 12., MUTED))
                        .child(bold(event.target.clone(), 13.).max_w(px(180.)).truncate())
                        .child(label(event.detail.clone(), 13., MUTED).truncate())
                        .child(label(event.age(), 12., MUTED).ml_auto().flex_shrink_0())
                },
            )),
        )
    }

    fn resource_alerts(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let [temperature, cpu, memory, system, data] = m.readings();
        let rule =
            |name: &'static str,
             glyph: &str,
             reading: Reading,
             presets: [u32; 3],
             field: fn(&mut Monitor) -> &mut u32| {
                let unit = reading.unit;
                let limit = reading.limit;
                let source = if name == reading.name {
                    "현재"
                } else {
                    reading.name
                };
                let max = if unit == "°C" { 120 } else { 100 };
                let choose = |n: u32| {
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.monitor.update(cx, |m, c| {
                            *field(m) = n.clamp(1, max);
                            c.notify();
                        });
                    })
                };
                let step = |id, title, n| {
                    button((name, id), title, false)
                        .role(gpui::Role::Button)
                        .aria_label(format!("{name} 기준 {title}1{unit}"))
                        .justify_center()
                        .w(px(32.))
                        .on_click(choose(n))
                };
                line()
                    .child(icon(glyph, MUTED, 17.))
                    .child(bold(name, 13.).w(px(92.)))
                    .child(label(
                        format!("{source} {:.1}{unit}", reading.value),
                        12.,
                        if reading.high() { ORANGE } else { MUTED },
                    ))
                    .child(row().ml_auto().gap(px(4.)).children(
                        presets.into_iter().enumerate().map(|(i, n)| {
                            let active = n == limit;
                            button((name, i), "", active)
                                .role(gpui::Role::Button)
                                .aria_label(format!("{name} 기준 {n}{unit}"))
                                .w(px(54.))
                                .justify_center()
                                .gap_0()
                                .child(label(
                                    format!("{n}{unit}"),
                                    12.,
                                    if active { CPU } else { MUTED },
                                ))
                                .on_click(choose(n))
                        }),
                    ))
                    .child(
                        row()
                            .ml(px(5.))
                            .border_1()
                            .border_color(rgb(LINE))
                            .rounded(px(8.))
                            .child(step(3usize, "−", limit - 1))
                            .child(bold(format!("{limit}{unit}"), 13.).w(px(50.)).text_center())
                            .child(step(4usize, "+", limit + 1)),
                    )
            };
        let status = if m.paused {
            "갱신이 일시 정지되어 자동 알림도 멈췄습니다."
        } else {
            "선택한 서버의 수치가 기준 이상이 되면 한 번 알립니다."
        };
        let test = button("alert-test", "테스트 알림", false)
            .border_1()
            .border_color(rgb(LINE))
            .on_click(cx.listener(|this, _, _, cx| {
                crate::notify_resources(
                    cx,
                    this.monitor.read(cx),
                    "자원 경고가 이 Mac에 표시됩니다.".into(),
                    true,
                );
                this.notice = concat!(
                    "테스트 알림을 요청했습니다. 보이지 않으면 시스템 설정 → 알림에서 ",
                    "Home Server Preview를 허용하세요."
                )
                .into();
                cx.notify();
            }));
        let enabled = m.alerts_enabled;
        let toggle = button(
            "alerts-enabled",
            if enabled { "켜짐" } else { "꺼짐" },
            false,
        )
        .role(gpui::Role::Button)
        .aria_label(if enabled {
            "Mac 알림 끄기"
        } else {
            "Mac 알림 켜기"
        })
        .px(px(6.))
        .gap(px(8.))
        .child(
            row()
                .w(px(34.))
                .h(px(20.))
                .px(px(2.))
                .bg(rgb(if enabled { CPU } else { 0xb1bac8 }))
                .rounded_full()
                .when(enabled, |r| r.justify_end())
                .child(div().size(px(16.)).rounded_full().bg(rgb(0xffffff))),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.monitor.update(cx, |m, c| {
                m.toggle_alerts();
                c.notify();
            });
        }));
        let disk = if system.value > data.value {
            system
        } else {
            data
        };
        group("자원 알림")
            .child(
                row()
                    .gap(px(8.))
                    .child(pair("Mac 알림", status))
                    .child(test)
                    .child(toggle),
            )
            .child(rule("CPU 온도", TEMP, temperature, [60, 75, 80], |m| {
                &mut m.temperature_alert
            }))
            .child(rule("CPU 사용률", CHIP, cpu, [50, 75, 90], |m| {
                &mut m.cpu_alert
            }))
            .child(rule("메모리", MEMORY_ICON, memory, [60, 80, 90], |m| {
                &mut m.memory_alert
            }))
            .child(rule("디스크", DRIVE, disk, [75, 85, 95], |m| {
                &mut m.disk_alert
            }))
    }

    fn node_bar_preferences(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        use crate::monitor::{NODE_INDICATORS, NodeBar};
        let bar = m.node_bar;
        let preview = crate::tray::node_title(m);
        let mut items = row().gap(px(6.)).flex_wrap();
        for (i, title) in NODE_INDICATORS.into_iter().enumerate() {
            items = items.child(
                button(("node-indicator", i), title, bar.visible[i])
                    .border_1()
                    .border_color(rgb(if bar.visible[i] { CPU } else { LINE }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.monitor.update(cx, |m, cx| {
                            m.node_bar.visible[i] = !m.node_bar.visible[i];
                            cx.notify();
                        });
                    })),
            );
        }
        group("메뉴 막대")
            .child(
                row()
                    .gap(px(10.))
                    .child(label("미리보기", 12., MUTED).flex_shrink_0())
                    .child(row().gap(px(6.)).flex_1().min_w_0().flex_wrap().children(
                        preview.split(" · ").enumerate().map(|(i, value)| {
                            bold(
                                if i == 0 {
                                    value.to_string()
                                } else {
                                    format!("·  {value}")
                                },
                                13.,
                            )
                            .min_w_0()
                            .truncate()
                        }),
                    ))
                    .rounded(px(8.))
                    .bg(rgb(BLUE_BG))
                    .px(px(12.))
                    .py(px(10.)),
            )
            .child(items)
            .child(label(
                if bar.visible.iter().any(|v| *v) {
                    "수신·송신은 본체의 네트워크 속도, 게스트는 실행 중인 수와 전체 수입니다."
                } else {
                    "정상 연결 시 서버 이름만 표시합니다. 수치를 보려면 원하는 항목을 선택하세요."
                },
                12.,
                MUTED,
            ))
            .child(
                line()
                    .child(
                        button("node-names", "항목 이름 표시", bar.show_names)
                            .border_1()
                            .border_color(rgb(LINE))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.monitor.update(cx, |m, cx| {
                                    m.node_bar.show_names = !m.node_bar.show_names;
                                    cx.notify();
                                })
                            })),
                    )
                    .when(
                        crate::tray::short_node_name(m.pve.name()) != m.pve.name(),
                        |v| {
                            v.child(
                                button("node-short", "짧은 서버 이름", bar.short_host)
                                    .border_1()
                                    .border_color(rgb(LINE))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.monitor.update(cx, |m, cx| {
                                            m.node_bar.short_host = !m.node_bar.short_host;
                                            cx.notify();
                                        })
                                    })),
                            )
                        },
                    )
                    .child(
                        button("node-reset", "기본값 복원", false)
                            .ml_auto()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.monitor.update(cx, |m, cx| {
                                    m.node_bar = NodeBar::default();
                                    cx.notify();
                                })
                            })),
                    ),
            )
            .child(label(
                "이 앱을 종료할 때까지 Proxmox에만 적용됩니다. 일시 정지나 연결 오류는 표시됩니다.",
                12.,
                MUTED,
            ))
    }

    pub(super) fn preferences(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        use crate::terminal_theme::Theme;
        let theme = cx.global::<crate::Session>().terminal_theme;
        let terminal = group("터미널").child(
            row()
                .gap(px(6.))
                .child(pair(
                    "화면 모드",
                    "셸과 로그에 적용되며 앱을 종료하면 초기화됩니다.",
                ))
                .children(
                    [
                        (Theme::Light, "라이트"),
                        (Theme::Dark, "다크"),
                        (Theme::System, "시스템"),
                    ]
                    .map(|(choice, title)| {
                        button(title, title, theme == choice)
                            .border_1()
                            .border_color(rgb(LINE))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.global_mut::<crate::Session>().terminal_theme = choice;
                                cx.notify();
                            }))
                    }),
                ),
        );
        if m.pve.active {
            return col()
                .gap(px(12.))
                .flex_shrink_0()
                .child(terminal)
                .child(self.terminal_shortcuts(cx))
                .child(self.node_bar_preferences(m, cx));
        }
        let h = m.lab.current();
        col()
            .gap(px(14.))
            .flex_shrink_0()
            .when(m.live.is_none(), |v| v.child(self.resource_alerts(m, cx)))
            .when(m.live.is_some(), |v| v.child(self.connection_card(m, cx)))
            .child(terminal)
            .child(self.terminal_shortcuts(cx))
            .child(
                group("메뉴 막대")
                    .child(label("상단에 표시할 항목을 선택하세요.", 12., MUTED))
                    .child(row().gap(px(5.)).flex_wrap().children(
                        METRIC_NAMES.into_iter().enumerate().map(|(i, t)| {
                            button(("indicator", i), t, m.indicators[i])
                                .border_1()
                                .border_color(rgb(LINE))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.monitor.update(cx, |m, c| {
                                        m.indicators[i] = !m.indicators[i];
                                        c.notify();
                                    });
                                }))
                        }),
                    ))
                    .child(
                        line()
                            .child(pair(
                                "측정 항목 이름",
                                "사용률 앞에 CPU, 메모리 등의 이름을 표시합니다.",
                            ))
                            .child(
                                button(
                                    "names",
                                    if m.show_names { "켜짐" } else { "꺼짐" },
                                    m.show_names,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.monitor.update(cx, |m, c| {
                                            m.show_names = !m.show_names;
                                            c.notify();
                                        })
                                    },
                                )),
                            ),
                    )
                    .when(m.live.is_none(), |v| {
                        v.child(
                            line()
                                .child(pair(
                                    "메뉴 막대 갱신",
                                    "대시보드와 패널은 1초 간격을 유지합니다.",
                                ))
                                .children([(1, "1초"), (5, "5초"), (10, "10초")].map(|(n, t)| {
                                    button(t, t, m.interval == n).on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.monitor.update(cx, |m, c| {
                                                m.interval = n;
                                                c.notify();
                                            })
                                        },
                                    ))
                                })),
                        )
                    }),
            )
            .when(m.live.is_none(), |v| {
                v.child(
                    group("관리")
                        .when(h.docker, |v| {
                            v.child(
                                line()
                                    .child(pair(
                                        "Docker 정리 허용",
                                        format!(
                                            "{} · 정지된 컨테이너 및 미사용 이미지·볼륨",
                                            h.name
                                        ),
                                    ))
                                    .child(
                                        button(
                                            "cleanup-toggle",
                                            if h.cleanup { "허용됨" } else { "꺼짐" },
                                            h.cleanup,
                                        )
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.clean_selection.clear();
                                                this.monitor.update(cx, |m, c| {
                                                    let h = m.lab.current_mut();
                                                    h.cleanup = !h.cleanup;
                                                    c.notify();
                                                });
                                            }),
                                        ),
                                    ),
                            )
                        })
                        .child(
                            line()
                                .child(pair(
                                    "데모 초기화",
                                    "서버 및 설정 변경은 앱을 종료하면 초기화됩니다.",
                                ))
                                .child(self.act("reset", "초기화", Action::Reset, cx)),
                        ),
                )
            })
    }
}
