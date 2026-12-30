//! Dokploy 세션은 현재 창과 게스트 선택의 수명에만 묶인다.
use super::*;
use crate::ssh::dokploy::{
    self, Action as Operation, Details, Kind, Project, Reply, Request, Revision, Session, Target,
};
use std::time::{Duration, Instant};

#[path = "dokploy_views.rs"]
mod views;

pub(super) struct Panel {
    key: Entity<Input>,
    port: Entity<Input>,
    search: Entity<Input>,
    session: Option<Arc<Session>>,
    data: Data,
}

#[derive(Default)]
struct Data {
    projects: Vec<Project>,
    filter: Option<Kind>,
    service_status: Option<HistoryStatus>,
    selected: Option<Target>,
    details: Option<Details>,
    history_filter: Option<HistoryStatus>,
    pending: Option<Operation>,
    busy: Option<&'static str>,
    watch: Option<Watch>,
    updated: Option<String>,
    notice: Option<String>,
    error: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum HistoryStatus {
    Success,
    Failed,
    InProgress,
    Canceled,
    Other,
}

struct Watch {
    action: Operation,
    previous: Option<String>,
    deadline: Instant,
    next: Instant,
}

impl Watch {
    fn finished(&self, revision: &Revision) -> bool {
        if revision.in_progress || revision.status == "running" {
            return false;
        }
        match self.action {
            Operation::Start => revision.status == "done",
            Operation::Stop => revision.status == "idle",
            Operation::Redeploy => revision.latest.is_some() && revision.latest != self.previous,
        }
    }
}

impl Panel {
    pub(super) fn connected(&self) -> bool {
        self.session.is_some()
    }

    pub(super) fn viewing_service(&self) -> bool {
        self.data.selected.is_some()
    }

    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "프로젝트, 환경, 서비스 검색", "", false);
        cx.observe(&search, |_, _, cx| cx.notify()).detach();
        Self {
            key: Input::secret(cx, "Dokploy API 키"),
            port: Input::new(cx, "포트", "3000", false),
            search,
            session: None,
            data: Data::default(),
        }
    }
    pub(super) fn disconnect(&mut self, cx: &mut gpui::App) {
        self.session = None;
        self.data = Data::default();
        self.key.update(cx, |f, c| f.set(String::new(), c));
        self.port.update(cx, |f, c| f.set("3000".into(), c));
        self.search.update(cx, |f, c| f.set(String::new(), c));
    }
    pub(super) fn dismiss(&mut self, cx: &mut gpui::App) {
        self.data.pending = None;
        if !self.key.read(cx).text.is_empty() {
            self.key.update(cx, |f, c| f.set(String::new(), c));
        }
    }
}

impl Data {
    fn showing_previous_catalog(&self) -> bool {
        // 목록을 요청할 때만 선택을 해제한다. 이력·제어 오류는 해당 서비스에만 표시한다.
        self.selected.is_none()
            && self.updated.is_some()
            && (self.busy.is_some() || self.error.is_some())
    }

    fn filtering_services(&self) -> bool {
        self.filter.is_some() || self.service_status.is_some()
    }

    fn can_review(&self, op: Operation) -> bool {
        self.busy.is_none()
            && self.watch.is_none()
            && self.selected.is_some()
            && self
                .details
                .as_ref()
                .is_some_and(|d| op.allowed(&d.revision))
    }

    fn confirmed(&mut self) -> Option<Request> {
        let action = self.pending.take()?;
        if !self.can_review(action) {
            return None;
        }
        Some(Request::Change {
            target: self.selected.clone()?,
            revision: self.details.as_ref()?.revision.clone(),
            action,
        })
    }

    fn begin(&mut self, req: &Request) -> bool {
        if self.busy.is_some() || self.pending.is_some() {
            return false;
        }
        self.error = None;
        self.busy = Some(match req {
            Request::List => {
                self.selected = None;
                self.details = None;
                self.history_filter = None;
                self.watch = None;
                self.notice = None;
                "프로젝트 조회 중"
            }
            Request::Read { target } => {
                if self.selected.as_ref() != Some(target) {
                    self.selected = Some(target.clone());
                    self.details = None;
                    self.history_filter = None;
                    self.notice = None;
                    self.watch = None;
                }
                "배포 이력 조회 중"
            }
            Request::Change {
                target,
                revision,
                action,
            } => {
                if self.selected.as_ref() != Some(target)
                    || !self.can_review(*action)
                    || self
                        .details
                        .as_ref()
                        .is_none_or(|d| d.revision != *revision)
                {
                    return false;
                }
                self.notice = None;
                "대상 확인 및 작업 요청 중"
            }
        });
        true
    }

