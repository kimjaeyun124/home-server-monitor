//! 스냅샷의 생성 시각과 현재 기준의 부모 관계는 서로 다른 순서다.
use super::*;
use std::collections::{HashMap, HashSet};

#[path = "snapshot_tree.rs"]
mod hierarchy;
#[path = "snapshot_time.rs"]
mod snapshot_time;

const PAGE_SIZE: usize = 6;

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    All,
    Path,
    Branches,
    Ram,
    Time,
}

fn current_path<'a>(
    points: &'a [Point],
    mut name: Option<&'a str>,
) -> (Vec<&'a Point>, Option<&'static str>) {
    let by_name: HashMap<_, _> = points.iter().map(|p| (p.name.as_str(), p)).collect();
    let mut visited = HashSet::new();
    let mut path = Vec::new();
    while let Some(key) = name {
        let Some(&point) = by_name.get(key) else {
            return (
                path,
                Some("목록에 없는 기준 또는 부모가 있어 경로가 불완전합니다."),
            );
        };
        if !visited.insert(point.name.as_str()) {
            return (path, Some("부모가 순환해 중복 직전까지만 표시합니다."));
        }
        path.push(point);
        name = point.parent.as_deref();
    }
    (path, None)
}

fn select<'a>(
    points: &'a [Point],
    current: Option<&'a str>,
    scope: Scope,
    query: &str,
) -> (Vec<&'a Point>, Option<&'static str>) {
    let (mut rows, warning) = match scope {
        Scope::Path => current_path(points, current),
        Scope::All | Scope::Branches | Scope::Time => (points.iter().collect(), None),
        Scope::Ram => (points.iter().filter(|p| p.ram).collect(), None),
    };
    let query = query.to_lowercase();
    if !query.trim().is_empty() {
        rows.retain(|p| {
            let fields = format!(
                "{} {} {}",
                p.name,
                p.description,
                p.parent.as_deref().unwrap_or("")
            )
            .to_lowercase();
            query.split_whitespace().all(|word| fields.contains(word))
        });
    }
    (rows, warning)
}

pub(super) struct Browser {
    search: Entity<Input>,
    at: Entity<Input>,
    scope: Scope,
    expanded: Option<String>,
    collapsed: HashSet<String>,
    page: usize,
}

