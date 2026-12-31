//! 배포 대상과 프로젝트 설정을 같은 SSH 세션에 고정한다.
use super::*;
use crate::deploy_client::{self, Kind, Project, Request, Response, Runtime, Spec};
use crate::ubuntu::{Container, Snapshot};
#[path = "project_editor.rs"]
mod editor;
use editor::Editor;
#[path = "project_delete_preview.rs"]
mod project_delete_preview;
#[path = "project_history.rs"]
mod project_history;
#[path = "project_list.rs"]
mod project_list;
#[path = "project_log.rs"]
mod project_log;
#[path = "project_review.rs"]
mod project_review;
#[path = "project_time.rs"]
mod project_time;
use project_time::Zone;
#[path = "project_update.rs"]
mod project_update;
#[path = "project_versions.rs"]
mod project_versions;
use project_log::{HistoryLink, Viewer};

struct ReviewOrigin {
    variable_page: Option<usize>,
    offset: gpui::Point<gpui::Pixels>,
    focus: Option<FocusHandle>,
}

#[derive(Clone, Copy)]
struct ListRead {
    at: time::OffsetDateTime,
    refresh_failed: bool,
}

impl ListRead {
    fn caption(self, zone: Zone) -> String {
        let utc = format!(
            "{} {:02}:{:02} UTC",
            self.at.date(),
            self.at.hour(),
            self.at.minute()
        );
        format!("마지막 조회  ·  {}", zone.display(&utc))
    }

    fn view(self, zone: Zone) -> Div {
        let (hint, color) = if self.refresh_failed {
            (
                "재조회 실패로 이전 정보를 표시합니다. ‘목록 새로고침’을 다시 누르세요.",
                ORANGE,
            )
        } else {
            ("자동 배포 결과는 ‘목록 새로고침’으로 확인하세요.", MUTED)
        };
        row()
            .w_full()
            .flex_wrap()
            .gap_x(px(12.))
            .gap_y(px(4.))
            .child(label(self.caption(zone), 12., INK))
            .child(label(hint, 12., color).min_w_0())
    }
}

pub(super) struct State {
    search: Entity<Input>,
    filter: project_list::Filter,
    cursor: project_list::Cursor,
    timeline: Option<project_history::Timeline>,
    zone: Zone,
    versions: project_versions::Versions,
    copied_endpoint: Option<&'static str>,
    list_offset: gpui::Point<gpui::Pixels>,
    target: Option<std::sync::Weak<()>>,
    images: bool,
    list: Option<Vec<Project>>,
    list_read: Option<ListRead>,
    docker_sudo: bool,
    selected: Option<String>,
    edit: Option<Editor>,
    pending: Option<Request>,
    review_origin: Option<ReviewOrigin>,
    busy: bool,
    unconfirmed: bool,
    delete_warnings: Vec<DeleteAttempt>,
    delete_preview: Option<project_delete_preview::Inventory>,
    error: String,
    message: String,
    check: Option<project_update::Check>,
    log: Option<Viewer>,
    pub(super) scroll: gpui::ScrollHandle,
}

impl State {
    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "이름, 소스, 브랜치, 도메인, port:8080", "", false);
        cx.observe(&search, |this, field, cx| {
            if this.projects.search == field {
                this.projects.search_changed(cx);
                cx.notify();
            }
        })
        .detach();
        Self {
            search,
            filter: Default::default(),
            cursor: Default::default(),
            timeline: None,
            zone: Zone::default(),
            versions: Default::default(),
            copied_endpoint: None,
            list_offset: Default::default(),
            target: None,
            images: false,
            list: None,
            list_read: None,
            docker_sudo: false,
            selected: None,
            edit: None,
            pending: None,
            review_origin: None,
            busy: false,
            unconfirmed: false,
            delete_warnings: Vec::new(),
            delete_preview: None,
            error: String::new(),
            message: String::new(),
            check: None,
            log: None,
            scroll: gpui::ScrollHandle::new(),
        }
    }

    fn loaded_for(&self, session: &std::sync::Weak<()>) -> bool {
        self.list.is_some()
            && session.strong_count() > 0
            && self.target.as_ref().is_some_and(|s| s.ptr_eq(session))
    }

    fn mark_list_stale(&mut self) {
        // 상세·로그로 이동해 일반 오류가 지워져도 이전 목록임을 알린다.
        if let Some(read) = &mut self.list_read {
            read.refresh_failed = true;
        }
    }

    pub(super) fn work_status(&self) -> Option<WorkStatus> {
        if self
            .target
            .as_ref()
            .is_some_and(|session| session.strong_count() == 0)
        {
            return None;
        }
        WorkStatus::current(
            self.busy,
            self.unconfirmed || !self.error.is_empty(),
            self.edit.is_some().then_some(WorkStatus::Draft),
        )
    }

    pub(super) fn switch_warning(&self) -> Option<&'static str> {
        if self.unconfirmed {
            return Some(if self.edit.is_some() {
                "직접 배포 결과를 확인하지 못했습니다. 작성 중인 배포 양식과 입력값도 사라집니다."
            } else {
                "직접 배포 결과를 확인하지 못했습니다. 배포 관리에서 결과를 다시 조회하세요."
            });
        }
        if self.edit.is_some() {
            Some("작성 중인 배포 양식과 입력값이 사라집니다.")
        } else if self.busy {
            Some("진행 중인 배포 요청의 결과를 이 창에서 확인할 수 없게 됩니다.")
        } else {
            None
        }
    }

    pub(super) fn showing_form(&self) -> bool {
        self.pending.is_some() || self.edit.is_some()
    }

    pub(super) fn cancel_confirmation(&mut self) {
        self.pending = None;
        self.delete_preview = None;
        self.review_origin = None;
        if let Some(edit) = &mut self.edit {
            edit.cancel_discard();
        }
    }

    fn close_check(&mut self) {
        self.check = None;
        self.message.clear();
    }

    fn reset_info(&mut self) {
        self.copied_endpoint = None;
        self.delete_preview = None;
        self.error.clear();
        self.close_check();
        self.log = None;
        self.pending = None;
        self.review_origin = None;
        self.scroll.set_offset(Default::default());
    }

    fn show(
        &mut self,
        result: Response,
        history: Option<HistoryLink>,
        cx: &mut Context<Dashboard>,
    ) {
        let history = history.map(|link| link.with_result(&result));
        self.error = result.error;
        self.delete_preview = result
            .delete_preview
            .filter(|_| matches!(self.pending, Some(Request::Delete { .. })))
            .map(|preview| project_delete_preview::Inventory::new(preview, &self.scroll, cx));
        if self.unconfirmed && !self.error.is_empty() {
            return;
        }
        self.message = result.message;
        // 이력에서 연 로그는 조회가 실패해도 닫을 때 원래 위치로 돌아가야 한다.
        self.log = (!result.log.is_empty() || history.is_some())
            .then(|| Viewer::new(&result.log, history, cx));
        if let Some(list) = result.projects {
            self.docker_sudo = result.docker_sudo;
            self.unconfirmed = false;
            self.versions = Default::default();
            if self
                .selected
                .as_ref()
                .is_some_and(|name| !list.iter().any(|p| p.name == *name))
            {
                // 삭제 직후 또는 결과를 다시 조회한 뒤 사라진 프로젝트의 상세·이력에서 벗어난다.
                self.selected = None;
                self.timeline = None;
                self.cursor = Default::default();
                self.list_offset = Default::default();
                self.clear_filter(cx);
            }
            self.list = Some(list);
            self.list_read = Some(ListRead {
                at: time::OffsetDateTime::now_utc(),
                refresh_failed: false,
            });
            self.edit = None;
            self.images = false;
        }
        if let (Some(branches), Some(edit)) = (result.branches, &mut self.edit) {
            edit.offer_branches(branches, cx);
        }
        self.scroll.set_offset(Default::default());
    }
}

