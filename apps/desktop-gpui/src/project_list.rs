//! SSH 직접 배포의 마지막 작업 결과와 현재 실행 상태는 서로 다를 수 있다.
use super::*;
use crate::dashboard::console::ToolLabel;
use time::OffsetDateTime;

#[path = "project_filters.rs"]
mod detail_filters;
#[path = "project_routes.rs"]
mod routes;

#[derive(Clone, Copy, Default, PartialEq)]
enum Scope {
    #[default]
    All,
    Attention,
    Auto,
    Routes,
    Overlaps,
    Certificates,
}

impl Scope {
    fn primary(self) -> Self {
        match self {
            Self::Overlaps => Self::Routes,
            _ => self,
        }
    }

    fn accepts(self, p: &Project, now: OffsetDateTime) -> bool {
        match self {
            Self::All => true,
            Self::Attention => {
                p.config.is_none()
                    || matches!(
                        p.runtime,
                        Some(Runtime::Conflict | Runtime::Partial | Runtime::Missing)
                    )
                    || p.history.first().is_some_and(|e| e.status == "실패")
                    || project_history::failure_before_latest_action(p).is_some()
            }
            Self::Auto => p.config.as_ref().is_some_and(|s| s.auto),
            // 다른 프로젝트와의 겹침 여부는 전체 목록이 있는 Filter에서 확인한다.
            Self::Routes | Self::Overlaps => p
                .config
                .as_ref()
                .is_some_and(|s| !s.domain.is_empty() || project_review::route_port(s).is_some()),
            Self::Certificates => p
                .config
                .as_ref()
                .and_then(|s| routes::Certificate::read(s, now))
                .is_some_and(routes::Certificate::needs_review),
        }
    }
}

#[derive(Default, PartialEq)]
pub(super) struct Filter {
    scope: Scope,
    recent: bool,
    details: detail_filters::Details,
}

impl Filter {
    fn rows<'a>(&self, all: &'a [Project], text: &str, now: OffsetDateTime) -> Vec<&'a Project> {
        self.selection(all, text, now).0
    }

    fn selection<'a>(
        &self,
        all: &'a [Project],
        text: &str,
        now: OffsetDateTime,
    ) -> (Vec<&'a Project>, routes::Overlaps) {
        let overlaps = if self.scope.primary() == Scope::Routes {
            routes::Overlaps::collect(all)
        } else {
            routes::Overlaps::default()
        };
        let query = text.trim().to_lowercase();
        let mut rows: Vec<_> = all
            .iter()
            .filter(|p| {
                if !self.scope.accepts(p, now)
                    || !self.details.matches(p)
                    || (self.scope == Scope::Overlaps && overlaps.label(p).is_none())
                {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                let mut terms = p.name.to_lowercase();
                if let Some(s) = &p.config {
                    let source = display_source(s);
                    for v in [
                        source.as_str(),
                        if s.kind.repository() { &s.branch } else { "" },
                        routes::host(s).unwrap_or_default(),
                    ] {
                        terms.push(' ');
                        terms.push_str(&v.to_lowercase());
                    }
                }
                query
                    .split_whitespace()
                    .all(|q| routes::matches(q, &terms, p.config.as_ref()))
            })
            .collect();
        // 서버의 첫 항목이 마지막 작업이다. 고정 형식 UTC 분까지 같으면 이름으로 정렬한다.
        fn last(p: &Project) -> Option<&str> {
            p.history.first().map(|e| e.time.as_str())
        }
        rows.sort_by(|a, b| {
            let by_time = if self.recent {
                last(b).cmp(&last(a))
            } else {
                std::cmp::Ordering::Equal
            };
            by_time.then_with(|| a.name.cmp(&b.name))
        });
        (rows, overlaps)
    }
}

#[derive(Default)]
pub(super) struct Cursor {
    name: Option<String>,
    reveal: std::cell::Cell<bool>,
}

impl Cursor {
    // 같은 위치에 다른 이름이 오거나 같은 이름이 여럿이면 자동으로 열지 않는다.
    fn position(&self, rows: &[&Project]) -> Option<usize> {
        let key = self.name.as_ref()?;
        let mut matches = rows.iter().enumerate().filter(|(_, p)| &p.name == key);
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    fn step(&mut self, rows: &[&Project], up: bool) {
        let Some(last) = rows.len().checked_sub(1) else {
            *self = Self::default();
            return;
        };
        let index = match (self.position(rows), up) {
            (Some(i), true) => i.saturating_sub(1),
            (Some(i), false) => (i + 1).min(last),
            (None, true) => last,
            (None, false) => 0,
        };
        self.name = Some(rows[index].name.clone());
        self.reveal.set(true);
    }

    fn search(&mut self, rows: &[&Project], text: &str) {
        *self = Self::default();
        if !text.trim().is_empty()
            && let [only] = rows
        {
            self.name = Some(only.name.clone());
        }
    }
}

impl State {
    pub(super) fn search_changed(&mut self, cx: &gpui::App) {
        self.scroll.set_offset(Default::default());
        let field = self.search.read(cx);
        let Some(list) = self
            .list
            .as_deref()
            .filter(|_| !field.composing() && !field.text.trim().is_empty())
        else {
            self.cursor = Cursor::default();
            return;
        };
        let rows = self
            .filter
            .rows(list, &field.text, OffsetDateTime::now_utc());
        self.cursor.search(&rows, &field.text);
    }

    pub(super) fn select_row(&mut self, name: String) {
        self.versions = Default::default();
        self.list_offset = self.scroll.offset();
        self.reset_info();
        self.selected = Some(name);
    }

