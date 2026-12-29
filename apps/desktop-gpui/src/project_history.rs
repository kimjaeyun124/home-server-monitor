//! 현재 대상의 프로젝트 목록에 포함된 최근 이력만 모은다.
use super::*;
use crate::dashboard::console::ToolLabel;
use crate::deploy_client::Event;

#[path = "project_days.rs"]
mod project_days;
use project_days::Days;
#[path = "project_outcomes.rs"]
mod project_outcomes;

const PER_PAGE: usize = 15;
const FAILURE_FG: u32 = 0x954807;
const FAILURE_BG: u32 = 0xfff6ec;

#[derive(Clone, Copy, PartialEq, Default)]
enum Scope {
    #[default]
    All,
    Failed,
    LatestFailed,
    Running,
    Auto,
    Deployments,
}
impl Scope {
    fn includes(self, event: &Event) -> bool {
        match self {
            Self::All => true,
            Self::Failed | Self::LatestFailed => event.status == "실패",
            Self::Running => event.status == "진행 중",
            Self::Auto => event.action == "자동 배포",
            Self::Deployments => deployment(event),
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

// 오른쪽 마지막 작업과 결과가 중복되지 않을 때만 별도 배포 경고를 붙인다.
pub(super) fn failure_before_latest_action(project: &Project) -> Option<&Event> {
    if deployment(project.history.first()?) {
        return None;
    }
    Some(FailureRun::from_project(project)?.latest)
}

pub(super) fn failure_badge(project: &Project) -> Option<Div> {
    let event = failure_before_latest_action(project)?;
    Some(
        label(format!("최근 {} 실패", event.action), 11., FAILURE_FG)
            .bg(rgb(FAILURE_BG))
            .px(px(6.))
            .rounded(px(4.))
            .flex_shrink_0()
            .font_weight(FontWeight::MEDIUM),
    )
}

struct Entry<'a> {
    project: &'a Project,
    event: &'a Event,
    failure: Option<FailureRun<'a>>,
}

impl<'a> Entry<'a> {
    fn select(zone: Zone, all: &'a [Project], query: &str, filter: Scope) -> Vec<Self> {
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
                        p.name,
                        zone.display(&e.time),
                        e.version,
                        e.action,
                        e.status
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

// 갱신 때 같은 행 번호로 들어온 다른 실행을 열지 않는다.
#[derive(Default)]
struct HistoryCursor {
    page: usize,
    selected: Option<(String, String)>,
    reveal: std::cell::Cell<bool>,
}

impl HistoryCursor {
    fn page(&self, len: usize) -> usize {
        self.page.min(len.saturating_sub(1) / PER_PAGE)
    }

    fn position(&self, rows: &[Entry<'_>]) -> Option<usize> {
        let (name, id) = self.selected.as_ref()?;
        let mut matches = rows
            .iter()
            .enumerate()
            .filter(|(_, e)| &e.project.name == name && &e.event.id == id);
        let (i, _) = matches.next()?;
        (matches.next().is_none() && i / PER_PAGE == self.page(rows.len())).then_some(i)
    }

    fn click(&mut self, rows: &[Entry<'_>], name: &str, id: &str) {
        // 복귀할 때는 키보드 이동 대신 사용자가 보던 스크롤 위치를 유지한다.
        self.reveal.set(false);
        self.selected = (!id.trim().is_empty()).then(|| (name.into(), id.into()));
        // 로그 조회는 필터 전 프로젝트 이력에서 ID를 찾으므로 숨겨진 중복도 제외한다.
        if !self.position(rows).is_some_and(|i| {
            let history = &rows[i].project.history;
            history.iter().filter(|e| e.id == id).count() == 1
        }) {
            self.selected = None;
        }
    }

    fn search(&mut self, zone: Zone, all: &[Project], text: &str, scope: Scope, days: &Days) {
        *self = Self::default();
        if text.trim().is_empty() && !days.filtered() {
            return;
        }
        let mut rows = Entry::select(zone, all, text, scope);
        days.apply(zone, &mut rows);
        if let [hit] = rows.as_slice() {
            self.selected = Some((hit.project.name.clone(), hit.event.id.clone()));
        }
    }

    fn step(&mut self, rows: &[Entry<'_>], up: bool) {
        if rows.is_empty() {
            *self = Self::default();
            return;
        }
        let first = self.page(rows.len()) * PER_PAGE;
        let index = match (self.position(rows), up) {
            (Some(i), true) => i.saturating_sub(1),
            (Some(i), false) => (i + 1).min(rows.len() - 1),
            (None, true) => (first + PER_PAGE).min(rows.len()) - 1,
            (None, false) => first,
        };
        let hit = &rows[index];
        self.selected = Some((hit.project.name.clone(), hit.event.id.clone()));
        self.page = index / PER_PAGE;
        self.reveal.set(true);
    }
}

// 키를 누른 직후 한 번만 보이게 하여 이후의 수동 스크롤을 방해하지 않는다.
pub(super) fn reveal_entry(scroll: gpui::ScrollHandle) -> impl IntoElement {
    gpui::canvas(
        move |item, w, _| {
            let view = scroll.bounds();
            let shift =
                (view.top() - item.top()).max(px(0.)) + (view.bottom() - item.bottom()).min(px(0.));
            if shift != px(0.) {
                scroll.set_offset(scroll.offset() + gpui::point(px(0.), shift));
                w.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

pub(super) struct Timeline {
    search: Entity<Input>,
    scope: Scope,
    days: Days,
    outcome_page: usize,
    cursor: HistoryCursor,
    previous: gpui::Point<gpui::Pixels>,
}

impl Timeline {
    pub(super) fn update_time_search(
        &mut self,
        zone: Zone,
        all: &[Project],
        cx: &gpui::App,
    ) -> bool {
        let query = &self.search.read(cx).text;
        if query.trim().is_empty() && !self.days.filtered() && !self.days.expanded {
            return false;
        }
        self.days.page = 0;
        self.outcome_page = 0;
        self.cursor.search(zone, all, query, self.scope, &self.days);
        true
    }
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
                    history.days.page = 0;
                    history.outcome_page = 0;
                    history.cursor.search(
                        this.projects.zone,
                        this.projects.list.as_deref().unwrap_or_default(),
                        &field.read(cx).text,
                        history.scope,
                        &history.days,
                    );
                    this.projects.scroll.set_offset(Default::default());
                    cx.notify();
                }
            })
            .detach();
            p.timeline = Some(Timeline {
                search,
                scope: Scope::All,
                days: Days::default(),
                outcome_page: 0,
                cursor: HistoryCursor::default(),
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
        let Some(history) = &mut p.timeline else {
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
                if history.days.expanded {
                    history.days.expanded = false;
                } else if field.focus.is_focused(w) && !field.text.is_empty() {
                    history.search.update(cx, |s, cx| s.set(String::new(), cx));
                } else if history.days.filtered() {
                    history.days = Days::default();
                    history.outcome_page = 0;
                    history.cursor.search(
                        p.zone,
                        p.list.as_deref().unwrap_or_default(),
                        &field.text,
                        history.scope,
                        &history.days,
                    );
                    p.scroll.set_offset(Default::default());
                } else {
                    self.toggle_history(w, cx);
                }
            }
            (false, "up" | "down") | (_, "enter")
                if !field.composing()
                    && (field.focus.is_focused(w) || self.focus.is_focused(w)) =>
            {
                let Some(all) = &p.list else { return false };
                let mut rows = Entry::select(p.zone, all, &field.text, history.scope);
                history.days.apply(p.zone, &mut rows);
                if key.key != "enter" {
                    history.cursor.step(&rows, key.key == "up");
                    if history
                        .cursor
                        .position(&rows)
                        .is_some_and(|i| i % PER_PAGE == 0)
                    {
                        p.scroll.set_offset(Default::default());
                    }
                } else if !e.is_held
                    && let Some(i) = history.cursor.position(&rows)
                {
                    let hit = &rows[i];
                    let name = hit.project.name.clone();
                    if key.modifiers.platform {
                        let target = hit.event.id.clone();
                        if !target.is_empty() {
                            self.project_request(Request::Log { name, target }, cx);
                        }
                    } else {
                        p.select_row(name);
                    }
                    w.focus(&self.focus, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn project_failure_notice(
        &self,
        project: &Project,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let failure = FailureRun::from_project(project)?;
        let last = failure.latest;
        let caption = if failure.count == 1 {
            format!("최근 {} 실패", last.action)
        } else {
            format!(
                "최근 {} 실패  ·  {}회 연속 실패",
                last.action, failure.count
            )
        };
        let log = |id: &'static str, title: &'static str, event: &Event| {
            self.project_button(
                id,
                title,
                Request::Log {
                    name: project.name.clone(),
                    target: event.id.clone(),
                },
                cx,
            )
            .flex_shrink_0()
        };
        let details = format!(
            "{}  ·  {}",
            self.projects.zone.display(&last.time),
            last.version
        );
        Some(
            row()
                .gap(px(8.))
                .p(px(11.))
                .rounded(px(9.))
                .bg(rgb(FAILURE_BG))
                .flex_wrap()
                .child(
                    col()
                        .gap(px(4.))
                        .flex_1()
                        .min_w(px(195.))
                        .child(label(caption, 13., FAILURE_FG).font_weight(FontWeight::SEMIBOLD))
                        .child(
                            label(details.clone(), 12., MUTED)
                                .truncate()
                                .id("failed-release-detail")
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ToolLabel(details.clone().into())).into()
                                }),
                        ),
                )
                .child(
                    row()
                        .gap(px(6.))
                        .ml_auto()
                        .flex_shrink_0()
                        .when_some(
                            failure.previous_success.filter(|e| !e.id.is_empty()),
                            |r, e| r.child(log("failed-release-previous", "직전 성공 로그", e)),
                        )
                        .when(!last.id.is_empty(), |r| {
                            r.child(log("failed-release-last", "실패 로그", last))
                        }),
                ),
        )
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
        let text = format!(
            "직전 성공  ·  {}  ·  {}",
            self.projects.zone.display(&previous.time),
            previous.version
        );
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
        let mut rows = Entry::select(self.projects.zone, all, text, history.scope);
        let summary = (history.days.expanded && !rows.is_empty())
            .then(|| history.days.summary(self.projects.zone, &rows, cx));
        history.days.apply(self.projects.zone, &mut rows);
        let pages = rows.len().div_ceil(PER_PAGE);
        let page = history.cursor.page(rows.len());
        let selected = history.cursor.position(&rows);
        let reveal = history.cursor.reveal.take();
        let mut filters = row().gap(px(4.)).flex_wrap();
        for (i, (scope, title)) in [
            (Scope::All, "전체"),
            (Scope::LatestFailed, "최근 배포 실패"),
            (Scope::Failed, "실패"),
            (Scope::Running, "진행 중"),
            (Scope::Auto, "자동 배포"),
            (Scope::Deployments, "배포 추이"),
        ]
        .into_iter()
        .enumerate()
        {
            filters = filters.child(
                button(("history-scope", i), title, history.scope == scope).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(h) = &mut this.projects.timeline {
                            h.scope = scope;
                            h.days.page = 0;
                            h.outcome_page = 0;
                            h.cursor.search(
                                this.projects.zone,
                                this.projects.list.as_deref().unwrap_or_default(),
                                &h.search.read(cx).text,
                                scope,
                                &h.days,
                            );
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
                                h.cursor = HistoryCursor {
                                    page: n,
                                    ..Default::default()
                                };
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
            "마지막 배포 실패  ·  시작·중지 제외"
        } else {
            "프로젝트별 최근 20건  ·  시작 시각순"
        };
        let mut panel = card()
            .p(px(16.))
            .gap(px(9.))
            .child(
                row()
                    .gap(px(9.))
                    .child(bold("최근 이력", 15.))
                    .child(label(count, 12., MUTED))
                    .when(all.iter().any(|p| !p.history.is_empty()), |r| {
                        r.child(history.days.toggle(cx))
                    })
                    .child(
                        div()
                            .ml_auto()
                            .flex_1()
                            .min_w(px(130.))
                            .max_w(px(315.))
                            .child(history.search.clone()),
                    )
                    .child(
                        if text.is_empty()
                            && history.scope == Scope::All
                            && !history.days.filtered()
                        {
                            label("⌘F", 11., MUTED).into_any_element()
                        } else {
                            button("history-clear", "초기화", false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(h) = &mut this.projects.timeline {
                                        h.scope = Scope::All;
                                        h.days = Days::default();
                                        h.outcome_page = 0;
                                        h.cursor = HistoryCursor::default();
                                        h.search.update(cx, |s, cx| s.set(String::new(), cx));
                                    }
                                }))
                                .into_any_element()
                        },
                    ),
            )
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(label(hint, 12., MUTED))
                    .when(!rows.is_empty(), |r| {
                        r.child(label("↑↓ 선택    ↵ 프로젝트    ⌘↵ 로그", 12., MUTED).ml_auto())
                    }),
            )
            .child(filters)
            .children(summary)
            .children(history.days.selection(cx))
            .when(
                history.scope == Scope::Deployments && !rows.is_empty(),
                |r| r.child(history.outcomes(self.projects.zone, &rows, selected, cx)),
            );
        if rows.is_empty() {
            return panel.child(label(
                if all.iter().all(|p| p.history.is_empty()) {
                    "아직 기록된 작업이 없습니다."
                } else if history.days.filtered() {
                    "선택한 날짜에 조건과 일치하는 기록이 없습니다. 작업일을 해제하거나 조건을 바꾸세요."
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
            let pointed = selected == Some(page * PER_PAGE + i);
            let e = entry.event;
            let name = entry.project.name.clone();
            let target = Request::Log {
                name: name.clone(),
                target: e.id.clone(),
            };
            let project = name.clone();
            let id = e.id.clone();
            let remember =
                move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                    let p = &mut this.projects;
                    if let Some(t) = &mut p.timeline {
                        let mut rows = Entry::select(
                            p.zone,
                            p.list.as_deref().unwrap_or_default(),
                            &t.search.read(cx).text,
                            t.scope,
                        );
                        t.days.apply(p.zone, &mut rows);
                        t.cursor.click(&rows, &project, &id);
                        cx.notify();
                    }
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
                            .when(pointed, |r| {
                                r.bg(rgb(BLUE_BG)).relative().child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top(px(7.))
                                        .bottom(px(7.))
                                        .w(px(3.))
                                        .rounded_full()
                                        .bg(rgb(CPU)),
                                )
                            })
                            .when(pointed && reveal, |r| {
                                r.relative()
                                    .child(reveal_entry(self.projects.scroll.clone()))
                            })
                            .flex_1()
                            .min_w_0()
                            .p(px(5.))
                            .pl(px(9.))
                            .gap(px(10.))
                            .cursor_pointer()
                            .rounded(px(7.))
                            .when(!pointed, |r| r.hover(|s| s.bg(rgb(0xf5f8fd))))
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
                                    .child(label(self.projects.zone.display(&e.time), 11., MUTED)),
                            )
                            .on_click(cx.listener(remember.clone()))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.projects.select_row(name.clone());
                                w.focus(&this.focus, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        self.project_button(
                            ("history-log", i),
                            if latest_failures {
                                "실패 로그"
                            } else {
                                "로그"
                            },
                            target,
                            cx,
                        )
                        .on_click(cx.listener(remember)),
                    ),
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

    pub(super) fn record(id: &str, action: &str, status: &str, time: &str) -> Event {
        Event {
            id: id.to_owned(),
            release: id.to_owned(),
            time: format!("2026-12-{time} UTC"),
            version: "main · a19bff".into(),
            action: action.into(),
            status: status.into(),
        }
    }
    pub(super) fn project(name: &str, history: Vec<Event>) -> Project {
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
    fn clicking_another_row_keeps_the_page_but_replaces_the_keyboard_target() {
        let all = [project(
            "api",
            (0..PER_PAGE + 3)
                .map(|i| record(&format!("job-{i}"), "배포", "성공", "26 12:00"))
                .collect(),
        )];
        let rows = Entry::select(Zone::Utc, &all, "", Scope::All);
        let mut c = HistoryCursor {
            page: 1,
            ..Default::default()
        };
        c.step(&rows, false);
        assert_eq!(c.position(&rows), Some(PER_PAGE));
        assert!(c.reveal.get());
        c.click(&rows, "api", &rows[PER_PAGE + 2].event.id);
        assert_eq!(c.page, 1);
        assert_eq!(c.position(&rows), Some(PER_PAGE + 2));
        assert!(!c.reveal.get());
        c.click(&rows, "api", &rows[0].event.id);
        assert_eq!(c.page, 1);
        assert!(c.selected.is_none());
    }

    #[test]
    fn a_clicked_run_must_be_unique_to_its_project_and_still_present() {
        let run = |id| record(id, "자동 배포", "성공", "26 12:00");
        let all = [
            project(
                "web",
                vec![run("common"), run("dup"), run("dup"), run(""), run(" ")],
            ),
            project("db", vec![run("common")]),
        ];
        let rows = Entry::select(Zone::Utc, &all, "", Scope::All);
        let mut c = HistoryCursor::default();
        // 필터로 한 행만 남아도 실제 로그 요청에서 두 실행을 구분할 수 없다.
        let hit = rows.iter().find(|r| r.event.id == "dup").unwrap();
        c.click(std::slice::from_ref(hit), "web", "dup");
        assert!(c.selected.is_none());
        for (name, id) in [
            ("web", "dup"),
            ("web", ""),
            ("web", " "),
            ("web", "gone"),
            ("unknown", "common"),
        ] {
            c.click(&rows, "db", "common");
            let row = &rows[c.position(&rows).unwrap()];
            assert_eq!(row.project.name, "db");
            c.click(&rows, name, id);
            assert!(c.selected.is_none(), "{name}/{id}");
        }
    }

    #[test]
    fn crosses_partial_pages_in_both_directions_and_clamps_to_the_ends() {
        let all = [project(
            "app",
            (0..PER_PAGE + 2)
                .map(|i| record(&i.to_string(), "배포", "성공", "26 12:00"))
                .collect(),
        )];
        let rows = Entry::select(Zone::Utc, &all, "", Scope::All);
        let mut c = HistoryCursor::default();
        c.step(&rows, true);
        assert_eq!(c.position(&rows), Some(PER_PAGE - 1));
        c.step(&rows, false);
        assert_eq!(c.page, 1);
        c.step(&rows, false);
        c.step(&rows, false);
        assert_eq!(c.position(&rows), Some(PER_PAGE + 1));
        for _ in 0..PER_PAGE + 3 {
            c.step(&rows, true);
        }
        assert_eq!(c.page, 0);
        assert_eq!(c.position(&rows), Some(0));
        c.step(&[], false);
        assert!(c.position(&rows).is_none());
    }

    #[test]
    fn tracks_the_same_project_and_event_across_insertions_and_rejects_ambiguity() {
        let event = || record("same", "자동 배포", "실패", "26 12:00");
        let mut all = vec![project("a", vec![event()]), project("b", vec![event()])];
        let mut c = HistoryCursor::default();
        c.step(&Entry::select(Zone::Utc, &all, "", Scope::All), false);
        all[0]
            .history
            .insert(0, record("new", "시작", "성공", "26 12:01"));
        assert_eq!(
            c.position(&Entry::select(Zone::Utc, &all, "", Scope::All)),
            Some(1)
        );
        all[0].history.push(event());
        assert_eq!(
            c.position(&Entry::select(Zone::Utc, &all, "", Scope::All)),
            None
        );
        all.remove(0);
        assert_eq!(
            c.position(&Entry::select(Zone::Utc, &all, "", Scope::All)),
            None
        );
    }

    #[test]
    fn selects_only_a_unique_nonempty_query_and_never_substitutes_a_later_refresh() {
        let mut all = [project(
            "frontend",
            vec![
                record("current", "배포", "실패", "26 12:00"),
                record("old", "배포", "성공", "25 12:00"),
            ],
        )];
        let mut c = HistoryCursor::default();
        c.search(Zone::Utc, &all, "frontend", Scope::All, &Days::default());
        assert!(c.selected.is_none());
        c.search(Zone::Utc, &all, "  ", Scope::Failed, &Days::default());
        assert!(c.selected.is_none());
        c.search(Zone::Utc, &all, "frontend", Scope::Failed, &Days::default());
        assert_eq!(
            c.position(&Entry::select(Zone::Utc, &all, "frontend", Scope::Failed)),
            Some(0)
        );
        all[0].history[0].id = "replacement".into();
        assert!(
            c.position(&Entry::select(Zone::Utc, &all, "frontend", Scope::Failed))
                .is_none()
        );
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
        let ids = Entry::select(Zone::Utc, &all, "", Scope::All)
            .into_iter()
            .map(|v| v.event.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["db", "first", "z-last", "web", "base"]);
        assert_eq!(
            Entry::select(Zone::Utc, &all, "", Scope::Running)[0]
                .project
                .name,
            "db"
        );
        assert_eq!(Entry::select(Zone::Utc, &all, "", Scope::Failed).len(), 2);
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
        let hits = Entry::select(Zone::Utc, &all, "  API 21  A19b 실패 ", Scope::Auto);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].event.id, "internal-ref");
        for query in ["internal-ref", "private-value", "성공", "20 13:32"] {
            assert!(Entry::select(Zone::Utc, &all, query, Scope::Auto).is_empty());
        }
        assert!(Entry::select(Zone::Utc, &[], "", Scope::All).is_empty());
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
        let rows = Entry::select(Zone::Utc, &all, "API 실패", Scope::LatestFailed);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].event.id, "latest");
        let failure = rows[0].failure.unwrap();
        assert_eq!(failure.count, 2);
        assert_eq!(failure.previous_success.unwrap().id, "rolled-back");
        assert_eq!(Entry::select(Zone::Utc, &all, "", Scope::Failed).len(), 4);
        assert!(Entry::select(Zone::Utc, &all, "업데이트", Scope::LatestFailed).is_empty());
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
            assert!(Entry::select(Zone::Utc, &all, "02:00 실패", Scope::LatestFailed).is_empty());
            assert_eq!(
                Entry::select(Zone::Utc, &all, "02:00 실패", Scope::Failed).len(),
                1
            );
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
            Entry::select(Zone::Utc, std::slice::from_ref(p), "", Scope::All)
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

    #[test]
    fn local_date_search_preserves_the_original_minute_order_and_execution_keys() {
        let all = [
            project("web", vec![record("web-1", "배포", "성공", "31 15:00")]),
            project(
                "api",
                vec![
                    record("api-2", "재배포", "성공", "31 15:00"),
                    record("api-1", "배포", "실패", "31 15:00"),
                    record("base", "배포", "성공", "31 14:59"),
                ],
            ),
        ];
        let ids = |zone, query| {
            Entry::select(zone, &all, query, Scope::All)
                .into_iter()
                .map(|row| row.event.id.as_str())
                .collect::<Vec<_>>()
        };
        let local = ids(Zone::Kst, "2027-01-01 00:00");
        assert_eq!(local, ["api-2", "api-1", "web-1"]);
        assert_eq!(local, ids(Zone::Utc, "2026-12-31 15:00"));
        assert!(ids(Zone::Utc, "2027-01-01").is_empty());
        assert_eq!(ids(Zone::Kst, "2026-12-31 KST"), ["base"]);
        assert_eq!(all[0].history[0].time, "2026-12-31 15:00 UTC");
    }
}
