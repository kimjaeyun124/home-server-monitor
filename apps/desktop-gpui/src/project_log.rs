//! 서버가 보호 처리한 출력만 사용한다. 줄에 붙이는 표시는 작업의 성공·실패 판정과 무관하다.
use super::*;
use gpui::{HighlightStyle, ListAlignment, ListOffset, ListState, Pixels, Point, StyledText};

#[path = "project_diagnosis.rs"]
mod diagnosis;

pub(super) struct HistoryLink {
    target: String,
    action: String,
    status: String,
    time: String,
    offset: Point<Pixels>,
}

impl HistoryLink {
    pub(super) fn with_result(mut self, result: &Response) -> Self {
        if let Some(status) = result.log_status(&self.target) {
            self.status = status.to_owned();
        }
        self
    }

    fn title(&self) -> String {
        let status = match self.status.as_str() {
            "진행 중" => "목록 조회 시 진행 중",
            status => status,
        };
        format!("{} {status}  ·  {}", self.action, self.time)
    }
}

impl State {
    pub(super) fn history_link(&self, request: &Request) -> Option<HistoryLink> {
        let Request::Log { name, target } = request else {
            return None;
        };
        let event = self
            .list
            .as_ref()?
            .iter()
            .find(|p| &p.name == name)?
            .history
            .iter()
            .find(|e| &e.id == target)?;
        Some(HistoryLink {
            target: target.clone(),
            action: format!("{name}  ·  {}", event.action),
            status: event.status.clone(),
            time: self.zone.display(&event.time),
            offset: self.scroll.offset(),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Marker {
    Text,
    Step,
    Error,
    Warning,
}

fn classify(line: &str) -> Marker {
    if diagnosis::proxy_advice(line).is_some() {
        return Marker::Error;
    }
    let line = line.trim_start();
    if line.starts_with("› ") {
        return Marker::Step;
    }
    // 흔한 빌드 요약 문구의 0 errors / 0 warnings를 진단 메시지로 잘못 세지 않는다.
    let mut prev = "";
    let mut kind = Marker::Text;
    let lower = line.to_ascii_lowercase();
    for word in lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        if !matches!(prev, "0" | "no") {
            match word {
                "error" | "errors" | "fatal" | "failed" | "failure" | "timeout" | "panic" => {
                    return Marker::Error;
                }
                "warn" | "warning" | "warnings" => kind = Marker::Warning,
                _ => {}
            }
        }
        prev = word;
    }
    let flagged = |word: &str| {
        line.split(word).skip(1).any(|s| {
            let rest = s.trim_start_matches([' ', ':', '·']);
            !rest.starts_with("없음") && !rest.starts_with("0건") && !rest.starts_with("0개")
        })
    };
    if flagged("실패") || line.contains("시간 초과") || flagged("오류") {
        Marker::Error
    } else if flagged("경고") {
        Marker::Warning
    } else {
        kind
    }
}

struct Line {
    text: SharedString,
    kind: Marker,
}

impl Line {
    fn read(text: &str) -> Vec<Self> {
        text.lines()
            .map(|s| Self {
                text: s.to_owned().into(),
                kind: classify(s),
            })
            .collect()
    }

    fn select(lines: &[Self], scope: Option<Marker>, query: &str) -> Vec<usize> {
        Self::select_range(lines, 0..lines.len(), scope, query)
    }

    fn select_range(
        lines: &[Self],
        range: std::ops::Range<usize>,
        scope: Option<Marker>,
        query: &str,
    ) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        // 문맥 이동을 위해 선택한 단계 안에서도 원래 줄 번호를 유지한다.
        range
            .map(|i| (i, &lines[i]))
            .filter(|(_, line)| scope.is_none_or(|kind| line.kind == kind))
            .filter(|(_, line)| query.is_empty() || line.text.to_lowercase().contains(&query))
            .map(|(i, _)| i)
            .collect()
    }
}

fn match_spans(text: &str, query: &str) -> Vec<std::ops::Range<usize>> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    // 검색은 소문자 기준이지만 화면의 바이트 위치는 원문 기준이다.
    // 예를 들어 İ는 소문자로 변환하면 i와 결합점 두 글자가 된다.
    let lower = text.to_lowercase();
    let query = query.to_lowercase();
    let mut matches = lower.match_indices(&query).peekable();
    let mut spans: Vec<std::ops::Range<usize>> = Vec::new();
    let mut offset = 0;
    for (i, ch) in text.char_indices() {
        while matches
            .peek()
            .is_some_and(|(start, hit)| start + hit.len() <= offset)
        {
            matches.next();
        }
        let Some(&(start, _)) = matches.peek() else {
            break;
        };
        offset += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
        if start < offset {
            let end = i + ch.len_utf8();
            if let Some(last) = spans.last_mut().filter(|r| r.end == i) {
                last.end = end;
            } else {
                spans.push(i..end);
            }
        }
    }
    spans
}

fn marked_text(text: SharedString, query: &str, size: f32, color: u32) -> Div {
    let spans = match_spans(&text, query);
    if spans.is_empty() {
        return label(text, size, color);
    }
    let mark = HighlightStyle {
        color: Some(rgb(0x523500).into()),
        background_color: Some(rgb(0xffdf80).into()),
        ..Default::default()
    };
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(StyledText::new(text).with_highlights(spans.into_iter().map(|r| (r, mark))))
}

#[derive(Default)]
struct Repeated {
    groups: Vec<Vec<usize>>,
    cursor: usize,
}

// 각 묶음은 표시 중인 줄 번호만 참조한다. 숫자·대소문자·내부 공백까지 같을 때만 합친다.
fn repeated_diagnostics(lines: &[Line], hits: &[usize]) -> Vec<Vec<usize>> {
    let mut by_message = std::collections::HashMap::<&str, Vec<usize>>::new();
    for &n in hits {
        let line = &lines[n];
        if matches!(line.kind, Marker::Error | Marker::Warning) {
            by_message.entry(line.text.trim()).or_default().push(n);
        }
    }
    let mut groups: Vec<_> = by_message.into_values().filter(|v| v.len() > 1).collect();
    groups.sort_unstable_by_key(|v| (std::cmp::Reverse(v.len()), v[0]));
    groups
}

// 한 단계는 해당 제목부터 다음 제목 직전까지다. 잘린 첫 부분을 다음 단계에 포함하지 않는다.
fn stage_range(lines: &[Line], start: usize) -> Option<std::ops::Range<usize>> {
    if lines.get(start)?.kind != Marker::Step {
        return None;
    }
    let len = lines[start + 1..]
        .iter()
        .take_while(|l| l.kind != Marker::Step)
        .count();
    Some(start..start + 1 + len)
}

fn stage_numbers(range: &std::ops::Range<usize>) -> String {
    if range.len() == 1 {
        format!("{}번째 줄", range.end)
    } else {
        format!("{}–{}줄", range.start + 1, range.end)
    }
}

struct StageView {
    range: std::ops::Range<usize>,
    previous_search: Entity<Input>,
    previous_offset: ListOffset,
}

pub(super) struct Viewer {
    history: Option<HistoryLink>,
    search: Entity<Input>,
    lines: Vec<Line>,
    scope: Option<Marker>,
    stage: Option<StageView>,
    results: Vec<usize>,
    repeats: Option<Repeated>,
    context: Option<(usize, ListOffset)>,
    list: ListState,
}

impl Viewer {
    pub(super) fn new(
        text: &str,
        history: Option<HistoryLink>,
        cx: &mut Context<Dashboard>,
    ) -> Self {
        let search = Self::search_field("로그 검색", cx);
        let lines = Line::read(text);
        Self {
            history,
            search,
            results: (0..lines.len()).collect(),
            list: ListState::new(lines.len(), ListAlignment::Top, px(80.)),
            lines,
            scope: None,
            stage: None,
            repeats: None,
            context: None,
        }
    }