    pub(super) fn return_to_list(
        &mut self,
        w: &mut Window,
        root: &FocusHandle,
        cx: &mut Context<Dashboard>,
    ) {
        let resume =
            self.timeline.is_none() && self.selected.is_some() && self.cursor.name == self.selected;
        self.selected = None;
        self.reset_info();
        self.scroll.set_offset(self.list_offset);
        if resume {
            w.focus(&self.search.read(cx).focus.clone(), cx);
        } else {
            w.focus(root, cx);
        }
    }

    pub(super) fn clear_filter(&mut self, cx: &mut Context<Dashboard>) {
        self.filter = Filter::default();
        self.search.update(cx, |f, cx| f.set(String::new(), cx));
        self.scroll.set_offset(Default::default());
    }
}

fn display_source(spec: &Spec) -> String {
    if spec.kind == Kind::Yaml {
        return String::new();
    }
    project_review::source(spec)
}

fn commit_id(spec: &Spec) -> Option<&str> {
    let id = spec.commit.as_str();
    (matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())).then_some(id)
}

fn repository_info(spec: &Spec) -> Vec<(&'static str, String)> {
    if !spec.kind.repository() {
        return Vec::new();
    }
    let mut info = Vec::new();
    if !spec.branch.is_empty() {
        info.push(("브랜치", spec.branch.clone()));
    }
    if !spec.file.is_empty() {
        info.push((
            if spec.kind.compose() {
                "Compose 파일"
            } else {
                "빌드 파일"
            },
            spec.file.clone(),
        ));
    }
    if let Some(id) = commit_id(spec) {
        info.push(("커밋", id[..10].to_owned()));
    }
    info
}

#[derive(Debug, PartialEq)]
enum RevisionMatch {
    Same,
    Different,
    Unknown,
}

struct RevisionPeer<'a> {
    name: &'a str,
    commit: Option<&'a str>,
    comparison: RevisionMatch,
    runtime: Option<Runtime>,
}

fn revision_peers<'a>(
    selected: &str,
    spec: &Spec,
    projects: &'a [Project],
) -> Vec<RevisionPeer<'a>> {
    if !spec.kind.repository() || spec.branch.is_empty() || spec.file.is_empty() {
        return Vec::new();
    }
    let Some(path) = editor::github_path(&spec.source) else {
        return Vec::new();
    };
    let current = commit_id(spec);
    projects
        .iter()
        .filter(|p| p.name != selected)
        .filter_map(|p| {
            let other = p.config.as_ref()?;
            if other.kind != spec.kind
                || other.branch != spec.branch
                || other.file != spec.file
                || !editor::github_path(&other.source)?.eq_ignore_ascii_case(path)
            {
                return None;
            }
            let commit = commit_id(other);
            // 화면의 짧은 표기가 같아도 전체 커밋과 실제 실행 상태는 다를 수 있다.
            let comparison = match (current, commit) {
                (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) => RevisionMatch::Same,
                (Some(_), Some(_)) => RevisionMatch::Different,
                _ => RevisionMatch::Unknown,
            };
            Some(RevisionPeer {
                name: &p.name,
                commit,
                comparison,
                runtime: p.runtime,
            })
        })
        .collect()
}

fn revision_comparison(state: &State, spec: &Spec) -> Option<Div> {
    let selected = state.selected.as_deref()?;
    let peers = revision_peers(selected, spec, state.list.as_deref()?);
    if peers.is_empty() {
        return None;
    }
    let count = peers.len();
    let current = commit_id(spec).unwrap_or("미확인");
    let rows = peers.into_iter().enumerate().map(|(i, peer)| {
        let (caption, color) = match peer.comparison {
            RevisionMatch::Same => ("일치", INK),
            RevisionMatch::Different => ("다름", CPU),
            RevisionMatch::Unknown => ("미확인", MUTED),
        };
        let hint = format!(
            "이 프로젝트  {current}\n{}  {}",
            peer.name,
            peer.commit.unwrap_or("미확인")
        );
        let short = peer.commit.map_or("—", |id| &id[..10]);
        row()
            .id(("project-revision", i))
            .gap(px(10.))
            .h(px(24.))
            .flex_shrink_0()
            .child(
                label(peer.name.to_owned(), 12., INK)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                label(short.to_owned(), 12., MUTED)
                    .w(px(85.))
                    .flex_shrink_0(),
            )
            .child(label(caption, 12., color).w(px(46.)).flex_shrink_0())
            .child(
                detail_filters::status(peer.runtime)
                    .w(px(102.))
                    .flex_shrink_0(),
            )
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone().into())).into())
    });
    Some(
        col()
            .gap(px(5.))
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(8.))
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(bold(format!("같은 소스의 다른 프로젝트 {count}개"), 12.))
                    .child(label("이 프로젝트와 설정 커밋 비교", 12., MUTED))
                    .when(count > 4, |r| {
                        r.child(label("스크롤하여 더 보기", 11., MUTED).ml_auto())
                    }),
            )
            .child(
                div()
                    .id(format!("project-revisions-{selected}"))
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .child(col().flex_shrink_0().children(rows)),
            ),
    )
}

