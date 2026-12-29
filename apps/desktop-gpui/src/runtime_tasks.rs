//! Swarm이 보낸 실행 순서와 현재 복제본 현황을 구분한다.
use super::*;

const ROWS: usize = 5;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    All,
    Preparing,
    Running,
    Failed,
    Finished,
    Other,
}

impl Kind {
    fn of(task: &Task) -> Self {
        let status = task.status.split_whitespace().next().unwrap_or("");
        if status.eq_ignore_ascii_case("running") {
            Self::Running
        } else if status.eq_ignore_ascii_case("failed") || status.eq_ignore_ascii_case("rejected") {
            Self::Failed
        } else if status.eq_ignore_ascii_case("complete") || status.eq_ignore_ascii_case("shutdown")
        {
            Self::Finished
        } else if [
            "new",
            "pending",
            "assigned",
            "accepted",
            "ready",
            "preparing",
            "starting",
        ]
        .iter()
        .any(|word| status.eq_ignore_ascii_case(word))
        {
            Self::Preparing
        } else {
            Self::Other
        }
    }

    fn matches(self, task: &Task) -> bool {
        self == Self::All || self == Self::of(task)
    }

    fn color(self) -> u32 {
        match self {
            Self::Preparing => CPU,
            Self::Running => GREEN,
            Self::Failed => ORANGE,
            _ => MUTED,
        }
    }
}

// 긴 레지스트리 주소가 잘려도 태그가 같은 두 버전을 구별할 수 있게 해시를 따로 표시한다.
fn image_parts(image: &str) -> (&str, Option<&str>) {
    if let Some((name, digest)) = image.rsplit_once("@sha256:")
        && !name.is_empty()
        && digest.len() == 64
        && digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return (name, Some(&digest[..12]));
    }
    (image, None)
}

#[derive(Default)]
pub(super) struct History {
    kind: Kind,
    page: usize,
    expanded: Option<usize>,
}

impl History {
    fn select(&mut self, kind: Kind, page: usize) {
        self.kind = kind;
        self.page = page;
        self.expanded = None;
    }

