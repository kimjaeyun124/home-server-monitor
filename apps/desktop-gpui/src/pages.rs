use super::*;
use crate::monitor::METRIC_NAMES;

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
                                    format!("Docker {}개", g.containers.len())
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
                            .map(|c| c.name)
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

    pub(super) fn dns_page(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let z = &m.dns;
        group("Cloudflare  /  DNS")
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
        for disk in m.disks() {
            let pct = disk.used * 100 / disk.total;
            if pct >= m.disk_alert {
                alerts = alerts.child(label(
                    format!("{}  ·  {} 사용량 {}%", h.name, disk.mount, pct),
                    13.,
                    ORANGE,
                ));
                count += 1;
            }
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

    pub(super) fn preferences(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let h = m.lab.current();
        col()
            .gap(px(14.))
            .flex_shrink_0()
            .child(
                group("메뉴 막대")
                    .child(label(
                        "상단에 표시할 항목을 선택하세요. 모든 항목을 끄면 데모 표시만 남습니다.",
                        12.,
                        MUTED,
                    ))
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
                    .child(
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
                    ),
            )
            .child(
                group("알림과 관리")
                    .child(
                        line()
                            .child(pair("디스크 사용량 경고", "활동 화면에 표시할 임계값"))
                            .children([(75, "75%"), (85, "85%"), (95, "95%")].map(|(n, t)| {
                                button(t, t, m.disk_alert == n).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.monitor.update(cx, |m, c| {
                                            m.disk_alert = n;
                                            c.notify();
                                        })
                                    },
                                ))
                            })),
                    )
                    .when(h.docker, |v| {
                        v.child(
                            line()
                                .child(pair(
                                    "Docker 정리 허용",
                                    format!("{} · 정지된 컨테이너 및 미사용 이미지·볼륨", h.name),
                                ))
                                .child(
                                    button(
                                        "cleanup-toggle",
                                        if h.cleanup { "허용됨" } else { "꺼짐" },
                                        h.cleanup,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.clean_selection.clear();
                                            this.monitor.update(cx, |m, c| {
                                                let h = m.lab.current_mut();
                                                h.cleanup = !h.cleanup;
                                                c.notify();
                                            });
                                        },
                                    )),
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
    }
}