    fn search_field(hint: &'static str, cx: &mut Context<Dashboard>) -> Entity<Input> {
        let search = Input::new(cx, hint, "", false);
        cx.observe(&search, |this, input, cx| {
            if let Some(v) = &mut this.projects.log
                && input == v.search
            {
                v.apply(input.read(cx).text.as_str());
                cx.notify();
            }
        })
        .detach();
        search
    }

    fn range(&self) -> std::ops::Range<usize> {
        self.stage
            .as_ref()
            .map_or(0..self.lines.len(), |s| s.range.clone())
    }

    fn has_line_filter(&self, cx: &Context<Dashboard>) -> bool {
        self.scope.is_some()
            || self.range().len() < self.lines.len()
            || !self.search.read(cx).text.trim().is_empty()
    }

    fn enter_stage(&mut self, start: usize, cx: &mut Context<Dashboard>) {
        if self.scope != Some(Marker::Step)
            || self.stage.is_some()
            || self.search.read(cx).composing()
        {
            return;
        }
        let Some(range) = stage_range(&self.lines, start) else {
            return;
        };
        self.stage = Some(StageView {
            range,
            previous_search: std::mem::replace(
                &mut self.search,
                Self::search_field("이 단계에서 검색", cx),
            ),
            previous_offset: self.list.logical_scroll_top(),
        });
        self.scope = None;
        self.apply("");
    }

    fn leave_stage(&mut self, cx: &mut Context<Dashboard>) {
        let Some(stage) = self.stage.take() else {
            return;
        };
        self.search = stage.previous_search;
        self.scope = Some(Marker::Step);
        self.repeats = None;
        let query = self.search.read(cx).text.clone();
        self.apply(&query);
        self.list.scroll_to(stage.previous_offset);
    }

