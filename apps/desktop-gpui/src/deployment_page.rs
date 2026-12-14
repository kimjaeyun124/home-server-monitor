use super::*;
use crate::{
    deploy::{Deployment, Source},
    monitor::Container,
};
use actions::Request;

pub(super) const CLOUD: &str =
    "M6 17a5 5 0 0 1 0-10a7 7 0 0 1 13 2a4 4 0 0 1 0 8 M12 22V10m-4 4 4-4 4 4";
const GIT: &str = "M6 3v12 M18 9c0 6-12 3-12 6 M3 18a3 3 0 1 1 6 0 3 3 0 1 1-6 0 M15 6a3 3 0 1 1 6 0 3 3 0 1 1-6 0";
const STACK: &str = "M2 7l10-5 10 5-10 5z M2 12l10 5 10-5 M2 17l10 5 10-5";
const DB: &str = "M4 5a8 3 0 1 0 16 0 8 3 0 1 0-16 0 M4 5v14a8 3 0 0 0 16 0V5 M4 12a8 3 0 0 0 16 0";

#[derive(Default, PartialEq, Clone, Copy)]
enum Tab {
    #[default]
    Summary,
    History,
    Logs,
}

#[derive(Default)]
pub(super) struct Selection {
    project: Option<String>,
    pub(super) service: Option<String>,
    pub(super) targets: bool,
    tab: Tab,
}

impl Selection {
    pub(super) fn select_project(&mut self, project: &str) {
        *self = Self {
            project: Some(project.into()),
            ..Default::default()
        };
    }
}

fn symbol(source: Source) -> &'static str {
    match source {
        Source::Image => BOX,
        Source::Git => GIT,
        Source::Compose => STACK,
        Source::Database => DB,
    }
}

fn target(m: &Monitor, h: &Host) -> String {
    if let Some(node) = h.parent.and_then(|id| m.lab.host(id).ok()) {
        format!("{}  /  {} {}  /  {}", node.name, h.kind, h.id, h.name)
    } else {
        format!("{}  /  {}", h.kind, h.name)
    }
}

fn section() -> Div {
    card().px(px(16.)).py(px(14.)).gap(px(11.))
}