impl Browser {
    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "이름, 설명, 부모 검색", "", false);
        let at = Input::new(cx, "YYYY-MM-DD 또는 YYYY-MM-DD HH:MM:SS", "", false);
        for field in [&search, &at] {
            cx.observe(field, |this, input, cx| {
                if let Some(s) = &mut this.pve.selected
                    && (s.recovery.browser.search == input || s.recovery.browser.at == input)
                {
                    let b = &mut s.recovery.browser;
                    b.page = 0;
                    b.expanded = None;
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            search,
            at,
            scope: Scope::All,
            expanded: None,
            collapsed: HashSet::new(),
            page: 0,
        }
    }

    pub(super) fn first_page(&mut self) {
        self.collapsed.clear();
        self.page = 0;
        self.expanded = None;
    }

    fn reset(&mut self, cx: &mut Context<Dashboard>) {
        self.first_page();
        self.scope = Scope::All;
        self.search.update(cx, |i, c| i.set(String::new(), c));
        self.at.update(cx, |i, c| i.set(String::new(), c));
        cx.notify();
    }

    pub(super) fn render(&self, tree: &Tree, cx: &Context<Dashboard>) -> Div {
        if tree.points.is_empty() {
            return if tree.parent.is_some() {
                label(
                    "현재 기준이 목록에 없습니다. 다시 조회해 주세요.",
                    13.,
                    ORANGE,
                )
            } else {
                label("저장된 스냅샷이 없습니다.", 13., MUTED)
            };
        }
        let query = &self.search.read(cx).text;
        let current = tree.parent.as_deref();
        let (mut points, warning) = select(&tree.points, current, self.scope, query);
        let target = if self.scope == Scope::Time {
            snapshot_time::Target::parse(&self.at.read(cx).text)
        } else {
            None
        };
        let note = target.map(|filter| filter.apply(&mut points));
        let searching = !query.trim().is_empty();
        let branches = (self.scope == Scope::Branches).then(|| {
            hierarchy::layout(
                &tree.points,
                current,
                searching.then_some(points.as_slice()),
                &self.collapsed,
            )
        });
        if self.scope == Scope::Time && target.is_none() {
            points.clear();
        }
        let total = branches.as_ref().map_or(points.len(), |b| b.rows.len());
        let pages = total.div_ceil(PAGE_SIZE);
        let page = self.page.min(pages.saturating_sub(1));
        let mut filters = row().gap(px(4.)).flex_wrap();
        for (scope, id, title) in [
            (Scope::All, "snap-all", "최신순"),
            (Scope::Branches, "snap-tree", "분기 보기"),
            (Scope::Path, "snap-path", "현재 기준 경로"),
            (Scope::Ram, "snap-ram", "메모리 포함"),
        ] {
            if scope == Scope::Ram && self.scope != scope && !tree.points.iter().any(|p| p.ram) {
                continue;
            }
            filters = filters.child(button(id, title, self.scope == scope).on_click(cx.listener(
                move |this, _, w, cx| {
                    if let Some(s) = &mut this.pve.selected {
                        let b = &mut s.recovery.browser;
                        b.scope = scope;
                        b.first_page();
                        if b.at.read(cx).focus.is_focused(w) {
                            w.focus(&b.search.read(cx).focus.clone(), cx);
                        }
                        cx.notify();
                    }
                },
            )));
        }
        let turn = |id, title, index| {
            button(id, title, false).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(s) = &mut this.pve.selected {
                    s.recovery.browser.page = index;
                    s.recovery.browser.expanded = None;
                    cx.notify();
                }
            }))
        };
        let summary =
            if matches!(self.scope, Scope::All | Scope::Branches) && query.trim().is_empty() {
                current.map_or_else(
                    || "기준 없음".into(),
                    |name| format!("현재 기준  ·  {name}"),
                )
            } else if self.scope == Scope::Time {
                String::new()
            } else {
                format!("{}개", points.len())
            };
        let mut list = col()
            .gap(px(8.))
            .child(
                filters
                    .child(
                        label(summary, 12., MUTED)
                            .flex_1()
                            .min_w_0()
                            .text_right()
                            .truncate(),
                    )
                    .when(self.scope != Scope::All || !query.is_empty(), |v| {
                        v.child(button("snap-reset", "초기화", false).on_click(cx.listener(
                            |this, _, w, cx| {
                                if let Some(s) = &mut this.pve.selected {
                                    s.recovery.browser.reset(cx);
                                    w.focus(&s.recovery.browser.search.read(cx).focus.clone(), cx);
                                }
                            },
                        )))
                    }),
            )
            .child(
                row()
                    .gap(px(6.))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(self.search.clone())
                            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                                if e.keystroke.key == "escape"
                                    && let Some(s) = &mut this.pve.selected
                                {
                                    let search = &s.recovery.browser.search;
                                    if !search.read(cx).composing()
                                        && !search.read(cx).text.is_empty()
                                    {
                                        search.update(cx, |i, c| i.set(String::new(), c));
                                        cx.stop_propagation();
                                    }
                                }
                            })),
                    )
                    .child(
                        button(
                            "snap-time",
                            if self.scope == Scope::Time {
                                "시각 닫기"
                            } else {
                                "시각 찾기"
                            },
                            self.scope == Scope::Time,
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            if let Some(s) = &mut this.pve.selected {
                                let b = &mut s.recovery.browser;
                                b.first_page();
                                if b.scope == Scope::Time {
                                    b.scope = Scope::All;
                                    w.focus(&b.search.read(cx).focus.clone(), cx);
                                } else {
                                    b.scope = Scope::Time;
                                    w.focus(&b.at.read(cx).focus.clone(), cx);
                                }
                                cx.notify();
                            }
                        })),
                    )
                    .when(pages > 1, |v| {
                        v.when(page > 0, |v| v.child(turn("snap-prev", "이전", page - 1)))
                            .child(label(format!("{} / {pages}", page + 1), 12., MUTED))
                            .when(page + 1 < pages, |v| {
                                v.child(turn("snap-next", "다음", page + 1))
                            })
                    }),
            )
            .when_some(warning, |v, msg| v.child(label(msg, 12., ORANGE)));
        if self.scope == Scope::Time {
            let hint = if self.at.read(cx).text.trim().is_empty() {
                "날짜를 고르거나 시각까지 입력하세요. 해당 시각 직전과 직후의 스냅샷을 찾습니다."
            } else {
                "날짜와 시각을 확인하세요. 예) 2026-12-27 14:30 또는 2026-12-27 14:30:20"
            };
            list = list.child(self.time_bar(tree, note.as_deref().unwrap_or(hint), cx));
            if target.is_none() {
                return list;
            }
        }
        if let Some(layout) = &branches {
            list = list.child(self.branch_tools(layout, current, searching, points.len(), cx));
        }
        if self.scope == Scope::Path && current.is_none() {
            return list.child(label("현재 기준으로 지정된 스냅샷이 없습니다.", 13., MUTED));
        }
        if points.is_empty() && (!query.trim().is_empty() || warning.is_none()) {
            return list.child(label("조건에 맞는 스냅샷이 없습니다.", 13., MUTED));
        }
        if self.scope == Scope::Path && points.len() > 1 {
            list = list.child(label(
                if query.trim().is_empty() {
                    "현재 기준에서 부모 방향으로 표시합니다."
                } else {
                    "현재 기준에서 부모 방향으로 검색 결과만 표시합니다."
                },
                12.,
                MUTED,
            ));
        }
        if let Some(layout) = branches {
            for (index, branch) in layout
                .rows
                .iter()
                .skip(page * PAGE_SIZE)
                .take(PAGE_SIZE)
                .enumerate()
            {
                list = list.child(self.branch(branch, current, searching, index == 0, cx));
            }
            return list;
        }
        for point in points.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            list = list.child(self.snapshot(point, current == Some(&point.name), target, cx));
        }
        list
    }

    fn time_bar(&self, tree: &Tree, note: &str, cx: &Context<Dashboard>) -> Div {
        let raw = self.at.read(cx).text.trim();
        let days = snapshot_time::recent(&tree.points);
        let field = div()
            .min_w_0()
            .flex_1()
            .child(self.at.clone())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key != "escape" {
                    return;
                }
                if let Some(s) = &mut this.pve.selected {
                    let b = &mut s.recovery.browser;
                    if e.is_held || b.at.read(cx).composing() {
                        cx.stop_propagation();
                        return;
                    }
                    if b.at.read(cx).text.is_empty() {
                        b.scope = Scope::All;
                        b.first_page();
                        w.focus(&b.search.read(cx).focus.clone(), cx);
                        cx.notify();
                    } else {
                        b.at.update(cx, |f, c| f.set(String::new(), c));
                    }
                    cx.stop_propagation();
                }
            }));
        let mut panel = col()
            .p(px(10.))
            .gap(px(7.))
            .rounded(px(8.))
            .bg(rgb(0xf4f7fb))
            .child(
                row()
                    .gap(px(9.))
                    .child(bold("한국 시각", 12.))
                    .child(field)
                    .when(!raw.is_empty(), |r| {
                        r.child(
                            button("snap-at-clear", "지우기", false).on_click(cx.listener(
                                |this, _, w, cx| {
                                    if let Some(s) = &mut this.pve.selected {
                                        let input = &s.recovery.browser.at;
                                        input.update(cx, |f, c| f.set(String::new(), c));
                                        w.focus(&input.read(cx).focus.clone(), cx);
                                    }
                                },
                            )),
                        )
                    }),
            );
        if !days.is_empty() {
            let mut dates = row()
                .gap(px(5.))
                .flex_wrap()
                .child(label("최근 생성일", 12., MUTED));
            for (ix, day) in days.into_iter().enumerate() {
                let date = day.to_string();
                dates = dates.child(
                    row()
                        .id(("snap-date", ix))
                        .cursor_pointer()
                        .role(gpui::Role::Button)
                        .aria_label(format!("{date} 스냅샷 보기"))
                        .px(px(8.))
                        .h(px(25.))
                        .rounded(px(6.))
                        .bg(rgb(if raw == date { BLUE_BG } else { 0xffffff }))
                        .hover(|r| r.bg(rgb(BLUE_BG)))
                        .child(label(date.clone(), 12., CPU))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Some(s) = &mut this.pve.selected {
                                let input = &s.recovery.browser.at;
                                input.update(cx, |f, c| f.set(date.clone(), c));
                                w.focus(&input.read(cx).focus.clone(), cx);
                            }
                        })),
                );
            }
            panel = panel.child(dates);
        }
        let invalid = !raw.is_empty() && snapshot_time::Target::parse(raw).is_none();
        panel.child(label(
            note.to_owned(),
            12.,
            if invalid { ORANGE } else { MUTED },
        ))
    }

    fn branch_tools(
        &self,
        view: &hierarchy::Layout<'_>,
        current: Option<&str>,
        searching: bool,
        hits: usize,
        cx: &Context<Dashboard>,
    ) -> Div {
        let text = if searching {
            format!(
                "일치 {hits}개  ·  상위 경로 {}개",
                view.rows.len().saturating_sub(hits)
            )
        } else {
            format!("분기점 {}개  ·  {}개 표시", view.forks, view.rows.len())
        };
        let mut bar = row()
            .gap(px(6.))
            .flex_wrap()
            .child(label(text, 12., MUTED))
            .child(div().ml_auto());
        if !searching && !self.collapsed.is_empty() {
            bar = bar.child(
                button("snapshot-expand-all", "모두 펼치기", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        if let Some(s) = &mut this.pve.selected {
                            s.recovery.browser.first_page();
                            cx.notify();
                        }
                    },
                )),
            );
        }
        if current.is_some() && view.current_index.is_none() {
            return bar.child(label("현재 기준 누락", 12., ORANGE));
        }
        if !searching && let (Some(i), Some(name)) = (view.current_index, current) {
            let name = name.to_owned();
            bar = bar.child(button("snapshot-reveal", "현재 기준 찾기", false).on_click(
                cx.listener(move |this, _, _, cx| {
                    if let Some(s) = &mut this.pve.selected {
                        let b = &mut s.recovery.browser;
                        b.collapsed.clear();
                        b.page = i / PAGE_SIZE;
                        b.expanded = Some(name.clone());
                        cx.notify();
                    }
                }),
            ));
        }
        bar
    }

    fn branch(
        &self,
        branch: &hierarchy::Branch<'_>,
        current: Option<&str>,
        searching: bool,
        first: bool,
        cx: &Context<Dashboard>,
    ) -> Div {
        let point = branch.point;
        let active = current == Some(&point.name);
        let mut item = col().flex_1().min_w_0();
        let open = self.expanded.as_ref() == Some(&point.name);
        if branch.warning.is_some()
            || branch.context
            || (!open && ((first && branch.depth > 0) || branch.depth > 4))
        {
            let mut caption = Vec::new();
            if let Some(message) = branch.warning {
                caption.push(message.to_owned());
            }
            if branch.context {
                caption.push("상위 경로".into());
            }
            if !open && let Some(parent) = &point.parent {
                caption.push(format!("부모  {parent}"));
            }
            item = item.child(
                label(
                    caption.join("  ·  "),
                    11.,
                    if branch.warning.is_some() {
                        ORANGE
                    } else {
                        MUTED
                    },
                )
                .truncate(),
            );
        }
        item = item.child(self.snapshot(point, active, None, cx));
        let mut side = row().w(px(43.)).flex_shrink_0().justify_center().mt(px(4.));
        if branch.children > 0 && !searching {
            let name = point.name.clone();
            let folded = self.collapsed.contains(&name);
            let action = if folded { "펼치기" } else { "접기" };
            side = side.child(
                row()
                    .id(SharedString::from(format!("snap-fold-{name}")))
                    .gap(px(3.))
                    .h(px(26.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .bg(rgb(if folded { BLUE_BG } else { 0xf1f5fa }))
                    .hover(|v| v.bg(rgb(0xdce8ff)))
                    .cursor_pointer()
                    .aria_label(format!("{name} 바로 아래 {}개 {action}", branch.children))
                    .child(icon(
                        if folded {
                            "M9 6l6 6-6 6"
                        } else {
                            "M6 9l6 6 6-6"
                        },
                        CPU,
                        14.,
                    ))
                    .child(label(branch.children.to_string(), 11., MUTED))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.pve.selected {
                            let b = &mut s.recovery.browser;
                            if !b.collapsed.remove(&name) {
                                b.collapsed.insert(name.clone());
                            }
                            b.expanded = None;
                            cx.notify();
                        }
                    })),
            );
        } else {
            side = side.child(icon(
                if branch.depth > 0 {
                    "M5 3v12h14m-4-4 4 4-4 4"
                } else {
                    BOX
                },
                if active { CPU } else { MUTED },
                15.,
            ));
        }
        row()
            .items_start()
            .gap(px(5.))
            .pl(px(14. * branch.depth.min(4) as f32))
            .when(active, |r| r.bg(rgb(0xf0f5ff)).rounded(px(7.)))
            .child(side)
            .child(item)
    }

    fn snapshot(
        &self,
        point: &Point,
        current: bool,
        target: Option<snapshot_time::Target>,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let name = point.name.clone();
        let open = self.expanded.as_ref() == Some(&name);
        let title = bold(name.clone(), 13.)
            .flex_1()
            .min_w_0()
            .when(!open, |v| v.truncate());
        col()
            .id(SharedString::from(format!("snapshot-{}", point.name)))
            .cursor_pointer()
            .border_t_1()
            .border_color(rgb(LINE))
            .py(px(6.))
            .gap(px(3.))
            .hover(|v| v.bg(rgb(0xf5f8ff)))
            .child(
                row()
                    .gap(px(7.))
                    .child(title)
                    .when(current, |v| {
                        v.child(label("현재 기준", 11., CPU).flex_shrink_0())
                    })
                    .when(point.ram, |v| {
                        v.child(label("메모리 포함", 11., MUTED).flex_shrink_0())
                    })
                    .child(
                        label(
                            target.map_or_else(|| time_text(point), |t| t.caption(point)),
                            12.,
                            MUTED,
                        )
                        .flex_shrink_0(),
                    )
                    .child(icon(
                        if open {
                            "M6 15l6-6 6 6"
                        } else {
                            "M6 9l6 6 6-6"
                        },
                        MUTED,
                        14.,
                    )),
            )
            .when_some(point.state.as_ref(), |v, state| {
                v.child(label(state.clone(), 12., ORANGE).truncate())
            })
            .when(open, |v| {
                v.child(label(
                    format!("부모  ·  {}", point.parent.as_deref().unwrap_or("없음")),
                    12.,
                    MUTED,
                ))
            })
            .when(open || !point.description.is_empty(), |v| {
                v.child(
                    label(
                        if point.description.is_empty() {
                            "설명 없음".to_owned()
                        } else {
                            point.description.clone()
                        },
                        12.,
                        if open { INK } else { MUTED },
                    )
                    .when(!open, |v| v.truncate()),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(s) = &mut this.pve.selected {
                    s.recovery.browser.expanded = (!open).then(|| name.clone());
                    cx.notify();
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, parent: Option<&str>) -> Point {
        Point {
            name: name.into(),
            parent: parent.map(str::to_owned),
            time: None,
            description: String::new(),
            ram: false,
            state: None,
        }
    }

    fn names(rows: &[&Point]) -> Vec<String> {
        rows.iter().map(|p| p.name.clone()).collect()
    }

    #[test]
    fn path_begins_at_current_even_on_an_older_page_and_skips_siblings() {
        let mut points = (0..PAGE_SIZE)
            .map(|i| sample(&format!("newer-{i}"), Some("base")))
            .collect::<Vec<_>>();
        points.extend([
            sample("base", None),
            sample("stable", Some("upgrade")),
            sample("upgrade", Some("base")),
        ]);
        let (path, warning) = select(&points, Some("stable"), Scope::Path, "");
        assert_eq!(names(&path), ["stable", "upgrade", "base"]);
        assert!(warning.is_none());
        assert_eq!(
            select(&points, Some("stable"), Scope::All, "").0[0].name,
            "newer-0"
        );
        assert_eq!(time_text(&points[0]), "시간 미상");
    }

    #[test]
    fn path_distinguishes_unset_reference_from_missing_links_and_cycles() {
        let points = [
            sample("missing", Some("gone")),
            sample("self", Some("self")),
            sample("a", Some("b")),
            sample("b", Some("a")),
        ];
        let (path, warning) = current_path(&points, None);
        assert!(path.is_empty() && warning.is_none());
        for (name, expected) in [
            ("missing", vec!["missing"]),
            ("gone", vec![]),
            ("self", vec!["self"]),
            ("b", vec!["b", "a"]),
        ] {
            let (path, warning) = current_path(&points, Some(name));
            assert_eq!(names(&path), expected);
            assert!(warning.is_some());
        }
    }

    #[test]
    fn filters_compose_after_path_traversal_without_hiding_a_broken_link() {
        let mut points = [
            sample("CurrentImage", Some("older")),
            sample("older", Some("Base")),
            sample("another", Some("Base")),
        ];
        points[1].description = "DB 확장 전".into();
        points[1].ram = true;
        let (path, warning) = select(
            &points,
            Some("CurrentImage"),
            Scope::Path,
            " bASe db  확장 ",
        );
        assert_eq!(names(&path), ["older"]);
        assert!(warning.is_some());
        assert_eq!(
            names(&select(&points, None, Scope::Ram, "base").0),
            ["older"]
        );
        assert!(select(&points, None, Scope::All, "확장 후").0.is_empty());
        assert_eq!(
            names(&select(&points, None, Scope::All, "current").0),
            ["CurrentImage"]
        );
    }
}