impl Dashboard {
    pub(super) fn project_summary(&self, spec: &Spec, cx: &Context<Self>) -> Div {
        let source = display_source(spec);
        let info = repository_info(spec);
        let auto = if spec.auto {
            "자동 배포 켜짐"
        } else {
            "자동 배포 꺼짐"
        };
        col()
            .gap(px(10.))
            .p(px(13.))
            .rounded(px(10.))
            .bg(rgb(0xf6f8fc))
            .child(
                row()
                    .gap(px(9.))
                    .flex_wrap()
                    .child(icon(
                        if spec.kind.compose() || spec.kind == Kind::Image {
                            BOX
                        } else {
                            deployment_page::CLOUD
                        },
                        CPU,
                        16.,
                    ))
                    .child(bold(spec.kind.title(), 13.))
                    .when(spec.kind.repository(), |r| {
                        r.child(
                            label(auto, 11., if spec.auto { CPU } else { MUTED })
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(rgb(if spec.auto { BLUE_BG } else { 0xe8edf5 })),
                        )
                    })
                    .child(label(format!("환경 변수 {}개", spec.env.len()), 12., MUTED).ml_auto()),
            )
            .when(!source.is_empty(), |c| {
                c.child(
                    label(source.clone(), 13., INK)
                        .truncate()
                        .id("project-source-summary")
                        .tooltip(move |_, cx| cx.new(|_| ToolLabel(source.clone().into())).into()),
                )
            })
            .when(!info.is_empty(), |c| {
                c.child(
                    row()
                        .flex_wrap()
                        .gap(px(12.))
                        .children(info.into_iter().enumerate().map(|(i, (title, value))| {
                            row()
                                .id(("project-source-info", i))
                                .min_w_0()
                                .max_w_full()
                                .gap(px(6.))
                                .child(label(title, 12., MUTED).flex_shrink_0())
                                .child(label(value.clone(), 12., INK).min_w_0().truncate())
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ToolLabel(value.clone().into())).into()
                                })
                        })),
                )
            })
            .children(revision_comparison(&self.projects, spec))
            .child(routes::connections(spec, self.projects.copied_endpoint, cx))
    }

    pub(in crate::dashboard) fn project_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let p = &mut self.projects;
        if p.unconfirmed && p.edit.is_none() {
            return false;
        }
        if p.log.is_some() {
            return self.project_log_key(e, w, cx);
        }
        let key = &e.keystroke;
        let m = key.modifiers;
        if !p.busy
            && p.check.is_some()
            && p.error.is_empty()
            && key.key == "escape"
            && !m.platform
            && !m.control
            && !m.shift
            && !m.alt
        {
            if !e.is_held {
                p.close_check();
                cx.notify();
            }
            return true;
        }
        if p.images || p.busy || m.control || m.alt {
            return false;
        }
        if let Some(edit) = &mut p.edit
            && edit.previewing_variables()
        {
            if key.key == "escape" && !m.platform && !m.shift && !e.is_held {
                self.finish_paste(false, w, cx);
            }
            return matches!(key.key.as_str(), "escape" | "enter" | "tab" | "g" | "f");
        }
        if p.pending.is_some() {
            if let Some(view) = &p.delete_preview
                && view.search_key(e, w, cx)
            {
                return true;
            }
            if key.key == "escape" && !m.platform && !m.shift {
                if !e.is_held {
                    self.back_from_project_review(w, cx);
                }
                return true;
            }
            return false;
        }
        if !m.platform
            && key.key == "tab"
            && let Some(edit) = &p.edit
        {
            return edit.tab(m.shift, w, cx);
        }
        if m.platform
            && key.key == "g"
            && let Some(edit) = &p.edit
        {
            if !e.is_held {
                edit.jump_issue(m.shift, w, cx);
            }
            return true;
        }
        if m.shift {
            return false;
        }
        if let Some(edit) = &mut p.edit {
            if !m.platform && key.key == "escape" && edit.continue_writing(w, cx) {
                return true;
            }
            return self.branch_key(e, w, cx) || self.variable_key(e, w, cx);
        }
        if p.selected.is_some() {
            if key.key == "escape" && !m.platform && !e.is_held {
                p.return_to_list(w, &self.focus, cx);
                cx.notify();
                return true;
            }
            return false;
        }
        if p.timeline.is_some() {
            return self.history_key(e, w, cx);
        }
        let Some(list) = p.list.as_deref().filter(|v| !v.is_empty()) else {
            return false;
        };
        let field = p.search.read(cx);
        match (m.platform, key.key.as_str()) {
            (true, "f") => {
                let focus = field.focus.clone();
                p.search_changed(cx);
                w.focus(&focus, cx);
            }
            (false, "escape") if field.focus.is_focused(w) => {
                if field.composing() || e.is_held {
                    return true;
                }
                if field.text.is_empty() {
                    p.cursor = Cursor::default();
                    w.focus(&self.focus, cx);
                } else {
                    p.search.update(cx, |f, cx| f.set(String::new(), cx));
                }
            }
            (false, "up" | "down" | "enter") if field.focus.is_focused(w) && !field.composing() => {
                let rows = p.filter.rows(list, &field.text, OffsetDateTime::now_utc());
                if key.key != "enter" {
                    p.cursor.step(&rows, key.key == "up");
                    if p.cursor.position(&rows) == Some(0) {
                        p.scroll.set_offset(Default::default());
                    }
                } else if !e.is_held
                    && let Some(i) = p.cursor.position(&rows)
                {
                    p.select_row(rows[i].name.clone());
                    w.focus(&self.focus, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn project_list(&self, all: &[Project], w: &Window, cx: &Context<Self>) -> Div {
        let p = &self.projects;
        let query = &p.search.read(cx).text;
        // 30일과 만료 경계에 걸쳐도 개수와 행은 같은 시각 기준으로 표시한다.
        let now = OffsetDateTime::now_utc();
        let (rows, overlaps) = p.filter.selection(all, query, now);
        let primary = p.filter.scope.primary();
        let searching = p.search.read(cx).focus.is_focused(w);
        let cursor = p.cursor.position(&rows);
        let reveal = p.cursor.reveal.take();
        let details = p.filter.details;
        let modified = p.filter.scope != Scope::All
            || p.filter.recent
            || details.active()
            || !query.is_empty();
        let mut controls = row().gap(px(5.)).flex_wrap();
        for (i, (scope, title)) in [
            (Scope::All, "전체"),
            (Scope::Attention, "확인 필요"),
            (Scope::Auto, "자동 배포"),
            (Scope::Routes, "도메인·포트"),
            (Scope::Certificates, "인증서 점검"),
        ]
        .into_iter()
        .enumerate()
        {
            let n = all.iter().filter(|item| scope.accepts(item, now)).count();
            controls = controls.child(
                button(("project-filter", i), title, primary == scope)
                    .child(label(
                        n.to_string(),
                        12.,
                        if matches!(scope, Scope::Attention | Scope::Certificates) && n > 0 {
                            ORANGE
                        } else {
                            MUTED
                        },
                    ))
                    .when(scope == Scope::Attention, |r| {
                        r.tooltip(|_, cx| {
                            cx.new(|_| {
                                ToolLabel(
                                    "최근 작업 실패, 활성 버전 없음, 컨테이너 누락이나 상태 이상"
                                        .into(),
                                )
                            })
                            .into()
                        })
                    })
                    .when(scope == Scope::Certificates, |r| {
                        r.tooltip(|_, cx| {
                            cx.new(|_| {
                                ToolLabel(
                                    "30일 이내 만료, 이미 만료 또는 미확인인 HTTPS 인증서".into(),
                                )
                            })
                            .into()
                        })
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.projects.filter.scope = scope;
                        this.projects.search_changed(cx);
                        cx.notify();
                    })),
            );
        }
        controls = controls.child(details.toggle(cx)).child(
            row().gap(px(3.)).ml_auto().children(
                [(false, "이름순"), (true, "최근순")]
                    .into_iter()
                    .map(|(recent, title)| {
                        button(
                            ("project-order", recent as usize),
                            title,
                            p.filter.recent == recent,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.projects.filter.recent = recent;
                            this.projects.cursor.reveal.set(true);
                            cx.notify();
                        }))
                    }),
            ),
        );
        let mut list = card()
            .gap(px(10.))
            .p(px(16.))
            .child(
                row()
                    .gap(px(9.))
                    .child(bold("배포 프로젝트", 15.))
                    .child(label(
                        if rows.len() == all.len() {
                            format!("{}개", all.len())
                        } else {
                            format!("{} / {}개", rows.len(), all.len())
                        },
                        12.,
                        MUTED,
                    ))
                    .when(searching && !rows.is_empty(), |r| {
                        r.child(label(
                            cursor.map_or_else(
                                || "↑↓ 선택".into(),
                                |i| format!("{} / {}  ↵", i + 1, rows.len()),
                            ),
                            11.,
                            CPU,
                        ))
                    })
                    .child(
                        div()
                            .ml_auto()
                            .flex_1()
                            .min_w(px(150.))
                            .max_w(px(315.))
                            .child(p.search.clone()),
                    )
                    .child(row().w(px(56.)).justify_center().child(if modified {
                        button("project-reset", "초기화", false)
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.projects.clear_filter(cx);
                                w.focus(&this.projects.search.read(cx).focus.clone(), cx);
                                cx.notify();
                            }))
                            .into_any_element()
                    } else {
                        label("⌘F", 11., MUTED).into_any_element()
                    })),
            )
            .child(controls)
            .when(details.expanded || details.active(), |list| {
                list.child(details.view(all, cx))
            });
        if primary == Scope::Routes {
            let selected = p.filter.scope == Scope::Overlaps;
            list = list.child(
                row()
                    .gap(px(9.))
                    .flex_wrap()
                    .child(
                        button("project-route-overlaps", "겹침만", selected)
                            .h(px(27.))
                            .px(px(8.))
                            .flex_shrink_0()
                            .child(label(
                                overlaps.len().to_string(),
                                12.,
                                if overlaps.is_empty() { MUTED } else { ORANGE },
                            ))
                            .tooltip(|_, cx| {
                                cx.new(|_| {
                                    ToolLabel(
                                        "도메인이나 서버 로컬 포트가 겹치는 프로젝트 수\n검색과 상세 조건 적용 전의 전체 설정 기준"
                                            .into(),
                                    )
                                })
                                .into()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.projects.filter.scope = if selected {
                                    Scope::Routes
                                } else {
                                    Scope::Overlaps
                                };
                                this.projects.search_changed(cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        label(
                            "전체 설정 기준  ·  도메인 없는 Compose는 파일에서 포트 확인  ·  port:8080  ·  domain:app.example.com",
                            12.,
                            MUTED,
                        )
                        .min_w_0(),
                    ),
            );
        } else if p.filter.scope == Scope::Certificates {
            list = list.child(label("마지막 조회 기준  ·  30일 이내 만료되거나 이미 만료된 인증서와 만료일을 확인하지 못한 항목입니다.", 12., MUTED));
        }
        if rows.is_empty() {
            return list.child(
                label(
                    if p.filter.scope == Scope::Overlaps && overlaps.is_empty() {
                        "다른 프로젝트와 도메인이나 서버 로컬 포트가 겹치는 설정이 없습니다."
                    } else if p.filter.scope == Scope::Overlaps {
                        "조건에 맞는 프로젝트가 없습니다. 검색어나 상세 조건을 변경하거나 ‘겹침만’을 해제하세요."
                    } else if details.active() {
                        "선택한 조건에 맞는 프로젝트가 없습니다. 배포 방식이나 실행 상태를 해제해 보세요."
                    } else if query.trim().is_empty() && p.filter.scope == Scope::Attention {
                        "현재 확인이 필요한 프로젝트가 없습니다."
                    } else if query.trim().is_empty() && p.filter.scope == Scope::Routes {
                        "직접 배포 설정에 도메인이나 서버 로컬 포트를 지정한 프로젝트가 없습니다."
                    } else if query.trim().is_empty() && p.filter.scope == Scope::Certificates {
                        "마지막으로 조회한 프로젝트에 점검 대상이 없습니다."
                    } else {
                        "조건에 맞는 프로젝트가 없습니다. 검색어나 필터를 변경하세요."
                    },
                    13.,
                    MUTED,
                )
                .py(px(16.)),
            );
        }
        for (i, project) in rows.into_iter().enumerate() {
            let name = project.name.clone();
            let pointed = cursor == Some(i) && searching;
            let route = project
                .config
                .as_ref()
                .filter(|_| matches!(primary, Scope::Routes | Scope::Certificates));
            let mut full_name = route.map_or_else(|| name.clone(), |s| routes::tooltip(&name, s));
            if project.runtime == Some(Runtime::Partial) {
                full_name.push_str("  ·  일부 실행 또는 상태 확인 필요");
            }
            let source = || {
                project.config.as_ref().map_or_else(
                    || "활성 버전 없음".to_owned(),
                    |s| {
                        let source = display_source(s);
                        [
                            s.kind.title(),
                            source.as_str(),
                            if s.kind.repository() { &s.branch } else { "" },
                        ]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("  ·  ")
                    },
                )
            };
            let recent = || match project.history.first() {
                Some(e) => col()
                    .gap(px(4.))
                    .items_end()
                    .child(
                        label(
                            format!("{} {}", e.action, e.status),
                            12.,
                            match e.status.as_str() {
                                "성공" => GREEN,
                                "실패" => ORANGE,
                                _ => MUTED,
                            },
                        )
                        .font_weight(FontWeight::MEDIUM),
                    )
                    .child(label(p.zone.display(&e.time), 11., MUTED)),
                None => col().child(label("작업 기록 없음", 12., MUTED)),
            };
            list = list.child(
                row().border_t_1().border_color(rgb(LINE)).pt(px(7.)).child(
                    row()
                        .id(("project", i))
                        .role(gpui::Role::Button)
                        .aria_label(format!("{name} 프로젝트 상세 보기"))
                        .w_full()
                        .gap(px(11.))
                        .px(px(7.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .when(!pointed, |v| v.hover(|r| r.bg(rgb(0xf5f8fd))))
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
                            r.child(project_history::reveal_entry(p.scroll.clone()))
                        })
                        .tooltip(move |_, cx| {
                            cx.new(|_| ToolLabel(full_name.clone().into())).into()
                        })
                        .child(icon(deployment_page::CLOUD, CPU, 18.))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(4.))
                                .child(
                                    row()
                                        .gap(px(9.))
                                        .child(bold(name.clone(), 14.).min_w_0().truncate())
                                        .when(Scope::Auto.accepts(project, now), |r| {
                                            r.child(label("자동", 11., CPU).flex_shrink_0())
                                        })
                                        .child(
                                            detail_filters::status(project.runtime).flex_shrink_0(),
                                        )
                                        .when_some(overlaps.label(project), |r, title| {
                                            r.child(
                                                label(title, 11., 0xa5480c)
                                                    .bg(rgb(0xfff6ec))
                                                    .px(px(6.))
                                                    .rounded(px(4.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .flex_shrink_0(),
                                            )
                                        }),
                                )
                                .child(if let Some(spec) = route {
                                    routes::destination(spec, now)
                                } else {
                                    let color = if project.config.is_some() {
                                        MUTED
                                    } else {
                                        ORANGE
                                    };
                                    row()
                                        .gap(px(7.))
                                        .min_w_0()
                                        .children(project_history::failure_badge(project))
                                        .child(label(source(), 12., color).min_w_0().truncate())
                                }),
                        )
                        .child(route.map_or_else(recent, routes::ports).flex_shrink_0())
                        .when(project.runtime.is_some(), |r| {
                            r.child(label("상세", 12., CPU).flex_shrink_0())
                        })
                        .child(icon("m9 5 7 7-7 7", MUTED, 15.))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.projects.cursor = Cursor::default();
                            this.projects.select_row(name.clone());
                            w.focus(&this.focus, cx);
                            cx.notify();
                        })),
                ),
            );
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy_client::Event;

    fn item(name: &str, runtime: Option<Runtime>, time: &str, status: &str) -> Project {
        Project {
            name: name.into(),
            config: Some(Spec::default()),
            runtime,
            history: vec![Event {
                id: String::new(),
                release: String::new(),
                action: "배포".into(),
                version: "이전 버전".into(),
                time: time.into(),
                status: status.into(),
            }],
        }
    }

    #[test]
    fn attention_keeps_a_failed_update_visible_while_the_old_version_runs() {
        let mut p = item(
            "web",
            Some(Runtime::Running),
            "2026-01-01 10:00 UTC",
            "실패",
        );
        assert!(Scope::Attention.accepts(&p, OffsetDateTime::UNIX_EPOCH));
        p.history[0].status = "성공".into();
        for runtime in [None, Some(Runtime::Stopped), Some(Runtime::Running)] {
            p.runtime = runtime;
            assert!(!Scope::Attention.accepts(&p, OffsetDateTime::UNIX_EPOCH));
        }
        for runtime in [Runtime::Partial, Runtime::Conflict, Runtime::Missing] {
            p.runtime = Some(runtime);
            assert!(Scope::Attention.accepts(&p, OffsetDateTime::UNIX_EPOCH));
        }
        p.runtime = None;
        p.history.clear();
        p.config = None;
        assert!(Scope::Attention.accepts(&p, OffsetDateTime::UNIX_EPOCH));
        assert!(!Scope::Auto.accepts(&p, OffsetDateTime::UNIX_EPOCH));
    }

    #[test]
    fn successful_power_actions_do_not_resolve_an_earlier_failed_deployment() {
        let now = OffsetDateTime::UNIX_EPOCH;
        let time = "2026-01-01 10:00 UTC";
        let mut service = item("shop", Some(Runtime::Running), time, "실패");
        service.history[0].id = "failed-id".into();
        service.history[0].action = "자동 배포".into();
        // 마지막 작업에 이미 실패가 나타나므로 보조 표시는 생략한다.
        assert!(project_history::failure_before_latest_action(&service).is_none());
        for (action, runtime) in [("시작", Runtime::Running), ("중지", Runtime::Stopped)] {
            let mut power = item("shop", None, time, "성공").history.remove(0);
            power.action = action.into();
            service.runtime = Some(runtime);
            service.history.insert(0, power);
            assert!(Scope::Attention.accepts(&service, now));
            assert_eq!(
                project_history::failure_before_latest_action(&service)
                    .unwrap()
                    .id,
                "failed-id"
            );
        }
        for (action, status) in [("롤백", "성공"), ("배포", "성공"), ("업데이트", "진행 중")]
        {
            let mut newer = item("shop", None, time, status).history.remove(0);
            newer.action = action.into();
            service.history.insert(0, newer);
            assert!(!Scope::Attention.accepts(&service, now));
            assert!(project_history::failure_before_latest_action(&service).is_none());
            service.history.remove(0);
        }
    }

    #[test]
    fn still_reports_independent_power_failure_without_inventing_a_release_failure() {
        let mut service = item("web", Some(Runtime::Stopped), "", "실패");
        service.history[0].action = "시작".into();
        assert!(Scope::Attention.accepts(&service, OffsetDateTime::UNIX_EPOCH));
        assert!(project_history::failure_before_latest_action(&service).is_none());
        service.history[0].status = "성공".into();
        assert!(!Scope::Attention.accepts(&service, OffsetDateTime::UNIX_EPOCH));
        service.history.clear();
        assert!(!Scope::Attention.accepts(&service, OffsetDateTime::UNIX_EPOCH));
    }

    #[test]
    fn peer_revisions_compare_full_commit_ids_independently_of_current_runtime() {
        let spec = Spec {
            kind: Kind::Git,
            source: "https://github.com/Lab/API".into(),
            branch: "main".into(),
            file: "Dockerfile".into(),
            commit: "a".repeat(40),
            ..Default::default()
        };
        let entry = |name: &str, state, commit: &str| Project {
            name: name.into(),
            runtime: state,
            history: vec![],
            config: Some(Spec {
                source: "git@github.com:lab/api.git".into(),
                commit: commit.into(),
                ..spec.clone()
            }),
        };
        let projects = [
            entry("api", Some(Runtime::Running), &spec.commit),
            entry("staging", Some(Runtime::Stopped), &"A".repeat(40)),
            entry(
                "canary",
                Some(Runtime::Running),
                &format!("{}b", "a".repeat(39)),
            ),
            entry("incomplete", None, "aaaaaaaaaa"),
            entry("other", None, &"a".repeat(64)),
            entry("invalid", None, &"z".repeat(40)),
        ];
        let peers = revision_peers("api", &spec, &projects);
        assert_eq!(
            peers.iter().map(|v| v.name).collect::<Vec<_>>(),
            ["staging", "canary", "incomplete", "other", "invalid"]
        );
        assert_eq!(peers[0].comparison, RevisionMatch::Same);
        assert!(peers[0].runtime == Some(Runtime::Stopped));
        assert_eq!(peers[1].comparison, RevisionMatch::Different);
        assert_eq!(peers[2].comparison, RevisionMatch::Unknown);
        assert_eq!(peers[3].comparison, RevisionMatch::Different);
        assert!(peers[4].commit.is_none());
        let long = Spec {
            commit: "A".repeat(64),
            ..spec.clone()
        };
        assert_eq!(
            revision_peers("api", &long, &projects)[3].comparison,
            RevisionMatch::Same
        );
        let missing = Spec {
            commit: String::new(),
            ..spec
        };
        assert!(
            revision_peers("api", &missing, &projects)
                .iter()
                .all(|p| p.comparison == RevisionMatch::Unknown)
        );
    }

    #[test]
    fn compare_only_complete_matching_github_project_sources() {
        let spec = Spec {
            kind: Kind::Compose,
            source: "git@github.com:team/app.git".into(),
            branch: "Release".into(),
            file: "ops/compose.yml".into(),
            ..Default::default()
        };
        let peer = |config| Project {
            name: "other".into(),
            runtime: None,
            history: vec![],
            config,
        };
        let mut entries = vec![
            peer(None),
            peer(Some(Spec {
                kind: Kind::Git,
                ..spec.clone()
            })),
            peer(Some(Spec {
                kind: Kind::Yaml,
                ..spec.clone()
            })),
            peer(Some(Spec {
                branch: "release".into(),
                ..spec.clone()
            })),
            peer(Some(Spec {
                file: "OPS/compose.yml".into(),
                ..spec.clone()
            })),
        ];
        for url in [
            "https://github.com/team/app?key=demo",
            "https://token@github.com/team/app",
            "https://github.com/team/.git",
            "git@github.com:team/else.git",
            "https://github.com/team/app/more",
        ] {
            entries.push(peer(Some(Spec {
                source: url.into(),
                ..spec.clone()
            })));
        }
        assert!(revision_peers("current", &spec, &entries).is_empty());
        let valid = Spec {
            source: "https://github.com/TEAM/app".into(),
            ..spec.clone()
        };
        entries.push(peer(Some(valid)));
        assert_eq!(revision_peers("current", &spec, &entries).len(), 1);
        for invalid in [
            Spec {
                kind: Kind::Image,
                ..spec.clone()
            },
            Spec {
                file: String::new(),
                ..spec.clone()
            },
            Spec {
                branch: String::new(),
                ..spec.clone()
            },
            Spec {
                source: "https://github.com/bad".into(),
                ..spec
            },
        ] {
            assert!(revision_peers("current", &invalid, &entries).is_empty());
        }
    }

    #[test]
    fn source_only_shows_metadata_applicable_to_the_configured_deployment_method() {
        let mut spec = Spec {
            source: "https://github.com/example/web".into(),
            branch: "main".into(),
            file: "docker/Dockerfile".into(),
            commit: "b".repeat(40),
            ..Default::default()
        };
        assert_eq!(
            repository_info(&spec),
            vec![
                ("브랜치", "main".into()),
                ("빌드 파일", "docker/Dockerfile".into()),
                ("커밋", "bbbbbbbbbb".into())
            ]
        );
        spec.kind = Kind::Compose;
        spec.file = "deploy/production.yml".into();
        spec.commit = "아".repeat(12) + "test";
        assert_eq!(
            repository_info(&spec),
            vec![
                ("브랜치", "main".into()),
                ("Compose 파일", "deploy/production.yml".into())
            ]
        );
        spec.kind = Kind::Image;
        spec.source = format!("web@sha256:{}", "c".repeat(64));
        assert!(repository_info(&spec).is_empty());
        assert_eq!(display_source(&spec), spec.source);
        spec.kind = Kind::Yaml;
        spec.yaml = Some("private contents".into());
        assert!(repository_info(&spec).is_empty());
        assert!(display_source(&spec).is_empty());
    }

    #[test]
    fn masks_credentials_in_the_summary_and_excludes_them_from_search() {
        let mut app = item("shop", None, "", "성공");
        let spec = app.config.as_mut().unwrap();
        spec.source = "https://user:private@github.com/example/shop".into();
        assert!(!display_source(spec).contains("private"));
        let apps = [app];
        assert!(
            Filter::default()
                .rows(&apps, "private", OffsetDateTime::UNIX_EPOCH)
                .is_empty()
        );
    }

    #[test]
    fn search_combines_public_fields_with_scope_without_matching_secrets_or_history() {
        let mut p = item("store", None, "", "성공");
        let s = p.config.as_mut().unwrap();
        s.source = "org/repo".into();
        s.domain = "web.example.test".into();
        s.branch = "Feature/UI".into();
        s.auto = true;
        s.env.insert("SECRET".into(), Some("private".into()));
        s.yaml = Some("dbpass".into());
        let all = [p, item("store-backup", None, "", "성공")];
        let mut filter = Filter {
            scope: Scope::Auto,
            ..Filter::default()
        };
        assert_eq!(
            filter
                .rows(
                    &all,
                    " STORE   rEpo /ui  EXAMPLE ",
                    OffsetDateTime::UNIX_EPOCH
                )
                .len(),
            1
        );
        assert_eq!(
            filter.rows(&all, "   ", OffsetDateTime::UNIX_EPOCH).len(),
            1
        );
        for word in ["secret", "private", "dbpass", "이전", "store-backup"] {
            assert!(
                filter
                    .rows(&all, word, OffsetDateTime::UNIX_EPOCH)
                    .is_empty()
            );
        }
        filter.scope = Scope::All;
        assert_eq!(
            filter.rows(&all, "store", OffsetDateTime::UNIX_EPOCH).len(),
            2
        );
    }

    #[test]
    fn compose_without_a_domain_does_not_claim_a_form_port() {
        for kind in [Kind::Compose, Kind::Yaml] {
            let mut all = [
                item("compose", Some(Runtime::Running), "", "성공"),
                item("app", Some(Runtime::Stopped), "", "성공"),
                item("worker", Some(Runtime::Running), "", "성공"),
            ];
            for project in &mut all {
                let spec = project.config.as_mut().unwrap();
                spec.port = 8080;
                spec.domain.clear();
            }
            all[0].config.as_mut().unwrap().kind = kind;
            let routes = Filter {
                scope: Scope::Routes,
                ..Filter::default()
            };
            let now = OffsetDateTime::UNIX_EPOCH;
            let overlaps = routes::Overlaps::collect(&all);
            assert_eq!(overlaps.len(), 2);
            assert_eq!(overlaps.label(&all[0]), None);
            assert_eq!(routes.rows(&all, "", now).len(), 2);
            let search = Filter::default();
            assert!(search.rows(&all, "compose port:8080", now).is_empty());
            assert_eq!(search.rows(&all, "compose", now).len(), 1);

            all[0].config.as_mut().unwrap().domain = "compose.example.test".into();
            assert_eq!(routes.rows(&all, "port:8080", now).len(), 3);
            assert_eq!(routes::Overlaps::collect(&all).len(), 3);
        }
    }

    #[test]
    fn conflicting_bindings_use_all_names_before_search_and_count_a_project_once() {
        let project = |name: &str, domain: &str, port: u16, state| {
            let mut p = item(name, Some(state), "", "성공");
            p.config = Some(Spec {
                domain: domain.into(),
                port,
                internal: 8080,
                ..Default::default()
            });
            p
        };
        let all = [
            project("api", "API.example.test", 8080, Runtime::Running),
            project("other", "api.example.test", 8888, Runtime::Stopped),
            project("db", "db.example.test", 8080, Runtime::Partial),
            project("free", "dev.api.example.test", 0, Runtime::Running),
            project("none", "", 0, Runtime::Running),
            project("empty", "", 0, Runtime::Running),
        ];
        let overlaps = routes::Overlaps::collect(&all);
        assert_eq!(overlaps.len(), 3);
        assert_eq!(overlaps.label(&all[0]), Some("도메인·포트 겹침"));
        assert_eq!(overlaps.label(&all[1]), Some("도메인 겹침"));
        assert_eq!(overlaps.label(&all[2]), Some("포트 겹침"));
        for single in &all[3..] {
            assert_eq!(overlaps.label(single), None);
        }
        let filter = Filter {
            scope: Scope::Overlaps,
            ..Default::default()
        };
        let names = |q: &str| {
            filter
                .rows(&all, q, OffsetDateTime::UNIX_EPOCH)
                .into_iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["api", "db", "other"]);
        assert_eq!(names("other port:8888"), ["other"]);
        assert_eq!(names("domain:api.example.test"), ["api", "other"]);
        assert!(names("dev.api").is_empty());
    }

    #[test]
    fn a_missing_config_or_repeated_name_does_not_create_another_owner() {
        let mut all = [
            item("api", None, "", ""),
            item("api", None, "", ""),
            item("missing", None, "", ""),
        ];
        for p in &mut all[..2] {
            p.config = Some(Spec {
                domain: "demo.example.test".into(),
                port: 9000,
                ..Default::default()
            });
        }
        all[2].config = None;
        assert_eq!(routes::Overlaps::collect(&all).len(), 0);
        all[1].name = "worker".into();
        assert_eq!(routes::Overlaps::collect(&all).len(), 2);
        all[1].config = None;
        assert_eq!(routes::Overlaps::collect(&all).len(), 0);
    }

    #[test]
    fn routes_include_stopped_projects_but_match_only_configured_host_ports() {
        let mut all = [
            item("api", Some(Runtime::Running), "", "성공"),
            item("backup", Some(Runtime::Stopped), "", "성공"),
            item("jobs", None, "", "성공"),
            item("empty", None, "", "실패"),
        ];
        let s = all[0].config.as_mut().unwrap();
        s.port = 8080;
        s.internal = 808;
        s.https = true;
        s.domain = "api.example.test".into();
        all[1].config.as_mut().unwrap().port = 8080;
        all[2].config.as_mut().unwrap().internal = 8080;
        all[3].config = None;
        let filter = Filter {
            scope: Scope::Routes,
            ..Filter::default()
        };
        let names = |q: &str| {
            filter
                .rows(&all, q, OffsetDateTime::UNIX_EPOCH)
                .into_iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(""), ["api", "backup"]);
        assert_eq!(names("PORT:8080"), ["api", "backup"]);
        assert_eq!(names("domain:API.EXAMPLE.TEST. port:8080"), ["api"]);
        assert_eq!(names("https://api.example.test/"), ["api"]);
        for query in [
            "port:808",
            "port:0",
            "port:65536",
            "port:",
            "domain:example.test",
            "http://api.example.test/",
        ] {
            assert!(names(query).is_empty(), "{query}");
        }
    }

    #[test]
    fn routes_keep_long_addresses_complete_and_skip_malformed_hosts() {
        let mut spec = Spec {
            domain: format!("{}.{}.example.test", "a".repeat(61), "b".repeat(61)),
            https: true,
            port: 3001,
            ..Default::default()
        };
        let hint = routes::tooltip("web", &spec);
        assert!(hint.lines().all(|line| line.len() <= 60));
        assert!(
            hint.replace('\n', "")
                .contains(&format!("https://{}", spec.domain))
        );
        spec.domain = "user:secret@api.example.test".into();
        assert!(routes::host(&spec).is_none());
        assert!(!routes::tooltip("web", &spec).contains("secret"));
    }

    #[test]
    fn newest_orders_utc_minutes_then_names_and_keeps_empty_history_at_the_end() {
        let mut all = [
            item("beta", None, "2026-12-31 23:59 UTC", "실패"),
            item("alpha", None, "2026-12-31 23:59 UTC", "성공"),
            item("web", None, "2027-01-01 00:00 UTC", "성공"),
            item("archive", None, "", "성공"),
        ];
        all[3].history.clear();
        let names = |recent| {
            Filter {
                recent,
                ..Filter::default()
            }
            .rows(&all, "", OffsetDateTime::UNIX_EPOCH)
            .into_iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
        };
        assert_eq!(names(true), ["web", "alpha", "beta", "archive"]);
        assert_eq!(names(false), ["alpha", "archive", "beta", "web"]);
        assert_eq!(all[0].name, "beta");
    }

    #[test]
    fn arrows_clamp_at_list_ends_and_start_at_either_edge() {
        let a = item("app", None, "", "성공");
        let b = item("db", None, "", "성공");
        let rows = [&a, &b];
        let mut c = Cursor::default();
        c.step(&rows, true);
        assert_eq!(c.position(&rows), Some(1));
        c.step(&rows, false);
        assert_eq!(c.position(&rows), Some(1));
        c.step(&rows, true);
        assert_eq!(c.position(&rows), Some(0));
        c.step(&rows, true);
        assert_eq!(c.position(&rows), Some(0));
        c.step(&[], false);
        assert!(c.position(&rows).is_none());
        c.step(&rows, false);
        assert_eq!(c.position(&rows), Some(0));
        assert!(c.reveal.take());
        assert!(!c.reveal.take());
    }

    #[test]
    fn keyboard_open_is_bound_to_a_unique_name_not_the_row_index() {
        let a = item("api", None, "2026-01-02 08:00 UTC", "성공");
        let b = item("billing", None, "2026-01-03 08:00 UTC", "성공");
        let copy = item("api", None, "2026-01-04 08:00 UTC", "성공");
        let mut c = Cursor::default();
        c.step(&[&a, &b], false);
        assert_eq!(c.position(&[&b, &a]), Some(1));
        assert_eq!(c.position(&[&b]), None);
        assert_eq!(c.position(&[&copy, &a]), None);
        c.step(&[&b], true);
        assert_eq!(c.position(&[&b]), Some(0));
    }

    #[test]
    fn only_a_single_nonempty_search_selects_a_project_automatically() {
        let a = item("app-dev", None, "", "성공");
        let b = item("app-prod", None, "", "성공");
        let mut c = Cursor::default();
        c.search(&[&a], "dev");
        assert_eq!(c.position(&[&a]), Some(0));
        c.search(&[&a, &b], "app");
        assert!(c.name.is_none());
        c.search(&[&a], "  ");
        assert!(c.name.is_none());
        c.search(&[&b], "PROD");
        c.search(&[], "removed");
        assert!(c.name.is_none());
    }
}