// 실행 직후 응답이 유실되면 기존 상태로 작업을 반복하지 않는다.
// 작성 중인 양식은 목록 조회 시 닫히므로 사용자가 먼저 취소할 때까지 보존한다.
fn allowed_during_recovery(req: &Request, editing: bool) -> bool {
    match req {
        Request::List => !editing,
        Request::Branches { .. } => editing,
        _ => false,
    }
}

fn runtime_badge(state: Runtime) -> Div {
    let (title, color) = match state {
        Runtime::Running => ("실행 중", GREEN),
        Runtime::Partial => ("일부 실행 또는 상태 확인 필요", ORANGE),
        Runtime::Stopped => ("정지", MUTED),
        Runtime::Missing => ("컨테이너 없음", ORANGE),
        Runtime::Conflict => ("관리 대상 불일치", ORANGE),
    };
    row()
        .gap(px(6.))
        .child(dot(color))
        .child(label(title, 12., color))
}

fn control(id: impl Into<gpui::ElementId>, title: &'static str, active: bool) -> Stateful<Div> {
    button(id, title, active)
        .border_1()
        .border_color(rgb(if active { 0xc7d9ff } else { LINE }))
}

fn delete_control(
    id: impl Into<gpui::ElementId>,
    title: &'static str,
    confirm: bool,
) -> Stateful<Div> {
    const RED: u32 = 0xb22e36;
    row()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(title)
        .h(px(30.))
        .px(px(11.))
        .rounded(px(7.))
        .cursor_pointer()
        .border_1()
        .border_color(rgb(if confirm { RED } else { 0xf1b9b8 }))
        .bg(rgb(if confirm { RED } else { 0xfff0ee }))
        .hover(move |s| s.bg(rgb(if confirm { 0x94252e } else { 0xffdfdc })))
        .child(
            label(title, 12., if confirm { 0xffffff } else { RED })
                .font_weight(FontWeight::SEMIBOLD),
        )
}

struct DeleteAttempt {
    name: String,
    generation: String,
    last_event: String,
    problem: &'static str,
    awaiting_list: bool,
}

// 서버 응답 원문은 보관하지 않고 실행 모듈에서 확인할 수 있는 단계만 남긴다.
fn delete_problem(error: &str) -> &'static str {
    let step = error
        .strip_suffix(" 실패")
        .or_else(|| error.strip_suffix(" 시간 초과"))
        .unwrap_or(error);
    match step {
        "프로젝트 중지" => "컨테이너 중지 단계에서 문제가 발생했습니다.",
        "프로젝트 컨테이너 삭제" => "컨테이너 삭제 단계에서 문제가 발생했습니다.",
        "프로젝트 네트워크 삭제" => "전용 네트워크 삭제 단계에서 문제가 발생했습니다.",
        "배포 전용 태그 재확인"
        | "배포 전용 이미지 태그 삭제"
        | "배포 이미지 태그가 변경됐습니다. Docker에서 확인하세요." => {
            "배포 전용 태그를 확인하거나 정리하지 못했습니다."
        }
        "자동 배포 중지" => {
            "자동 배포 타이머를 중지하지 못했습니다. 게스트에서 타이머 상태를 확인하세요."
        }
        "자동 배포 설정 정리" => "자동 배포 설정 정리 단계에서 문제가 발생했습니다.",
        "도메인 프록시 확인"
        | "전용 프록시 설정이 다릅니다. 다른 도메인과 Caddy 설정을 확인하세요."
        | "같은 이름의 외부 프록시가 있습니다. 기존 프록시를 유지합니다." => {
            "전용 프록시를 확인하지 못했습니다. Caddy 설정과 다른 사이트를 확인하세요."
        }
        "전용 프록시 종료" => {
            "전용 프록시 삭제 결과를 확인하지 못했습니다. 실행 상태를 확인하세요."
        }
        "도메인 및 인증서 설정 반영" | "전용 프록시 설정 복원" => {
            "프록시 설정 반영 또는 복원에 실패했습니다. 다른 사이트의 연결도 확인하세요."
        }
        "데이터 볼륨 목록 확인"
        | "데이터 볼륨 소유 확인"
        | "데이터 볼륨 사용 확인"
        | "프로젝트 데이터 볼륨 삭제"
        | "볼륨 상태가 변경되었습니다. 다시 확인하세요." => {
            "데이터 볼륨을 확인하거나 정리하지 못했습니다."
        }
        "원본 이미지 사용 확인"
        | "다른 컨테이너의 이미지 사용 확인"
        | "원본 태그 재확인"
        | "로컬 원본 이미지 삭제" => "원본 이미지 태그를 확인하거나 정리하지 못했습니다.",
        _ => "게스트가 삭제 오류를 반환했습니다.",
    }
}

impl DeleteAttempt {
    fn for_request(req: &Request) -> Option<Self> {
        let Request::Delete {
            name,
            generation,
            last_event,
            ..
        } = req
        else {
            return None;
        };
        Some(Self {
            name: name.clone(),
            generation: generation.clone(),
            last_event: last_event.clone(),
            problem: "응답이 끊겨 삭제 결과를 확인하지 못했습니다.",
            awaiting_list: true,
        })
    }

    fn matches(&self, project: &Project) -> bool {
        // 같은 이름으로 새로 만든 프로젝트에는 경고를 넘기지 않는다.
        // 첫 배포 실패로 활성 설정이 없으면 이력 ID만으로 구분할 수 있다.
        let same_generation = !self.generation.is_empty()
            && project
                .config
                .as_ref()
                .is_some_and(|s| s.generation == self.generation);
        self.name == project.name
            && (same_generation || project.history.iter().any(|e| e.id == self.last_event))
    }
}

// 이번 삭제가 일부만 처리됐을 수 있으면 새 목록을 받기 전까지 이전 상태로 조작하지 않는다.
fn update_delete_warnings(
    warnings: &mut Vec<DeleteAttempt>,
    attempt: Option<DeleteAttempt>,
    reply: &Result<Response, &'static str>,
) -> bool {
    match reply {
        Ok(report) if report.error.is_empty() => {
            if let Some(list) = &report.projects {
                warnings.retain_mut(|w| {
                    w.awaiting_list = false;
                    list.iter().any(|p| w.matches(p))
                });
            }
        }
        // 게스트의 오류 응답과 실행 승인 뒤 응답 유실은 부분 삭제 가능성이 있다.
        Ok(_) | Err(crate::ssh::deploy::UNKNOWN) => {
            if let Some(mut attempt) = attempt {
                if let Ok(report) = reply {
                    attempt.problem = delete_problem(&report.error);
                }
                warnings.retain(|w| w.name != attempt.name);
                warnings.push(attempt);
                return true;
            }
        }
        Err(_) => {}
    }
    false
}

#[derive(Clone, Copy)]
enum DeleteResource {
    Volumes,
    Images,
}

impl DeleteResource {
    fn toggle(self, request: &mut Request) {
        if let Request::Delete {
            delete_volumes,
            delete_images,
            ..
        } = request
        {
            let selected = match self {
                Self::Volumes => delete_volumes,
                Self::Images => delete_images,
            };
            *selected = !*selected;
        }
    }

