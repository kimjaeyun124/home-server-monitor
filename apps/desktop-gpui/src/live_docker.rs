//! 실측 목록과 상세 패널은 전체 컨테이너 ID를 기준으로 같은 대상을 가리킨다.
use super::*;
use crate::{
    ssh::{self, Target},
    ubuntu::{Container, ControlRequest, DockerAction, Live, Snapshot, value},
};
use std::collections::BTreeMap;

fn memory(c: &Container) -> String {
    c.memory_bytes
        .map_or_else(|| "—".into(), |n| format!("{:.1} MiB", n as f64 / 1048576.))
}

fn state(c: &Container) -> Div {
    let color = match c.state.as_str() {
        "running" if c.health.as_deref() != Some("unhealthy") => GREEN,
        "running" | "restarting" | "dead" => ORANGE,
        _ => MUTED,
    };
    row()
        .w(px(86.))
        .gap(px(6.))
        .child(dot(color))
        .child(label(c.state_label().to_owned(), 12., color).truncate())
}

impl Dashboard {
    fn container_link(&self, c: &Container, cx: &Context<Self>) -> Stateful<Div> {
        let id = c.id.clone();
        row()
            .id(SharedString::from(format!("pick-{}", c.id)))
            .flex_1()
            .min_w_0()
            .h_full()
            .when(ssh::valid_id(&id), |v| {
                v.cursor_pointer()
                    .hover(|s| s.bg(rgb(0xf4f7fd)))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        w.focus(&this.focus, cx);
                        this.pending_action = None;
                        this.live_selected = Some(id.clone());
                        cx.notify();
                    }))
            })
    }

    fn container_links(&self, c: &Container, cx: &Context<Self>) -> Div {
        let Some(target) = ssh::Container::from_snapshot(c) else {
            return row().child(label("ID 확인 필요", 12., MUTED));
        };
        let shell = target.clone();
        row()
            .gap(px(3.))
            .justify_end()
            .when(target.running(), |r| {
                r.child(button("shell", "터미널", false).on_click(cx.listener(
                    move |this, _, w, cx| this.live_ssh(Some(Target::Shell(shell.clone())), w, cx),
                )))
            })
            .child(
                button("logs", "로그", true).on_click(cx.listener(move |this, _, w, cx| {
                    this.live_ssh(Some(Target::Logs(target.clone())), w, cx)
                })),
            )
    }

    fn docker_filters(&self, cx: &Context<Self>) -> Div {
        row()
            .gap(px(3.))
            .flex_wrap()
            .children(
                ["전체", "실행 중", "정지", "재시작 중", "기타"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| {
                        button(("filter", i), t, self.filter == i).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.filter = i;
                                cx.notify();
                            },
                        ))
                    }),
            )
            .child(label("정렬", 12., MUTED).ml_auto())
            .children(
                ["기본", "CPU", "메모리", "이름"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, t)| {
                        button(("sort", i), t, self.sort == i).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.sort = i;
                                cx.notify();
                            },
                        ))
                    }),
            )
    }

    pub(super) fn live_docker(&self, s: &Snapshot, narrow: bool, cx: &Context<Self>) -> Div {
        let overview = self.page == Page::Overview;
        let query = self.search.read(cx).text.trim().to_lowercase();
        let mut rows: Vec<_> = s
            .containers()
            .iter()
            .filter(|c| {
                let group = match c.state.as_str() {
                    "running" => 1,
                    "stopped" | "exited" => 2,
                    "restarting" => 3,
                    _ => 4,
                };
                overview
                    || ((self.filter == 0 || self.filter == group)
                        && (query.is_empty()
                            || c.name.to_lowercase().contains(&query)
                            || c.image.to_lowercase().contains(&query)))
            })
            .collect();
        if overview {
            rows.sort_by_key(|c| c.state == "running" && c.health.as_deref() != Some("unhealthy"));
            rows.truncate(3);
        } else {
            match self.sort {
                1 => rows.sort_by(|a, b| {
                    b.cpu_percent
                        .unwrap_or(-1.)
                        .total_cmp(&a.cpu_percent.unwrap_or(-1.))
                }),
                2 => rows.sort_by_key(|c| std::cmp::Reverse(c.memory_bytes)),
                3 => rows.sort_by(|a, b| a.name.cmp(&b.name)),
                _ => {}
            }
        }
        let mut view = card().p(px(15.)).gap(px(10.)).child(
            row()
                .gap(px(10.))
                .child(bold("Docker 컨테이너", 15.))
                .child(label(s.docker_label(), 12., MUTED))
                .when(overview, |r| {
                    r.child(button("docker-all", "전체 보기", true).ml_auto().on_click(
                        cx.listener(|this, _, w, cx| this.live_navigate(Page::Docker, w, cx)),
                    ))
                })
                .when(!overview, |r| {
                    r.child(div().w(px(218.)).ml_auto().child(self.search.clone()))
                }),
        );
        if s.docker().is_none() {
            return view.child(label(
                "G10 에이전트에서 Docker 정보를 받지 못했습니다.",
                13.,
                MUTED,
            ));
        }
        if !overview {
            view = view.child(self.docker_filters(cx));
            if let Some(notice) = self
                .monitor
                .read(cx)
                .live
                .as_ref()
                .and_then(|l| l.control_notice.as_ref())
            {
                view = view.child(
                    label(notice.clone(), 12., INK)
                        .px(px(8.))
                        .py(px(6.))
                        .bg(rgb(BLUE_BG))
                        .rounded(px(5.)),
                );
            }
        }
        view.child(
            row()
                .h(px(30.))
                .px(px(8.))
                .bg(rgb(0xf6f8fb))
                .rounded(px(5.))
                .child(label("컨테이너 / 이미지", 12., MUTED).flex_1())
                .child(label("상태", 12., MUTED).w(px(86.)))
                .when(!narrow, |r| {
                    r.child(label("게시 포트", 12., MUTED).w(px(126.)))
                })
                .child(label("CPU", 12., MUTED).text_right().w(px(68.)))
                .child(label("메모리", 12., MUTED).text_right().w(px(96.)))
                .child(
                    label("SSH", 12., MUTED)
                        .w(px(132.))
                        .text_right()
                        .pr(px(10.)),
                ),
        )
        .when(rows.is_empty(), |r| {
            r.child(label("표시할 컨테이너가 없습니다.", 13., MUTED).my(px(14.)))
        })
        .children(rows.into_iter().map(|c| {
            row()
                .id(SharedString::from(format!("container-{}", c.id)))
                .px(px(8.))
                .h(px(49.))
                .flex_shrink_0()
                .border_b_1()
                .border_color(rgb(LINE))
                .child(
                    self.container_link(c, cx)
                        .child(icon(BOX, MUTED, 16.).mr(px(8.)))
                        .child(
                            col()
                                .min_w_0()
                                .flex_1()
                                .pr(px(10.))
                                .child(bold(c.name.clone(), 13.).truncate())
                                .child(label(c.image.clone(), 12., MUTED).truncate()),
                        )
                        .child(state(c))
                        .when(!narrow, |r| {
                            r.child(label(c.ports_label(), 12., MUTED).w(px(126.)).truncate())
                        })
                        .child(
                            label(value(c.cpu_percent, "%"), 13., INK)
                                .text_right()
                                .w(px(68.)),
                        )
                        .child(label(memory(c), 13., INK).text_right().w(px(96.))),
                )
                .child(self.container_links(c, cx).w(px(132.)))
        }))
    }

    pub(super) fn live_deployments(&self, s: &Snapshot, cx: &Context<Self>) -> Div {
        let mut images = BTreeMap::new();
        for c in s.containers() {
            images.entry(&c.image).or_insert_with(Vec::new).push(c);
        }
        card()
            .p(px(16.))
            .gap(px(10.))
            .child(
                row()
                    .gap(px(10.))
                    .child(bold("배포된 이미지", 15.))
                    .child(label(format!("{}개", images.len()), 12., MUTED)),
            )
            .child(label(
                "이미지를 사용하는 컨테이너를 선택하면 상세 정보와 관리 메뉴가 열립니다.",
                12.,
                MUTED,
            ))
            .when(images.is_empty(), |r| {
                r.child(label(
                    if s.docker().is_none() {
                        "Docker 조회 불가"
                    } else {
                        "배포된 컨테이너가 없습니다."
                    },
                    13.,
                    MUTED,
                ))
            })
            .children(images.into_iter().map(|(image, items)| {
                col()
                    .gap(px(6.))
                    .pt(px(12.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(bold(image.clone(), 13.).truncate().flex_1().min_w_0())
                            .when_some(items.first(), |r, c| r.child(self.image_check(c, cx))),
                    )
                    .children(items.into_iter().map(|c| {
                        row().h(px(34.)).child(
                            self.container_link(c, cx)
                                .gap(px(9.))
                                .child(icon(BOX, MUTED, 15.))
                                .child(label(c.name.clone(), 13., INK).truncate().flex_1())
                                .child(label(c.ports_label(), 12., MUTED).truncate().w(px(180.)))
                                .child(state(c))
                                .child(icon("m9 5 7 7-7 7", MUTED, 14.)),
                        )
                    }))
            }))
    }

    fn close_live_drawer(&mut self, cx: &mut Context<Self>) {
        self.live_selected = None;
        self.pending_action = None;
        cx.notify();
    }

    fn live_controls(&self, c: &Container, live: &Live, cx: &Context<Self>) -> Div {
        let mut section = col()
            .gap(px(8.))
            .flex_shrink_0()
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(bold("컨테이너 제어", 13.));
        if let Some(notice) = &live.control_notice {
            section = section.child(label(notice.clone(), 12., MUTED));
        }
        if self.monitor.read(cx).paused {
            return section.child(label("갱신을 재개한 뒤 제어할 수 있습니다.", 12., MUTED));
        }
        if let Some(reason) = live.control_blocker() {
            return section.child(label(reason, 12., MUTED));
        }
        if let Some(request) = &self.pending_action {
            let expected = request.clone();
            let action = request.action.label();
            return section
                .child(bold(
                    format!(
                        "G10  /  {}  ·  {}",
                        request.name,
                        request.id.chars().take(12).collect::<String>()
                    ),
                    13.,
                ))
                .child(label(
                    format!("이 컨테이너를 {action}하시겠습니까?"),
                    13.,
                    INK,
                ))
                .when(request.action != DockerAction::Start, |r| {
                    r.child(label(
                        "실행 중인 서비스의 연결이 끊길 수 있습니다.",
                        12.,
                        ORANGE,
                    ))
                })
                .child(
                    row()
                        .gap(px(8.))
                        .justify_end()
                        .child(button("cancel-action", "취소", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.pending_action = None;
                                cx.notify();
                            },
                        )))
                        .child(button("confirm-action", "확인", true).on_click(cx.listener(
                            move |this, _, _, cx| {
                                if this.pending_action.as_ref() != Some(&expected)
                                    || this.live_selected.as_deref() != Some(expected.id.as_str())
                                {
                                    return;
                                }
                                this.pending_action = None;
                                crate::control_ubuntu(expected.clone(), cx);
                                cx.notify();
                            },
                        ))),
                );
        }
        let actions = [
            DockerAction::Start,
            DockerAction::Stop,
            DockerAction::Restart,
        ];
        if !actions.iter().any(|a| a.allowed(c)) {
            return section.child(label(
                "현재 상태에서는 실행할 수 있는 작업이 없습니다.",
                12.,
                MUTED,
            ));
        }
        section.child(
            row()
                .gap(px(8.))
                .children(actions.into_iter().filter(|a| a.allowed(c)).map(|action| {
                    let request = ControlRequest::new(c, action);
                    button(action.label(), action.label(), false)
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pending_action = Some(request.clone());
                            cx.notify();
                        }))
                })),
        )
    }

    pub(super) fn live_drawer(&self, id: &str, live: &Live, cx: &Context<Self>) -> Div {
        let mut panel = col()
            .id("g10-detail")
            .overflow_y_scroll()
            .w(px(406.))
            .h_full()
            .bg(rgb(0xffffff))
            .p(px(22.))
            .gap(px(16.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(BOX, CPU, 17.))
                    .child(bold("G10  /  Docker", 15.))
                    .child(
                        button("close", "닫기", false)
                            .ml_auto()
                            .border_1()
                            .border_color(rgb(LINE))
                            .on_click(cx.listener(|this, _, _, cx| this.close_live_drawer(cx))),
                    ),
            );
        if let Some(c) = live
            .latest
            .as_ref()
            .and_then(|s| s.containers().iter().find(|c| c.id == id))
        {
            let fields = [
                ("이미지", c.image.clone()),
                ("ID", c.id.chars().take(12).collect()),
                (
                    "상태",
                    c.status
                        .clone()
                        .unwrap_or_else(|| c.state_label().to_owned()),
                ),
                ("상태 검사", c.health.clone().unwrap_or_else(|| "—".into())),
                ("게시 포트", c.ports_label()),
                ("CPU", value(c.cpu_percent, "%")),
                ("메모리", memory(c)),
                (
                    "마지막 시작",
                    c.started_at.clone().unwrap_or_else(|| "—".into()),
                ),
                (
                    "재시작 횟수",
                    c.restart_count
                        .map_or_else(|| "—".into(), |n| n.to_string()),
                ),
            ];
            panel = panel
                .child(
                    row()
                        .gap(px(6.))
                        .child(bold(c.name.clone(), 18.).flex_1().min_w_0().truncate())
                        .child(state(c)),
                )
                .child(self.container_links(c, cx))
                .child(self.live_controls(c, live, cx))
                .children(fields.into_iter().map(|(title, text)| {
                    row()
                        .pt(px(9.))
                        .gap(px(10.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .child(label(title, 12., MUTED).w(px(84.)))
                        .child(label(text, 13., INK).flex_1().min_w_0())
                }));
        } else {
            panel = panel.child(label(
                "목록에서 이 컨테이너를 찾을 수 없습니다. G10 연결 상태와 목록을 확인하세요.",
                13.,
                MUTED,
            ));
        }
        row()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x182642).alpha(0.30))
            .child(
                div()
                    .id("dismiss-g10")
                    .h_full()
                    .flex_1()
                    .on_click(cx.listener(|this, _, _, cx| this.close_live_drawer(cx))),
            )
            .child(panel)
    }
}
