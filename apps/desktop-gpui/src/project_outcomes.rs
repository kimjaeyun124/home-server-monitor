//! 조회된 배포 시도만 프로젝트별로 묶는다. 시작·중지와 아직 끝나지 않은 실행으로 성공률을 바꾸지 않는다.
use super::*;
use std::collections::BTreeMap;

const GROUP_SIZE: usize = 4;

#[derive(Default)]
struct Outcomes {
    attempts: Vec<usize>,
    success: usize,
    failed: usize,
    running: usize,
}

impl Outcomes {
    fn rate(&self) -> String {
        let completed = self.success + self.failed;
        if completed == 0 {
            return "완료 없음".into();
        }
        let percent = (100 * self.success + completed / 2) / completed;
        format!("성공 {}/{} · {percent}%", self.success, completed)
    }
}

fn results<'a>(rows: &[Entry<'a>]) -> Vec<(&'a str, Outcomes)> {
    let mut projects = BTreeMap::<&str, Outcomes>::new();
    for (index, entry) in rows.iter().enumerate() {
        let counts = projects.entry(&entry.project.name).or_default();
        counts.attempts.push(index);
        match entry.event.status.as_str() {
            "성공" => counts.success += 1,
            "실패" => counts.failed += 1,
            "진행 중" => counts.running += 1,
            _ => {}
        }
    }
    let mut projects = projects.into_iter().collect::<Vec<_>>();
    projects.sort_by_key(|(_, group)| std::cmp::Reverse(group.failed));
    projects
}

impl HistoryCursor {
    fn point_to(&mut self, rows: &[Entry<'_>], name: &str, id: &str) {
        *self = Self::default();
        let mut matching = rows
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.project.name == name && entry.event.id == id);
        if let Some((index, _)) = matching.next()
            && matching.next().is_none()
            && !id.is_empty()
        {
            self.page = index / PER_PAGE;
            self.selected = Some((name.into(), id.into()));
            self.reveal.set(true);
        }
    }
}

impl Timeline {
    pub(super) fn outcomes(
        &self,
        zone: Zone,
        rows: &[Entry<'_>],
        selected: Option<usize>,
        cx: &Context<Dashboard>,
    ) -> Div {
        let groups = results(rows);
        let pages = groups.len().div_ceil(GROUP_SIZE);
        let page = self.outcome_page.min(pages.saturating_sub(1));
        let mut heading = row()
            .flex_wrap()
            .gap(px(6.))
            .child(bold(format!("프로젝트 {}개", groups.len()), 13.))
            .child(label("실패 많은 순  ·  시작·중지 제외", 12., MUTED));
        if pages > 1 {
            heading = heading.child(label(format!("{} / {pages}", page + 1), 12., MUTED).ml_auto());
            for (id, title, destination) in [
                ("outcomes-prev", "앞 그룹", page.checked_sub(1)),
                (
                    "outcomes-next",
                    "다음 그룹",
                    (page + 1 < pages).then_some(page + 1),
                ),
            ] {
                if let Some(n) = destination {
                    heading =
                        heading.child(button(id, title, false).h(px(25.)).px(px(6.)).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if let Some(h) = &mut this.projects.timeline {
                                    h.outcome_page = n;
                                    cx.notify();
                                }
                            }),
                        ));
                }
            }
        }
        let mut panel = col()
            .gap(px(7.))
            .px(px(10.))
            .py(px(9.))
            .rounded(px(9.))
            .bg(rgb(0xf6f8fc))
            .child(heading)
            .child(row().flex_wrap().gap(px(5.)).child(label(
                "과거 → 최근   ·   완료된 배포 기준   ·   표시를 누르면 이력으로 이동합니다.",
                11.,
                MUTED,
            )));
        for (name, group) in groups.into_iter().skip(page * GROUP_SIZE).take(GROUP_SIZE) {
            let full_name = SharedString::from(name.to_owned());
            let mut line = row().gap(px(2.));
            let title = row()
                .gap(px(7.))
                .child(
                    bold(full_name.clone(), 13.)
                        .id(("outcome-name", group.attempts[0]))
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .tooltip(move |_, cx| cx.new(|_| ToolLabel(full_name.clone())).into()),
                )
                .when(group.running > 0, |v| {
                    v.child(label(format!("진행 중 {}", group.running), 11., CPU))
                })
                .when(group.failed > 0, |v| {
                    v.child(label(format!("실패 {}", group.failed), 11., FAILURE_FG))
                })
                .child(label(group.rate(), 12., MUTED));
            for index in group.attempts.into_iter().rev() {
                let event = rows[index].event;
                let (symbol, fg, bg) = match event.status.as_str() {
                    "성공" => ("✓", 0x0a6649, 0xd9f2e8),
                    "실패" => ("×", 0xa23924, 0xffdfd7),
                    "진행 중" => ("…", CPU, 0xdbe8ff),
                    _ => ("?", MUTED, 0xe6ebf3),
                };
                let hint = SharedString::from(format!(
                    "{}  ·  {}  ·  {} {}",
                    name,
                    zone.display(&event.time),
                    event.action,
                    event.status
                ));
                let name = name.to_owned();
                let id = event.id.clone();
                line = line.child(
                    row()
                        .id(("outcome", index))
                        .h(px(22.))
                        .flex_1()
                        .min_w_0()
                        .max_w(px(28.))
                        .justify_center()
                        .rounded(px(5.))
                        .bg(rgb(bg))
                        .cursor_pointer()
                        .role(gpui::Role::Button)
                        .aria_label(hint.clone())
                        .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone())).into())
                        .when(selected == Some(index), |v| {
                            v.border_2().border_color(rgb(CPU))
                        })
                        .hover(|v| v.border_1().border_color(rgb(CPU)))
                        .child(label(symbol, 13., fg).font_weight(FontWeight::BOLD))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            let p = &mut this.projects;
                            if let Some(t) = &mut p.timeline
                                && t.scope == Scope::Deployments
                            {
                                // 갱신 사이에 행이 바뀌어도 같은 프로젝트의 같은 실행만 선택한다.
                                let mut rows = Entry::select(
                                    p.zone,
                                    p.list.as_deref().unwrap_or_default(),
                                    &t.search.read(cx).text,
                                    t.scope,
                                );
                                t.days.apply(p.zone, &mut rows);
                                t.cursor.point_to(&rows, &name, &id);
                                w.focus(&this.focus, cx);
                                cx.notify();
                            }
                        })),
                );
            }
            panel = panel.child(
                col()
                    .pt(px(7.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .gap(px(4.))
                    .child(title)
                    .child(line),
            );
        }
        panel
    }
}
