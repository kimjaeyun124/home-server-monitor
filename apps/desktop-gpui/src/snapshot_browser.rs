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
        Scope::All | Scope::Branches => (points.iter().collect(), None),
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

struct TimeSearch {
    days: Vec<time::Date>,
    target: Option<snapshot_time::Target>,
    note: String,
    invalid: bool,
}

fn search_time(scope: Scope, points: &mut Vec<&Point>, input: &str) -> TimeSearch {
    // 날짜를 고른 뒤에도 같은 범위와 검색어에 맞는 다른 날짜로 바로 이동할 수 있다.
    let days = snapshot_time::recent(points.iter().copied());
    let target = snapshot_time::Target::parse(input);
    let invalid = target.is_none() && !input.trim().is_empty();
    let note = match target {
        Some(t) if matches!(scope, Scope::Path | Scope::Branches) => t.apply_in_order(points),
        Some(t) => t.apply(points),
        None if invalid => {
            points.clear();
            "날짜와 시각을 확인하세요. 예) 2026-12-27 14:30 또는 2026-12-27 14:30:20".into()
        }
        None => "날짜를 고르거나 시각까지 입력하세요. 해당 시각 직전과 그 시각 이후의 가장 가까운 스냅샷을 찾습니다.".into(),
    };
    TimeSearch {
        days,
        target,
        note,
        invalid,
    }
}

