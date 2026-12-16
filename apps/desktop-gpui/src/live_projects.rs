//! 배포 화면은 G10의 실시간 세션만 사용한다. 데모 프로젝트와 상태를 공유하지 않는다.
use super::*;
use crate::deploy_client::{self, Kind, Project, Request, Response, Spec};
use crate::ubuntu::{Container, Snapshot};
#[path = "project_editor.rs"]
mod editor;
use editor::Editor;

#[derive(Default)]
pub(super) struct State {
    images: bool,
    list: Option<Vec<Project>>,
    selected: Option<String>,
    edit: Option<Editor>,
    pending: Option<Request>,
    busy: bool,
    error: String,
    message: String,
    log: String,
    pub(super) scroll: gpui::ScrollHandle,
}

impl State {
    pub(super) fn cancel_confirmation(&mut self) {
        self.pending = None;
    }

    fn reset_info(&mut self) {
        self.error.clear();
        self.message.clear();
        self.log.clear();
        self.pending = None;
        self.scroll.set_offset(Default::default());
    }

    fn show(&mut self, result: Response) {
        self.error = result.error;
        self.message = result.message;
        self.log = result.log;
        if let Some(list) = result.projects {
            self.list = Some(list);
            self.edit = None;
            self.images = false;
        }
        if let (Some(branches), Some(edit)) = (result.branches, &mut self.edit) {
            edit.branches = branches;
        }
        self.scroll.set_offset(Default::default());
    }
}

fn control(id: impl Into<gpui::ElementId>, title: &'static str, active: bool) -> Stateful<Div> {
    button(id, title, active)
        .border_1()
        .border_color(rgb(if active { 0xc7d9ff } else { LINE }))
}

