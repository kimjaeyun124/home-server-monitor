//! 선택한 서버에서 이미 받은 이력만 날짜별로 요약한다. 필터가 가린 실행으로 분모를 늘리지 않는다.
use super::*;
use std::collections::BTreeMap;

const PAGE: usize = 5;
const OUTCOMES: [(&str, u32); 4] = [
    ("성공", GREEN),
    ("실패", FAILURE_FG),
    ("진행 중", CPU),
    ("기타", MUTED),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Day(Option<time::Date>);

impl Day {
    fn from(zone: Zone, e: &Event) -> Self {
        Self(zone.minute(&e.time).map(|t| t.date()))
    }
    fn title(self) -> String {
        self.0.map_or_else(|| "시각 미상".into(), |d| d.to_string())
    }
}

#[derive(Default)]
struct Counts([usize; 4]);

impl Counts {
    fn total(&self) -> usize {
        self.0.iter().sum()
    }

    fn meter(&self, max: usize) -> Div {
        let mut meter = row()
            .flex_1()
            .min_w(px(0.))
            .h(px(6.))
            .bg(rgb(LINE))
            .rounded_full()
            .overflow_hidden();
        for (n, (_, color)) in self.0.into_iter().zip(OUTCOMES) {
            if n > 0 {
                meter = meter.child(
                    div()
                        .h_full()
                        .flex_shrink_0()
                        .w(relative(n as f32 / max.max(1) as f32))
                        .bg(rgb(color)),
                );
            }
        }
        meter
    }
}

fn summarize(zone: Zone, rows: &[Entry<'_>]) -> BTreeMap<Day, Counts> {
    let mut tally = BTreeMap::<Day, Counts>::new();
    for row in rows {
        let event = row.event;
        let slot = match event.status.as_str() {
            "성공" => 0,
            "실패" => 1,
            "진행 중" => 2,
            _ => 3,
        };
        tally.entry(Day::from(zone, event)).or_default().0[slot] += 1;
    }
    tally
}

#[derive(Default)]
pub(super) struct Days {
    pub(super) expanded: bool,
    pub(super) page: usize,
    selected: Option<Day>,
}

impl Days {
    pub(super) fn filtered(&self) -> bool {
        self.selected.is_some()
    }

    pub(super) fn apply(&self, zone: Zone, rows: &mut Vec<Entry<'_>>) {
        if let Some(day) = self.selected {
            rows.retain(|row| Day::from(zone, row.event) == day);
        }
    }

    pub(super) fn toggle(&self, cx: &Context<Dashboard>) -> impl IntoElement {
        button(
            "history-days",
            if self.expanded {
                "날짜 접기"
            } else {
                "날짜별"
            },
            self.expanded || self.filtered(),
        )
        .px(px(8.))
        .h(px(26.))
        .role(gpui::Role::Button)
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(t) = &mut this.projects.timeline {
                t.days.expanded = !t.days.expanded;
                this.projects.scroll.set_offset(Default::default());
                cx.notify();
            }
        }))
    }

    pub(super) fn selection(&self, cx: &Context<Dashboard>) -> Option<Div> {
        let selected = self.selected?;
        Some(
            row().gap(px(6.)).child(label("작업일", 12., MUTED)).child(
                row()
                    .id("clear-work-day")
                    .h(px(28.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(rgb(BLUE_BG))
                    .hover(|d| d.bg(rgb(0xe2ebff)))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{} 선택 해제", selected.title()))
                    .child(label(format!("{}   ×", selected.title()), 12., CPU))
                    .on_click(cx.listener(|this, _, _, cx| this.choose_work_day(None, cx))),
            ),
        )
    }

    pub(super) fn summary(&self, zone: Zone, rows: &[Entry<'_>], cx: &Context<Dashboard>) -> Div {
        // 날짜를 선택한 뒤에도 다른 날과 다시 비교할 수 있게 날짜 적용 전의 결과를 쓴다.
        let tally = summarize(zone, rows);
        let pages = tally.len().div_ceil(PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        let max = tally.values().map(Counts::total).max().unwrap_or(1);
        let mut bar = row()
            .gap(px(6.))
            .flex_wrap()
            .child(bold("날짜별 작업", 13.))
            .child(label(
                format!("조건에 맞는 {}건  ·  날짜를 선택하세요", rows.len()),
                12.,
                MUTED,
            ));
        if pages > 1 {
            bar = bar.child(label(format!("{} / {}", page + 1, pages), 12., MUTED).ml_auto());
            for (id, text, target) in [
                ("days-before", "이전", page.checked_sub(1)),
                ("days-after", "다음", (page + 1 < pages).then_some(page + 1)),
            ] {
                if let Some(n) = target {
                    bar = bar.child(button(id, text, false).h(px(24.)).px(px(6.)).on_click(
                        cx.listener(move |this, _, _, cx| {
                            if let Some(t) = &mut this.projects.timeline {
                                t.days.page = n;
                                cx.notify();
                            }
                        }),
                    ));
                }
            }
        }
        let mut head = row()
            .px(px(8.))
            .gap(px(4.))
            .child(label("작업일", 11., MUTED).w(px(96.)))
            .child(label("건수", 11., MUTED).flex_1())
            .child(label("전체", 11., MUTED).w(px(40.)).text_right());
        for (title, color) in OUTCOMES {
            head = head.child(label(title, 11., color).w(px(44.)).text_right());
        }
        let mut panel = col()
            .gap(px(4.))
            .py(px(8.))
            .border_y_1()
            .border_color(rgb(LINE))
            .child(bar)
            .child(head);
        for (i, (day, counts)) in tally
            .into_iter()
            .rev()
            .skip(page * PAGE)
            .take(PAGE)
            .enumerate()
        {
            let selected = self.selected == Some(day);
            let [ok, fail, running, other] = counts.0;
            let mut line = row()
                .id(("work-day", page * PAGE + i))
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{} 성공 {ok} 실패 {fail} 진행 중 {running} 기타 {other}",
                    day.title()
                ))
                .h(px(30.))
                .px(px(8.))
                .gap(px(4.))
                .cursor_pointer()
                .rounded(px(6.))
                .when(selected, |d| d.bg(rgb(BLUE_BG)))
                .hover(|d| d.bg(rgb(0xe2ebff)))
                .on_click(cx.listener(move |this, _, _, cx| this.choose_work_day(Some(day), cx)))
                .child(label(day.title(), 12., if selected { CPU } else { INK }).w(px(96.)))
                .child(counts.meter(max))
                .child(
                    bold(counts.total().to_string(), 12.)
                        .w(px(40.))
                        .text_right(),
                );
            for (n, (_, color)) in counts.0.into_iter().zip(OUTCOMES) {
                let label = if n == 0 {
                    label("–", 12., MUTED)
                } else {
                    label(n.to_string(), 12., color)
                };
                line = line.child(label.w(px(44.)).text_right());
            }
            panel = panel.child(line);
        }
        panel
    }
}

impl Dashboard {
    fn choose_work_day(&mut self, day: Option<Day>, cx: &mut Context<Self>) {
        let p = &mut self.projects;
        if let Some(t) = &mut p.timeline {
            t.days.selected = day;
            t.days.expanded = false;
            t.cursor.search(
                p.zone,
                p.list.as_deref().unwrap_or_default(),
                &t.search.read(cx).text,
                t.scope,
                &t.days,
            );
            p.scroll.set_offset(Default::default());
            cx.notify();
        }
    }
}
