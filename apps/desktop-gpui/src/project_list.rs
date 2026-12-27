//! SSH 직접 배포의 마지막 작업 결과와 현재 실행 상태는 서로 다를 수 있다.
use super::*;
use crate::dashboard::console::ToolLabel;

#[path = "project_routes.rs"]
mod routes;

#[derive(Clone, Copy, Default, PartialEq)]
enum Scope {
    #[default]
    All,
    Attention,
    Auto,
    Routes,
}

impl Scope {
    fn accepts(self, p: &Project) -> bool {
        match self {
            Self::All => true,
            Self::Attention => {
                p.config.is_none()
                    || matches!(
                        p.runtime,
                        Some(Runtime::Conflict | Runtime::Partial | Runtime::Missing)
                    )
                    || p.history.first().is_some_and(|e| e.status == "실패")
            }
            Self::Auto => p.config.as_ref().is_some_and(|s| s.auto),
            Self::Routes => p
                .config
                .as_ref()
                .is_some_and(|s| s.port > 0 || !s.domain.is_empty()),
        }
    }
}

#[derive(Default, PartialEq)]
pub(super) struct Filter {
    scope: Scope,
    recent: bool,
}

impl Filter {
    fn rows<'a>(&self, all: &'a [Project], text: &str) -> Vec<&'a Project> {
        let query = text.trim().to_lowercase();
        let mut rows: Vec<_> = all
            .iter()
            .filter(|p| {
                if !self.scope.accepts(p) {
                    return false;
                }
                if query.is_empty() {
                    return true;
                }
                let mut terms = p.name.to_lowercase();
                if let Some(s) = &p.config {
                    for v in [
                        s.source.as_str(),
                        s.branch.as_str(),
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
        rows
    }
}

impl State {
    pub(super) fn select_row(&mut self, name: String) {
        self.versions = Default::default();
        self.list_offset = self.scroll.offset();
        self.reset_info();
        self.selected = Some(name);
    }

    pub(super) fn return_to_list(&mut self) {
        self.selected = None;
        self.reset_info();
        self.scroll.set_offset(self.list_offset);
    }

    fn clear_filter(&mut self, cx: &mut Context<Dashboard>) {
        self.filter = Filter::default();
        self.search.update(cx, |f, cx| f.set(String::new(), cx));
        self.scroll.set_offset(Default::default());
    }
}

impl Dashboard {
    pub(in crate::dashboard) fn project_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let p = &mut self.projects;
        if p.log.is_some() {
            return self.project_log_key(e, w, cx);
        }
        let key = &e.keystroke;
        let m = key.modifiers;
        if p.images || p.busy || p.pending.is_some() || m.control || m.alt {
            return false;
        }
        if !m.platform
            && key.key == "tab"
            && let Some(edit) = &p.edit
        {
            return edit.tab(m.shift, w, cx);
        }
        if m.shift {
            return false;
        }
        if let Some(edit) = &mut p.edit {
            if !m.platform && key.key == "escape" && edit.continue_writing(w, cx) {
                return true;
            }
            return self.branch_key(e, w, cx);
        }
        if p.selected.is_some() {
            if key.key == "escape" && !m.platform && !e.is_held {
                p.return_to_list();
                w.focus(&self.focus, cx);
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
                p.scroll.set_offset(Default::default());
                w.focus(&field.focus.clone(), cx);
            }
            (false, "escape") if field.focus.is_focused(w) => {
                if field.composing() || e.is_held {
                    return true;
                }
                if field.text.is_empty() {
                    w.focus(&self.focus, cx);
                } else {
                    p.search.update(cx, |f, cx| f.set(String::new(), cx));
                }
            }
            (false, "enter") if field.focus.is_focused(w) => {
                if !field.composing()
                    && !e.is_held
                    && !field.text.trim().is_empty()
                    && let [project] = p.filter.rows(list, &field.text).as_slice()
                {
                    p.select_row(project.name.clone());
                    w.focus(&self.focus, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(super) fn project_list(&self, all: &[Project], cx: &Context<Self>) -> Div {
        let p = &self.projects;
        let query = &p.search.read(cx).text;
        let rows = p.filter.rows(all, query);
        let modified = p.filter != Filter::default() || !query.is_empty();
        let mut controls = row().gap(px(5.)).flex_wrap();
        for (i, (scope, title)) in [
            (Scope::All, "전체"),
            (Scope::Attention, "확인 필요"),
            (Scope::Auto, "자동 배포"),
            (Scope::Routes, "도메인·포트"),
        ]
        .into_iter()
        .enumerate()
        {
            let n = all.iter().filter(|item| scope.accepts(item)).count();
            controls = controls.child(
                button(("project-filter", i), title, p.filter.scope == scope)
                    .child(label(
                        n.to_string(),
                        12.,
                        if scope == Scope::Attention && n > 0 {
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
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.projects.filter.scope = scope;
                        this.projects.scroll.set_offset(Default::default());
                        cx.notify();
                    })),
            );
        }
        controls = controls.child(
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
            .child(controls);
        if p.filter.scope == Scope::Routes {
            list = list.child(label(
                "프로젝트 설정 기준  ·  서버 로컬 포트는 port:8080, 도메인은 domain:app.example.com으로 검색하세요.",
                12., MUTED,
            ));
        }
        if rows.is_empty() {
            return list.child(
                label(
                    if query.trim().is_empty() && p.filter.scope == Scope::Attention {
                        "현재 확인이 필요한 프로젝트가 없습니다."
                    } else if query.trim().is_empty() && p.filter.scope == Scope::Routes {
                        "직접 배포 설정에 도메인이나 서버 로컬 포트를 지정한 프로젝트가 없습니다."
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
            let route = project
                .config
                .as_ref()
                .filter(|_| p.filter.scope == Scope::Routes);
            let full_name = route.map_or_else(|| name.clone(), |s| routes::tooltip(&name, s));
            let source = || {
                project.config.as_ref().map_or_else(
                    || "활성 버전 없음".to_owned(),
                    |s| {
                        [s.kind.title(), &s.source, &s.branch]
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
                    .child(label(e.time.clone(), 11., MUTED)),
                None => col().child(label("작업 기록 없음", 12., MUTED)),
            };
            list = list.child(
                row().border_t_1().border_color(rgb(LINE)).pt(px(7.)).child(
                    row()
                        .id(("project", i))
                        .w_full()
                        .gap(px(11.))
                        .px(px(7.))
                        .py(px(6.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .hover(|v| v.bg(rgb(0xf5f8fd)))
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
                                        .when(Scope::Auto.accepts(project), |r| {
                                            r.child(label("자동", 11., CPU).flex_shrink_0())
                                        })
                                        .when_some(project.runtime, |r, state| {
                                            r.child(runtime_badge(state).flex_shrink_0())
                                        }),
                                )
                                .child(if let Some(spec) = route {
                                    routes::destination(spec)
                                } else {
                                    label(
                                        source(),
                                        12.,
                                        if project.config.is_some() {
                                            MUTED
                                        } else {
                                            ORANGE
                                        },
                                    )
                                    .truncate()
                                }),
                        )
                        .child(route.map_or_else(recent, routes::ports).flex_shrink_0())
                        .child(icon("m9 5 7 7-7 7", MUTED, 15.))
                        .on_click(cx.listener(move |this, _, w, cx| {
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
        assert!(Scope::Attention.accepts(&p));
        p.history[0].status = "성공".into();
        for runtime in [None, Some(Runtime::Stopped), Some(Runtime::Running)] {
            p.runtime = runtime;
            assert!(!Scope::Attention.accepts(&p));
        }
        for runtime in [Runtime::Partial, Runtime::Conflict, Runtime::Missing] {
            p.runtime = Some(runtime);
            assert!(Scope::Attention.accepts(&p));
        }
        p.runtime = None;
        p.history.clear();
        p.config = None;
        assert!(Scope::Attention.accepts(&p));
        assert!(!Scope::Auto.accepts(&p));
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
            recent: false,
        };
        assert_eq!(filter.rows(&all, " STORE   rEpo /ui  EXAMPLE ").len(), 1);
        assert_eq!(filter.rows(&all, "   ").len(), 1);
        for word in ["secret", "private", "dbpass", "이전", "store-backup"] {
            assert!(filter.rows(&all, word).is_empty());
        }
        filter.scope = Scope::All;
        assert_eq!(filter.rows(&all, "store").len(), 2);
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
            recent: false,
        };
        let names = |q: &str| {
            filter
                .rows(&all, q)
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
                scope: Scope::All,
                recent,
            }
            .rows(&all, "")
            .into_iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>()
        };
        assert_eq!(names(true), ["web", "alpha", "beta", "archive"]);
        assert_eq!(names(false), ["alpha", "archive", "beta", "web"]);
        assert_eq!(all[0].name, "beta");
    }
}