impl Dashboard {
    fn project_request(&mut self, req: Request, cx: &mut Context<Self>) {
        if self.projects.busy || self.page != Page::Deployments {
            return;
        }
        self.projects.reset_info();
        let model = self.monitor.read(cx);
        let Some(live) = model.live.as_ref() else {
            return;
        };
        let Some(profile) = cx.global::<crate::Session>().ubuntu.clone() else {
            return;
        };
        if model.paused
            || live.error.is_some()
            || !live
                .latest
                .as_ref()
                .is_some_and(|s| s.system.hostname == "g10-server" && s.docker().is_some())
        {
            self.projects.error = "G10 연결과 Docker 상태를 확인하고 갱신을 재개하세요.".into();
            cx.notify();
            return;
        }
        if let Some((name, _)) = req.change() {
            if let Some(reason) = live.control_blocker() {
                self.projects.error = reason.into();
                cx.notify();
                return;
            }
            self.projects.selected = Some(name.to_string());
        }
        let session = Arc::downgrade(&live.session);
        self.projects.busy = true;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { deploy_client::send(&profile, req) });
        cx.spawn(async move |view, cx| {
            let reply = task.await;
            let _ = view.update(cx, |this, cx| {
                this.projects.busy = false;
                if session.upgrade().is_none() {
                    this.projects = State::default();
                    this.projects.error =
                        "G10 연결이 변경됐습니다. 프로젝트를 다시 불러오세요.".into();
                } else {
                    match reply {
                        Ok(report) => this.projects.show(report),
                        Err(reason) => this.projects.error = reason.into(),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn project_button(
        &self,
        id: impl Into<gpui::ElementId>,
        title: &'static str,
        req: Request,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        control(id, title, false).on_click(cx.listener(move |this, _, _, cx| {
            if this.projects.busy {
                return;
            }
            if req.change().is_some() {
                this.projects.reset_info();
                this.projects.pending = Some(req.clone());
                cx.notify();
            } else {
                this.project_request(req.clone(), cx);
            }
        }))
    }

    pub(super) fn image_check(&self, c: &Container, cx: &Context<Self>) -> Stateful<Div> {
        self.project_button(
            SharedString::from(format!("image-{}", c.id)),
            "버전 확인",
            Request::Inspect {
                id: c.id.clone(),
                image: c.image.clone(),
            },
            cx,
        )
    }

    fn project_form(&mut self, cx: &mut Context<Self>) {
        self.projects.reset_info();
        let project = self
            .projects
            .list
            .iter()
            .flatten()
            .find(|p| Some(&p.name) == self.projects.selected.as_ref());
        self.projects.edit = Some(Editor::new(project, cx));
        cx.notify();
    }

    pub(super) fn live_projects(&self, s: &Snapshot, cx: &Context<Self>) -> Div {
        let p = &self.projects;
        let mut area = col().w_full().gap(px(12.)).flex_shrink_0();
        if p.busy {
            return area.child(card().p(px(22.)).gap(px(9.))
                .child(bold("G10에서 요청을 처리하고 있습니다", 15.))
                .child(label("빌드와 상태 확인에는 몇 분이 걸릴 수 있습니다. 다른 메뉴를 열어도 작업은 계속됩니다.",12.,MUTED)));
        }
        if let Some(request) = &p.pending {
            return area.child(self.project_confirmation(request, cx));
        }
        if !p.error.is_empty() {
            area = area.child(label(p.error.clone(), 13., ORANGE));
        }
        if let Some(form) = &p.edit {
            return area.child(self.render_editor(form, cx));
        }
        area = area.child(
            row()
                .gap(px(7.))
                .flex_wrap()
                .children(
                    [(false, "프로젝트"), (true, "사용 중인 이미지")]
                        .into_iter()
                        .map(|(images, title)| {
                            control(title, title, p.images == images).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.projects.reset_info();
                                    this.projects.images = images;
                                    this.projects.selected = None;
                                    cx.notify();
                                },
                            ))
                        }),
                )
                .when(!p.images, |bar| {
                    bar.child(
                        self.project_button(
                            "load-projects",
                            if p.list.is_none() {
                                "G10에서 불러오기"
                            } else {
                                "새로고침"
                            },
                            Request::List,
                            cx,
                        )
                        .ml_auto(),
                    )
                    .child(
                        control("new-project", "＋ 새 프로젝트", true).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.projects.selected = None;
                                this.project_form(cx);
                            },
                        )),
                    )
                }),
        );
        if !p.message.is_empty() {
            area = area.child(label(
                p.message.clone(),
                13.,
                if p.message.ends_with("실패") {
                    ORANGE
                } else {
                    INK
                },
            ));
        }
        if !p.log.is_empty() {
            area = area.child(
                card()
                    .p(px(14.))
                    .gap(px(9.))
                    .child(
                        row().child(bold("빌드 및 실행 로그", 14.)).child(
                            control("dismiss-log", "닫기", false)
                                .ml_auto()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.projects.log.clear();
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        col()
                            .id("build-log")
                            .max_h(px(290.))
                            .overflow_y_scroll()
                            .p(px(12.))
                            .rounded(px(7.))
                            .bg(rgb(0xf4f6fa))
                            .child(
                                label(p.log.clone(), 12., INK)
                                    .font_family("Menlo")
                                    .line_height(px(19.)),
                            ),
                    ),
            );
        }
        if p.images {
            return area.child(self.live_deployments(s, cx));
        }
        if let Some(project) = p
            .list
            .iter()
            .flatten()
            .find(|item| p.selected.as_ref() == Some(&item.name))
        {
            return area.child(self.project_detail(project, cx));
        }
        let mut list = card()
            .gap(px(12.))
            .p(px(17.))
            .child(bold("G10 프로젝트", 15.));
        if p.list.as_ref().is_none_or(Vec::is_empty) {
            list = list.child(label(if p.list.is_none() {
                "G10에서 기존 프로젝트를 불러오거나 새 프로젝트를 만드세요."
            } else {
                "등록된 프로젝트가 없습니다. GitHub 저장소, 이미지 또는 Compose로 시작하세요."
            },13.,INK)).child(label("앱으로 배포한 프로젝트만 표시합니다. 기존 컨테이너는 ‘사용 중인 이미지’에서 확인하세요.",12.,MUTED));
        }
        for (i, project) in p.list.iter().flatten().enumerate() {
            let name = project.name.clone();
            let status = project.history.first().map_or("기록 없음", |e| &e.status);
            list = list.child(
                row()
                    .id(("project", i))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .py(px(11.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .hover(|v| v.bg(rgb(0xf6f8fc)))
                    .child(icon(deployment_page::CLOUD, CPU, 17.))
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(3.))
                            .child(bold(name.clone(), 14.))
                            .child(
                                label(
                                    project.config.as_ref().map_or_else(
                                        || "활성 버전 없음".into(),
                                        |s| format!("{}  ·  {}", s.kind.title(), s.source),
                                    ),
                                    12.,
                                    MUTED,
                                )
                                .truncate(),
                            ),
                    )
                    .when(project.config.as_ref().is_some_and(|s| s.auto), |v| {
                        v.child(label("자동 배포", 12., CPU))
                    })
                    .child(label(
                        status.to_owned(),
                        12.,
                        if status == "성공" { GREEN } else { ORANGE },
                    ))
                    .child(icon("m9 5 7 7-7 7", MUTED, 15.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.projects.reset_info();
                        this.projects.selected = Some(name.clone());
                        cx.notify();
                    })),
            );
        }
        area.child(list)
    }