    fn apply(&mut self, query: &str) {
        self.context = None;
        self.results = if let Some(stage) = &self.stage {
            Line::select_range(&self.lines, stage.range.clone(), self.scope, query)
        } else {
            Line::select(&self.lines, self.scope, query)
        };
        if let Some(repeated) = &mut self.repeats {
            repeated.groups = repeated_diagnostics(&self.lines, &self.results);
            repeated.cursor = 0;
        }
        self.list.reset(self.visible_count());
    }

    fn visible_count(&self) -> usize {
        self.repeats
            .as_ref()
            .map_or(self.results.len(), |r| r.groups.len())
    }

    fn occurrences(&self) -> &[usize] {
        match &self.repeats {
            None => &self.results,
            Some(r) => r.groups.get(r.cursor).map_or(&[], Vec::as_slice),
        }
    }

    fn reveal(&mut self, line: usize) {
        if self.occurrences().binary_search(&line).is_err() {
            return;
        }
        let position = self
            .context
            .map_or_else(|| self.list.logical_scroll_top(), |(_, pos)| pos);
        self.context = Some((line, position));
        self.list.reset(self.lines.len());
        // 긴 줄이 여러 번 감기면 목표가 화면 아래로 밀리므로 짧은 앞줄만 미리 보인다.
        let lead = self.lines[..line]
            .iter()
            .rev()
            .take(2)
            .take_while(|l| l.text.chars().count() <= 55)
            .count();
        self.list.scroll_to(ListOffset {
            item_ix: line - lead,
            offset_in_item: px(0.),
        });
    }

    fn step(&mut self, forward: bool) {
        let Some((line, _)) = self.context else {
            return;
        };
        let hits = self.occurrences();
        let Ok(i) = hits.binary_search(&line) else {
            return;
        };
        let n = hits.len();
        let next = if forward { i + 1 } else { i + n - 1 };
        self.reveal(hits[next % n]);
    }

    fn back(&mut self) {
        if let Some((_, position)) = self.context.take() {
            self.list.reset(self.visible_count());
            self.list.scroll_to(position);
        }
    }

    fn repeated_row(&self, index: usize, repeated: &Repeated, cx: &Context<Dashboard>) -> Div {
        let group = &repeated.groups[index];
        let active = index == repeated.cursor;
        let first = group[0];
        let last = group[group.len() - 1];
        let line = &self.lines[first];
        let (tag, ink, tint) = if line.kind == Marker::Error {
            ("오류 후보", 0xac382e, 0xfff0ee)
        } else {
            ("경고", 0x835411, 0xfff8e8)
        };
        let open = |n: usize| {
            cx.listener(move |this, _: &gpui::ClickEvent, w, cx| {
                if let Some(v) = &mut this.projects.log
                    && let Some(repeated) = &mut v.repeats
                    && repeated
                        .groups
                        .get(index)
                        .is_some_and(|g| g.binary_search(&n).is_ok())
                {
                    repeated.cursor = index;
                    v.reveal(n);
                    w.focus(&this.focus, cx);
                    cx.notify();
                }
            })
        };
        div().w_full().pb(px(4.)).child(
            row()
                .px(px(12.))
                .py(px(8.))
                .gap(px(8.))
                .rounded(px(7.))
                .bg(rgb(if active { BLUE_BG } else { 0xffffff }))
                .child(
                    col()
                        .id(("build-repeat-title", first))
                        .role(gpui::Role::Button)
                        .aria_label(format!(
                            "{tag} {}회, {}번째 줄에서 처음 발생 보기",
                            group.len(),
                            first + 1
                        ))
                        .cursor_pointer()
                        .on_click(open(first))
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(
                            row()
                                .gap(px(8.))
                                .child(
                                    label(tag, 11., ink)
                                        .px(px(5.))
                                        .rounded(px(4.))
                                        .bg(rgb(tint)),
                                )
                                .child(bold(format!("{}회", group.len()), 12.))
                                .when(active, |r| r.child(label("선택", 11., CPU)))
                                .child(label(format!("{}~{}줄", first + 1, last + 1), 11., MUTED)),
                        )
                        .child(
                            marked_text(
                                line.text.trim().to_owned().into(),
                                &self.search.read(cx).text,
                                12.,
                                INK,
                            )
                            .font_family("Menlo")
                            .truncate(),
                        ),
                )
                .children(
                    [("처음", first), ("마지막", last)]
                        .into_iter()
                        .map(|(title, n)| {
                            button(("build-repeat", n), title, false)
                                .flex_shrink_0()
                                .aria_label(format!("{}번째 줄에서 {} 발생 보기", n + 1, title))
                                .on_click(open(n))
                        }),
                ),
        )
    }

