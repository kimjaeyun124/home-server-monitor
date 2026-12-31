//! Swarm이 보낸 실행 순서와 현재 복제본 현황을 구분한다.
use super::*;
use std::{
    cell::Cell,
    collections::BTreeMap,
    sync::{Arc, Weak},
};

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

fn pinned_image(image: &str) -> Option<(&str, &str)> {
    let (name, digest) = image.split_once("@sha256:")?;
    (!name.is_empty()
        && !name.contains('@')
        && !name.chars().any(char::is_whitespace)
        && digest.len() == 64
        && digest.bytes().all(|b| b.is_ascii_hexdigit()))
    .then_some((name, digest))
}

// 행에서만 짧게 표시한다. 다른 태그에 같은 이미지가 있어도 전체 다이제스트로 비교한다.
fn image_parts(image: &str) -> (&str, Option<&str>) {
    match pinned_image(image) {
        Some((name, digest)) => (name, Some(&digest[..12])),
        None => (image, None),
    }
}

#[derive(Default)]
struct NodeCounts {
    total: usize,
    failed: usize,
}

fn node_counts(tasks: &[Task]) -> BTreeMap<&str, NodeCounts> {
    let mut nodes = BTreeMap::<_, NodeCounts>::new();
    for task in tasks {
        let counts = nodes.entry(task.node.trim()).or_default();
        counts.total += 1;
        counts.failed += usize::from(Kind::Failed.matches(task));
    }
    nodes
}

fn node_label(node: &str) -> &str {
    if node.is_empty() {
        "노드 미지정"
    } else {
        node
    }
}

struct TaskLabels<'a> {
    number: usize,
    state: &'a str,
    node: &'a str,
    aria: String,
}

fn task_labels(index: usize, item: &Task, expanded: bool) -> TaskLabels<'_> {
    // 같은 복제본의 기록은 필터와 페이지를 적용하기 전의 조회 순서로 구분한다.
    let number = index + 1;
    let state = if item.status.trim().is_empty() {
        "상태 미확인"
    } else {
        item.status.as_str()
    };
    let node = node_label(item.node.trim());
    let action = if expanded { "접기" } else { "펼치기" };
    TaskLabels {
        number,
        state,
        node,
        aria: format!(
            "{} 실행 기록 {number}번, {state}, {node}, {action}",
            item.name
        ),
    }
}

#[derive(Default)]
pub(super) struct History {
    kind: Kind,
    // None은 전체 노드, 빈 문자열은 아직 노드가 지정되지 않은 기록이다.
    node: Option<String>,
    digest: Option<String>,
    page: usize,
    expanded: Option<usize>,
    reveal: Cell<bool>,
    // 같은 서비스·같은 쪽을 다시 열어도 앞서 만든 접근성 버튼은 사용하지 않는다.
    controls: Arc<()>,
}

pub(super) struct Controls<'a, 'app> {
    pub service: &'a str,
    pub session: Option<&'a Weak<()>>,
    pub cx: &'a Context<'app, Dashboard>,
}

fn filter_name(title: impl AsRef<str>, selected: bool, enabled: bool) -> String {
    let selection = if selected { " · 선택됨" } else { "" };
    let disabled = if enabled { "" } else { " · 사용 불가" };
    format!("실행 기록 {}{selection}{disabled}", title.as_ref())
}