pub(super) struct Browser {
    search: Entity<Input>,
    at: Entity<Input>,
    time_open: bool,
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
                    s.recovery.browser.reset_page();
                    cx.notify();
                }
            })
            .detach();
        }
        Self {
            search,
            at,
            time_open: false,
            scope: Scope::All,
            expanded: None,
            collapsed: HashSet::new(),
            page: 0,
        }
    }

    pub(super) fn first_page(&mut self) {
        self.collapsed.clear();
        self.reset_page();
    }

    fn reset_page(&mut self) {
        self.page = 0;
        self.expanded = None;
    }

    fn toggle_time(&mut self, w: &mut Window, cx: &mut Context<Dashboard>) {
        self.time_open = !self.time_open;
        self.reset_page();
        if self.time_open {
            w.focus(&self.at.read(cx).focus.clone(), cx);
        } else {
            w.focus(&self.search.read(cx).focus.clone(), cx);
        }
        cx.notify();
    }

    fn reset(&mut self, cx: &mut Context<Dashboard>) {
        self.first_page();
        self.scope = Scope::All;
        self.time_open = false;
        self.search.update(cx, |i, c| i.set(String::new(), c));
        self.at.update(cx, |i, c| i.set(String::new(), c));
        cx.notify();
    }

    pub(super) fn render(&self, tree: &Tree, cx: &Context<Dashboard>) -> Div {
        if tree.points.is_empty() {
            let (message, color) = if tree.parent.is_some() {
                ("현재 기준이 목록에 없습니다. 다시 조회해 주세요.", ORANGE)
            } else {
                ("저장된 스냅샷이 없습니다.", MUTED)
            };
            return div().child(recovery_status("snap-empty", message, 13., color));
        }
        let query = &self.search.read(cx).text;
        let current = tree.parent.as_deref();
        let (mut points, warning) = select(&tree.points, current, self.scope, query);
        let time = self
            .time_open
            .then(|| search_time(self.scope, &mut points, &self.at.read(cx).text));
        let target = time.as_ref().and_then(|t| t.target);
        let invalid = time.as_ref().is_some_and(|t| t.invalid);
        let searching = !query.trim().is_empty() || target.is_some();
        let branches = (self.scope == Scope::Branches && !invalid).then(|| {
            hierarchy::layout(
                &tree.points,
                current,
                searching.then_some(points.as_slice()),
                &self.collapsed,
            )
        });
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
            let selected = self.scope == scope;
            let status = if selected { " · 선택됨" } else { "" };
            filters = filters.child(
                button(id, title, selected)
                    .role(gpui::Role::Button)
                    .aria_label(format!("스냅샷 {title}{status}"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.pve.selected {
                            let b = &mut s.recovery.browser;
                            b.scope = scope;
                            b.reset_page();
                            cx.notify();
                        }
                    })),
            );
        }
        let turn = |id, title, index| {
            button(id, title, false)
                .role(gpui::Role::Button)
                .aria_label(format!("스냅샷 {title} 페이지 · {} / {pages}", index + 1))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(s) = &mut this.pve.selected {
                        s.recovery.browser.page = index;
                        s.recovery.browser.expanded = None;
                        cx.notify();
                    }
                }))
        };
        let summary = if invalid {
            String::new()
        } else if matches!(self.scope, Scope::All | Scope::Branches) && !searching {
            current.map_or_else(
                || "기준 없음".into(),
                |name| format!("현재 기준  ·  {name}"),
            )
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
                    .when(
                        self.scope != Scope::All || !query.is_empty() || self.time_open,
                        |v| {
                            v.child(
                                button("snap-reset", "초기화", false)
                                    .role(gpui::Role::Button)
                                    .aria_label("스냅샷 검색 및 필터 초기화")
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        if let Some(s) = &mut this.pve.selected {
                                            s.recovery.browser.reset(cx);
                                            w.focus(
                                                &s.recovery.browser.search.read(cx).focus.clone(),
                                                cx,
                                            );
                                        }
                                    })),
                            )
                        },
                    ),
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
                                    // 검색어를 지운 같은 키 입력이 상위 생성 양식까지 닫지 않게 한다.
                                    if e.is_held || search.read(cx).composing() {
                                        cx.stop_propagation();
                                        return;
                                    }
                                    if !search.read(cx).text.is_empty() {
                                        search.update(cx, |i, c| i.set(String::new(), c));
                                        cx.stop_propagation();
                                    }
                                }
                            })),
                    )
                    .child(
                        button(
                            "snap-time",
                            if self.time_open {
                                "시각 닫기"
                            } else {
                                "시각 찾기"
                            },
                            self.time_open,
                        )
                        .role(gpui::Role::Button)
                        .aria_label(if self.time_open {
                            "스냅샷 시각 닫기"
                        } else {
                            "스냅샷 시각 찾기"
                        })
                        .on_click(cx.listener(|this, _, w, cx| {
                            if let Some(s) = &mut this.pve.selected {
                                s.recovery.browser.toggle_time(w, cx);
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
            .when_some(warning, |v, msg| {
                v.child(recovery_status("snap-path-warning", msg, 12., ORANGE))
            });
        if let Some(time) = time {
            list = list.child(self.time_bar(time, cx));
        }
        if let Some(layout) = &branches {
            list = list.child(self.branch_tools(layout, current, searching, points.len(), cx));
        }
        if self.scope == Scope::Path && current.is_none() {
            return list.child(recovery_status(
                "snap-no-current",
                "현재 기준으로 지정된 스냅샷이 없습니다.",
                13.,
                MUTED,
            ));
        }
        if invalid {
            return list;
        }
        if points.is_empty() && (searching || warning.is_none()) {
            return list.child(recovery_status(
                "snap-no-matches",
                "조건에 맞는 스냅샷이 없습니다.",
                13.,
                MUTED,
            ));
        }
        if self.scope == Scope::Path && points.len() > 1 {
            list = list.child(label(
                if !searching {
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
                list = list.child(self.branch(branch, current, searching, target, index == 0, cx));
            }
            return list;
        }
        for point in points.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            list = list.child(self.snapshot(point, current == Some(&point.name), target, cx));
        }
        list
    }

    fn time_bar(&self, time: TimeSearch, cx: &Context<Dashboard>) -> Div {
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
                    if b.at.read(cx).text.trim().is_empty() {
                        b.toggle_time(w, cx);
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
                    .when(!self.at.read(cx).text.is_empty(), |r| {
                        r.child(
                            button("snap-at-clear", "지우기", false)
                                .role(gpui::Role::Button)
                                .aria_label("스냅샷 검색 시각 지우기")
                                .on_click(cx.listener(|this, _, w, cx| {
                                    if let Some(s) = &mut this.pve.selected {
                                        let input = &s.recovery.browser.at;
                                        input.update(cx, |f, c| f.set(String::new(), c));
                                        w.focus(&input.read(cx).focus.clone(), cx);
                                    }
                                })),
                        )
                    }),
            );
        if !time.days.is_empty() {
            let mut dates = row()
                .gap(px(5.))
                .flex_wrap()
                .child(label("최근 생성일", 12., MUTED));
            for (ix, day) in time.days.into_iter().enumerate() {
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
                        .bg(rgb(
                            if time.target == Some(snapshot_time::Target::Day(day)) {
                                BLUE_BG
                            } else {
                                0xffffff
                            },
                        ))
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
        panel.child(recovery_status(
            "snap-time-notice",
            time.note,
            12.,
            if time.invalid { ORANGE } else { MUTED },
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
                button("snapshot-expand-all", "모두 펼치기", false)
                    .role(gpui::Role::Button)
                    .aria_label("스냅샷 분기 모두 펼치기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.pve.selected {
                            s.recovery.browser.first_page();
                            cx.notify();
                        }
                    })),
            );
        }
        if current.is_some() && view.current_index.is_none() {
            return bar.child(label("현재 기준 누락", 12., ORANGE));
        }
        if !searching && let (Some(i), Some(name)) = (view.current_index, current) {
            let name = name.to_owned();
            bar = bar.child(
                button("snapshot-reveal", "현재 기준 찾기", false)
                    .role(gpui::Role::Button)
                    .aria_label("스냅샷 현재 기준 찾기")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = &mut this.pve.selected {
                            let b = &mut s.recovery.browser;
                            b.collapsed.clear();
                            b.page = i / PAGE_SIZE;
                            b.expanded = Some(name.clone());
                            cx.notify();
                        }
                    })),
            );
        }
        bar
    }

    fn branch(
        &self,
        branch: &hierarchy::Branch<'_>,
        current: Option<&str>,
        searching: bool,
        target: Option<snapshot_time::Target>,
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
        let target = target.filter(|_| !branch.context);
        item = item.child(self.snapshot(point, active, target, cx));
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
                    .role(gpui::Role::Button)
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
        let mut details = format!("스냅샷 {name}");
        if current {
            details.push_str(" · 현재 기준");
        }
        if point.ram {
            details.push_str(" · 메모리 포함");
        }
        details.push_str(if open {
            " · 상세 접기"
        } else {
            " · 상세 보기"
        });
        let title = bold(name.clone(), 13.)
            .flex_1()
            .min_w_0()
            .when(!open, |v| v.truncate());
        col()
            .id(SharedString::from(format!("snapshot-{}", point.name)))
            .role(gpui::Role::Button)
            .aria_label(details)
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

    // 2026-12-28 한국 시각 자정 전후의 초 단위 차이.
    fn timed(name: &str, parent: Option<&str>, seconds: i64) -> Point {
        Point {
            time: Some(1_798_383_600 + seconds),
            ..sample(name, parent)
        }
    }

    #[test]
    fn path_ignores_a_closer_sibling_and_keeps_current_before_parent() {
        let points = [
            timed("current", Some("base"), 10),
            timed("sibling", Some("base"), 0),
            timed("base", Some("root"), -10),
            timed("root", None, -86_401),
        ];
        let (mut path, _) = select(&points, Some("current"), Scope::Path, "");
        let result = search_time(Scope::Path, &mut path, "2026-12-28 00:00");
        assert_eq!(names(&path), ["current", "base"]);
        assert_eq!(result.note, "직전 1개  ·  직후 1개");
        assert_eq!(result.days.len(), 3);
    }

    #[test]
    fn ram_and_query_limit_nearest_ties_unknown_count_and_recent_days() {
        let ram = |point: Point| Point { ram: true, ..point };
        let points = [
            timed("db-disk-new", None, 172_800),
            ram(timed("other", None, 86_400)),
            ram(timed("db-a", None, 8)),
            ram(timed("db-b", None, 8)),
            ram(timed("other-exact", None, 0)),
            timed("db-disk", None, 0),
            ram(timed("db-before", None, -8)),
            ram(sample("db-unknown", None)),
            sample("db-disk-unknown", None),
        ];
        let (mut rows, _) = select(&points, None, Scope::Ram, "db");
        let result = search_time(Scope::Ram, &mut rows, "2026-12-28 00:00");
        assert_eq!(names(&rows), ["db-before", "db-a", "db-b"]);
        assert_eq!(result.note, "직전 1개  ·  직후 2개  ·  시각 미상 1개 제외");
        assert_eq!(result.days.len(), 2);
    }

    #[test]
    fn blank_time_keeps_rows_and_invalid_time_hides_rows_but_keeps_date_choices() {
        let points = [timed("now", None, 0), timed("old", None, -1)];
        let mut rows = points.iter().collect();
        let blank = search_time(Scope::All, &mut rows, "  ");
        assert!(!blank.invalid && blank.target.is_none());
        assert_eq!(names(&rows), ["now", "old"]);
        let invalid = search_time(Scope::All, &mut rows, "2026-12-28 25:00");
        assert!(invalid.invalid && invalid.target.is_none());
        assert!(rows.is_empty());
        assert_eq!(invalid.days, blank.days);
        assert_eq!(invalid.days.len(), 2);
    }

    #[test]
    fn time_hit_reveals_a_folded_parent_as_context_even_at_the_same_second() {
        let points = [
            timed("db-later", Some("root"), 1),
            timed("db-hit", Some("root"), 0),
            timed("root", None, 0),
        ];
        let folds = HashSet::from(["root".into()]);
        let (mut hits, _) = select(&points, None, Scope::Branches, "db");
        let result = search_time(Scope::Branches, &mut hits, "2026-12-28 00:00");
        assert_eq!(result.note, "직전 0개  ·  시각 일치 1개");
        let found = hierarchy::layout(&points, None, Some(&hits), &folds);
        assert_eq!(
            found
                .rows
                .iter()
                .map(|b| (b.point.name.as_str(), b.context))
                .collect::<Vec<_>>(),
            [("root", true), ("db-hit", false)]
        );
        let restored = hierarchy::layout(&points, None, None, &folds);
        assert_eq!(restored.rows.len(), 1);
        assert_eq!(restored.rows[0].point.name, "root");
    }
}