    fn render_line(&self, index: usize, cx: &Context<Dashboard>) -> Div {
        let number = if self.context.is_some() {
            index
        } else {
            if let Some(r) = &self.repeats {
                return if index < r.groups.len() {
                    self.repeated_row(index, r, cx)
                } else {
                    div()
                };
            }
            let Some(&n) = self.results.get(index) else {
                return div();
            };
            n
        };
        let Some(line) = self.lines.get(number) else {
            return div();
        };
        if self.context.is_none()
            && self.scope == Some(Marker::Step)
            && let Some(range) = stage_range(&self.lines, number)
        {
            return self.stage_row(range, cx);
        }
        let (color, bg) = match line.kind {
            Marker::Text => (INK, 0xf8f9fc),
            Marker::Warning => (0x835411, 0xfff8e8),
            Marker::Error => (0xac382e, 0xfff0ee),
            Marker::Step => (0x2759b4, 0xedf4ff),
        };
        let active = self.context.is_some_and(|(n, _)| number == n);
        let query = if self.context.is_none() || self.occurrences().binary_search(&number).is_ok() {
            self.search.read(cx).text.as_str()
        } else {
            ""
        };
        let can_reveal = self.context.is_none() && self.has_line_filter(cx);
        let entry = row()
            .items_start()
            .gap(px(10.))
            .px(px(10.))
            .py(px(2.))
            .w_full()
            .min_h(px(23.))
            .font_family("Menlo")
            .line_height(px(19.))
            .bg(rgb(if active { BLUE_BG } else { bg }))
            .child(
                label(
                    format!("{}", number + 1),
                    11.,
                    if active { CPU } else { MUTED },
                )
                .w(px(43.))
                .text_right()
                .flex_shrink_0(),
            )
            .child(
                marked_text(line.text.clone(), query, 12., color)
                    .min_w_0()
                    .flex_1(),
            )
            .when(active, |r| r.child(label("선택", 11., CPU)));
        div().w_full().child(if can_reveal {
            entry
                .id(("build-line", number))
                .cursor_pointer()
                .hover(|v| v.bg(rgb(BLUE_BG)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(viewer) = &mut this.projects.log {
                        viewer.reveal(number);
                        w.focus(&this.focus, cx);
                        cx.notify();
                    }
                }))
                .into_any_element()
        } else {
            entry.into_any_element()
        })
    }