impl Dashboard {
    pub(super) fn deployments(&self, m: &Monitor, cx: &Context<Self>) -> Div {
        let h = m.lab.current();
        let picking = self.deployment.targets || !h.can_deploy();
        let mut page = col().gap(px(12.)).flex_shrink_0();
        let mut destination = section().child(
            row()
                .gap(px(9.))
                .child(icon(CLOUD, CPU, 18.).flex_shrink_0())
                .child(bold(target(m, h), 14.).truncate().flex_1().min_w_0())
                .when(h.can_deploy(), |r| {
                    r.child(
                        button(
                            "deployment-target",
                            if picking { "취소" } else { "대상 변경" },
                            false,
                        )
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.deployment.targets = !this.deployment.targets;
                            cx.notify();
                        })),
                    )
                })
                .when(!picking, |r| {
                    r.child(
                        self.act(
                            "project-add",
                            "＋ 프로젝트",
                            Action::Deployment(Request::Project(None)),
                            cx,
                        )
                        .bg(rgb(BLUE_BG))
                        .border_color(rgb(0xcbdcff)),
                    )
                }),
        );
        if picking {
            let hint = "실행 중인 VM·LXC 또는 일반 서버를 선택하세요. 대상을 바꾸면 기존 터미널 탭이 닫힙니다.";
            let hosts = m.lab.hosts.iter().filter(|s| s.kind != PVE);
            let rows = hosts.map(|s| {
                let active = h.id == s.id;
                let status = if !s.running {
                    "정지"
                } else if !s.docker {
                    "Docker 미설치"
                } else {
                    "현재 대상"
                };
                row()
                    .gap(px(10.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(9.))
                    .child(dot(if s.can_deploy() { GREEN } else { MUTED }))
                    .child(bold(target(m, s), 13.).flex_1().min_w_0().truncate())
                    .child(label(
                        format!("프로젝트 {}개", s.projects.len()),
                        12.,
                        MUTED,
                    ))
                    .when(s.can_deploy() && !active, |r| {
                        r.child(self.act(
                            ("deploy-to", s.id as usize),
                            "선택",
                            Action::Open(s.id, Page::Deployments),
                            cx,
                        ))
                    })
                    .when(!s.can_deploy() || active, |r| {
                        r.child(label(status, 12., MUTED))
                    })
            });
            return page.child(destination.child(label(hint, 12., MUTED)).children(rows));
        }
        let Some(project) = h
            .projects
            .iter()
            .find(|p| Some(*p) == self.deployment.project.as_ref())
            .or_else(|| h.projects.first())
        else {
            return page.child(destination).child(
                section()
                    .items_center()
                    .py(px(40.))
                    .child(icon(STACK, CPU, 30.))
                    .child(bold("첫 프로젝트를 만들어 보세요", 17.))
                    .child(label(
                        "Git 저장소, Docker 이미지, Compose, 데이터베이스를 한곳에서 관리합니다.",
                        13.,
                        MUTED,
                    ))
                    .child(
                        self.act(
                            "first-project",
                            "프로젝트 만들기",
                            Action::Deployment(Request::Project(None)),
                            cx,
                        )
                        .bg(rgb(BLUE_BG)),
                    ),
            );
        };
        let services: Vec<_> = h
            .containers
            .iter()
            .filter_map(|c| {
                let d = c.deployment.as_deref()?;
                (d.project == *project).then_some((c, d))
            })
            .collect();
        destination = destination.child(
            row()
                .gap(px(5.))
                .flex_wrap()
                .child(label("프로젝트", 12., MUTED).mr(px(6.)))
                .children(h.projects.iter().enumerate().map(|(i, p)| {
                    let name = p.clone();
                    button(("project", i), "", p == project)
                        .gap(px(0.))
                        .child(
                            label(p.clone(), 13., if p == project { CPU } else { INK })
                                .max_w(px(175.))
                                .truncate(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.deployment.select_project(&name);
                            this.notice.clear();
                            cx.notify();
                        }))
                }))
                .child(
                    self.act(
                        "project-edit",
                        "이름 변경",
                        Action::Deployment(Request::Project(Some(project.clone()))),
                        cx,
                    )
                    .ml_auto(),
                )
                .when(services.is_empty(), |r| {
                    r.child(self.act(
                        "project-remove",
                        "삭제",
                        Action::Deployment(Request::Remove(project.clone())),
                        cx,
                    ))
                }),
        );
        page = page.child(destination);
        let selected = services
            .iter()
            .copied()
            .find(|(c, _)| Some(c.name.as_ref()) == self.deployment.service.as_deref())
            .or_else(|| services.first().copied());
        let mut list =
            section().child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(bold(format!("서비스  {}", services.len()), 15.).mr_auto())
                    .children(
                        [
                            Source::Image,
                            Source::Git,
                            Source::Compose,
                            Source::Database,
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, source)| {
                            let action = Action::Deployment(Request::Configure {
                                project: project.clone(),
                                name: None,
                                source,
                            });
                            button(("new-service", i), "", false)
                                .gap(px(0.))
                                .px(px(9.))
                                .border_1()
                                .border_color(rgb(LINE))
                                .child(icon(symbol(source), CPU, 15.).mr(px(6.)))
                                .child(label(source.title(), 12., INK))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.prompt(action.clone(), w, cx)
                                }))
                        }),
                    ),
            );
        if services.is_empty() {
            list = list
                .child(label("위에서 배포할 서비스 종류를 선택하세요.", 13., MUTED).my(px(16.)));
        } else {
            list = list.child(
                col()
                    .id("deployment-list")
                    .overflow_y_scroll()
                    .max_h(px(206.))
                    .gap(px(3.))
                    .children(services.iter().enumerate().map(|(idx, (c, d))| {
                        let cfg = &d.current().config;
                        let active = selected.is_some_and(|(s, _)| s.name == c.name);
                        let name = c.name.to_string();
                        let color = match c.status {
                            Status::Running => GREEN,
                            Status::Restarting => ORANGE,
                            Status::Stopped => MUTED,
                        };
                        row()
                            .id(("service", idx))
                            .px(px(12.))
                            .h(px(49.))
                            .gap(px(10.))
                            .rounded(px(8.))
                            .flex_shrink_0()
                            .when(active, |r| r.bg(rgb(BLUE_BG)))
                            .when(!active, |r| r.hover(|s| s.bg(rgb(0xf5f7fa))))
                            .cursor_pointer()
                            .child(
                                icon(symbol(cfg.source), if active { CPU } else { MUTED }, 17.)
                                    .flex_shrink_0(),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(bold(name.clone(), 13.).truncate())
                                    .child(label(cfg.origin.clone(), 12., MUTED).truncate()),
                            )
                            .child(label(cfg.environment, 12., MUTED).w(px(54.)))
                            .child(label(format!("v{}", d.current().number), 12., MUTED).w(px(40.)))
                            .child(row().gap(px(6.)).w(px(80.)).child(dot(color)).child(label(
                                c.status.label(),
                                12.,
                                color,
                            )))
                            .child(icon("M9 5l7 7-7 7", MUTED, 14.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.deployment.service = Some(name.clone());
                                this.deployment.tab = Tab::Summary;
                                this.notice.clear();
                                cx.notify();
                            }))
                    })),
            );
        }
        if h.containers.iter().any(|c| c.deployment.is_none()) {
            let unassigned = h.containers.iter().filter(|c| c.deployment.is_none());
            list = list.child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(10.))
                    .child(label("기존 컨테이너 연결", 12., MUTED))
                    .children(unassigned.enumerate().map(|(i, c)| {
                        let req = Request::Attach {
                            project: project.clone(),
                            name: c.name.to_string(),
                        };
                        self.act(("attach", i), "＋", Action::Deployment(req), cx)
                            .child(
                                label(c.name.to_string(), 12., INK)
                                    .max_w(px(175.))
                                    .truncate(),
                            )
                    })),
            );
        }
        page = page.child(list);
        if let Some((c, d)) = selected {
            page = page.child(self.service_detail(m, c, d, cx));
        }
        page
    }

    fn service_detail(
        &self,
        m: &Monitor,
        c: &Container,
        d: &Deployment,
        cx: &Context<Self>,
    ) -> Div {
        let name = c.name.to_string();
        let cfg = &d.current().config;
        let running = c.status == Status::Running;
        let cleanup = m.lab.current().cleanup;
        let mut detail = section()
            .child(
                row()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(bold(name.clone(), 16.).mr_auto().max_w(px(220.)).truncate())
                    .child(self.act(
                        "service-edit",
                        "설정 변경",
                        Action::Deployment(Request::Configure {
                            project: d.project.clone(),
                            name: Some(name.clone()),
                            source: cfg.source,
                        }),
                        cx,
                    ))
                    .child(
                        self.act(
                            "service-redeploy",
                            "재배포",
                            Action::Deployment(Request::Publish {
                                name: name.clone(),
                                rollback: None,
                            }),
                            cx,
                        )
                        .bg(rgb(BLUE_BG))
                        .border_color(rgb(0xcbdcff)),
                    )
                    .when(running, |r| {
                        r.child(self.act(
                            "service-terminal",
                            "터미널",
                            Action::Console(Some(name.clone())),
                            cx,
                        ))
                    })
                    .children(
                        [
                            Operation::Start,
                            Operation::Stop,
                            Operation::Restart,
                            Operation::Delete,
                        ]
                        .into_iter()
                        .filter(|op| {
                            op.available(c.status) && (*op != Operation::Delete || cleanup)
                        })
                        .map(|op| {
                            self.act(
                                op.title(),
                                op.title(),
                                Action::Container(name.clone(), op),
                                cx,
                            )
                        }),
                    ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .children(
                        [
                            (Tab::Summary, "개요"),
                            (Tab::History, "배포 이력"),
                            (Tab::Logs, "로그"),
                        ]
                        .into_iter()
                        .map(|(tab, title)| {
                            button(
                                ("deployment-tab", tab as usize),
                                title,
                                self.deployment.tab == tab,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.deployment.tab = tab;
                                    cx.notify();
                                },
                            ))
                        }),
                    )
                    .child(
                        button("service-docker", "Docker 상세", false)
                            .ml_auto()
                            .border_1()
                            .border_color(rgb(LINE))
                            .on_click(cx.listener({
                                let selected = name.clone();
                                move |this, _, _, cx| {
                                    this.selected = this
                                        .monitor
                                        .read(cx)
                                        .lab
                                        .current()
                                        .containers
                                        .iter()
                                        .position(|c| c.name == selected);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        if !cleanup && c.status == Status::Stopped {
            detail = detail.child(label(
                "삭제하려면 설정에서 이 대상의 Docker 정리를 허용하세요.",
                12.,
                MUTED,
            ));
        }
        let table = col()
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(10.));
        match self.deployment.tab {
            Tab::Summary => {
                let (cpu, ram) = usage(c, m.current());
                let keys = cfg
                    .keys()
                    .map(|key| format!("{key}=••••"))
                    .collect::<Vec<_>>()
                    .join("   ");
                let line = |key: &'static str, value: String| {
                    row()
                        .gap(px(10.))
                        .child(label(key, 12., MUTED).w(px(90.)))
                        .child(label(value, 13., INK).flex_1().min_w_0())
                };
                detail.child(
                    table
                        .child(line(cfg.source.title(), cfg.origin.clone()))
                        .when(cfg.source.repository(), |r| {
                            r.child(line("빌드", format!("{}  /  {}", cfg.branch, cfg.file)))
                        })
                        .child(line(
                            "접속",
                            format!("{}   ·   게시 포트 {}", cfg.route(), c.port),
                        ))
                        .child(line(
                            "환경 변수",
                            if keys.is_empty() {
                                "없음".into()
                            } else {
                                keys
                            },
                        ))
                        .child(line("리소스", format!("CPU {cpu}   ·   메모리 {ram}"))),
                )
            }
            Tab::History => detail.child(
                table
                    .child(label(
                        "최근 배포 10건 · 롤백하면 선택한 설정으로 새 버전이 만들어집니다.",
                        12.,
                        MUTED,
                    ))
                    .children(d.history.iter().enumerate().map(|(i, r)| {
                        let title = if let Some(from) = r.rollback {
                            format!("v{}  ·  v{from}에서 복구", r.number)
                        } else {
                            format!("v{}", r.number)
                        };
                        let source = if r.config.source.repository() {
                            format!("{} / {}", r.config.branch, r.config.file)
                        } else {
                            r.config.origin.clone()
                        };
                        let port = if r.config.port.is_empty() {
                            "내부".to_string()
                        } else {
                            format!("포트 {}", r.config.port)
                        };
                        let age = match r.created.elapsed().as_secs() {
                            0..=4 => "방금".to_owned(),
                            n @ 5..=59 => format!("{n}초 전"),
                            n @ 60..=3599 => format!("{}분 전", n / 60),
                            n => format!("{}시간 전", n / 3600),
                        };
                        row()
                            .gap(px(8.))
                            .child(bold(title, 12.))
                            .child(label(age, 12., MUTED))
                            .child(
                                label(
                                    format!(
                                        "{}  ·  {source}  ·  {port}  ·  {}",
                                        r.config.environment,
                                        r.config.route()
                                    ),
                                    12.,
                                    MUTED,
                                )
                                .truncate()
                                .flex_1()
                                .min_w_0(),
                            )
                            .when(i == 0, |v| v.child(label("현재 버전", 12., CPU)))
                            .when(i > 0, |v| {
                                v.child(self.act(
                                    ("rollback", i),
                                    "롤백",
                                    Action::Deployment(Request::Publish {
                                        name: name.clone(),
                                        rollback: Some(r.number),
                                    }),
                                    cx,
                                ))
                            })
                    })),
            ),
            Tab::Logs => detail.child(
                table
                    .bg(rgb(0x192338))
                    .rounded(px(8.))
                    .p(px(12.))
                    .font_family("Menlo")
                    .child(label(
                        format!("[데모] {}  ·  {}  ·  {}", c.name, c.image, c.status.label()),
                        12.,
                        0xc0d7ff,
                    ))
                    .children(
                        m.lab
                            .logs(&name)
                            .take(20)
                            .map(|e| label(format!("{}   {}", e.age(), e.detail), 12., 0xe2e7ef)),
                    ),
            ),
        }
    }
}