    // 상태가 바뀌는 요청은 절대 반복하지 않는다. 접수된 뒤에는 이력 조회만 이어 간다.
    fn finish(&mut self, req: Request, result: crate::lab::Result<Reply>, now: Instant) {
        self.busy = None;
        self.pending = None;
        match (req, result) {
            (Request::List, Ok(Reply::Catalog { projects })) => {
                self.projects = projects;
                self.updated = Some(crate::ubuntu::clock(time::OffsetDateTime::now_utc()));
            }
            (Request::Read { target }, Ok(Reply::Detail { projects, detail }))
                if self.selected.as_ref() == Some(&target) =>
            {
                self.projects = projects;
                self.updated = Some(crate::ubuntu::clock(time::OffsetDateTime::now_utc()));
                if let Some(watch) = &mut self.watch {
                    if watch.finished(&detail.revision) {
                        self.notice = Some(match watch.action {
                            Operation::Start => {
                                "시작 요청 후 배포 완료 상태를 확인했습니다.".into()
                            }
                            Operation::Stop => "중지 요청 후 대기 상태를 확인했습니다.".into(),
                            Operation::Redeploy => {
                                match detail.history.first().map(|v| v.status.as_str()) {
                                    Some("done") => "새 배포가 완료되었습니다.".into(),
                                    Some("error") => {
                                        "새 배포가 실패했습니다. 배포 이력을 확인하세요.".into()
                                    }
                                    Some("cancelled" | "canceled") => {
                                        "새 배포가 취소되었습니다.".into()
                                    }
                                    _ => "새 배포 이력이 도착했습니다. 아래에서 결과를 확인하세요."
                                        .into(),
                                }
                            }
                        });
                        self.watch = None;
                    } else if now >= watch.deadline {
                        self.notice = Some(
                            "작업 결과를 아직 확인하지 못했습니다. 새로고침으로 다시 확인하세요."
                                .into(),
                        );
                        self.watch = None;
                    } else {
                        watch.next = now + Duration::from_secs(5);
                    }
                }
                self.details = Some(detail);
            }
            (
                Request::Change {
                    action, revision, ..
                },
                Ok(Reply::Accepted),
            ) => {
                self.notice = Some(format!(
                    "{} 요청이 접수되었습니다. 상태와 이력을 확인하고 있습니다.",
                    action.title()
                ));
                self.watch = Some(Watch {
                    action,
                    previous: revision.latest,
                    deadline: now + Duration::from_secs(180),
                    next: now,
                });
                self.details = None;
            }
            (_, failed) => {
                if self.watch.is_some() {
                    self.notice =
                        Some("작업은 접수됐습니다. 다시 실행하기 전에 상태를 확인하세요.".into());
                }
                self.error = Some(
                    failed
                        .err()
                        .unwrap_or("작업 결과가 일치하지 않습니다. 다시 조회하세요."),
                );
                self.details = None;
                self.watch = None;
            }
        }
    }
}

impl Dashboard {
    fn connect_dokploy(&mut self, cx: &mut Context<Self>) {
        let Some(route) = self.pve.route(self.monitor.read(cx)) else {
            return;
        };
        let panel = &mut self.dokploy;
        if panel.data.busy.is_some()
            || panel.session.is_some()
            || self.page != Page::Deployments
            || !self.delivery.api()
        {
            return;
        }
        let session = Session::new(
            route.session,
            &panel.port.read(cx).text,
            &panel.key.read(cx).text,
        );
        panel.key.update(cx, |field, c| field.set(String::new(), c));
        match session {
            Ok(s) => {
                panel.session = Some(Arc::new(s));
                self.request_dokploy(Request::List, cx);
            }
            Err(e) => {
                panel.data.error = Some(e);
                cx.notify();
            }
        }
    }

    pub(super) fn reload_dokploy(&mut self, cx: &mut Context<Self>) {
        let data = &self.dokploy.data;
        let req = match &data.selected {
            Some(target) => Request::Read {
                target: target.clone(),
            },
            None => Request::List,
        };
        self.request_dokploy(req, cx);
    }

    pub(super) fn follow_dokploy(&mut self, cx: &mut Context<Self>) {
        let d = &self.dokploy.data;
        if self.page != Page::Deployments
            || !self.delivery.api()
            || d.busy.is_some()
            || d.selected.is_none()
            || d.pending.is_some()
        {
            return;
        }
        if d.watch.as_ref().is_some_and(|w| Instant::now() >= w.next) {
            self.reload_dokploy(cx);
        }
    }