    fn stage_row(&self, range: std::ops::Range<usize>, cx: &Context<Dashboard>) -> Div {
        let index = range.start;
        let lines = &self.lines[range.clone()];
        let count = |kind| lines.iter().filter(|l| l.kind == kind).count();
        let errors = count(Marker::Error);
        let warnings = count(Marker::Warning);
        let query = &self.search.read(cx).text;
        let title = self.lines[index].text.trim_start();
        let caption = if query.contains('›') {
            title
        } else {
            title.trim_start_matches("› ")
        };
        let numbers = stage_numbers(&range);
        div().w_full().pb(px(4.)).child(
            row()
                .id(("build-stage", index))
                .px(px(12.))
                .py(px(8.))
                .gap(px(9.))
                .rounded(px(7.))
                .bg(rgb(0xffffff))
                .hover(|r| r.bg(rgb(BLUE_BG)))
                .cursor_pointer()
                .role(gpui::Role::Button)
                .aria_label(format!(
                    "{caption} 단계 열기, {numbers}, 오류 후보 {errors}, 경고 {warnings}"
                ))
                .child(
                    dot(if errors > 0 {
                        0xac382e
                    } else if warnings > 0 {
                        ORANGE
                    } else {
                        MUTED
                    })
                    .flex_shrink_0(),
                )
                .child(
                    col()
                        .gap(px(3.))
                        .flex_1()
                        .min_w_0()
                        .child(
                            marked_text(caption.to_owned().into(), query, 13., INK)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate(),
                        )
                        .child(
                            row()
                                .gap(px(12.))
                                .flex_wrap()
                                .child(label(numbers, 11., MUTED))
                                .child(label(
                                    format!("오류 후보 {errors}"),
                                    11.,
                                    if errors > 0 { 0xac382e } else { MUTED },
                                ))
                                .child(label(
                                    format!("경고 {warnings}"),
                                    11.,
                                    if warnings > 0 { 0x835411 } else { MUTED },
                                )),
                        ),
                )
                .child(label("단계 보기  ›", 12., CPU).flex_shrink_0())
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(viewer) = &mut this.projects.log {
                        viewer.enter_stage(index, cx);
                        w.focus(&this.focus, cx);
                        cx.notify();
                    }
                })),
        )
    }

    fn filters(&self, cx: &Context<Dashboard>) -> Div {
        let mut bar = row().gap(px(4.)).flex_wrap();
        for (i, (scope, title)) in [
            (None, "전체"),
            (Some(Marker::Error), "오류 후보"),
            (Some(Marker::Warning), "경고"),
            (Some(Marker::Step), "작업 단계"),
        ]
        .into_iter()
        .enumerate()
        {
            if self.stage.is_some() && scope == Some(Marker::Step) {
                continue;
            }
            let count = self.lines[self.range()]
                .iter()
                .filter(|l| scope.is_none_or(|s| s == l.kind))
                .count();
            bar = bar.child(
                button(
                    ("build-scope", i),
                    title,
                    self.scope == scope && self.repeats.is_none(),
                )
                .child(label(count.to_string(), 11., MUTED))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(v) = &mut this.projects.log {
                        v.scope = scope;
                        v.repeats = None;
                        v.apply(&v.search.read(cx).text);
                        cx.notify();
                    }
                })),
            );
        }
        bar = bar.child(
            button("build-repeats", "반복 진단", self.repeats.is_some()).on_click(cx.listener(
                |this, _, _, cx| {
                    if let Some(v) = &mut this.projects.log {
                        v.scope = None;
                        v.repeats = Some(Repeated::default());
                        v.apply(&v.search.read(cx).text);
                        cx.notify();
                    }
                },
            )),
        );
        if let Some(repeated) = &self.repeats {
            let groups = &repeated.groups;
            let n = groups.iter().map(Vec::len).sum::<usize>();
            return bar
                .child(label(format!("{}종  ·  총 {n}회", groups.len()), 12., MUTED).ml_auto());
        }
        if self.scope == Some(Marker::Step) {
            if !self.search.read(cx).text.trim().is_empty() {
                bar = bar.child(
                    label(format!("검색 결과 {}개", self.results.len()), 12., MUTED).ml_auto(),
                );
            }
            return bar;
        }
        if self.has_line_filter(cx) {
            bar = bar.child(label(format!("결과 {}줄", self.results.len()), 12., MUTED).ml_auto());
            if !self.results.is_empty() {
                bar = bar.child(label("·  줄 선택 시 문맥 보기", 12., MUTED))
            }
        }
        bar
    }

    pub(super) fn view(&self, state: &State, w: &Window, cx: &Context<Dashboard>) -> Div {
        let (title, failed) = if let Some(history) = &self.history {
            (history.title(), history.status == "실패")
        } else {
            let title = if state.message.is_empty() {
                state.selected.clone().unwrap_or_default()
            } else {
                state.message.clone()
            };
            (title, state.message.ends_with("실패"))
        };
        let header = row()
            .gap(px(10.))
            .child(bold("빌드 및 실행 로그", 15.))
            .child(
                label(title, 12., if failed { ORANGE } else { MUTED })
                    .min_w_0()
                    .flex_1()
                    .truncate(),
            )
            .child(control("dismiss-log", "닫기", false).on_click(cx.listener(
                |this, _, w, cx| {
                    this.close_project_log(w, cx);
                },
            )));
        let mut panel = card().p(px(15.)).gap(px(10.)).child(header);
        if self.lines.is_empty() {
            return panel.when(state.error.is_empty(), |panel| {
                panel.child(label("이 작업에 표시할 로그가 없습니다.", 13., MUTED))
            });
        }
        if self.context.is_none()
            && let Some(stage) = &self.stage
        {
            let start = stage.range.start;
            panel = panel.child(
                row()
                    .gap(px(10.))
                    .child(
                        button("return-to-stages", "‹ 작업 단계", true)
                            .flex_shrink_0()
                            .on_click(cx.listener(|this, _, w, cx| {
                                if let Some(v) = &mut this.projects.log {
                                    v.leave_stage(cx);
                                    w.focus(&this.focus, cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        bold(self.lines[start].text.clone(), 13.)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(label(stage_numbers(&stage.range), 12., MUTED).flex_shrink_0()),
            );
        }
        if let Some((n, _)) = self.context {
            let hits = self.occurrences();
            panel = panel.child(
                row()
                    .gap(px(10.))
                    .child(
                        button(
                            "back-to-hits",
                            if self.repeats.is_some() {
                                "‹ 반복 진단"
                            } else {
                                "‹ 검색 결과"
                            },
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(v) = &mut this.projects.log {
                                v.back();
                                cx.notify();
                            }
                        })),
                    )
                    .child(label(format!("전체 로그  ·  {}번째 줄", n + 1), 12., INK))
                    .when(hits.len() > 1, |r| {
                        let position = hits.partition_point(|i| *i <= n);
                        r.child(
                            label(format!("{} / {}", position, hits.len()), 12., MUTED).ml_auto(),
                        )
                        .children(
                            [(false, "‹ 이전"), (true, "다음 ›")].into_iter().map(
                                |(forward, title)| {
                                    control(("log-navigation", forward as usize), title, false)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(v) = &mut this.projects.log {
                                                v.step(forward);
                                                cx.notify();
                                            }
                                        }))
                                },
                            ),
                        )
                    }),
            );
        } else {
            panel = panel
                .child(
                    row()
                        .gap(px(9.))
                        .child(
                            div()
                                .flex_1()
                                .max_w(px(330.))
                                .min_w(px(135.))
                                .child(self.search.clone()),
                        )
                        .child(label("⌘F", 11., MUTED))
                        .when(
                            self.scope.is_some()
                                || self.repeats.is_some()
                                || !self.search.read(cx).text.is_empty(),
                            |r| {
                                r.child(button("reset-log", "초기화", false).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.clear_log_query(cx);
                                    },
                                )))
                            },
                        )
                        .when(self.visible_count() > 1, |r| {
                            r.child(row().ml_auto().gap(px(4.)).children(
                                [(false, "맨 위"), (true, "맨 아래")].into_iter().map(
                                    |(end, title)| {
                                        button(("log-edge", end as usize), title, false).on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if let Some(v) = &mut this.projects.log {
                                                    if let Some(r) = &mut v.repeats {
                                                        r.cursor = if end {
                                                            r.groups.len().saturating_sub(1)
                                                        } else {
                                                            0
                                                        };
                                                    }
                                                    if end {
                                                        v.list.scroll_to_end()
                                                    } else {
                                                        v.list.scroll_to(ListOffset::default())
                                                    }
                                                    cx.notify();
                                                }
                                            }),
                                        )
                                    },
                                ),
                            ))
                        }),
                )
                .child(self.filters(cx));
        }
        let mut note_height = px(0.);
        if failed && let Some((note, height)) = self.diagnosis(cx) {
            panel = panel.child(note);
            note_height = height;
        }
        if self.visible_count() == 0 {
            return panel.child(
                label(
                    if self.repeats.is_some() {
                        "지금 범위에 두 번 이상 나온 동일한 오류 후보나 경고가 없습니다."
                    } else if self.scope == Some(Marker::Step)
                        && self.search.read(cx).text.trim().is_empty()
                    {
                        "이 로그에는 단계 표시가 없습니다. 전체 또는 오류 후보를 확인하세요."
                    } else {
                        "일치하는 줄이 없습니다. 검색어나 필터를 변경하세요."
                    },
                    13.,
                    MUTED,
                )
                .py(px(15.)),
            );
        }
        let height = (w.viewport_size().height
            - note_height
            - px(if w.viewport_size().width < px(970.) {
                360.
            } else {
                315.
            }))
        .max(px(150.))
            + if self.context.is_some() {
                px(42.)
            } else if self.stage.is_some() {
                -px(40.)
            } else {
                px(0.)
            };
        panel.child(
            div()
                .h(height)
                .w_full()
                .rounded(px(8.))
                .overflow_hidden()
                .bg(rgb(0xf8f9fc))
                .child(
                    gpui::list(
                        self.list.clone(),
                        cx.processor(|this, i, _, cx| {
                            this.projects
                                .log
                                .as_ref()
                                .map_or_else(div, |v| v.render_line(i, cx))
                                .into_any_element()
                        }),
                    )
                    .size_full(),
                ),
        )
    }
}