    fn rows<'a>(&self, tasks: &'a [Task]) -> impl Iterator<Item = (usize, &'a Task)> {
        let kind = self.kind;
        tasks
            .iter()
            .enumerate()
            .filter(move |(_, task)| kind.matches(task))
            .skip(self.page * ROWS)
            .take(ROWS)
    }

    fn filters(&self, tasks: &[Task], cx: &Context<Dashboard>) -> Div {
        let mut bar = row().gap(px(5.)).flex_wrap();
        for (kind, title) in [
            (Kind::All, "전체"),
            (Kind::Preparing, "준비 중"),
            (Kind::Running, "실행 중"),
            (Kind::Failed, "실패·거부"),
            (Kind::Finished, "완료·종료"),
            (Kind::Other, "기타·미확인"),
        ] {
            let count = tasks.iter().filter(|task| kind.matches(task)).count();
            bar = bar.child(
                button(("swarm-state", kind as usize), title, self.kind == kind)
                    .flex_shrink_0()
                    .px(px(8.))
                    .child(label(
                        count.to_string(),
                        12.,
                        if count == 0 { MUTED } else { kind.color() },
                    ))
                    .when(count == 0, |b| b.opacity(0.55).cursor_default())
                    .when(count > 0, |b| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.delivery.history.select(kind, 0);
                            cx.notify();
                        }))
                    }),
            );
        }
        let pages = tasks
            .iter()
            .filter(|task| self.kind.matches(task))
            .count()
            .div_ceil(ROWS);
        if pages > 1 {
            let page = self.page;
            let turn = |id, title, target: Option<usize>| {
                button(id, title, false)
                    .px(px(7.))
                    .when(target.is_none(), |b| b.opacity(0.4).cursor_default())
                    .when_some(target, |b, n| {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            let history = &mut this.delivery.history;
                            history.select(history.kind, n);
                            cx.notify();
                        }))
                    })
            };
            bar = bar.child(
                row()
                    .ml_auto()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .child(turn("tasks-prev", "이전", page.checked_sub(1)))
                    .child(label(format!("{} / {pages}", page + 1), 12., MUTED))
                    .child(turn(
                        "tasks-next",
                        "다음",
                        (page + 1 < pages).then_some(page + 1),
                    )),
            );
        }
        bar
    }

    fn task(&self, index: usize, item: &Task, cx: &Context<Dashboard>) -> Stateful<Div> {
        let expanded = self.expanded == Some(index);
        let color = Kind::of(item).color();
        let (name, hash) = image_parts(&item.image);
        let state = if item.status.trim().is_empty() {
            "상태 미확인"
        } else {
            item.status.as_str()
        };
        let node = if item.node.is_empty() {
            "노드 미지정"
        } else {
            &item.node
        };
        col()
            .id(("swarm-task", index))
            .role(gpui::Role::Button)
            .aria_label(format!(
                "{} 실행 기록 {}",
                item.name,
                if expanded { "접기" } else { "펼치기" }
            ))
            .gap(px(5.))
            .px(px(9.))
            .py(px(8.))
            .rounded(px(7.))
            .cursor_pointer()
            .when(expanded, |d| d.bg(rgb(0xf4f7fd)))
            .hover(|r| r.bg(rgb(0xf4f7fd)))
            .child(
                row()
                    .gap(px(8.))
                    .child(dot(color).flex_shrink_0())
                    .child(bold(item.name.clone(), 13.).min_w_0().flex_1().truncate())
                    .child(
                        label(state.to_owned(), 12., color)
                            .max_w(px(200.))
                            .truncate(),
                    )
                    .child(icon(
                        if expanded {
                            "m5 9 7 7 7-7"
                        } else {
                            "m9 5 7 7-7 7"
                        },
                        MUTED,
                        14.,
                    )),
            )
            .child(
                row()
                    .ml(px(15.))
                    .gap(px(8.))
                    .child(
                        label(node.to_owned(), 12., MUTED)
                            .max_w(px(138.))
                            .truncate(),
                    )
                    .child(label("·", 12., MUTED))
                    .child(
                        label(name.to_owned(), 12., MUTED)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .when_some(hash, |r, h| {
                        r.child(label(format!("sha256  {h}"), 11., MUTED).flex_shrink_0())
                    }),
            )
            .when(expanded, |d| {
                d.child(
                    col()
                        .ml(px(15.))
                        .mt(px(3.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(rgb(LINE))
                        .gap(px(5.))
                        .children(
                            [
                                ("작업", item.name.as_str()),
                                ("상태", state),
                                ("노드", node),
                                ("이미지", item.image.as_str()),
                            ]
                            .into_iter()
                            .map(|(field, value)| {
                                row()
                                    .items_start()
                                    .gap(px(6.))
                                    .child(label(field, 12., MUTED).w(px(50.)).flex_shrink_0())
                                    .child(label(value.to_owned(), 12., INK).min_w_0().flex_1())
                            }),
                        ),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.delivery.history.expanded = (!expanded).then_some(index);
                cx.notify();
            }))
    }

    pub(super) fn view(&self, tasks: &[Task], cx: &Context<Dashboard>) -> Div {
        if tasks.is_empty() {
            return label("저장된 실행 기록이 없습니다.", 12., MUTED);
        }
        let mut body = col()
            .pt(px(9.))
            .border_t_1()
            .border_color(rgb(LINE))
            .gap(px(5.))
            .child(self.filters(tasks, cx))
            .child(label(
                "실행 기록은 최대 20건입니다. 과거 실패도 포함되니 현재 복제본 수를 함께 확인하세요.",
                12.,
                MUTED,
            ));
        for (i, item) in self.rows(tasks) {
            body = body.child(self.task(i, item, cx));
        }
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(status: &str) -> Task {
        Task {
            name: "demo.1".into(),
            node: "lab".into(),
            image: "test".into(),
            status: status.into(),
        }
    }

    #[test]
    fn matches_the_state_word_only_and_distinguishes_stops_from_failure() {
        for status in ["Failed 5 hours ago", " REJECTED ", "rejected"] {
            assert!(Kind::Failed.matches(&task(status)));
        }
        for status in ["Shutdown 8 days ago", "Complete"] {
            assert!(Kind::Finished.matches(&task(status)));
        }
        for status in ["Pending", "Starting"] {
            assert!(Kind::Preparing.matches(&task(status)));
        }
        for status in ["", "Orphaned", "FailedOver", "Unknown Failed"] {
            assert!(Kind::Other.matches(&task(status)));
        }
        assert!(Kind::Running.matches(&task("Running 1 day ago")));
    }

    #[test]
    fn keeps_unrecognized_states_and_partial_matches_in_other() {
        for status in [
            "Remove",
            "ReadySoon",
            "Completed",
            "Unknown Starting",
            " \t ",
        ] {
            assert!(Kind::Other.matches(&task(status)), "{status:?}");
        }
    }

    #[test]
    fn counts_and_pages_preparing_tasks_before_switching_to_finished() {
        let states = [
            "  nEw 2 seconds ago",
            "Running",
            "Pending",
            "COMPLETE 1 hour ago",
            "Assigned",
            "Orphaned",
            "Accepted",
            "Rejected",
            "Ready",
            "Shutdown\t2 hours ago",
            "Preparing",
            "Starting",
        ];
        let tasks = states.map(task);
        let count = |kind: Kind| tasks.iter().filter(|item| kind.matches(item)).count();
        assert_eq!(count(Kind::All), states.len());
        assert_eq!(count(Kind::Preparing), 7);
        assert_eq!(count(Kind::Running), 1);
        assert_eq!(count(Kind::Failed), 1);
        assert_eq!(count(Kind::Finished), 2);
        assert_eq!(count(Kind::Other), 1);

        let rows = |history: &History| {
            history
                .rows(&tasks)
                .map(|(index, item)| {
                    assert_eq!(item.status, states[index]);
                    index
                })
                .collect::<Vec<_>>()
        };
        let mut history = History::default();
        history.select(Kind::Preparing, 0);
        assert_eq!(rows(&history), [0, 2, 4, 6, 8]);
        history.expanded = Some(8);
        history.select(Kind::Preparing, 1);
        assert!(history.expanded.is_none());
        assert_eq!(rows(&history), [10, 11]);
        history.expanded = Some(11);
        history.select(Kind::Finished, 0);
        assert!(history.expanded.is_none());
        assert_eq!(rows(&history), [3, 9]);
    }

    #[test]
    fn navigates_after_filtering_without_reordering_or_losing_the_original_index() {
        let tasks = (0..20)
            .map(|i| {
                if i % 3 == 0 {
                    task("Failed")
                } else {
                    task("Running")
                }
            })
            .collect::<Vec<_>>();
        let mut history = History {
            expanded: Some(2),
            ..History::default()
        };
        history.select(Kind::Failed, 0);
        assert!(history.expanded.is_none());
        let rows = |h: &History| h.rows(&tasks).map(|(i, _)| i).collect::<Vec<_>>();
        assert_eq!(rows(&history), [0, 3, 6, 9, 12]);
        history.select(Kind::Failed, 1);
        assert_eq!(rows(&history), [15, 18]);
        history.select(Kind::Other, 0);
        assert!(rows(&history).is_empty());
        history.select(Kind::All, 0);
        assert_eq!(rows(&history), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn displays_only_complete_sha256_suffixes_as_image_identifiers() {
        let digest = "ab12".repeat(16);
        let full = format!("registry.example:5000/shop:v1@sha256:{digest}");
        assert_eq!(
            image_parts(&full),
            ("registry.example:5000/shop:v1", Some("ab12ab12ab12"))
        );
        for sample in [
            "shop:v2@sha256:aaaa",
            "shop:v2",
            &format!("shop@sha256:{}", "x".repeat(64)),
            &format!("@sha256:{digest}"),
            &format!("sha256:{digest}"),
        ] {
            assert_eq!(image_parts(sample), (sample, None));
        }
    }
}