impl History {
    pub(super) fn bind(
        &self,
        button: Stateful<Div>,
        controls: &Controls,
        action: impl Fn(&mut Dashboard, &str, &mut Context<Dashboard>) + 'static,
    ) -> Stateful<Div> {
        let Some(session) = controls.session.cloned() else {
            return button.cursor_default();
        };
        let service = controls.service.to_owned();
        let revision = Arc::downgrade(&self.controls);
        let activate = std::rc::Rc::new(controls.cx.listener(move |this, _: &(), _, cx| {
            let panel = &this.delivery;
            if this.page != Page::Deployments
                || this.dashboard_covered()
                || !panel.runtime()
                || panel.busy
                || revision.upgrade().is_none()
                || !this
                    .pve
                    .route(this.monitor.read(cx))
                    .is_some_and(|r| session.ptr_eq(&r.session))
            {
                return;
            }
            let Some(catalog) = &panel.catalog else {
                return;
            };
            let input = panel.search.read(cx);
            if input.composing()
                || !panel
                    .filter
                    .select(catalog, &input.text)
                    .services
                    .iter()
                    .any(|(_, s)| s.id == service)
            {
                return;
            }
            action(this, &service, cx);
            cx.notify();
        }));
        let press = activate.clone();
        button
            .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                press(&(), w, cx)
            })
            .on_click(move |_, w, cx| activate(&(), w, cx))
    }

    fn select(&mut self, kind: Kind, page: usize) {
        self.controls = Arc::default();
        self.kind = kind;
        self.page = page;
        self.expanded = None;
        self.reveal.set(false);
    }

    fn select_node(&mut self, node: Option<String>) {
        self.node = node;
        self.select(self.kind, 0);
    }

    fn select_image(&mut self, digest: Option<String>) {
        self.digest = digest;
        self.select(self.kind, 0);
    }

    fn matching<'a>(
        &self,
        tasks: &'a [Task],
        kind: Kind,
    ) -> impl Iterator<Item = (usize, &'a Task)> {
        tasks.iter().enumerate().filter(move |(_, task)| {
            self.node
                .as_deref()
                .is_none_or(|node| node == task.node.trim())
                && kind.matches(task)
                && self.digest.as_deref().is_none_or(|selected| {
                    pinned_image(&task.image)
                        .is_some_and(|(_, hash)| hash.eq_ignore_ascii_case(selected))
                })
        })
    }

    fn rows<'a>(&self, tasks: &'a [Task]) -> impl Iterator<Item = (usize, &'a Task)> {
        self.matching(tasks, self.kind)
            .skip(self.page * ROWS)
            .take(ROWS)
    }

    pub(super) fn has_rows(&self, tasks: &[Task]) -> bool {
        self.rows(tasks).next().is_some()
    }

    pub(super) fn step(&mut self, tasks: &[Task], up: bool) -> bool {
        // 페이지는 필터 결과 순서로 계산하고 펼친 행은 원본 기록의 인덱스로 구분한다.
        let indices: Vec<_> = self.matching(tasks, self.kind).map(|(i, _)| i).collect();
        let first = self.page * ROWS;
        let end = (first + ROWS).min(indices.len());
        if first >= end {
            return false;
        }
        let current = indices[first..end]
            .iter()
            .position(|&i| self.expanded == Some(i));
        let next = match current {
            None if up => end - 1,
            None => first,
            Some(i) if up => (first + i).saturating_sub(1),
            Some(i) => (first + i + 1).min(indices.len() - 1),
        };
        self.page = next / ROWS;
        self.controls = Arc::default();
        self.expanded = Some(indices[next]);
        self.reveal.set(true);
        true
    }

    fn nodes(&self, tasks: &[Task], controls: &Controls) -> Div {
        let nodes = node_counts(tasks);
        let multiple = nodes.len() > 1;
        let mut choices = row().flex_wrap().gap(px(5.));
        for (i, (node, counts)) in nodes.into_iter().enumerate() {
            let selected = self.node.as_deref() == Some(node);
            let title = node_label(node).to_owned();
            let key = node.to_owned();
            let total = format!("{}건", counts.total);
            let failed = format!("실패·거부 {}건", counts.failed);
            choices = choices.child(
                row()
                    .id(("swarm-node", i))
                    .h(px(30.))
                    .max_w_full()
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded(px(7.))
                    .when(selected, |r| r.bg(rgb(BLUE_BG)))
                    .when(multiple, |r| {
                        let choice = r
                            .role(gpui::Role::Button)
                            .aria_label(filter_name(
                                format!("노드 {title} {total}, {failed}"),
                                selected,
                                true,
                            ))
                            .aria_selected(selected)
                            .cursor_pointer()
                            .hover(|r| r.bg(rgb(0xe2ebff)));
                        self.bind(choice, controls, move |this, _, _| {
                            this.delivery.history.select_node(Some(key.clone()));
                        })
                    })
                    .child(
                        label(title.clone(), 12., if selected { CPU } else { INK })
                            .min_w_0()
                            .max_w(px(138.))
                            .truncate(),
                    )
                    .child(label(total, 12., MUTED).flex_shrink_0())
                    .child(
                        label(failed, 12., if counts.failed > 0 { ORANGE } else { MUTED })
                            .flex_shrink_0(),
                    )
                    .tooltip(move |_, cx| {
                        cx.new(|_| console::ToolLabel(title.clone().into())).into()
                    }),
            );
        }
        row()
            .items_start()
            .gap(px(5.))
            .when(multiple, |r| {
                let all = self.node.is_none();
                let reset = button("swarm-all-nodes", "전체 노드", all)
                    .role(gpui::Role::Button)
                    .aria_selected(all)
                    .aria_label(filter_name(
                        format!("전체 노드 {}건", tasks.len()),
                        all,
                        true,
                    ))
                    .flex_shrink_0();
                r.child(self.bind(reset, controls, |this, _, _| {
                    this.delivery.history.select_node(None)
                }))
            })
            .child(
                div()
                    .id("swarm-nodes")
                    .min_w_0()
                    .flex_1()
                    .max_h(px(65.))
                    .overflow_y_scroll()
                    .child(choices),
            )
    }

    fn filters(&self, tasks: &[Task], controls: &Controls) -> Div {
        let mut bar = row().gap(px(5.)).flex_wrap();
        for (kind, title) in [
            (Kind::All, "전체"),
            (Kind::Preparing, "준비 중"),
            (Kind::Running, "실행 중"),
            (Kind::Failed, "실패·거부"),
            (Kind::Finished, "완료·종료"),
            (Kind::Other, "기타·미확인"),
        ] {
            let count = self.matching(tasks, kind).count();
            let selected = self.kind == kind;
            bar = bar.child(
                button(("swarm-state", kind as usize), title, selected)
                    .role(gpui::Role::Button)
                    .aria_selected(selected)
                    .aria_label(filter_name(
                        format!("상태 {title} {count}건"),
                        selected,
                        count > 0,
                    ))
                    .flex_shrink_0()
                    .px(px(8.))
                    .child(label(
                        count.to_string(),
                        12.,
                        if count == 0 { MUTED } else { kind.color() },
                    ))
                    .when(count == 0, |b| b.opacity(0.55).cursor_default())
                    .when(count > 0, |b| {
                        self.bind(b, controls, move |this, _, _| {
                            this.delivery.history.select(kind, 0)
                        })
                    }),
            );
        }
        let pages = self.matching(tasks, self.kind).count().div_ceil(ROWS);
        if pages > 1 {
            let page = self.page;
            let turn = |id, title, target: Option<usize>| {
                let name = target.map_or_else(
                    || format!("실행 기록 {title} · 사용 불가"),
                    |n| format!("실행 기록 {title} {} / {pages}쪽", n + 1),
                );
                button(id, title, false)
                    .role(gpui::Role::Button)
                    .aria_label(name)
                    .px(px(7.))
                    .when(target.is_none(), |b| b.opacity(0.4).cursor_default())
                    .when_some(target, |b, n| {
                        self.bind(b, controls, move |this, _, _| {
                            let history = &mut this.delivery.history;
                            history.select(history.kind, n);
                        })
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

    fn task(&self, index: usize, item: &Task, controls: &Controls) -> Stateful<Div> {
        let expanded = self.expanded == Some(index);
        let color = Kind::of(item).color();
        let (name, hash) = image_parts(&item.image);
        let TaskLabels {
            number,
            state,
            node,
            aria,
        } = task_labels(index, item, expanded);
        let entry = col()
            .id(("swarm-task", index))
            .role(gpui::Role::Button)
            .aria_label(aria)
            .aria_expanded(expanded)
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
                    .child(
                        bold(format!("#{number}"), 12.)
                            .w(px(28.))
                            .flex_shrink_0()
                            .text_center()
                            .rounded(px(4.))
                            .bg(rgb(BLUE_BG)),
                    )
                    .child(bold(item.name.clone(), 13.).min_w_0().flex_1().truncate())
                    .child(
                        label(state.to_owned(), 12., color)
                            .min_w_0()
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
            });
        self.bind(entry, controls, move |this, _, _| {
            let history = &mut this.delivery.history;
            history.controls = Arc::default();
            history.expanded = (!expanded).then_some(index);
            history.reveal.set(false);
        })
    }

    pub(super) fn view(
        &self,
        tasks: &[Task],
        scroll: &gpui::ScrollHandle,
        controls: &Controls,
    ) -> Div {
        if tasks.is_empty() {
            return label("저장된 실행 기록이 없습니다.", 12., MUTED);
        }
        let mut body = col()
            .pt(px(9.))
            .border_t_1()
            .border_color(rgb(LINE))
            .gap(px(5.))
            .child(label(
                format!(
                    "조회한 전체 기록 {}건(최대 20건)을 노드별로 집계했습니다. 과거 실패도 포함되니 현재 복제본 수를 함께 확인하세요.",
                    tasks.len()
                ),
                12.,
                MUTED,
            ))
            .child(self.nodes(tasks, controls))
            .when_some(self.digest.as_ref(), |body, digest| {
                let full = format!("sha256:{digest}");
                body.child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(
                            self.bind(button("swarm-all-images", "이미지 조건 해제", true)
                                .role(gpui::Role::Button)
                                .aria_label(format!("이미지 조건 해제  {full}")),
                                controls, |this, _, _| this.delivery.history.select_image(None)),
                        )
                        .child(label(format!("sha256  {}", &digest[..12]), 12., CPU)
                            .id("swarm-image-digest")
                            .tooltip(move |_, cx| cx.new(|_| console::ToolLabel(full.clone().into())).into())),
                )
            })
            .child(self.filters(tasks, controls));
        let mut rows = self.rows(tasks).peekable();
        if rows.peek().is_none() {
            return body.child(label(
                if self.digest.is_some() {
                    "이 이미지에 해당하는 기록이 없습니다. 노드와 상태를 바꾸거나 이미지 조건을 해제하세요."
                } else {
                    "선택한 노드와 상태에 맞는 기록이 없습니다. ‘전체 노드’ 또는 상태 ‘전체’를 선택하세요."
                },
                12.,
                MUTED,
            ));
        }
        for (i, item) in rows {
            body = body.child(
                self.task(i, item, controls)
                    .when(self.expanded == Some(i) && self.reveal.take(), |r| {
                        r.relative().child(proxmox_page::reveal_row(scroll.clone()))
                    }),
            );
            if self.expanded == Some(i)
                && self.digest.is_none()
                && let Some((_, digest)) = pinned_image(&item.image)
            {
                let digest = digest.to_owned();
                body = body.child(
                    row().justify_end().child(
                        self.bind(
                            button("swarm-only-image", "이 이미지 버전만", true)
                                .role(gpui::Role::Button)
                                .aria_label(format!("이 이미지 버전만 보기  sha256:{digest}")),
                            controls,
                            move |this, _, _| {
                                this.delivery.history.select_image(Some(digest.clone()))
                            },
                        ),
                    ),
                );
            }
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
    fn names_distinguish_selected_filters_with_no_matching_rows() {
        assert_eq!(
            filter_name("상태 전체 7건", true, true),
            "실행 기록 상태 전체 7건 · 선택됨"
        );
        assert_eq!(
            filter_name("상태 준비 중 0건", false, false),
            "실행 기록 상태 준비 중 0건 · 사용 불가"
        );
        // 노드를 바꾸면서 적용한 상태 조건이 0건이 되어도 현재 선택 자체는 유지된다.
        assert_eq!(
            filter_name("상태 준비 중 0건", true, false),
            "실행 기록 상태 준비 중 0건 · 선택됨 · 사용 불가"
        );
        assert_eq!(
            filter_name("전체 노드 7건", false, true),
            "실행 기록 전체 노드 7건"
        );
    }

    #[test]
    fn previous_buttons_expire_even_after_returning_to_the_same_filter() {
        let mut history = History::default();
        let initial = Arc::downgrade(&history.controls);
        history.select_node(Some("worker".into()));
        history.select_node(None);
        assert!(initial.upgrade().is_none());
        let all = Arc::downgrade(&history.controls);
        history.select_image(Some("0".repeat(64)));
        assert!(all.upgrade().is_none());
        history.select_image(None);
        let page = Arc::downgrade(&history.controls);
        history.select(Kind::Running, 0);
        assert!(page.upgrade().is_none());
        let row = Arc::downgrade(&history.controls);
        assert!(history.step(&[task("Running 2 minutes ago")], false));
        assert!(row.upgrade().is_none());
        let reopened = Arc::downgrade(&history.controls);
        drop(history);
        assert!(reopened.upgrade().is_none());
    }

    #[test]
    fn distinguishes_identical_attempts_by_original_number_across_filtered_pages() {
        let failed = "Failed 2 minutes ago";
        let tasks = [failed, "Running", failed, failed, failed, failed, failed].map(task);
        let first = task_labels(0, &tasks[0], false);
        assert_eq!(first.number, 1);
        assert_eq!(
            first.aria,
            "demo.1 실행 기록 1번, Failed 2 minutes ago, lab, 펼치기"
        );

        let mut history = History::default();
        history.select(Kind::Failed, 1);
        let (index, item) = history.rows(&tasks).next().unwrap();
        let last = task_labels(index, item, false);
        assert_eq!(last.number, 7);
        assert_eq!(
            last.aria,
            "demo.1 실행 기록 7번, Failed 2 minutes ago, lab, 펼치기"
        );
        assert_eq!(
            task_labels(index, item, true).aria,
            "demo.1 실행 기록 7번, Failed 2 minutes ago, lab, 접기"
        );
    }

    #[test]
    fn announces_the_same_missing_state_and_node_as_the_visible_row() {
        let mut item = task(" \t ");
        item.node.clear();
        let labels = task_labels(0, &item, false);
        assert_eq!((labels.state, labels.node), ("상태 미확인", "노드 미지정"));
        assert_eq!(
            labels.aria,
            "demo.1 실행 기록 1번, 상태 미확인, 노드 미지정, 펼치기"
        );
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
    fn node_totals_include_unassigned_tasks_and_keep_failure_scope_when_switching() {
        let tasks: Vec<_> = (0..20)
            .map(|i| {
                let mut row = task(match i {
                    0 | 2 | 4 | 6 | 8 | 10 => "Failed 2 minutes ago",
                    12 | 17 => "rEjEcTeD",
                    19 => "Pending",
                    _ => "Running",
                });
                row.node = match i {
                    17 => " ",
                    19 => "",
                    n if n % 2 == 0 => " worker-a ",
                    _ => "worker-b",
                }
                .into();
                row
            })
            .collect();
        let counts = node_counts(&tasks);
        assert_eq!(counts.len(), 3);
        assert_eq!(
            (counts["worker-a"].total, counts["worker-a"].failed),
            (10, 7)
        );
        assert_eq!(
            (counts["worker-b"].total, counts["worker-b"].failed),
            (8, 0)
        );
        assert_eq!((counts[""].total, counts[""].failed), (2, 1));
        let mut history = History::default();
        let indices = |h: &History| h.rows(&tasks).map(|(i, _)| i).collect::<Vec<_>>();
        history.select_node(Some("worker-a".into()));
        history.select(Kind::Failed, 1);
        assert_eq!(indices(&history), [10, 12]);
        history.expanded = Some(12);
        history.select_node(Some("worker-b".into()));
        assert_eq!(history.page, 0);
        assert!(history.expanded.is_none() && history.kind == Kind::Failed);
        assert!(indices(&history).is_empty());
        assert_eq!(history.matching(&tasks, Kind::Running).count(), 8);
        history.select_node(Some(String::new()));
        assert_eq!(indices(&history), [17]);
        history.select(Kind::All, 0);
        assert_eq!(indices(&history), [17, 19]);
        history.select_node(None);
        assert_eq!(indices(&history), [0, 1, 2, 3, 4]);
        assert_eq!(history.matching(&tasks, Kind::Failed).count(), 8);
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
    fn history_keys_cross_filtered_pages_and_stop_at_both_ends() {
        let tasks: Vec<_> = (0..20)
            .map(|i| {
                let mut item = task(if i % 3 == 1 { "Running" } else { "Failed" });
                if i % 3 == 2 {
                    item.node = "other".into();
                }
                item
            })
            .collect();
        let mut history = History::default();
        history.select_node(Some("lab".into()));
        history.select(Kind::Failed, 0);
        for (up, page, index) in [
            (true, 0, 12),
            (false, 1, 15),
            (false, 1, 18),
            (false, 1, 18),
            (true, 1, 15),
            (true, 0, 12),
        ] {
            assert!(history.step(&tasks, up));
            assert_eq!((history.page, history.expanded), (page, Some(index)));
            assert_eq!(history.node.as_deref(), Some("lab"));
            assert!(history.kind == Kind::Failed);
            assert!(history.reveal.take());
        }
        history.select(Kind::Failed, 0);
        assert!(history.step(&tasks, false));
        assert!(history.step(&tasks, true));
        assert_eq!((history.page, history.expanded), (0, Some(0)));
    }

    #[test]
    fn changing_filters_clears_keyboard_expansion_and_pending_scroll() {
        let mut tasks = [task("Failed"), task("Running")];
        tasks[1].node = "other".into();
        let mut history = History::default();
        history.select(Kind::Failed, 0);
        assert!(history.step(&tasks, false));
        history.select_node(Some("other".into()));
        assert!(history.expanded.is_none() && !history.reveal.get());
        assert!(!history.has_rows(&tasks));
        assert!(!history.step(&tasks, true));
        assert!(!history.step(&tasks, false));
        assert!(history.expanded.is_none() && !history.reveal.get());
        history.select(Kind::Running, 0);
        assert!(history.step(&tasks, false));
        assert_eq!(history.expanded, Some(1));
        history.select(Kind::All, 0);
        assert!(history.expanded.is_none() && !history.reveal.get());
    }

    #[test]
    fn image_filter_uses_the_entire_digest_across_tags_and_composes_with_other_filters() {
        let digest = "abcdef01".repeat(8);
        let mut other = digest.clone();
        other.replace_range(63.., "2");
        let mut tasks = [
            "Failed", "Running", "Rejected", "Failed", "Failed", "Failed",
        ]
        .map(task);
        for item in &mut tasks {
            item.image = format!("web:latest@sha256:{digest}");
        }
        tasks[2].image = format!("mirror:5000/api:v2@sha256:{}", digest.to_uppercase());
        tasks[3].image = format!("web:latest@sha256:{other}");
        tasks[4].image = "web:latest".into();
        tasks[5].node = "worker".into();
        let indices = |h: &History| h.rows(&tasks).map(|(i, _)| i).collect::<Vec<_>>();
        let mut h = History::default();
        h.select_node(Some("lab".into()));
        h.select(Kind::Failed, 0);
        h.expanded = Some(2);
        h.select_image(Some(digest));
        assert!(h.expanded.is_none());
        assert_eq!(indices(&h), [0, 2]);
        assert_eq!(h.matching(&tasks, Kind::All).count(), 3);
        assert_eq!(h.matching(&tasks, Kind::Running).count(), 1);
        h.select_node(Some("worker".into()));
        assert_eq!(indices(&h), [5]);
        h.select(Kind::Running, 0);
        assert!(!h.has_rows(&tasks) && !h.step(&tasks, false));
        h.select(Kind::Failed, 0);
        h.select_node(Some("lab".into()));
        h.select_image(None);
        assert_eq!(indices(&h), [0, 2, 3, 4]);
    }

    #[test]
    fn image_changes_reset_pages_and_keys_keep_original_task_indices() {
        let digest = "d".repeat(64);
        let tasks = (0..2 * (ROWS + 1))
            .map(|i| {
                let mut t = task("Running");
                if i % 2 == 1 {
                    t.image = format!("web@sha256:{digest}");
                }
                t
            })
            .collect::<Vec<_>>();
        let mut h = History::default();
        h.select(Kind::All, 1);
        assert!(h.step(&tasks, false));
        h.select_image(Some(digest));
        assert_eq!(h.page, 0);
        assert!(h.expanded.is_none() && !h.reveal.get());
        for i in 0..=ROWS {
            assert!(h.step(&tasks, false));
            assert_eq!(h.expanded, Some(2 * i + 1));
            assert_eq!(h.page, i / ROWS);
        }
        h.select_image(None);
        assert_eq!(h.page, 0);
        assert!(h.expanded.is_none() && !h.reveal.get());
        assert_eq!(h.rows(&tasks).next().unwrap().0, 0);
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
            &format!("shop@sha256:{digest}@sha256:{digest}"),
            &format!("  @sha256:{digest}"),
            &format!("shop@sha256:{digest}0"),
            &format!("shop@sha256:{}한", "a".repeat(61)),
        ] {
            assert_eq!(image_parts(sample), (sample, None));
        }
    }
}