impl Dashboard {
    fn close_project_log(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.projects.log.take()
            && let Some(h) = v.history
        {
            self.projects.error.clear();
            self.projects.scroll.set_offset(h.offset);
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn clear_log_query(&mut self, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.projects.log {
            v.scope = None;
            v.repeats = None;
            v.search.update(cx, |f, cx| f.set(String::new(), cx));
        }
    }

    pub(super) fn project_log_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(v) = &mut self.projects.log else {
            return false;
        };
        let k = &e.keystroke;
        if k.modifiers.alt || k.modifiers.control || (k.modifiers.shift && k.key != "enter") {
            return false;
        }
        match (k.modifiers.platform, k.key.as_str()) {
            (true, "f") if !v.lines.is_empty() => {
                v.back();
                self.projects.scroll.set_offset(Default::default());
                w.focus(&v.search.read(cx).focus.clone(), cx);
            }
            (false, "up" | "down") if v.context.is_none() && v.repeats.is_some() => {
                let field = v.search.read(cx);
                if field.composing() || !(field.focus.is_focused(w) || self.focus.is_focused(w)) {
                    return false;
                }
                if let Some(r) = &mut v.repeats
                    && !r.groups.is_empty()
                {
                    r.cursor = if k.key == "up" {
                        r.cursor.saturating_sub(1)
                    } else {
                        (r.cursor + 1).min(r.groups.len() - 1)
                    };
                    v.list.scroll_to_reveal_item(r.cursor);
                }
            }
            (false, "enter") if !e.is_held => {
                if v.search.read(cx).composing() {
                    return true;
                }
                if v.context.is_some() {
                    v.step(!k.modifiers.shift);
                } else if let Some(r) = &v.repeats {
                    if let Some(group) = r.groups.get(r.cursor) {
                        v.reveal(if k.modifiers.shift {
                            group[group.len() - 1]
                        } else {
                            group[0]
                        });
                        w.focus(&self.focus, cx);
                    }
                } else if v.scope == Some(Marker::Step) && !v.results.is_empty() {
                    let index = if k.modifiers.shift {
                        v.results.len() - 1
                    } else {
                        0
                    };
                    v.enter_stage(v.results[index], cx);
                    w.focus(&self.focus, cx);
                } else if v.has_line_filter(cx) && !v.results.is_empty() {
                    v.reveal(if k.modifiers.shift {
                        v.results[v.results.len() - 1]
                    } else {
                        v.results[0]
                    });
                    w.focus(&self.focus, cx);
                } else {
                    return false;
                }
            }
            (false, "escape") => {
                let field = v.search.read(cx);
                if e.is_held || field.composing() {
                    return true;
                }
                if v.context.is_some() {
                    v.back();
                } else if !field.text.is_empty() || v.scope.is_some() || v.repeats.is_some() {
                    self.clear_log_query(cx);
                } else if v.stage.is_some() {
                    v.leave_stage(cx);
                    w.focus(&self.focus, cx);
                } else {
                    self.close_project_log(w, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_title_accepts_only_final_results_for_the_selected_event() {
        use serde_json::json;

        let target = "20260101000000-aaaaaaaa";
        let log = "[보호된 로그]\n빌드 출력 · 완료 · 실패";
        let check = |status: &str, result: &Response, expected: &str, shown: &str| {
            let link = HistoryLink {
                target: target.into(),
                action: "web  ·  자동 배포".into(),
                status: status.into(),
                time: "09:00 KST".into(),
                offset: Default::default(),
            }
            .with_result(result);
            assert_eq!(result.log, log);
            assert_eq!(link.status, expected);
            assert_eq!(
                link.title(),
                format!("web  ·  자동 배포 {shown}  ·  09:00 KST")
            );
        };
        for (event, expected) in [
            (json!({"id":target,"status":"성공"}), Some("성공")),
            (json!({"id":target,"status":"실패"}), Some("실패")),
            (
                json!({"id":"20260101000000-aaaaaaab","status":"실패"}),
                None,
            ),
            (json!({"id":target,"status":"완료"}), None),
            (json!({"id":target,"status":"진행 중"}), None),
            (json!({"id":target,"status":false}), None),
            (json!({"status":"실패"}), None),
            (json!([]), None),
        ] {
            let result: Response =
                serde_json::from_value(json!({"log":log,"log_event":event})).unwrap();
            check(
                "진행 중",
                &result,
                expected.unwrap_or("진행 중"),
                expected.unwrap_or("목록 조회 시 진행 중"),
            );
        }
        let legacy: Response = serde_json::from_value(json!({"log":log})).unwrap();
        check("진행 중", &legacy, "진행 중", "목록 조회 시 진행 중");
        check("실패", &legacy, "실패", "실패");
        check("성공", &legacy, "성공", "성공");
    }

    #[test]
    fn marked_spans_follow_the_filtered_text_without_rewriting_it() {
        let text = "오류: Build 빌드 [가림] bUiLd";
        let parts = match_spans(text, "  build ")
            .into_iter()
            .map(|r| &text[r])
            .collect::<Vec<_>>();
        assert_eq!(parts, ["Build", "bUiLd"]);
        assert_eq!(Line::select(&Line::read(text), None, " build "), [0]);
        assert!(match_spans(text, " \t ").is_empty());
        assert!(match_spans(text, "숨겨진 값").is_empty());
        assert_eq!(&text[match_spans(text, "빌드")[0].clone()], "빌드");
    }

    #[test]
    fn folded_search_uses_original_byte_boundaries_even_inside_expansions() {
        let text = "İ: K ↔ 이미지 ΟΣ";
        for (query, shown) in [
            ("i", "İ"),
            ("\u{307}", "İ"),
            ("i\u{307}: k", "İ: K"),
            ("K", "K"),
            ("이미지", "이미지"),
            ("ος", "ΟΣ"),
        ] {
            let spans = match_spans(text, query);
            assert_eq!(spans.len(), 1);
            assert_eq!(&text[spans[0].clone()], shown);
        }
    }

    #[test]
    fn adjacent_hits_share_a_single_highlight_in_large_logs() {
        let hits = match_spans(&"Aa".repeat(16_000), "a");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0], 0..32_000);
        assert_eq!(match_spans("aa bb aa", "a"), [0..2, 6..8]);
    }

    #[test]
    fn classifies_build_diagnostics_without_changing_the_output() {
        for text in [
            "#6 ERROR: exit 1",
            "[WARN] task failed",
            "thread 'a' panicked: panic",
            "이미지 빌드 실패",
            "재배포 시간 초과",
            "오류가 발생했습니다.",
        ] {
            assert_eq!(classify(text), Marker::Error, "{text}");
        }
        for text in [
            "[보호된 로그]",
            "0 errors, 0 warnings",
            "오류 없음 · 경고 0건",
            "실패 0개",
            "no failures",
            "no errors",
            "errorless",
        ] {
            assert_eq!(classify(text), Marker::Text, "{text}");
        }
        assert_eq!(classify("› 컨테이너 교체 및 상태 확인"), Marker::Step);
        assert_eq!(classify("npm WARN deprecated"), Marker::Warning);
        assert_eq!(classify("경고 · 이전 버전"), Marker::Warning);
    }

    #[test]
    fn keeps_line_numbers_and_redaction_with_intersecting_filters() {
        let lines = Line::read(
            "› 빌드\r\n\r\n[보호된 로그]\r\n[web] ERROR DB\n[api] ERROR db\n[api] WARN db\n",
        );
        assert_eq!(lines.len(), 6);
        assert_eq!(Line::select(&lines, Some(Marker::Error), " Api "), vec![4]);
        assert_eq!(Line::select(&lines, None, "dB"), vec![3, 4, 5]);
        assert_eq!(Line::select(&lines, Some(Marker::Step), "빌드"), vec![0]);
        assert_eq!(Line::select(&lines, None, "보호된"), vec![2]);
        assert_eq!(lines[2].text.as_ref(), "[보호된 로그]");
        assert_eq!(lines[4].text.as_ref(), "[api] ERROR db");
        assert!(Line::select(&lines, Some(Marker::Warning), "web").is_empty());
    }

    #[test]
    fn step_identity_is_the_source_line_even_when_two_titles_match() {
        let lines = Line::read(
            "초기 ERROR\n› 빌드\nERROR api\n› 빌드\nwarning api\n[보호된 로그]\nERROR db\n",
        );
        assert_eq!(stage_range(&lines, 0), None);
        assert_eq!(stage_range(&lines, 1), Some(1..3));
        assert_eq!(stage_range(&lines, 2), None);
        let second = stage_range(&lines, 3).unwrap();
        assert_eq!(stage_numbers(&second), "4–7줄");
        assert_eq!(
            Line::select_range(&lines, second.clone(), Some(Marker::Error), ""),
            [6]
        );
        assert!(Line::select_range(&lines, second.clone(), Some(Marker::Error), "api").is_empty());
        assert_eq!(
            Line::select_range(&lines, second.clone(), Some(Marker::Warning), "API"),
            [4]
        );
        assert_eq!(Line::select_range(&lines, second, None, "보호된"), [5]);
        assert_eq!(Line::select(&lines, Some(Marker::Error), ""), [0, 2, 6]);
    }

    #[test]
    fn adjacent_and_final_stage_titles_do_not_claim_neighboring_lines() {
        let lines = Line::read("› 내려받기\r\n  › 설치\r\n› 복구\r\n");
        for n in 0..3 {
            let region = stage_range(&lines, n).unwrap();
            assert_eq!(region, n..n + 1);
            assert_eq!(stage_numbers(&region), format!("{}번째 줄", n + 1));
        }
        assert_eq!(stage_range(&lines, 3), None);
        assert_eq!(stage_range(&[], 0), None);
        assert_eq!(stage_range(&Line::read("build › setup\n"), 0), None);
    }

    #[test]
    fn empty_and_large_logs_keep_the_first_and_last_line_addressable() {
        assert!(Line::select(&Line::read(""), None, "").is_empty());
        let lines = Line::read(&("a\n".repeat(15000) + "ERROR 마지막 줄"));
        assert_eq!(Line::select(&lines, Some(Marker::Error), ""), vec![15000]);
        assert_eq!(Line::select(&lines, None, "a").first(), Some(&0));
    }

    #[test]
    fn groups_only_repeated_diagnostics_by_frequency_then_first_line() {
        let lines = Line::read(
            " warning: retry 1\n[보호된 로그]\n  error: 없음 A\n\
             warning: retry 1  \nwarning: retry  1\nwarning: retry 2\n\
             Warning: retry 1\n[보호된 로그]\n실패: 대기\n› 오류\n\
             error: 없음 A\n실패: 대기\n› 오류\n실패: 대기\n0 errors\n0 errors",
        );
        let hits = Line::select(&lines, None, "");
        assert_eq!(
            repeated_diagnostics(&lines, &hits),
            vec![vec![8, 11, 13], vec![0, 3], vec![2, 10]]
        );
        assert_eq!(lines[0].text.as_ref(), " warning: retry 1");
        assert_eq!(lines[3].text.as_ref(), "warning: retry 1  ");
        assert!(repeated_diagnostics(&[], &[]).is_empty());
    }

    #[test]
    fn recurrence_counts_only_matches_in_the_active_stage() {
        let lines = Line::read(
            "› A\nerror: one\nerror: two\nwarning\nerror: one\nwarning\n› B\nerror: two\nerror: one",
        );
        let first = stage_range(&lines, 0).unwrap();
        let hits = Line::select_range(&lines, first, None, "ERROR");
        assert_eq!(repeated_diagnostics(&lines, &hits), vec![vec![1, 4]]);
        let second = stage_range(&lines, 6).unwrap();
        let hits = Line::select_range(&lines, second, None, "");
        assert!(repeated_diagnostics(&lines, &hits).is_empty());
        let hits = Line::select(&lines, None, "");
        assert_eq!(
            repeated_diagnostics(&lines, &hits),
            vec![vec![1, 4, 8], vec![2, 7], vec![3, 5]]
        );
    }
}