    fn request_dokploy(&mut self, req: Request, cx: &mut Context<Self>) {
        if self.page != Page::Deployments || !self.delivery.api() {
            return;
        }
        let Some(route) = self.pve.route(self.monitor.read(cx)) else {
            return;
        };
        let Some(connection) = self.dokploy.session.as_ref().map(Arc::downgrade) else {
            return;
        };
        if !self.dokploy.data.begin(&req) {
            return;
        }
        cx.notify();
        let owner = connection.clone();
        let request = req.clone();
        let work = cx
            .background_executor()
            .spawn(async move { dokploy::send(route, owner, request) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                if !this
                    .dokploy
                    .session
                    .as_ref()
                    .is_some_and(|s| connection.ptr_eq(&Arc::downgrade(s)))
                {
                    return;
                }
                let initial = matches!(req, Request::List) && this.dokploy.data.updated.is_none();
                this.dokploy.data.finish(req, result, Instant::now());
                if initial && this.dokploy.data.error.is_some() {
                    this.dokploy.session = None;
                }
                this.follow_dokploy(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::dokploy::Deployment;

    fn current() -> Target {
        Target {
            project_id: "p".into(),
            project: "project".into(),
            environment_id: "env".into(),
            environment: "test".into(),
            kind: Kind::Compose,
            id: "one".into(),
            name: "app".into(),
        }
    }

    fn details(id: &str, state: &str) -> Details {
        Details {
            revision: Revision {
                app_name: "sample".into(),
                created: "2026".into(),
                status: state.into(),
                local: true,
                latest: Some(id.into()),
                in_progress: state == "running",
            },
            history: vec![Deployment {
                id: id.into(),
                title: "sample".into(),
                status: state.into(),
                created: "2026".into(),
                started: None,
                finished: None,
            }],
            total: 1,
        }
    }

    fn review() -> Data {
        Data {
            selected: Some(current()),
            details: Some(details("before", "done")),
            pending: Some(Operation::Redeploy),
            ..Default::default()
        }
    }

    #[test]
    fn catalog_errors_only_refer_to_a_previous_successful_snapshot() {
        let mut d = Data::default();
        let now = Instant::now();
        assert!(d.begin(&Request::List));
        d.finish(Request::List, Err("첫 요청 실패"), now);
        assert!(!d.showing_previous_catalog());
        assert!(d.updated.is_none());
        assert!(d.begin(&Request::List));
        d.finish(Request::List, Ok(Reply::Catalog { projects: vec![] }), now);
        let first = d.updated.clone().unwrap();
        assert!(!d.showing_previous_catalog());
        assert!(d.begin(&Request::List));
        assert!(d.showing_previous_catalog());
        d.finish(Request::List, Err("목록 조회 실패"), now);
        assert!(d.showing_previous_catalog());
        assert_eq!(d.updated.as_ref(), Some(&first));
        assert!(d.begin(&Request::List));
        assert!(d.showing_previous_catalog());
        d.finish(
            Request::List,
            Ok(Reply::Catalog {
                projects: vec![Project {
                    id: "current".into(),
                    name: "current".into(),
                    environments: vec![],
                }],
            }),
            now,
        );
        assert!(!d.showing_previous_catalog());
        assert!(d.error.is_none());
        assert!(d.begin(&Request::List));
        d.finish(Request::List, Err("목록 조회 실패"), now);
        assert!(d.showing_previous_catalog());
        assert_eq!(d.projects[0].id, "current");
    }

    #[test]
    fn service_failures_do_not_mark_the_project_list_as_failed() {
        let mut d = Data {
            updated: Some("12:00:00".into()),
            ..Default::default()
        };
        let request = Request::Read { target: current() };
        assert!(d.begin(&request));
        assert!(!d.showing_previous_catalog());
        d.finish(request, Err("상세 조회 실패"), Instant::now());
        assert!(!d.showing_previous_catalog());
        assert_eq!(d.error, Some("상세 조회 실패"));
        assert!(d.begin(&Request::List));
        assert!(d.showing_previous_catalog());
        d.finish(Request::List, Ok(Reply::Accepted), Instant::now());
        assert!(d.showing_previous_catalog());
    }

    #[test]
    fn catalog_filters_survive_returning_to_a_project_with_no_environments() {
        let mut d = Data {
            filter: Some(Kind::Compose),
            service_status: Some(HistoryStatus::Failed),
            ..Default::default()
        };
        let read = Request::Read { target: current() };
        assert!(d.begin(&read));
        assert_eq!(d.history_filter, None);
        d.finish(
            read,
            Ok(Reply::Detail {
                projects: vec![],
                detail: details("new", "error"),
            }),
            Instant::now(),
        );
        d.history_filter = Some(HistoryStatus::InProgress);
        assert!(d.begin(&Request::List));
        assert_eq!(d.history_filter, None);
        d.finish(
            Request::List,
            Ok(Reply::Catalog {
                projects: vec![Project {
                    id: "p".into(),
                    name: "project".into(),
                    environments: vec![],
                }],
            }),
            Instant::now(),
        );
        assert!(d.projects[0].environments.is_empty());
        assert_eq!(d.service_status, Some(HistoryStatus::Failed));
        assert!(d.filter == Some(Kind::Compose));
    }

    #[test]
    fn recent_history_filter_follows_only_the_selected_service() {
        let mut d = review();
        d.history_filter = Some(HistoryStatus::Failed);
        // 확인 중이거나 조회 중인 요청은 화면을 실제로 떠나지 않는다.
        assert!(!d.begin(&Request::List));
        assert_eq!(d.history_filter, Some(HistoryStatus::Failed));
        d.pending = None;
        let read = Request::Read { target: current() };
        assert!(d.begin(&read));
        assert!(!d.begin(&Request::List));
        assert_eq!(d.history_filter, Some(HistoryStatus::Failed));
        d.finish(
            read,
            Ok(Reply::Detail {
                projects: vec![],
                detail: details("new", "done"),
            }),
            Instant::now(),
        );
        assert_eq!(d.history_filter, Some(HistoryStatus::Failed));
        let mut other = current();
        other.environment_id = "another".into();
        assert!(d.begin(&Request::Read { target: other }));
        assert_eq!(d.history_filter, None);
        let mut d = review();
        d.pending = None;
        d.history_filter = Some(HistoryStatus::InProgress);
        assert!(d.begin(&Request::List));
        assert_eq!(d.history_filter, None);
    }

    #[test]
    fn confirmation_is_single_use_and_only_valid_for_the_current_revision() {
        let mut d = review();
        assert!(!d.begin(&Request::List));
        let send = d.confirmed().unwrap();
        assert!(d.confirmed().is_none());
        assert!(d.begin(&send));
        assert!(!d.begin(&send));
        assert!(!d.can_review(Operation::Stop));
        d.finish(send.clone(), Err("결과 불명"), Instant::now());
        assert!(d.watch.is_none() && d.details.is_none());
        assert!(!d.begin(&send));
        let mut d = review();
        d.pending = None;
        d.details = Some(details("new", "done"));
        assert!(!d.begin(&send));
        d.details = Some(details("before", "done"));
        d.selected.as_mut().unwrap().environment_id = "another".into();
        assert!(!d.begin(&send));
    }

    #[test]
    fn followup_requires_new_history_and_has_a_deadline() {
        let mut d = review();
        let req = d.confirmed().unwrap();
        let now = Instant::now();
        assert!(d.begin(&req));
        d.finish(req, Ok(Reply::Accepted), now);
        assert!(d.watch.is_some() && d.details.is_none());
        let read = Request::Read { target: current() };
        for (id, state, busy) in [
            ("before", "done", true),
            ("after", "running", true),
            ("after", "error", false),
        ] {
            assert!(d.begin(&read));
            d.finish(
                read.clone(),
                Ok(Reply::Detail {
                    projects: Vec::new(),
                    detail: details(id, state),
                }),
                now,
            );
            assert_eq!(d.watch.is_some(), busy);
            assert_eq!(d.can_review(Operation::Redeploy), !busy);
        }
        assert!(d.notice.as_ref().unwrap().contains("실패"));
        d.pending = Some(Operation::Redeploy);
        let req = d.confirmed().unwrap();
        assert!(d.begin(&req));
        d.finish(req, Ok(Reply::Accepted), now);
        assert!(d.begin(&read));
        d.finish(
            read,
            Ok(Reply::Detail {
                projects: Vec::new(),
                detail: details("after", "done"),
            }),
            now + Duration::from_secs(181),
        );
        assert!(d.watch.is_none());
        assert!(d.notice.unwrap().contains("아직"));
    }

    #[test]
    fn only_local_actions_allowed_by_current_status_can_be_confirmed() {
        let mut d = review();
        assert!(d.can_review(Operation::Stop));
        assert!(!d.can_review(Operation::Start));
        d.details.as_mut().unwrap().revision.local = false;
        assert!(d.confirmed().is_none());
        d.details = Some(details("before", "idle"));
        assert!(d.can_review(Operation::Start));
        assert!(!d.can_review(Operation::Stop));
        for state in ["running", "unknown"] {
            d.details = Some(details("before", state));
            for action in [Operation::Start, Operation::Stop, Operation::Redeploy] {
                assert!(!d.can_review(action));
            }
        }
    }
}