    fn project_detail(&self, project: &Project, cx: &Context<Self>) -> Div {
        let name = &project.name;
        let mut detail = card().p(px(16.)).gap(px(12.)).child(
            row()
                .gap(px(9.))
                .child(
                    control("projects-back", "‹ 목록", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.projects.selected = None;
                            this.projects.reset_info();
                            cx.notify();
                        },
                    )),
                )
                .child(bold(name.clone(), 16.).truncate().flex_1())
                .child(
                    control("edit-release", "설정 및 배포", true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.project_form(cx);
                        },
                    )),
                ),
        );
        if let Some(s) = &project.config {
            let meta = if s.kind.repository() {
                format!(
                    "{}   ·   {}   ·   {}",
                    s.source,
                    s.branch,
                    s.commit.chars().take(10).collect::<String>()
                )
            } else if s.kind == Kind::Image {
                s.source.clone()
            } else {
                "Compose YAML".into()
            };
            detail = detail
                .child(label(meta, 13., INK))
                .child(label(
                    format!(
                        "{}   ·   환경 변수 {}개   ·   자동 배포 {}",
                        s.kind.title(),
                        s.env.len(),
                        if s.auto { "켜짐" } else { "꺼짐" }
                    ),
                    12.,
                    MUTED,
                ))
                .when(s.port > 0, |r| {
                    r.child(label(format!("G10 로컬 포트  {}", s.port), 12., MUTED))
                })
                .when(!s.domain.is_empty(), |r| {
                    r.child(label(
                        format!(
                            "{}://{}   {}",
                            if s.https { "https" } else { "http" },
                            s.domain,
                            s.certificate
                        ),
                        12.,
                        CPU,
                    ))
                })
                .child(
                    row()
                        .gap(px(7.))
                        .flex_wrap()
                        .child(self.project_button(
                            "check-release",
                            "버전 확인",
                            Request::Check { name: name.clone() },
                            cx,
                        ))
                        .child(self.project_button(
                            "update-release",
                            "최신 버전 배포",
                            Request::Update {
                                name: name.clone(),
                                generation: s.generation.clone(),
                            },
                            cx,
                        ))
                        .when(s.auto, |r| {
                            r.child(self.project_button(
                                "pause-release",
                                "자동 배포 중지",
                                Request::Pause {
                                    name: name.clone(),
                                    generation: s.generation.clone(),
                                },
                                cx,
                            ))
                        }),
                );
        }
        detail = detail.child(bold("최근 배포 이력", 14.));
        for (i, e) in project.history.iter().enumerate() {
            let current = project
                .config
                .as_ref()
                .is_some_and(|s| s.release == e.release);
            detail = detail.child(
                row()
                    .gap(px(7.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(9.))
                    .child(
                        col()
                            .gap(px(4.))
                            .flex_1()
                            .min_w_0()
                            .child(bold(format!("{}  ·  {}", e.action, e.version), 13.).truncate())
                            .child(label(e.time.clone(), 12., MUTED)),
                    )
                    .when(current && e.id == e.release, |r| {
                        r.child(label("현재", 12., CPU))
                    })
                    .child(label(
                        e.status.clone(),
                        12.,
                        if e.status == "성공" { GREEN } else { ORANGE },
                    ))
                    .child(self.project_button(
                        ("release-log", i),
                        "로그",
                        Request::Log {
                            name: name.clone(),
                            target: e.id.clone(),
                        },
                        cx,
                    ))
                    .when_some(
                        project
                            .config
                            .as_ref()
                            .filter(|_| !current && e.status == "성공"),
                        |r, s| {
                            r.child(self.project_button(
                                ("release-rollback", i),
                                "롤백",
                                Request::Rollback {
                                    name: name.clone(),
                                    generation: s.generation.clone(),
                                    target: e.release.clone(),
                                },
                                cx,
                            ))
                        },
                    ),
            );
        }
        detail
    }

    fn project_confirmation(&self, req: &Request, cx: &Context<Self>) -> Div {
        let (name, verb) = req.change().expect("배포 변경 요청");
        let mut view = card()
            .p(px(18.))
            .gap(px(12.))
            .child(bold(format!("G10  /  {name}  ·  {verb} 확인"), 16.));
        match req {
            Request::Publish {spec:s,..} => {
                view=view.child(label(format!("{}   {}   {}   {}",s.kind.title(),s.source,s.branch,s.file),13.,INK))
                    .child(label(format!("환경 변수 {}개  ·  자동 배포 {}",s.env.len(),if s.auto {"켜짐"}else{"꺼짐"}),12.,MUTED))
                    .when(s.port>0,|r|r.child(label(format!("로컬 게시 포트 {}",s.port),12.,INK)))
                    .when(!s.domain.is_empty(), |r| r.child(label(format!("{}://{}  ·  G10의 80·443 포트를 전용 Caddy가 사용합니다.",
                        if s.https {"https"} else {"http"},s.domain),13.,ORANGE)))
                    .when(s.auto, |r|r.child(label("G10에 사용자 타이머를 설치합니다. 이 브랜치에 올라온 새 코드는 추가 확인 없이 배포됩니다.",13.,ORANGE)));
            }
            Request::Rollback{target,..}=> view=view.child(label(format!("{target} 버전의 이미지와 환경 설정을 복원하고 자동 배포를 끕니다. 데이터 볼륨은 복원되지 않습니다."),13.,ORANGE)),
            Request::Update{..}=>view=view.child(label("현재 브랜치와 이미지 태그에서 최신 버전을 가져와 다시 배포합니다.",13.,INK)),
            _=>{}
        }
        view.when(!matches!(req,Request::Pause{..}),|r|r.child(label("신뢰하는 소스만 배포하세요. 프로젝트의 코드가 서버에서 실행되며 교체 중 서비스가 잠시 끊길 수 있습니다.",13.,ORANGE)))
            .child(row().gap(px(8.)).justify_end()
                .child(control("cancel-project","취소",false).on_click(cx.listener(|this,_,_,cx| {
                    this.projects.pending=None;cx.notify();
                })))
                .child(control("confirm-project",verb,true).on_click(cx.listener(|this,_,_,cx| {
                    if let Some(req)=this.projects.pending.take(){this.project_request(req,cx);}
                }))))
    }
}
