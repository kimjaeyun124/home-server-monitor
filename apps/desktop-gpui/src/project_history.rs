//! 현재 대상의 프로젝트 목록에 포함된 최근 이력만 모은다.
use super::*;
use crate::dashboard::console::ToolLabel;
use crate::deploy_client::Event;

const PER_PAGE: usize = 15;

#[derive(Clone, Copy, PartialEq, Default)]
enum Scope {
    #[default]
    All,
    Failed,
    LatestFailed,
    Running,
    Auto,
}
impl Scope {
    fn includes(self, event: &Event) -> bool {
        match self {
            Self::All => true,
            Self::Failed | Self::LatestFailed => event.status == "실패",
            Self::Running => event.status == "진행 중",
            Self::Auto => event.action == "자동 배포",
        }
    }
}

// 시작·중지는 같은 버전의 실행 상태만 바꾼다. 이 작업이 성공해도 실패한 배포를 숨기지 않는다.
fn deployment(event: &Event) -> bool {
    matches!(
        event.action.as_str(),
        "배포" | "자동 배포" | "업데이트" | "재배포" | "롤백"
    )
}

#[derive(Clone, Copy)]
struct FailureRun<'a> {
    latest: &'a Event,
    count: usize,
    previous_success: Option<&'a Event>,
}

impl<'a> FailureRun<'a> {
    fn from_project(project: &'a Project) -> Option<Self> {
        let mut attempts = project.history.iter().filter(|e| deployment(e));
        let latest = attempts.next().filter(|e| e.status == "실패")?;
        // 진행 중인 기록에서는 연속 횟수를 끊되 더 앞선 성공 로그는 계속 찾아 준다.
        let count = 1 + attempts.clone().take_while(|e| e.status == "실패").count();
        let previous_success = attempts.find(|e| e.status == "성공");
        Some(Self {
            latest,
            count,
            previous_success,
        })
    }
}

struct Entry<'a> {
    project: &'a Project,
    event: &'a Event,
    failure: Option<FailureRun<'a>>,
}

impl<'a> Entry<'a> {
    fn select(all: &'a [Project], query: &str, filter: Scope) -> Vec<Self> {
        let query = query.to_lowercase();
        let terms = query.split_whitespace().collect::<Vec<_>>();
        let mut rows = Vec::new();
        for p in all {
            // 검색으로 최신 성공을 거른 뒤 과거 실패를 최신으로 오인하지 않게 한다.
            let failure = if filter == Scope::LatestFailed {
                let Some(run) = FailureRun::from_project(p) else {
                    continue;
                };
                Some(run)
            } else {
                None
            };
            let events = failure
                .as_ref()
                .map_or(p.history.as_slice(), |run| std::slice::from_ref(run.latest));
            for e in events {
                if !filter.includes(e) {
                    continue;
                }
                if !terms.is_empty() {
                    let words = format!(
                        "{}\n{}\n{}\n{}\n{}",
                        p.name, e.time, e.version, e.action, e.status
                    )
                    .to_lowercase();
                    if !terms.iter().all(|t| words.contains(t)) {
                        continue;
                    }
                }
                rows.push(Self {
                    project: p,
                    event: e,
                    failure,
                });
            }
        }
        // 같은 분의 기록은 프로젝트 이름순, 한 프로젝트 안에서는 서버가 보낸 순서를 유지한다.
        rows.sort_by(|a, b| {
            b.event
                .time
                .cmp(&a.event.time)
                .then_with(|| a.project.name.cmp(&b.project.name))
        });
        rows
    }

    fn current(&self) -> bool {
        let e = self.event;
        e.status == "성공"
            && e.id == e.release
            && !e.id.is_empty()
            && self
                .project
                .config
                .as_ref()
                .is_some_and(|s| s.release == e.id)
    }
}

pub(super) struct Timeline {
    search: Entity<Input>,
    scope: Scope,
    page: usize,
    previous: gpui::Point<gpui::Pixels>,
}