    fn action(self, selected: bool) -> &'static str {
        match (self, selected) {
            (_, false) => "보존",
            (Self::Volumes, true) => "영구 삭제",
            (Self::Images, true) => "조건부 정리",
        }
    }

    fn checkbox(self, selected: bool, cx: &Context<Dashboard>) -> Stateful<Div> {
        let (id, title, detail) = match self {
            Self::Volumes => (
                "delete-project-volumes",
                "전용 데이터 볼륨",
                "선택하면 이름 있는 전용 볼륨과 데이터를 지웁니다. 외부 컨테이너가 쓰거나 소유권이 불분명하면 서비스 중지 전에 프로젝트 삭제를 중단합니다. 보존한 볼륨 때문에 같은 프로젝트 이름을 쓸 수 없으면 다른 이름으로 배포하세요.",
            ),
            Self::Images => (
                "delete-project-images",
                "원본 이미지의 로컬 태그",
                "선택하면 이 게스트에서 원본 태그를 정리합니다. 다이제스트로 지정한 이미지, 다른 태그나 컨테이너가 쓰는 이미지, 배포 때와 다른 이미지를 가리키는 태그는 제외합니다.",
            ),
        };
        let action = self.action(selected);
        let color = if selected { 0xb22e36 } else { MUTED };
        row()
            .id(id)
            .role(gpui::Role::CheckBox)
            .aria_label(format!("{title} · {action} · {detail}"))
            .aria_toggled(selected.into())
            .gap(px(10.))
            .p(px(10.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if selected { 0xf1b9b8 } else { LINE }))
            .bg(rgb(if selected { 0xfff0ee } else { 0xffffff }))
            .hover(move |s| s.border_color(rgb(color)))
            .cursor_pointer()
            .child(
                row()
                    .size(px(16.))
                    .flex_shrink_0()
                    .justify_center()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(color))
                    .when(selected, |v| {
                        v.bg(rgb(color)).child(label("✓", 12., 0xffffff))
                    }),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(bold(title, 13.))
                    .child(label(detail, 12., MUTED)),
            )
            .child(
                label(action, 12., color)
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 1
                    && let Some(request) = this.projects.pending.as_mut()
                {
                    self.toggle(request);
                    cx.notify();
                }
            }))
    }
}

fn delete_title(volumes: bool, images: bool) -> &'static str {
    match (volumes, images) {
        (false, false) => "프로젝트 영구 삭제",
        (true, false) => "프로젝트와 볼륨 영구 삭제",
        (false, true) => "프로젝트 영구 삭제 및 로컬 태그 정리",
        (true, true) => "프로젝트·볼륨 영구 삭제 및 로컬 태그 정리",
    }
}

impl Dashboard {
    pub(super) fn load_guest_projects(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let p = &self.projects;
        if p.edit.is_none() && p.pending.is_none() && (refresh || p.list.is_none()) {
            self.project_request(Request::List, cx);
        }
    }

    fn project_target(&self, cx: &gpui::App) -> String {
        let model = self.monitor.read(cx);
        if model.pve.active {
            return self
                .pve
                .current(model)
                .map_or_else(|| "선택한 게스트".into(), |i| i.guest.label());
        }
        "G10".into()
    }

    fn project_uses_sudo(&self, cx: &gpui::App) -> bool {
        self.projects.docker_sudo
            && self
                .pve
                .route(self.monitor.read(cx))
                .is_some_and(|route| route.vm.is_some() && self.projects.loaded_for(&route.session))
    }

    fn project_list_read(&self, cx: &gpui::App) -> Option<ListRead> {
        let read = self.projects.list_read?;
        let model = self.monitor.read(cx);
        let session = if model.pve.active {
            self.pve.route(model)?.session
        } else {
            Arc::downgrade(&model.live.as_ref()?.session)
        };
        self.projects.loaded_for(&session).then_some(read)
    }

