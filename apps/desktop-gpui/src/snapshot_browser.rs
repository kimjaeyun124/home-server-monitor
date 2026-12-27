//! 스냅샷의 생성 시각과 현재 기준의 부모 관계는 서로 다른 순서다.
use super::*;
use std::collections::{HashMap, HashSet};

const PAGE_SIZE: usize = 6;

#[derive(Clone, Copy, PartialEq)]
enum Scope {
    All,
    Path,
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
        Scope::All => (points.iter().collect(), None),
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
    scope: Scope,
    expanded: Option<String>,
    page: usize,
}

impl Browser {
    pub(super) fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "이름, 설명, 부모 검색", "", false);
        cx.observe(&search, |this, input, cx| {
            if let Some(s) = &mut this.pve.selected
                && s.recovery.browser.search == input
            {
                s.recovery.browser.first_page();
                cx.notify();
            }
        })
        .detach();
        Self {
            search,
            scope: Scope::All,
            expanded: None,
            page: 0,
        }
    }

    pub(super) fn first_page(&mut self) {
        self.page = 0;
        self.expanded = None;
    }

    fn reset(&mut self, cx: &mut Context<Dashboard>) {
        self.first_page();
        self.scope = Scope::All;
        self.search.update(cx, |i, c| i.set(String::new(), c));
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
        let (points, warning) = select(&tree.points, current, self.scope, query);
        let pages = points.len().div_ceil(PAGE_SIZE);
        let page = self.page.min(pages.saturating_sub(1));
        let mut filters = row().gap(px(4.)).flex_wrap();
        for (scope, id, title) in [
            (Scope::All, "snap-all", "최신순"),
            (Scope::Path, "snap-path", "현재 기준 경로"),
            (Scope::Ram, "snap-ram", "메모리 포함"),
        ] {
            if scope == Scope::Ram && self.scope != scope && !tree.points.iter().any(|p| p.ram) {
                continue;
            }
            filters = filters.child(button(id, title, self.scope == scope).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(s) = &mut this.pve.selected {
                        let b = &mut s.recovery.browser;
                        b.scope = scope;
                        b.first_page();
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
        let summary = if self.scope == Scope::All && query.trim().is_empty() {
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
                    .when(pages > 1, |v| {
                        v.when(page > 0, |v| v.child(turn("snap-prev", "이전", page - 1)))
                            .child(label(format!("{} / {pages}", page + 1), 12., MUTED))
                            .when(page + 1 < pages, |v| {
                                v.child(turn("snap-next", "다음", page + 1))
                            })
                    }),
            )
            .when_some(warning, |v, msg| v.child(label(msg, 12., ORANGE)));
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
        for point in points.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            list = list.child(self.snapshot(point, current == Some(&point.name), cx));
        }
        list
    }

    fn snapshot(&self, point: &Point, current: bool, cx: &Context<Dashboard>) -> Stateful<Div> {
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
                    .child(label(time_text(point), 12., MUTED).flex_shrink_0())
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