impl Dashboard {
    pub(super) fn toggle_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let p = &mut self.projects;
        let previous = p.scroll.offset();
        p.reset_info();
        if let Some(view) = p.timeline.take() {
            p.scroll.set_offset(view.previous);
        } else {
            let search = Input::new(cx, "프로젝트, 작업, 버전, 날짜 검색", "", false);
            cx.observe(&search, |this, field, cx| {
                if let Some(history) = &mut this.projects.timeline
                    && history.search == field
                {
                    history.page = 0;
                    this.projects.scroll.set_offset(Default::default());
                    cx.notify();
                }
            })
            .detach();
            p.timeline = Some(Timeline {
                search,
                scope: Scope::All,
                page: 0,
                previous,
            });
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn history_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let p = &mut self.projects;
        let Some(history) = &p.timeline else {
            return false;
        };
        let field = history.search.read(cx);
        let key = &e.keystroke;
        match (key.modifiers.platform, key.key.as_str()) {
            (true, "f") => {
                p.scroll.set_offset(Default::default());
                w.focus(&field.focus.clone(), cx);
            }
            (false, "escape") => {
                if e.is_held || field.composing() {
                    return true;
                }
                if field.focus.is_focused(w) && !field.text.is_empty() {
                    history.search.update(cx, |s, cx| s.set(String::new(), cx));
                } else {
                    self.toggle_history(w, cx);
                }
            }
            (false, "enter") if field.focus.is_focused(w) => {
                if !field.composing()
                    && !e.is_held
                    && !field.text.trim().is_empty()
                    && let Some(all) = &p.list
                    && let [hit] = Entry::select(all, &field.text, history.scope).as_slice()
                {
                    p.select_row(hit.project.name.clone());
                    w.focus(&self.focus, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn failure_context(
        &self,
        i: usize,
        project: &Project,
        failure: FailureRun<'_>,
        cx: &Context<Self>,
    ) -> Div {
        let caption = if failure.count == 1 {
            "1회 실패".into()
        } else {
            format!("{}회 연속 실패", failure.count)
        };
        let summary = row()
            .gap(px(10.))
            .rounded(px(7.))
            .bg(rgb(0xf7f9fc))
            .px(px(11.))
            .py(px(7.))
            .child(
                label(caption, 12., ORANGE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_shrink_0(),
            );
        let Some(previous) = failure.previous_success else {
            return summary.child(label("조회 범위에 이전 성공 기록 없음", 12., MUTED).truncate());
        };
        let text = format!("직전 성공  ·  {}  ·  {}", previous.time, previous.version);
        let detail = format!("{}  ·  {}", previous.action, text);
        summary
            .child(
                label(text, 12., MUTED)
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .id(("prior-deploy", i))
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(detail.clone().into())).into()),
            )
            .child(
                self.project_button(
                    ("history-success-log", i),
                    "성공 로그",
                    Request::Log {
                        name: project.name.clone(),
                        target: previous.id.clone(),
                    },
                    cx,
                )
                .flex_shrink_0(),
            )
    }

    pub(super) fn project_history(
        &self,
        history: &Timeline,
        all: &[Project],
        cx: &Context<Self>,
    ) -> Div {
        let text = &history.search.read(cx).text;
        let rows = Entry::select(all, text, history.scope);
        let pages = rows.len().div_ceil(PER_PAGE);
        let page = history.page.min(pages.saturating_sub(1));
        let mut filters = row().gap(px(4.)).flex_wrap();
        for (i, (scope, title)) in [
            (Scope::All, "전체"),
            (Scope::LatestFailed, "최근 배포 실패"),
            (Scope::Failed, "실패"),
            (Scope::Running, "진행 중"),
            (Scope::Auto, "자동 배포"),
        ]
        .into_iter()
        .enumerate()
        {
            filters = filters.child(
                button(("history-scope", i), title, history.scope == scope).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(h) = &mut this.projects.timeline {
                            h.scope = scope;
                            h.page = 0;
                        }
                        this.projects.scroll.set_offset(Default::default());
                        cx.notify();
                    },
                )),
            );
        }
        if pages > 1 {
            let mut paging = row().gap(px(5.)).ml_auto().child(label(
                format!("{} / {}", page + 1, pages),
                12.,
                MUTED,
            ));
            for (i, (title, target)) in [
                ("이전", page.checked_sub(1)),
                ("다음", (page + 1 < pages).then_some(page + 1)),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(n) = target {
                    paging = paging.child(button(("history-page", i), title, false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(h) = &mut this.projects.timeline {
                                h.page = n;
                            }
                            this.projects.scroll.set_offset(Default::default());
                            cx.notify();
                        }),
                    ));
                }
            }
            filters = filters.child(paging);
        }
        let latest_failures = history.scope == Scope::LatestFailed;
        let count = if latest_failures {
            format!("{}개 프로젝트", rows.len())
        } else {
            format!("{}건", rows.len())
        };
        let hint = if latest_failures {
            "프로젝트별 최근 20건 중 마지막 배포가 실패한 경우입니다. 시작·중지는 제외합니다."
        } else {
            "프로젝트별 최근 20건을 시작 시각순으로 표시합니다. 이름을 누르면 프로젝트가 열립니다."
        };
        let mut panel = card()
            .p(px(16.))
            .gap(px(9.))
            .child(
                row()
                    .gap(px(9.))
                    .child(bold("최근 이력", 15.))
                    .child(label(count, 12., MUTED))
                    .child(
                        div()
                            .ml_auto()
                            .flex_1()
                            .min_w(px(130.))
                            .max_w(px(315.))
                            .child(history.search.clone()),
                    )
                    .child(if text.is_empty() && history.scope == Scope::All {
                        label("⌘F", 11., MUTED).into_any_element()
                    } else {
                        button("history-clear", "초기화", false)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(h) = &mut this.projects.timeline {
                                    h.scope = Scope::All;
                                    h.search.update(cx, |s, cx| s.set(String::new(), cx));
                                }
                            }))
                            .into_any_element()
                    }),
            )
            .child(label(hint, 12., MUTED))
            .child(filters);
        if rows.is_empty() {
            return panel.child(label(
                if all.iter().all(|p| p.history.is_empty()) {
                    "아직 기록된 작업이 없습니다."
                } else if latest_failures && text.trim().is_empty() {
                    "조회한 기록에서 마지막 배포가 실패한 프로젝트가 없습니다."
                } else {
                    "조건에 맞는 이력이 없습니다. 검색어나 필터를 변경하세요."
                },
                13.,
                MUTED,
            ));
        }
        for (i, entry) in rows
            .into_iter()
            .skip(page * PER_PAGE)
            .take(PER_PAGE)
            .enumerate()
        {
            let e = entry.event;
            let name = entry.project.name.clone();
            let target = Request::Log {
                name: name.clone(),
                target: e.id.clone(),
            };
            let detail = format!("{}  ·  {}", name, e.version);
            let color = match e.status.as_str() {
                "성공" => GREEN,
                "실패" => ORANGE,
                _ => CPU,
            };
            panel = panel.child(
                row()
                    .gap(px(9.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(
                        row()
                            .id(("history-item", i))
                            .flex_1()
                            .min_w_0()
                            .p(px(5.))
                            .gap(px(10.))
                            .cursor_pointer()
                            .rounded(px(7.))
                            .hover(|r| r.bg(rgb(0xf5f8fd)))
                            .tooltip(move |_, cx| {
                                cx.new(|_| ToolLabel(detail.clone().into())).into()
                            })
                            .child(
                                col()
                                    .gap(px(4.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        row()
                                            .gap(px(7.))
                                            .child(bold(name.clone(), 14.).min_w_0().truncate())
                                            .when(entry.current(), |r| {
                                                r.child(
                                                    label("현재 버전", 11., CPU).flex_shrink_0(),
                                                )
                                            }),
                                    )
                                    .child(label(e.version.clone(), 12., MUTED).truncate()),
                            )
                            .child(
                                col()
                                    .flex_shrink_0()
                                    .items_end()
                                    .gap(px(4.))
                                    .child(
                                        label(format!("{}  ·  {}", e.action, e.status), 12., color)
                                            .font_weight(FontWeight::MEDIUM),
                                    )
                                    .child(label(e.time.clone(), 11., MUTED)),
                            )
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.projects.select_row(name.clone());
                                w.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(self.project_button(
                        ("history-log", i),
                        if latest_failures {
                            "실패 로그"
                        } else {
                            "로그"
                        },
                        target,
                        cx,
                    )),
            );
            if let Some(failure) = entry.failure {
                panel = panel.child(self.failure_context(i, entry.project, failure, cx));
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, action: &str, status: &str, time: &str) -> Event {
        Event {
            id: id.to_owned(),
            release: id.to_owned(),
            time: format!("2026-12-{time} UTC"),
            version: "main · a19bff".into(),
            action: action.into(),
            status: status.into(),
        }
    }
    fn project(name: &str, history: Vec<Event>) -> Project {
        Project {
            name: name.into(),
            config: Some(Spec {
                release: "base".into(),
                ..Spec::default()
            }),
            runtime: None,
            history,
        }
    }
    #[test]
    fn interleaves_by_utc_minute_without_using_random_event_suffixes() {
        let all = [
            project("web", vec![record("web", "배포", "실패", "21 00:00")]),
            project(
                "api",
                vec![
                    record("first", "시작", "성공", "21 00:00"),
                    record("z-last", "중지", "실패", "21 00:00"),
                    record("base", "배포", "성공", "20 23:59"),
                ],
            ),
            project("old", vec![]),
            project("db", vec![record("db", "배포", "진행 중", "21 00:10")]),
        ];
        let ids = Entry::select(&all, "", Scope::All)
            .into_iter()
            .map(|v| v.event.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["db", "first", "z-last", "web", "base"]);
        assert_eq!(
            Entry::select(&all, "", Scope::Running)[0].project.name,
            "db"
        );
        assert_eq!(Entry::select(&all, "", Scope::Failed).len(), 2);
    }

    #[test]
    fn intersects_terms_with_event_scope_without_matching_private_settings_or_ids() {
        let mut p = project(
            "api-frontend",
            vec![
                record("internal-ref", "자동 배포", "실패", "21 00:00"),
                record("base", "배포", "성공", "20 13:32"),
            ],
        );
        p.config.as_mut().unwrap().yaml = Some("private-value".into());
        let all = [p];
        let hits = Entry::select(&all, "  API 21  A19b 실패 ", Scope::Auto);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event.id, "internal-ref");
        for query in ["internal-ref", "private-value", "성공", "20 13:32"] {
            assert!(Entry::select(&all, query, Scope::Auto).is_empty());
        }
        assert!(Entry::select(&[], "", Scope::All).is_empty());
    }

    #[test]
    fn latest_deploy_failure_keeps_server_order_and_ignores_power_changes() {
        let mut rollback = record("rolled-back", "롤백", "성공", "19 02:00");
        rollback.release = "older-release".into();
        let all = [project(
            "api",
            vec![
                record("started", "시작", "성공", "19 02:01"),
                record("latest", "재배포", "실패", "19 02:00"),
                record("control", "중지", "실패", "19 02:00"),
                record("update", "업데이트", "실패", "19 02:00"),
                rollback,
                record("old", "배포", "실패", "19 01:59"),
            ],
        )];
        let rows = Entry::select(&all, "API 실패", Scope::LatestFailed);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].event.id, "latest");
        let failure = rows[0].failure.unwrap();
        assert_eq!(failure.count, 2);
        assert_eq!(failure.previous_success.unwrap().id, "rolled-back");
        assert_eq!(Entry::select(&all, "", Scope::Failed).len(), 4);
        assert!(Entry::select(&all, "업데이트", Scope::LatestFailed).is_empty());
    }

    #[test]
    fn searching_for_an_old_failure_cannot_hide_a_new_success_or_an_active_build() {
        for (action, status) in [("배포", "성공"), ("자동 배포", "진행 중"), ("롤백", "성공")]
        {
            let all = [project(
                "site",
                vec![
                    record("new", action, status, "21 02:15"),
                    record("old", "자동 배포", "실패", "21 02:00"),
                ],
            )];
            assert!(Entry::select(&all, "02:00 실패", Scope::LatestFailed).is_empty());
            assert_eq!(Entry::select(&all, "02:00 실패", Scope::Failed).len(), 1);
        }
    }

    #[test]
    fn unresolved_attempt_interrupts_streak_and_missing_success_is_not_inferred() {
        let mut p = project(
            "worker",
            vec![
                record("latest", "자동 배포", "실패", "21 12:00"),
                record("wait", "배포", "진행 중", "21 11:30"),
                record("older", "업데이트", "실패", "21 10:00"),
            ],
        );
        let run = FailureRun::from_project(&p).unwrap();
        assert_eq!(run.count, 1);
        assert!(run.previous_success.is_none());
        p.history.push(record("origin", "배포", "성공", "20 10:00"));
        let run = FailureRun::from_project(&p).unwrap();
        assert_eq!(run.count, 1);
        assert_eq!(run.previous_success.unwrap().id, "origin");
        p.history = vec![record("only", "시작", "실패", "21 12:00")];
        assert!(FailureRun::from_project(&p).is_none());
        p.history.clear();
        assert!(FailureRun::from_project(&p).is_none());
    }

    #[test]
    fn labels_only_successful_release_origin_even_after_rollback_or_failed_update() {
        let mut rollback = record("back", "롤백", "성공", "22 00:00");
        rollback.release = "base".into();
        let mut p = project(
            "api",
            vec![rollback, record("base", "배포", "성공", "21 12:40")],
        );
        let labels = |p: &Project| {
            Entry::select(std::slice::from_ref(p), "", Scope::All)
                .iter()
                .map(Entry::current)
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(&p), [false, true]);
        p.history[1].status = "실패".into();
        assert_eq!(labels(&p), [false, false]);
        p.config = None;
        assert_eq!(labels(&p), [false, false]);
    }
}