    fn project_request(&mut self, req: Request, cx: &mut Context<Self>) {
        if self.projects.busy || self.page != Page::Deployments {
            return;
        }
        if self.projects.unconfirmed && !allowed_during_recovery(&req, self.projects.edit.is_some())
        {
            return;
        }
        let history = self.projects.history_link(&req);
        let deletion = DeleteAttempt::for_request(&req);
        if let Request::DeletePreview {
            name,
            generation,
            last_event,
        } = &req
        {
            // 확인 화면과 사용자가 고른 옵션은 유지하되 이전 조회값은 즉시 지운다.
            if !self.monitor.read(cx).pve.active
                || self.projects.selected.as_ref() != Some(name)
                || !matches!(&self.projects.pending, Some(Request::Delete {
                    name: project, generation: version, last_event: event, ..
                }) if (project, version, event) == (name, generation, last_event))
            {
                return;
            }
            self.projects.delete_preview = None;
            self.projects.error.clear();
            self.projects.scroll.set_offset(Default::default());
        } else {
            self.projects.reset_info();
        }
        self.projects.check = project_update::Check::for_request(&req);
        let model = self.monitor.read(cx);
        let change = req.change().map(|(name, _)| name.to_owned());
        let listing = matches!(req, Request::List);
        let returns_list = listing || change.is_some();
        let (session, task) = if model.pve.active {
            let Some(route) = self.pve.route(model).filter(|_| self.delivery.native()) else {
                if listing {
                    self.projects.mark_list_stale();
                }
                self.projects.error = "게스트의 연결 상태를 확인하세요.".into();
                cx.notify();
                return;
            };
            let session = route.session.clone();
            let loaded = self.projects.loaded_for(&session);
            if !matches!(req, Request::List) && !loaded {
                self.projects = State::new(cx);
                self.projects.error = "대상이 바뀌었습니다. 프로젝트를 다시 불러오세요.".into();
                cx.notify();
                return;
            }
            // 새 세션의 목록 요청이 실패해도 이전 VM의 목록과 권한을 재사용하지 않는다.
            if !loaded && self.projects.list.is_some() {
                self.projects = State::new(cx);
            }
            let docker_sudo = loaded && route.vm.is_some() && self.projects.docker_sudo;
            let task = cx
                .background_executor()
                .spawn(async move { crate::ssh::deploy::send(route, req, docker_sudo) });
            (session, task)
        } else {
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
                if listing {
                    self.projects.mark_list_stale();
                }
                self.projects.error = "G10 연결과 Docker 상태를 확인하고 갱신을 재개하세요.".into();
                cx.notify();
                return;
            }
            if change.is_some()
                && let Some(reason) = live.control_blocker()
            {
                self.projects.error = reason.into();
                cx.notify();
                return;
            }
            let session = Arc::downgrade(&live.session);
            if self
                .projects
                .target
                .as_ref()
                .is_some_and(|s| !s.ptr_eq(&session))
            {
                self.projects = State::new(cx);
                self.projects.error = "G10 연결이 변경됐습니다. 프로젝트를 다시 불러오세요.".into();
                cx.notify();
                return;
            }
            let task = cx
                .background_executor()
                .spawn(async move { deploy_client::send(&profile, req) });
            (session, task)
        };
        if change.is_some() {
            self.projects.selected = change;
        }
        self.projects.target = Some(session.clone());
        self.projects.busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let mut reply = task.await;
            let _ = view.update(cx, |this, cx| {
                // 이전 게스트의 응답이 새 대상의 입력이나 진행 상태를 덮지 않게 한다.
                if !this
                    .projects
                    .target
                    .as_ref()
                    .is_some_and(|s| s.ptr_eq(&session))
                {
                    return;
                }
                this.projects.busy = false;
                if session.upgrade().is_none() {
                    this.projects = State::new(cx);
                    this.projects.error = "연결이 변경됐습니다. 프로젝트를 다시 불러오세요.".into();
                } else {
                    if let Ok(report) = &mut reply {
                        // 로그·브랜치 등의 응답에 목록이 섞여도 기존 목록과 조회 시각을 유지한다.
                        if !returns_list || !report.error.is_empty() {
                            report.projects = None;
                        } else if listing && report.projects.is_none() {
                            report.error = "응답에 프로젝트 목록이 없습니다.".into();
                        }
                    }
                    if listing && !reply.as_ref().is_ok_and(|r| r.projects.is_some()) {
                        this.projects.mark_list_stale();
                    }
                    if update_delete_warnings(&mut this.projects.delete_warnings, deletion, &reply)
                    {
                        this.projects.unconfirmed = true;
                    }
                    match reply {
                        Ok(report) => this.projects.show(report, history, cx),
                        Err(crate::ssh::deploy::UNKNOWN) => {
                            this.projects.unconfirmed = true;
                            this.projects.scroll.set_offset(Default::default());
                        }
                        Err(reason) if history.is_some() => this.projects.show(
                            Response {
                                error: reason.into(),
                                ..Default::default()
                            },
                            history,
                            cx,
                        ),
                        Err(reason) => this.projects.error = reason.into(),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn review_project(&mut self, request: Request, w: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.projects;
        if p.unconfirmed {
            return;
        }
        let origin = ReviewOrigin {
            variable_page: None,
            offset: p.scroll.offset(),
            focus: p.edit.as_ref().and_then(|_| w.focused(cx)),
        };
        p.reset_info();
        p.review_origin = Some(origin);
        p.pending = Some(request);
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn back_from_project_review(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.projects;
        let Some(request) = p.pending.take() else {
            return;
        };
        if matches!(request, Request::Delete { .. }) {
            p.delete_preview = None;
            p.error.clear();
        }
        let origin = p.review_origin.take();
        if let Some(place) = &origin {
            p.scroll.set_offset(place.offset);
        }
        let focus = origin.and_then(|place| place.focus);
        w.focus(focus.as_ref().unwrap_or(&self.focus), cx);
        cx.notify();
    }

    fn project_button(
        &self,
        id: impl Into<gpui::ElementId>,
        title: &'static str,
        req: Request,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let action = if matches!(req, Request::Delete { .. }) {
            delete_control(id, title, false)
        } else {
            control(id, title, false)
        };
        action.on_click(cx.listener(move |this, _, w, cx| {
            if this.projects.busy {
                return;
            }
            if req.change().is_some() {
                this.review_project(req.clone(), w, cx);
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

    pub(super) fn live_projects(
        &self,
        s: Option<&Snapshot>,
        w: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let p = &self.projects;
        let mut area = col().w_full().gap(px(12.)).flex_shrink_0();
        if p.busy && matches!(p.pending, Some(Request::Delete { .. })) {
            return area.child(
                card()
                    .p(px(22.))
                    .gap(px(9.))
                    .child(bold(
                        format!("{}  ·  삭제 대상 조회 중", self.project_target(cx)),
                        15.,
                    ))
                    .child(label(
                        "컨테이너와 저장된 자원을 확인하고 있습니다. 삭제는 실행하지 않습니다.",
                        12.,
                        MUTED,
                    )),
            );
        }
        if p.busy {
            return area.child(card().p(px(22.)).gap(px(9.))
                .child(bold(format!("{}  ·  요청 처리 중", self.project_target(cx)), 15.))
                .child(label("빌드와 상태 확인에는 몇 분이 걸릴 수 있습니다. 다른 메뉴를 열어도 작업은 계속됩니다.",12.,MUTED)));
        }
        if let Some(request) = &p.pending {
            return area.child(self.project_confirmation(request, cx));
        }
        // 직접 배포의 사전 검사가 실패해도 기존 서비스는 별도로 조회할 수 있다.
        if s.is_none() && p.list.is_none() && !p.error.is_empty() && !p.unconfirmed {
            let permission = if self
                .pve
                .route(self.monitor.read(cx))
                .is_some_and(|r| r.vm.is_some())
            {
                "VM의 SSH 계정이 직접 또는 비밀번호 없는 sudo로 Docker와 Compose를 실행할 수 있는지 확인하세요."
            } else {
                "직접 배포하려면 SSH 계정으로 Docker와 Compose를 실행할 수 있어야 합니다."
            };
            return area.child(
                card()
                    .gap(px(12.))
                    .p(px(17.))
                    .child(bold("직접 배포를 준비할 수 없습니다", 15.))
                    .child(label(p.error.clone(), 13., ORANGE))
                    .child(label(permission, 13., INK))
                    .child(label(
                        "기존 Dokploy 서비스와 컨테이너는 실행 현황에서 별도로 조회할 수 있습니다.",
                        13.,
                        MUTED,
                    ))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(control("show-runtime", "실행 현황 보기", true).on_click(
                                cx.listener(|this, _, w, cx| this.show_guest_runtime(w, cx)),
                            ))
                            .child(self.project_button(
                                "load-projects",
                                "직접 배포 다시 확인",
                                Request::List,
                                cx,
                            ))
                            .child(control("guest-settings", "연결 설정", false).on_click(
                                cx.listener(|this, _, w, cx| {
                                    this.guest_navigate(Page::Overview, w, cx)
                                }),
                            )),
                    ),
            );
        }
        if !p.error.is_empty() {
            area = area.child(label(p.error.clone(), 13., ORANGE));
        }
        if p.unconfirmed {
            let name = p.selected.as_deref().unwrap_or("프로젝트");
            let guidance = match p.delete_warnings.iter().find(|w| w.awaiting_list && w.name == name) {
                Some(w) => format!("{} 삭제 시도는 배포 이력에 남지 않습니다. 목록을 다시 조회해 프로젝트와 남은 자원을 확인하세요.", w.problem),
                None => "작업의 일부 또는 전부가 처리됐을 수 있습니다. 다시 실행하기 전에 최근 이력과 컨테이너 상태를 확인하세요.".to_owned(),
            };
            let notice = card()
                .p(px(16.))
                .gap(px(8.))
                .child(bold(format!("{}  /  {name}", self.project_target(cx)), 14.))
                .child(bold("작업 후 상태를 다시 확인하세요", 16.).text_color(rgb(ORANGE)))
                .child(label(guidance, 13., INK));
            if p.edit.is_none() {
                return area.child(notice.child(row().justify_end().child(self.project_button(
                    "check-project-result",
                    "결과 다시 조회",
                    Request::List,
                    cx,
                ))));
            }
            area = area.child(notice.child(label(
                "입력 내용은 남아 있습니다. 양식을 취소하면 결과를 다시 조회할 수 있습니다.",
                12.,
                MUTED,
            )));
        }
        if let Some(form) = &p.edit {
            return area.child(self.render_editor(form, w, cx));
        }
        if let Some(log) = &p.log {
            return area.child(log.view(p, w, cx));
        }
        let mut bar = row().gap(px(7.)).flex_wrap();
        if s.is_some() {
            for (images, title) in [(false, "프로젝트"), (true, "사용 중인 이미지")] {
                bar = bar.child(
                    control(title, title, p.images == images).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.projects.reset_info();
                            this.projects.images = images;
                            this.projects.timeline = None;
                            this.projects.selected = None;
                            cx.notify();
                        },
                    )),
                );
            }
        } else {
            bar = bar
                .child(icon(deployment_page::CLOUD, CPU, 17.))
                .child(label(
                    if p.list.is_some() {
                        "SSH 직접 배포"
                    } else {
                        "SSH 직접 배포  ·  API 키 없이 사용"
                    },
                    13.,
                    INK,
                ))
                .when(self.project_uses_sudo(cx), |bar| {
                    bar.child(label("Docker · sudo", 12., ORANGE))
                });
        }
        if !p.images || s.is_none() {
            if p.selected.is_none() && p.list.is_some() {
                bar = bar.child(
                    control(
                        "recent-events",
                        if p.timeline.is_some() {
                            "‹ 프로젝트 목록"
                        } else {
                            "최근 이력"
                        },
                        p.timeline.is_some(),
                    )
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_history(w, cx))),
                );
            }
            if p.list.is_some() {
                bar = bar.child(self.project_time_controls(cx));
            }
            bar = bar.child(
                self.project_button(
                    "load-projects",
                    if p.list.is_some() {
                        "목록 새로고침"
                    } else if s.is_some() {
                        "G10에서 불러오기"
                    } else {
                        "다시 연결"
                    },
                    Request::List,
                    cx,
                )
                .ml_auto(),
            );
            if s.is_some() || p.list.is_some() {
                bar = bar.child(control("new-project", "＋ 새 프로젝트", true).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.projects.selected = None;
                        this.project_form(cx);
                    }),
                ));
            } else {
                bar = bar.child(control("guest-access", "연결 설정", false).on_click(
                    cx.listener(|this, _, w, cx| this.guest_navigate(Page::Overview, w, cx)),
                ));
            }
        }
        area = area.child(bar);
        if let Some(check) = &p.check
            && p.error.is_empty()
        {
            area = area.child(check.view(&p.message, cx));
        } else if !p.message.is_empty() {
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
        if p.images
            && let Some(s) = s
        {
            return area.child(self.live_deployments(s, cx));
        }
        let read = self.project_list_read(cx);
        if let Some(read) = read {
            area = area.child(read.view(p.zone));
        }
        if let Some(project) = p
            .list
            .iter()
            .flatten()
            .find(|item| p.selected.as_ref() == Some(&item.name))
        {
            return area.child(self.project_detail(project, cx));
        }
        if let (Some(history), Some(list)) = (&p.timeline, &p.list) {
            return area.child(self.project_history(history, list, cx));
        }
        if let Some(list) = p.list.as_ref().filter(|v| !v.is_empty()) {
            return area.child(self.project_list(list, w, cx));
        }
        let prompt = match (p.list.is_none(), s.is_some()) {
            (true, false) => {
                "프로젝트를 불러오려면 게스트의 SSH 연결과 Docker Compose 설치를 확인하세요."
            }
            (true, true) => "G10에서 기존 프로젝트를 불러오거나 새 프로젝트를 만드세요.",
            (false, _) if read.is_some_and(|r| r.refresh_failed) => {
                "마지막 조회 때는 등록된 프로젝트가 없었습니다. 현재 목록은 확인하지 못했습니다."
            }
            (false, _) => {
                "등록된 프로젝트가 없습니다. GitHub 저장소, 이미지 또는 Compose로 시작하세요."
            }
        };
        area.child(card().gap(px(12.)).p(px(17.))
            .child(bold("배포 프로젝트", 15.))
            .child(label(prompt, 13., INK))
            .child(label(if s.is_some() {
                "앱으로 배포한 프로젝트만 표시합니다. 기존 컨테이너는 ‘사용 중인 이미지’에서 확인하세요."
            } else {
                "이 앱에서 배포한 프로젝트만 관리합니다. 기존 Dokploy 서비스는 ‘실행 현황’에서 확인하세요."
            }, 12., MUTED)))
    }

    fn project_detail(&self, project: &Project, cx: &Context<Self>) -> Div {
        let name = &project.name;
        let allowed = project.runtime != Some(Runtime::Conflict);
        let mut detail =
            card().p(px(16.)).gap(px(12.)).child(
                row()
                    .gap(px(9.))
                    .child(
                        control(
                            "projects-back",
                            if self.projects.timeline.is_some() {
                                "‹ 이력"
                            } else {
                                "‹ 목록"
                            },
                            false,
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            this.projects.return_to_list(w, &this.focus, cx);
                            cx.notify();
                        })),
                    )
                    .child(bold(name.clone(), 16.).truncate().flex_1())
                    .when_some(project.runtime, |r, state| r.child(runtime_badge(state)))
                    .when_some(
                        self.projects
                            .target
                            .clone()
                            .filter(|_| project.runtime.is_some()),
                        |r, session| {
                            if self.delivery.reading_runtime() {
                                return r.child(label("컨테이너 조회 중", 12., MUTED));
                            }
                            let name = name.clone();
                            r.child(
                                control("project-containers", "컨테이너 보기", false).on_click(
                                    cx.listener(move |this, _, w, cx| {
                                        if this.page == Page::Deployments
                                            && this.projects.selected.as_ref() == Some(&name)
                                            && this
                                                .pve
                                                .route(this.monitor.read(cx))
                                                .is_some_and(|route| session.ptr_eq(&route.session))
                                        {
                                            this.view_project_containers(&name, w, cx);
                                        }
                                    }),
                                ),
                            )
                        },
                    )
                    .when(allowed, |r| {
                        r.child(control("edit-release", "설정 및 배포", true).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.project_form(cx);
                            }),
                        ))
                    }),
            );
        if let Some(attempt) = self
            .projects
            .delete_warnings
            .iter()
            .find(|w| w.matches(project))
        {
            let next = if project.deletion_ids().is_some() {
                "일부 자원이 이미 삭제됐을 수 있습니다. ‘프로젝트 삭제’에서 ‘삭제 대상 조회’로 남은 항목을 확인하세요."
            } else {
                "일부 자원이 이미 삭제됐을 수 있습니다. 실행 현황에서 컨테이너 상태를 확인하세요."
            };
            detail = detail.child(
                col()
                    .gap(px(4.))
                    .child(bold("이 창의 마지막 삭제 시도", 13.).text_color(rgb(ORANGE)))
                    .child(label(attempt.problem, 13., INK))
                    .child(label(next, 12., MUTED)),
            );
        }
        if let Some(notice) = self.project_failure_notice(project, cx) {
            detail = detail.child(notice);
        }
        if !allowed {
            detail = detail.child(label("현재 배포와 소유자 또는 버전이 다른 컨테이너가 있습니다. 실행 현황에서 확인하세요.", 13., ORANGE));
        }
        if let Some(s) = &project.config {
            detail = detail.child(self.project_summary(s, cx)).child(
                row()
                    .gap(px(7.))
                    .flex_wrap()
                    .child(self.project_button(
                        "check-release",
                        "버전 확인",
                        Request::Check { name: name.clone() },
                        cx,
                    ))
                    .when(allowed, |r| {
                        r.child(self.project_button(
                            "update-release",
                            "최신 버전 배포",
                            Request::Update {
                                name: name.clone(),
                                generation: s.generation.clone(),
                            },
                            cx,
                        ))
                    })
                    .when(allowed && project.runtime.is_some(), |r| {
                        let r = r.child(self.project_button(
                            "redeploy-project",
                            "재배포",
                            Request::Redeploy {
                                name: name.clone(),
                                generation: s.generation.clone(),
                            },
                            cx,
                        ));
                        r.when(
                            matches!(project.runtime, Some(Runtime::Stopped | Runtime::Partial)),
                            |r| {
                                r.child(self.project_button(
                                    "start-project",
                                    "시작",
                                    Request::Start {
                                        name: name.clone(),
                                        generation: s.generation.clone(),
                                    },
                                    cx,
                                ))
                            },
                        )
                        .when(
                            !s.auto
                                && matches!(
                                    project.runtime,
                                    Some(Runtime::Running | Runtime::Partial)
                                ),
                            |r| {
                                r.child(self.project_button(
                                    "stop-project",
                                    "중지",
                                    Request::Stop {
                                        name: name.clone(),
                                        generation: s.generation.clone(),
                                    },
                                    cx,
                                ))
                            },
                        )
                    })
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
        if allowed && project.runtime.is_some() && self.monitor.read(cx).pve.active {
            if let Some(request) = project.delete_request() {
                detail = detail.child(
                    row()
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .pt(px(10.))
                        .gap(px(8.))
                        .flex_wrap()
                        .child(label(
                            "삭제한 프로젝트와 배포 이력은 복구할 수 없습니다.",
                            12.,
                            MUTED,
                        ))
                        .child(
                            self.project_button("delete-project", "프로젝트 삭제", request, cx)
                                .ml_auto(),
                        ),
                );
            } else {
                let reason = if project.config.as_ref().is_some_and(|s| s.auto) {
                    "서비스를 중지하거나 프로젝트를 삭제하려면 먼저 자동 배포를 중지하세요."
                } else {
                    "최신 배포 상태를 확인할 수 없어 삭제할 수 없습니다. 목록을 새로고침하세요."
                };
                detail = detail.child(label(reason, 12., MUTED));
            }
        }
        let versions = &self.projects.versions;
        detail = detail.child(versions.summary(project, self.projects.zone, cx));
        for (i, e) in project.history.iter().enumerate() {
            if !versions.show(project, e) {
                continue;
            }
            let current = project
                .config
                .as_ref()
                .is_some_and(|s| !s.release.is_empty() && s.release == e.release);
            detail = detail.child(
                row()
                    .gap(px(7.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(9.))
                    .child(versions.line(i, e, self.projects.zone, cx))
                    .when(current && project_versions::original(e), |r| {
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
                            .filter(|_| allowed && project_versions::previous(project, e)),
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
        let mut view = card().p(px(18.)).gap(px(12.)).child(bold(
            format!("{}  /  {name}  ·  {verb} 확인", self.project_target(cx)),
            16.,
        ));
        let project = self.projects.list.iter().flatten().find(|p| p.name == name);
        let mut can_confirm = true;
        let mut deletion_impact = None;
        if let Request::Delete {
            generation,
            last_event,
            delete_volumes,
            delete_images,
            ..
        } = req
        {
            can_confirm = self.projects.selected.as_deref() == Some(name)
                && self
                    .pve
                    .route(self.monitor.read(cx))
                    .is_some_and(|route| self.projects.loaded_for(&route.session))
                && project.and_then(Project::deletion_ids)
                    == Some((generation.as_str(), last_event.as_str()));
            if can_confirm {
                let retry = project
                    .is_some_and(|p| self.projects.delete_warnings.iter().any(|w| w.matches(p)));
                let inspection = self
                    .projects
                    .deletion_inspection(name, generation, last_event);
                deletion_impact = Some(inspection.impact(*delete_volumes, *delete_images));
                view = view
                    .when_some(project.and_then(|p| p.runtime), |v, state| v.child(runtime_badge(state)))
                    .child(bold("실행 중인 서비스가 있으면 중지합니다. 삭제한 프로젝트는 복구할 수 없습니다.", 14.).text_color(rgb(0xb22e36)))
                    .child(label("서비스 컨테이너, 전용 네트워크와 앱 전용 버전 태그를 삭제합니다.", 13., INK))
                    .child(label("프로젝트 설정, 환경 변수, 이력과 로그를 영구 삭제합니다.", 13., INK))
                    .when_some(project.and_then(|p| p.config.as_ref()).filter(|s| !s.domain.is_empty()), |v, spec| {
                        let domain = spec.domain.clone();
                        v.child(col().gap(px(4.))
                            .child(bold(format!("프로젝트 도메인  ·  {domain}"), 13.)
                                .min_w_0().truncate().id("delete-project-domain")
                                .tooltip(move |_, cx| cx.new(|_| console::ToolLabel(domain.clone().into())).into()))
                            .child(label("게스트의 경로를 해제합니다. Cloudflare DNS와 터널은 유지됩니다.", 12., MUTED)))
                    })
                    .when(retry, |v| {
                        v.child(label(
                            "이전 시도에서 일부 자원이 삭제됐을 수 있습니다. ‘보존’은 남은 볼륨과 이미지 태그에만 적용됩니다. 이미 삭제된 자원은 복원되지 않습니다.",
                            13.,
                            ORANGE,
                        ))
                    })
                    .when_some(project_delete_preview::request(req), |v, preview| {
                        v.child(self.deletion_inventory(preview, inspection, cx))
                    })
                    .child(bold("추가 삭제 항목", 13.))
                    .child(DeleteResource::Volumes.checkbox(*delete_volumes, cx))
                    .child(DeleteResource::Images.checkbox(*delete_images, cx))
                    .child(label("레지스트리의 이미지와 외부 DNS 레코드는 두 옵션에 관계없이 유지합니다.", 12., MUTED));
                if !self.projects.error.is_empty() {
                    can_confirm = false;
                    view = view.child(label(
                        "조회에 실패했습니다. 다시 조회하거나 취소한 뒤 목록을 새로고침하세요.",
                        12.,
                        ORANGE,
                    ));
                } else if !project_delete_preview::allows(
                    self.projects
                        .delete_preview
                        .as_ref()
                        .map(|view| &view.preview),
                    req,
                ) {
                    can_confirm = false;
                    view = view.child(label(
                        "확인할 수 없는 항목은 보존으로 바꾸거나 다시 조회하세요.",
                        12.,
                        ORANGE,
                    ));
                }
            } else {
                view = view.child(label(
                    "삭제 대상이나 배포 상태가 바뀌었습니다. 목록을 다시 조회하세요.",
                    13.,
                    ORANGE,
                ));
            }
        }
        if let Request::Publish {
            spec, generation, ..
        } = req
        {
            let previous = project.and_then(|p| p.config.as_ref());
            match project_review::baseline(previous, generation) {
                Ok(previous) => {
                    if previous.is_none()
                        && let Some(existing) = project
                        && let Some(note) = project_review::name_notice(
                            existing,
                            self.projects.selected.as_deref() == Some(name),
                        )
                    {
                        // 상세 화면과 같은 충돌이다. 활성 설정이 없어도 다른 컨테이너를 교체할 수 없다.
                        can_confirm = existing.runtime != Some(Runtime::Conflict);
                        view = view.child(label(note, 13., ORANGE));
                    }
                    if let Some(list) = &self.projects.list
                        && let Some(warning) = project_review::overlaps(list, name, spec, cx)
                    {
                        view = view.child(warning);
                    }
                    view = view.child(project_review::publish(
                        previous,
                        spec,
                        self.projects
                            .review_origin
                            .as_ref()
                            .and_then(|o| o.variable_page),
                        cx,
                    ));
                }
                Err(message) => {
                    can_confirm = false;
                    view = view.child(label(message, 13., ORANGE));
                }
            }
        }
        if let Request::Rollback { target, .. } = req
            && let Some(project) = project
        {
            view = view.child(project_review::rollback(
                project,
                target,
                self.projects.zone,
            ));
        }
        if let Request::Redeploy { generation, .. } = req {
            let saved = project.and_then(|p| p.config.as_ref());
            match project_review::baseline(saved, generation) {
                Ok(Some(spec)) if spec.domain.is_empty() => {}
                Ok(Some(spec))
                    if spec.domain.contains('.')
                        && !spec.domain.contains('_')
                        && crate::dns::domain(&spec.domain)
                        && spec.port >= 1024 =>
                {
                    let scheme = if spec.https { "https" } else { "http" };
                    let url = format!("{scheme}://{}", spec.domain);
                    let target = format!("127.0.0.1:{}", spec.port);
                    let route = format!("{url} → {target}");
                    view = view
                        .child(
                            row()
                                .id("redeploy-proxy-route")
                                .min_w_0()
                                .gap(px(8.))
                                .role(gpui::Role::Status)
                                .aria_label(route.clone())
                                .child(label(url, 13., CPU).min_w_0().truncate())
                                .child(label(format!("→ {target}"), 13., INK).flex_shrink_0())
                                .tooltip(move |_, cx| {
                                    cx.new(|_| console::ToolLabel(route.clone().into())).into()
                                }),
                        )
                        .child(label(
                            "전용 Caddy에 이 경로를 다시 적용합니다. 80·443 포트를 사용하며 DNS 레코드는 유지됩니다.",
                            13.,
                            ORANGE,
                        ));
                }
                _ => {
                    can_confirm = false;
                    view = view.child(label(
                        "저장된 배포 설정을 확인할 수 없습니다. 프로젝트 목록을 다시 조회하세요.",
                        13.,
                        ORANGE,
                    ));
                }
            }
        }
        let notice = match req {
            Request::Rollback { target, .. } => {
                let version = if project.is_some() { "선택한" } else { target.as_str() };
                format!("{version} 버전의 이미지와 환경 설정을 복원하고 자동 배포를 끕니다. 데이터 볼륨은 복원되지 않습니다.")
            },
            Request::Update {..} => "현재 브랜치와 이미지 태그에서 최신 버전을 가져와 다시 배포합니다.".into(),
            Request::Start {..} => "현재 프로젝트의 정지된 컨테이너를 시작합니다.".into(),
            Request::Stop {..} => "이 프로젝트의 모든 컨테이너가 중지되어 서비스가 끊깁니다. 데이터 볼륨은 유지됩니다.".into(),
            Request::Redeploy {..} => "현재 버전에 고정한 이미지와 저장된 환경 설정으로 컨테이너를 다시 만듭니다.".into(),
            Request::Pause {..} => "이 브랜치의 자동 배포를 중지합니다. 실행 중인 서비스는 유지됩니다.".into(),
            _ => String::new(),
        };
        if !notice.is_empty() {
            view = view.child(label(notice, 13., ORANGE));
        }
        if can_confirm && self.project_uses_sudo(cx) {
            let automatic = match req {
                Request::Publish { spec, .. } => spec.auto,
                Request::Update { .. } => project
                    .and_then(|p| p.config.as_ref())
                    .is_some_and(|s| s.auto),
                _ => false,
            };
            view = view.child(label(
                if automatic {
                    "승인하면 이 프로젝트의 Docker·Compose 작업에 기존 sudo 권한을 사용합니다. 자동 배포 타이머로 실행할 때도 같습니다."
                } else {
                    "승인하면 이 프로젝트의 Docker·Compose 작업에 기존 sudo 권한을 사용합니다."
                },
                13.,
                ORANGE,
            ));
        }
        if can_confirm
            && matches!(
                req,
                Request::Publish { .. }
                    | Request::Update { .. }
                    | Request::Rollback { .. }
                    | Request::Redeploy { .. }
            )
        {
            view = view.child(label("신뢰하는 소스만 배포하세요. 프로젝트의 코드가 서버에서 실행되며 교체 중 서비스가 잠시 끊길 수 있습니다.",13.,ORANGE));
        }
        if let Some(impact) = deletion_impact {
            view = view.child(impact);
        }
        view.child(
            row()
                .gap(px(8.))
                .justify_end()
                .child(
                    control("cancel-project", "취소  Esc", false).on_click(cx.listener(
                        |this, event: &ClickEvent, w, cx| {
                            if event.click_count() == 1 {
                                this.back_from_project_review(w, cx);
                            }
                        },
                    )),
                )
                .when(can_confirm, |v| {
                    let confirm = if let Request::Delete {
                        delete_volumes,
                        delete_images,
                        ..
                    } = req
                    {
                        delete_control(
                            "confirm-project",
                            delete_title(*delete_volumes, *delete_images),
                            true,
                        )
                    } else {
                        control("confirm-project", verb, true)
                    };
                    v.child(confirm.on_click(cx.listener(|this, event, _, cx| {
                        if let Some(req) = take_confirmed(&mut this.projects.pending, event) {
                            this.project_request(req, cx);
                        }
                    })))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DeleteAttempt, DeleteResource, ListRead, Project, Request, Response, Runtime, Zone,
        allowed_during_recovery, delete_title, update_delete_warnings,
    };
    use time::{OffsetDateTime, format_description::well_known::Rfc3339};

    #[test]
    fn list_read_caption_uses_the_successful_minute_across_korean_midnight() {
        for (at, utc, kst) in [
            (
                "2024-02-28T15:00:00Z",
                "2024-02-28 15:00 UTC",
                "2024-02-29 00:00 KST",
            ),
            (
                "2026-12-31T14:59:59Z",
                "2026-12-31 14:59 UTC",
                "2026-12-31 23:59 KST",
            ),
            (
                "2026-12-31T15:00:01Z",
                "2026-12-31 15:00 UTC",
                "2027-01-01 00:00 KST",
            ),
        ] {
            let mut read = ListRead {
                at: OffsetDateTime::parse(at, &Rfc3339).unwrap(),
                refresh_failed: false,
            };
            let original = read.caption(Zone::Utc);
            assert_eq!(original, format!("마지막 조회  ·  {utc}"));
            read.refresh_failed = true;
            assert_eq!(read.caption(Zone::Kst), format!("마지막 조회  ·  {kst}"));
            assert_eq!(read.caption(Zone::Utc), original);
        }
    }

    #[test]
    fn recovery_preserves_open_drafts_until_the_form_is_closed() {
        let branches = Request::Branches {
            source: "https://github.com/example/web.git".into(),
        };
        assert!(!allowed_during_recovery(&Request::List, true));
        assert!(allowed_during_recovery(&branches, true));
        assert!(allowed_during_recovery(&Request::List, false));
        assert!(!allowed_during_recovery(&branches, false));
    }

    #[test]
    fn recovery_blocks_both_publication_and_controls_from_the_previous_view() {
        let publish = Request::Publish {
            name: "web".into(),
            generation: String::new(),
            spec: Box::default(),
        };
        let stop = Request::Stop {
            name: "web".into(),
            generation: "previous".into(),
        };
        for editing in [false, true] {
            assert!(!allowed_during_recovery(&publish, editing));
            assert!(!allowed_during_recovery(&stop, editing));
        }
    }

    fn delete_project(name: &str) -> Project {
        serde_json::from_value(serde_json::json!({
            "name": name, "config": {"generation": "current"}, "runtime": "stopped",
            "history": [{"id":"latest","release":"rev","time":"","version":"","action":"배포","status":"성공"}]
        }))
        .unwrap()
    }

    #[test]
    fn deletion_choices_are_independent_and_only_apply_to_one_review() {
        let project = delete_project("web");
        let check = |request: &Request, volumes: bool, images: bool| {
            let Request::Delete {
                delete_volumes,
                delete_images,
                ..
            } = request
            else {
                panic!("프로젝트 삭제 요청이 필요합니다.");
            };
            let title = delete_title(*delete_volumes, *delete_images);
            assert_eq!(title.contains("볼륨"), volumes);
            assert_eq!(title.contains("로컬 태그"), images);
            assert!(title.contains("영구 삭제"));
            assert_eq!(title.ends_with("로컬 태그 정리"), images);
            let payload = serde_json::to_value(request).unwrap();
            assert_eq!(payload["delete_volumes"], volumes);
            assert_eq!(payload["delete_images"], images);
            assert_eq!(payload["generation"], "current");
            assert_eq!(payload["last_event"], "latest");
        };
        let mut request = project.delete_request().unwrap();
        check(&request, false, false);
        DeleteResource::Volumes.toggle(&mut request);
        check(&request, true, false);
        DeleteResource::Images.toggle(&mut request);
        check(&request, true, true);
        check(&project.delete_request().unwrap(), false, false);
        DeleteResource::Volumes.toggle(&mut request);
        check(&request, false, true);
        DeleteResource::Images.toggle(&mut request);
        check(&request, false, false);
    }

    fn list_reply(projects: Vec<Project>) -> Result<Response, &'static str> {
        Ok(Response {
            projects: Some(projects),
            ..Default::default()
        })
    }

    #[test]
    fn delete_problem_survives_failed_reload_without_becoming_a_deployment_event() {
        let mut warnings = Vec::new();
        let project = delete_project("web");
        let request = project.delete_request().unwrap();
        let failure = Ok(Response {
            error: "프로젝트 네트워크 삭제 실패".into(),
            ..Default::default()
        });
        assert!(update_delete_warnings(
            &mut warnings,
            DeleteAttempt::for_request(&request),
            &failure
        ));
        let failed_read = Err("조회 시간 초과");
        assert!(!update_delete_warnings(&mut warnings, None, &failed_read));
        assert!(warnings[0].awaiting_list);
        let list = list_reply(vec![project]);
        for _ in 0..2 {
            assert!(!update_delete_warnings(&mut warnings, None, &list));
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].problem.contains("네트워크 삭제"));
            assert!(!warnings[0].awaiting_list);
        }
        let lost = Err(crate::ssh::deploy::UNKNOWN);
        assert!(update_delete_warnings(
            &mut warnings,
            DeleteAttempt::for_request(&request),
            &lost
        ));
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].problem.contains("응답이 끊겨"));
        let mut replacement = delete_project("web");
        replacement.config.as_mut().unwrap().generation = "new".into();
        replacement.history[0].id = "new-event".into();
        update_delete_warnings(&mut warnings, None, &list_reply(vec![replacement]));
        assert!(warnings.is_empty());
    }

    #[test]
    fn only_recognized_delete_steps_are_carried_into_the_project_detail() {
        for (reason, stage) in [
            ("자동 배포 중지 시간 초과", "자동 배포 타이머"),
            ("도메인 프록시 확인 실패", "전용 프록시"),
            ("전용 프록시 종료 시간 초과", "프록시 삭제 결과"),
            ("전용 프록시 설정 복원 실패", "다른 사이트"),
            ("도메인 및 인증서 설정 반영 실패", "다른 사이트"),
            (
                "전용 프록시 설정이 다릅니다. 다른 도메인과 Caddy 설정을 확인하세요.",
                "다른 사이트",
            ),
            ("프로젝트 데이터 볼륨 삭제 시간 초과", "데이터 볼륨"),
            ("배포 전용 태그 재확인 실패", "배포 전용 태그"),
            ("로컬 원본 이미지 삭제 실패", "원본 이미지 태그"),
            ("프로젝트 컨테이너 삭제 실패", "컨테이너 삭제"),
        ] {
            assert!(super::delete_problem(reason).contains(stage));
        }
        assert_eq!(
            super::delete_problem("프로젝트 네트워크 삭제 실패\nexample-sensitive"),
            "게스트가 삭제 오류를 반환했습니다."
        );
    }

    #[test]
    fn failed_delete_keeps_the_warning_but_resets_both_choices_after_refresh() {
        let mut request = delete_project("web").delete_request().unwrap();
        DeleteResource::Volumes.toggle(&mut request);
        DeleteResource::Images.toggle(&mut request);
        let attempt = || DeleteAttempt::for_request(&request);
        let mut warnings = Vec::new();
        assert!(!update_delete_warnings(
            &mut warnings,
            attempt(),
            &Err("승인 전 연결 실패")
        ));
        assert!(warnings.is_empty());

        let failure = Ok(Response {
            error: "삭제 실패".into(),
            projects: Some(vec![]),
            ..Default::default()
        });
        assert!(update_delete_warnings(&mut warnings, attempt(), &failure));
        assert!(!update_delete_warnings(&mut warnings, None, &failure));
        assert!(!allowed_during_recovery(&request, false));
        assert!(allowed_during_recovery(&Request::List, false));
        let mut refreshed = delete_project("web");
        refreshed.runtime = Some(Runtime::Missing);
        refreshed.history[0].id = "older".into();
        let list = list_reply(vec![refreshed]);
        update_delete_warnings(&mut warnings, None, &list);
        let projects = list.unwrap().projects.unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].matches(&projects[0]));
        assert!(matches!(
            projects[0].delete_request(),
            Some(Request::Delete {
                delete_volumes: false,
                delete_images: false,
                ..
            })
        ));
    }

    #[test]
    fn only_an_actual_delete_error_requires_rechecking_the_previous_resources() {
        let project = delete_project("web");
        let delete = project.delete_request().unwrap();
        let preview = super::project_delete_preview::request(&delete).unwrap();
        let mut warnings = Vec::new();
        let reply = Ok(Response {
            error: "네트워크 정리 실패".into(),
            ..Default::default()
        });
        for request in [&preview, &Request::List] {
            assert!(!update_delete_warnings(
                &mut warnings,
                DeleteAttempt::for_request(request),
                &reply
            ));
        }
        assert!(warnings.is_empty());
        assert!(update_delete_warnings(
            &mut warnings,
            DeleteAttempt::for_request(&delete),
            &reply
        ));
        assert!(warnings[0].matches(&project));
        assert!(!update_delete_warnings(
            &mut warnings,
            DeleteAttempt::for_request(&delete),
            &list_reply(vec![])
        ));
        assert!(warnings.is_empty());
    }

    #[test]
    fn lost_delete_replies_are_tracked_per_project_until_replaced_or_removed() {
        let mut warnings = Vec::new();
        let mut web = delete_project("web");
        let api = delete_project("api");
        let attempt = |p: &Project| DeleteAttempt::for_request(&p.delete_request().unwrap());
        let lost = Err(crate::ssh::deploy::UNKNOWN);
        for project in [&web, &api, &web] {
            assert!(update_delete_warnings(
                &mut warnings,
                attempt(project),
                &lost
            ));
        }
        assert_eq!(warnings.len(), 2);
        web.config.as_mut().unwrap().generation = "new".into();
        web.history[0].id = "new".into();
        let list = list_reply(vec![web, delete_project("api")]);
        update_delete_warnings(&mut warnings, None, &list);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].matches(&api));
        update_delete_warnings(&mut warnings, attempt(&api), &list_reply(vec![]));
        assert!(warnings.is_empty());
    }

    #[test]
    fn failed_first_deployment_requires_a_shared_event_even_with_the_same_name() {
        let mut web = delete_project("web");
        web.config = None;
        web.runtime = Some(Runtime::Missing);
        web.history[0].status = "실패".into();
        let attempt = DeleteAttempt::for_request(&web.delete_request().unwrap()).unwrap();
        let mut next = delete_project("web");
        next.history[0].id = "other".into();
        next.history.extend(web.history);
        assert!(attempt.matches(&next));
        next.history.pop();
        assert!(!attempt.matches(&next));
    }
}
