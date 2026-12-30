//! 검색 입력은 PTY로 전송하지 않고 현재 패널의 스크롤 기록만 탐색한다.
use super::super::console::ToolLabel;
use super::*;
use kerminal_terminal::{
    RenderSnapshot, TerminalEngineError, TerminalSearchRequest, TerminalSearchResult,
    snapshot::TerminalSearchMatch,
};

#[derive(Clone, Copy, Default)]
struct Options {
    case_sensitive: bool,
    regex: bool,
}

impl Options {
    fn search(
        &self,
        engine: &TerminalEngine,
        query: &str,
    ) -> Result<TerminalSearchResult, &'static str> {
        let request = TerminalSearchRequest {
            query: query.to_owned(),
            case_sensitive: self.case_sensitive,
            regex: self.regex,
            backwards: false,
            max_matches: 10000,
        };
        // 정규식은 엔진이 격자를 순회하는 중에도 중단할 수 있다. 중간 결과는 표시하지 않는다.
        let started = Instant::now();
        engine
            .search_cancellable(&request, || {
                self.regex && started.elapsed() > Duration::from_millis(120)
            })
            .map_err(|error| match error {
                TerminalEngineError::InvalidSearch(_) if self.regex => "식 오류",
                TerminalEngineError::SearchCancelled => "시간 초과",
                _ => "검색 실패",
            })
    }
}

#[derive(Clone, Copy)]
enum Toggle {
    Case,
    Regex,
}

#[derive(Clone, Copy, PartialEq)]
enum LogMark {
    Error,
    Warning,
}

impl LogMark {
    fn pattern(self) -> &'static str {
        // 메시지의 수준을 추측하지 않는다. 영어는 error_rate 같은 키 안의 부분 일치를 제외한다.
        match self {
            Self::Error => {
                r"\b(?:err|errors?|fatal|panic|crit|critical|fail|failed|failure|exception)\b|오류|실패"
            }
            Self::Warning => r"\b(?:warn|warnings?)\b|경고",
        }
    }
}

// 본문 복사본을 보관하지 않고 사용자가 마지막으로 찾은 셀 위치만 그린다.
struct LogMap {
    epoch: u64,
    origin: u64,
    hits: std::sync::Arc<[TerminalSearchMatch]>,
}

impl LogMap {
    fn positions(
        &self,
        frame: &RenderSnapshot,
        new_output: bool,
    ) -> impl Iterator<Item = (usize, Range<TerminalPoint>)> {
        let delta = frame
            .scroll_origin
            .checked_sub(self.origin)
            .and_then(|n| i64::try_from(n).ok());
        self.hits.iter().enumerate().filter_map(move |(i, hit)| {
            let mut range = hit.range.clone();
            // 수신 후에는 덮어쓸 수 없는 당시 스크롤 기록만 따라간다. 재배치된 열은 추측하지 않는다.
            if self.epoch != frame.grid_epoch || new_output && range.end.line >= 0 {
                return None;
            }
            range.start.line = range.start.line.checked_sub(delta?)?;
            range.end.line = range.end.line.checked_sub(delta?)?;
            (range.start.line >= -(frame.history_size as i64)).then_some((i, range))
        })
    }
}

fn nearest_match(result: &TerminalSearchResult, line: i64) -> Option<usize> {
    result
        .matches
        .iter()
        .enumerate()
        .min_by_key(|(_, hit)| hit.range.start.line.abs_diff(line))
        .map(|(i, _)| i)
}

pub(super) struct Find {
    map: Option<LogMap>,
    mark: Option<LogMark>,
    pub field: Entity<Input>,
    query: String,
    index: Option<usize>,
    count: String,
    new_output: bool,
    truncated: bool,
    options: Options,
    error: Option<&'static str>,
}

// 로그가 밀려나면 같은 순번에 다른 결과가 들어온다. 단축키를 누른 순간의
// 강조 위치는 터미널이 출력과 함께 옮겨 둔 좌표이므로 같은 줄의 여러 결과도 구별한다.
fn adjacent_log_match(
    result: &TerminalSearchResult,
    selected: Option<TerminalPoint>,
    previous: bool,
) -> usize {
    let hits = &result.matches;
    let last = hits.len() - 1;
    let Some(start) = selected else {
        return if previous { last } else { 0 };
    };
    let position = (start.line, start.column);
    let next = hits.partition_point(|hit| {
        let point = hit.range.start;
        let key = (point.line, point.column);
        if previous {
            key < position
        } else {
            key <= position
        }
    });
    if previous {
        next.checked_sub(1).unwrap_or(last)
    } else {
        next % hits.len()
    }
}

impl Find {
    pub(super) fn log_positions(
        &self,
        frame: &RenderSnapshot,
    ) -> impl Iterator<Item = (bool, Range<TerminalPoint>)> {
        self.map
            .iter()
            .flat_map(move |map| map.positions(frame, self.new_output))
            .map(|(i, range)| (self.index == Some(i), range))
    }

    pub(super) fn received_log_output(&mut self) {
        // 수신 중에는 다시 검색하지 않는다. 0/0도 다음에 다시 확인할 수 있는 결과다.
        self.new_output = !self.count.is_empty();
    }

    pub(super) fn reset_results(&mut self) {
        self.query.clear();
        self.clear_matches();
    }

    // 재개할 때는 입력 관찰자가 같은 문구를 다시 검색해 과거 위치로 이동하지 않도록 쿼리를 남긴다.
    pub(super) fn clear_matches(&mut self) {
        self.new_output = false;
        self.truncated = false;
        self.map = None;
        self.index = None;
        self.count.clear();
        self.error = None;
    }
}

impl Pane {
    pub fn input_focus(&self, cx: &App) -> FocusHandle {
        self.find.as_ref().map_or_else(
            || self.focus.clone(),
            |find| find.field.read(cx).focus.clone(),
        )
    }

    pub(super) fn open_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.find
            && find.mark.take().is_some()
        {
            find.options = Options::default();
            find.reset_results();
            self.clear_selection();
        }
        if self.find.is_none() {
            let field = Input::new(cx, "터미널 검색", "", true);
            cx.observe(&field, |this, field, cx| {
                if !field.read(cx).composing()
                    && this
                        .find
                        .as_ref()
                        .is_some_and(|f| f.mark.is_none() && f.query != field.read(cx).text)
                {
                    this.find_match(false, cx);
                }
            })
            .detach();
            self.find = Some(Find {
                map: None,
                mark: None,
                field,
                query: String::new(),
                index: None,
                count: String::new(),
                new_output: false,
                truncated: false,
                options: Options::default(),
                error: None,
            });
        }
        w.focus(&self.input_focus(cx), cx);
        cx.notify();
    }

    pub(super) fn next_log_mark(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mark = match &self.find {
            None => LogMark::Error,
            Some(find) => match find.mark {
                Some(LogMark::Error) => LogMark::Warning,
                Some(LogMark::Warning) => LogMark::Error,
                None => return, // 작성 중인 일반 검색어를 바꾸지 않는다.
            },
        };
        self.show_log_mark(mark, w, cx);
    }

    fn show_log_mark(&mut self, mark: LogMark, w: &mut Window, cx: &mut Context<Self>) {
        if !self.target.read_only() {
            return;
        }
        if self.find.is_none() {
            self.open_find(w, cx);
        }
        let Some(find) = &mut self.find else { return };
        find.mark = Some(mark);
        find.options = Options {
            regex: true,
            case_sensitive: false,
        };
        find.reset_results();
        w.focus(&find.field.read(cx).focus.clone(), cx);
        self.find_match(false, cx);
    }

    pub(in super::super) fn search_log_text(
        &mut self,
        query: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.target.read_only() {
            return;
        }
        self.open_find(w, cx);
        if let Some(find) = &mut self.find {
            // 한쪽에만 켜져 있던 정규식이나 대소문자 구분이 비교 결과에 영향을 주지 않게 한다.
            find.options = Options::default();
            find.reset_results();
            find.field
                .update(cx, |field, cx| field.set(query.to_owned(), cx));
            self.find_match(false, cx);
        }
    }

    pub(super) fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.clear_selection();
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn toggle_find(&mut self, option: Toggle, w: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        if find.field.read(cx).composing() {
            return;
        }
        match option {
            Toggle::Case => find.options.case_sensitive = !find.options.case_sensitive,
            Toggle::Regex => find.options.regex = !find.options.regex,
        }
        find.reset_results();
        w.focus(&find.field.read(cx).focus.clone(), cx);
        self.find_match(false, cx);
    }

    pub(super) fn latest_log_match(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        if !self.target.read_only() || find.field.read(cx).composing() {
            return;
        }
        find.index = None;
        w.focus(&find.field.read(cx).focus.clone(), cx);
        self.find_match(false, cx);
    }

    pub(super) fn locate_log_match(&mut self, line: i64, cx: &mut Context<Self>) -> bool {
        if !self.target.read_only()
            || !self
                .find
                .as_ref()
                .is_some_and(|find| !find.query.is_empty() && !find.field.read(cx).composing())
        {
            return false;
        }
        self.find_on_grid(false, Some(line), cx);
        true
    }

    pub(super) fn find_match(&mut self, previous: bool, cx: &mut Context<Self>) {
        self.find_on_grid(previous, None, cx);
    }

    fn find_on_grid(&mut self, previous: bool, line: Option<i64>, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        if find.field.read(cx).composing() {
            return;
        }
        let query = match find.mark {
            Some(mark) => mark.pattern().to_owned(),
            None => find.field.read(cx).text.clone(),
        };
        find.map = None;
        find.new_output = false;
        find.truncated = false;
        let current = find.index.take().filter(|_| query == find.query);
        find.error = None;
        find.query = query;
        self.selection = None;
        self.anchor = None;
        let engine = self.engine.get_mut();
        let frame = self
            .target
            .read_only()
            .then(|| engine.render_snapshot(RenderSnapshotRequest::default()));
        engine.set_selection(None);
        cx.notify();
        if find.query.is_empty() {
            find.count.clear();
            return;
        }
        // 출력이나 창 크기가 바뀌면 줄 좌표도 달라지므로 이동할 때 현재 격자에서 다시 찾는다.
        let result = match find.options.search(engine, &find.query) {
            Ok(result) => result,
            Err(error) => {
                find.error = Some(error);
                find.count.clear();
                return;
            }
        };
        let total = result.matches.len();
        if total == 0 {
            find.count = "0/0".into();
            return;
        }
        let closest = line.and_then(|line| nearest_match(&result, line));
        let index = match (closest, current, frame.as_ref()) {
            (Some(i), _, _) => i,
            (_, None, _) => total - 1,
            (_, Some(_), Some(frame)) => {
                adjacent_log_match(&result, frame.selection.map(|s| s.start), previous)
            }
            (_, Some(index), _) if previous => (index + total - 1) % total,
            (_, Some(index), _) => (index + 1) % total,
        };
        find.index = Some(index);
        find.truncated = result.truncated;
        find.count = format!(
            "{}/{}{}",
            index + 1,
            total,
            if result.truncated { "+" } else { "" }
        );
        let range = result.matches[index].range.clone();
        find.map = frame.map(|frame| LogMap {
            epoch: frame.grid_epoch,
            origin: frame.scroll_origin,
            hits: result.matches,
        });
        let offset = (i64::from(engine.size().rows()) / 2 - range.start.line).max(0) as usize;
        engine.scroll_to_offset(offset);
        let mut end = range.end;
        end.column = end.column.saturating_sub(1);
        engine.set_selection(Some(TerminalSelection {
            start: range.start,
            end,
            kind: TerminalSelectionKind::Character,
        }));
    }

    fn log_pause_control(&self, colors: &'static Palette, cx: &Context<Self>) -> Stateful<Div> {
        let compact = self.find.is_some();
        let live = self.live_log();
        let limit = LOG_PAUSE_LIMIT / 1024;
        let stop = "표시 정지";
        let (title, detail, hint) = if let Some(bytes) = &self.log_pause.pending {
            let n = bytes.len();
            let detail = match (compact, n < 1024) {
                (true, true) => format!("{n} B"),
                (true, false) => format!("{} KiB", n / 1024),
                (false, true) => format!("{n} B / {limit} KiB"),
                (false, false) => format!("{} / {limit} KiB", n / 1024),
            };
            (
                "재개",
                detail,
                format!("로그 표시 재개 · {n} B 보류 중 · {limit} KiB에서 자동 재개"),
            )
        } else if let Some(reason) = self.log_pause.auto_resume_reason {
            let hint = format!("{reason} · 자동 재개 · {}", self.status);
            if live {
                let detail = if compact {
                    "자동 재개"
                } else {
                    "한도 · 자동 재개"
                };
                (
                    stop,
                    detail.to_owned(),
                    format!("로그 표시 정지 · {limit} KiB {hint}"),
                )
            } else {
                ("자동 재개", self.status.to_owned(), hint)
            }
        } else {
            (
                stop,
                self.status.to_owned(),
                format!("로그 표시 정지 · 수신은 계속되며 {limit} KiB 또는 수신 종료 시 자동 재개"),
            )
        };
        let paused = self.log_pause.pending.is_some();
        let hint: SharedString = hint.into();
        col()
            .id(if paused { "resume-log" } else { "pause-log" })
            .aria_label(hint.clone())
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone())).into())
            .w(px(if compact { 54. } else { 80. }))
            .h(px(30.))
            .justify_center()
            .items_center()
            .rounded(px(5.))
            .flex_shrink_0()
            .when(live, |v| {
                v.role(gpui::Role::Button)
                    .cursor_pointer()
                    .bg(rgb(if paused { colors.tint } else { colors.button }))
                    .hover(move |r| r.bg(rgb(colors.hover)))
                    .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                    .on_click(cx.listener(move |p, _, w, cx| p.set_log_paused(!paused, w, cx)))
            })
            .child(label(title, 11., colors.accent).line_height(px(14.)))
            .child(
                label(
                    detail,
                    10.,
                    if paused || self.log_pause.auto_resume_reason.is_some() {
                        colors.warning
                    } else {
                        colors.muted
                    },
                )
                .line_height(px(12.))
                .max_w_full()
                .truncate(),
            )
    }

    pub(super) fn status_bar(&self, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let log_control = self.live_log() || self.log_pause.auto_resume_reason.is_some();
        let bar = row()
            .h(px(35.))
            .px(px(8.))
            .gap(px(6.))
            .when(self.target.read_only(), |v| v.px(px(5.)).gap(px(3.)))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(colors.rule))
            .when(log_control, |r| {
                r.gap(px(2.)).child(self.log_pause_control(colors, cx))
            });
        let control = |id: &'static str, title: &'static str| {
            row()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(title)
                .cursor_pointer()
                .rounded(px(5.))
                .px(px(if self.target.read_only() { 5. } else { 6. }))
                .when(log_control, |r| r.px(px(3.)))
                .h(px(24.))
                .flex_shrink_0()
                .hover(|s| s.bg(rgb(colors.hover)))
                .child(label(title, 12., colors.muted))
        };
        if let Some(find) = &self.find {
            let action =
                |id: &'static str, title: &'static str, hint: &'static str, active: bool| {
                    row()
                        .id(id)
                        .role(gpui::Role::Button)
                        .aria_label(hint)
                        .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.into())).into())
                        .cursor_pointer()
                        .rounded(px(5.))
                        .size(px(24.))
                        .justify_center()
                        .flex_shrink_0()
                        .when(active, |r| {
                            r.bg(rgb(colors.tint))
                                .border_1()
                                .border_color(rgb(colors.accent))
                        })
                        .hover(|r| r.bg(rgb(colors.hover)))
                        .child(label(
                            title,
                            12.,
                            if active { colors.accent } else { colors.muted },
                        ))
                };
            let bar = bar.gap(px(2.)).px(px(5.));
            let hits = if self.target.read_only() && !find.count.is_empty() {
                let hint = if find.truncated {
                    "1만 개 한도 · 마지막 결과 ⌥Enter · 구간 이동 ⌥ + 스크롤 막대 클릭"
                } else if find.new_output {
                    "새 출력 · 최신 일치 ⌥Enter · 구간 이동 ⌥ + 스크롤 막대 클릭"
                } else {
                    "최신 일치 ⌥Enter · 가까운 결과로 ⌥ + 스크롤 막대 클릭"
                };
                let (icon, color) = if find.truncated && !find.new_output {
                    ("↓", colors.warning)
                } else if find.new_output {
                    ("↻", colors.accent)
                } else {
                    ("↓", colors.muted)
                };
                let hint: SharedString = format!("{} · {hint}", find.count).into();
                row()
                    .id("latest-log-match")
                    .role(gpui::Role::Button)
                    .aria_label(hint.clone())
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone())).into())
                    .cursor_pointer()
                    .rounded(px(5.))
                    .h(px(24.))
                    .px(px(4.))
                    .gap(px(3.))
                    .flex_shrink_0()
                    .when(log_control, |r| r.flex_initial().min_w_0())
                    .when(find.new_output, |v| v.bg(rgb(colors.tint)))
                    .hover(|v| v.bg(rgb(colors.hover)))
                    .child(label(icon, 13., color))
                    .child(label(find.count.clone(), 11., color).truncate().min_w_0())
                    .on_click(cx.listener(|p, _, w, cx| p.latest_log_match(w, cx)))
                    .into_any_element()
            } else {
                label(
                    find.error.unwrap_or(&find.count).to_owned(),
                    11.,
                    if find.error.is_some() {
                        colors.warning
                    } else {
                        colors.muted
                    },
                )
                .px(px(3.))
                .flex_shrink_0()
                .into_any_element()
            };
            let bar = if let Some(selected) = find.mark {
                // 기존 검색 포커스를 재사용해 확대·분할 전환과 Esc의 순서를 그대로 유지한다.
                let tab = |id, title, hint, mark| {
                    control(id, title)
                        .aria_label(hint)
                        .tooltip(move |_, cx| {
                            cx.new(|_| ToolLabel(SharedString::from(hint))).into()
                        })
                        .when(mark == selected, |v| {
                            v.bg(rgb(colors.tint))
                                .border_1()
                                .border_color(rgb(colors.accent))
                        })
                        .on_click(cx.listener(move |p, _, w, cx| p.show_log_mark(mark, w, cx)))
                };
                bar.track_focus(&find.field.read(cx).focus)
                    .child(tab(
                        "log-errors",
                        "오류",
                        "오류·실패 표기 찾기",
                        LogMark::Error,
                    ))
                    .child(tab(
                        "log-warnings",
                        "경고",
                        "경고 표기 찾기",
                        LogMark::Warning,
                    ))
                    .child(hits)
                    .child(div().flex_1().min_w_0())
                    .child(
                        control("log-text", "⌘F")
                            .aria_label("문구 검색으로 전환")
                            .on_click(cx.listener(|p, _, w, cx| p.open_find(w, cx))),
                    )
            } else {
                bar.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(log_control, |r| r.min_w(px(60.)))
                        .px(px(7.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(colors.rule))
                        .bg(rgb(colors.surface))
                        .child(find.field.clone()),
                )
                .child(hits)
                .child(
                    action(
                        "find-case",
                        "Aa",
                        "대소문자 구분",
                        find.options.case_sensitive,
                    )
                    .on_click(cx.listener(|p, _, w, cx| p.toggle_find(Toggle::Case, w, cx))),
                )
                .child(
                    action("find-regex", ".*", "정규식 검색", find.options.regex)
                        .on_click(cx.listener(|p, _, w, cx| p.toggle_find(Toggle::Regex, w, cx))),
                )
            };
            return bar
                .child(
                    action("find-prev", "↑", "이전 결과  ⇧Enter", false)
                        .on_click(cx.listener(|p, _, _, cx| p.find_match(true, cx))),
                )
                .child(
                    action("find-next", "↓", "다음 결과  Enter", false)
                        .on_click(cx.listener(|p, _, _, cx| p.find_match(false, cx))),
                )
                .child(
                    action("find-close", "×", "검색 닫기  Esc", false)
                        .on_click(cx.listener(|p, _, w, cx| p.close_find(w, cx))),
                );
        }
        let bar = if log_control {
            bar.child(div().flex_1().min_w_0())
        } else {
            let status: SharedString = match self.retry {
                Some(Retry::Waiting(delay)) => format!("SSH 연결 끊김 · {delay}초 후 자동 재연결"),
                Some(Retry::Connecting) => "SSH 재연결 중…".into(),
                None => self.warning.unwrap_or(self.status).to_owned(),
            }
            .into();
            bar.child(dot(if self.retry.is_some() {
                colors.warning
            } else if self.ready {
                colors.success
            } else {
                colors.muted
            }))
            .child(
                label(status.clone(), 11., colors.muted)
                    .id("panel-status")
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(status.clone())).into())
                    .truncate()
                    .min_w_0()
                    .flex_1(),
            )
        };
        bar.when(self.target.read_only(), |bar| {
            bar.child(
                control("log-marks", "오류 찾기")
                    .aria_label("오류·경고 표기 찾기 ⇧⌘E")
                    .tooltip(|_, cx| {
                        cx.new(|_| ToolLabel("오류·경고 표기 찾기  ⇧⌘E".into()))
                            .into()
                    })
                    .on_click(cx.listener(|p, _, w, cx| p.next_log_mark(w, cx))),
            )
            .child(
                control("log-oldest", "↑ 처음")
                    .aria_label("남아 있는 가장 오래된 로그로 이동 ⌘↑")
                    .on_click(cx.listener(|p, _, w, cx| p.move_log(LogMove::Oldest, w, cx))),
            )
            .child(
                control("log-latest", "최신 ↓")
                    .aria_label("최근 로그로 이동 ⌘↓")
                    .bg(rgb(colors.tint))
                    .on_click(cx.listener(|p, _, w, cx| p.move_log(LogMove::Latest, w, cx))),
            )
        })
        .child(control("find", "검색 ⌘F").on_click(cx.listener(|p, _, w, cx| p.open_find(w, cx))))
        .when(!self.target.read_only(), |bar| {
            bar.child(
                control("smaller", "−").on_click(cx.listener(|p, _, w, cx| p.zoom(-1, w, cx))),
            )
            .child(
                label(format!("{} pt", self.font_size), 11., colors.muted)
                    .id("reset-size")
                    .cursor_pointer()
                    .on_click(cx.listener(|p, _, w, cx| p.zoom(0, w, cx))),
            )
            .child(control("larger", "+").on_click(cx.listener(|p, _, w, cx| p.zoom(1, w, cx))))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_search_and_pattern_modes_are_independent() {
        let mut engine = new_engine(true);
        engine.process_output(b"Error 503\r\nERROR 504\r\nWARN\r\nerror.503\r\n");
        let count = |options: Options, query| options.search(&engine, query).unwrap().matches.len();
        let mut options = Options::default();
        assert_eq!(count(options, "error.503"), 1);
        assert_eq!(count(options, "ERROR|WARN"), 0);
        options.case_sensitive = true;
        assert_eq!(count(options, "ERROR"), 1);
        options.regex = true;
        assert_eq!(count(options, "ERROR|WARN"), 2);
        options.case_sensitive = false;
        assert_eq!(count(options, "ERROR|WARN"), 4);
        assert_eq!(count(options, r"error.50\d"), 3);
    }

    #[test]
    fn log_markers_count_occurrences_without_matching_parts_of_english_keys() {
        let mut engine = new_engine(true);
        engine.process_output(
            concat!(
                "[ERROR] err: failure CRIT FaTaL failed\r\n",
                "error_rate warning_code terror warned exceptions\r\n",
                "{\"level\":\"warning\",\"note\":\"ok\"}\r\n",
                "오류가 발생했습니다. 연결 실패\r\n",
                "WARN 경고 warnings\r\n"
            )
            .as_bytes(),
        );
        let options = Options {
            regex: true,
            case_sensitive: false,
        };
        let errors = options.search(&engine, LogMark::Error.pattern()).unwrap();
        assert_eq!(errors.matches.len(), 8);
        assert_eq!(
            options
                .search(&engine, LogMark::Warning.pattern())
                .unwrap()
                .matches
                .len(),
            4
        );
    }

    #[test]
    fn markers_follow_new_log_output_without_changing_literal_find() {
        let mut engine = new_engine(true);
        let options = Options {
            regex: true,
            ..Default::default()
        };
        let pattern = LogMark::Error.pattern();
        assert!(options.search(&engine, pattern).unwrap().matches.is_empty());
        engine.process_output(b"info\r\n[panic] exception\r\n");
        assert_eq!(options.search(&engine, pattern).unwrap().matches.len(), 2);
        assert!(
            Options::default()
                .search(&engine, pattern)
                .unwrap()
                .matches
                .is_empty()
        );
    }

    #[test]
    fn identical_literal_queries_respect_each_log_buffers_own_matches() {
        let mut api = new_engine(true);
        let mut worker = new_engine(true);
        api.process_output("GET [주문.42] 접수\r\nGET [주문X42] 접수\r\n".as_bytes());
        worker.process_output("[주문.42] 처리\r\n[주문.42] 완료\r\n".as_bytes());
        let hits = |query: &str| {
            [&api, &worker].map(|log| Options::default().search(log, query).unwrap().matches.len())
        };
        assert_eq!(hits("[주문.42]"), [1, 2]);
        assert_eq!(hits("get"), [2, 0]);
        assert_eq!(hits("예외"), [0, 0]);
    }

    #[test]
    fn log_navigation_stays_with_a_match_as_earlier_hits_expire() {
        let mut engine = new_engine(true);
        engine.process_output("ERROR\r\n".repeat(800).as_bytes());
        let before = Options::default().search(&engine, "ERROR").unwrap();
        let index = before.matches.len() - 15;
        let start = before.matches[index].range.start;
        engine.set_selection(Some(TerminalSelection {
            start,
            end: TerminalPoint { column: 4, ..start },
            kind: TerminalSelectionKind::Character,
        }));
        engine.process_output("ERROR\r\n".repeat(30).as_bytes());
        let selected = engine
            .render_snapshot(Default::default())
            .selection
            .map(|s| s.start);
        let after = Options::default().search(&engine, "ERROR").unwrap();
        assert_eq!(before.matches.len(), after.matches.len());
        assert_eq!(adjacent_log_match(&after, selected, true), index - 31);
        assert_eq!(adjacent_log_match(&after, selected, false), index - 29);

        engine.process_output("ERROR\r\n".repeat(800).as_bytes());
        let expired = engine
            .render_snapshot(Default::default())
            .selection
            .map(|s| s.start);
        assert!(expired.is_none());
        let latest = Options::default().search(&engine, "ERROR").unwrap();
        assert_eq!(
            adjacent_log_match(&latest, expired, true),
            latest.matches.len() - 1
        );
        assert_eq!(adjacent_log_match(&latest, expired, false), 0);
    }

    #[test]
    fn log_navigation_distinguishes_columns_and_wraps_in_both_directions() {
        let mut engine = new_engine(true);
        engine.process_output("오류 · 오류 · 오류\r\n".as_bytes());
        let hits = Options::default().search(&engine, "오류").unwrap();
        assert_eq!(hits.matches.len(), 3);
        for (i, hit) in hits.matches.iter().enumerate() {
            assert_eq!(
                adjacent_log_match(&hits, Some(hit.range.start), true),
                (i + 2) % 3
            );
            assert_eq!(
                adjacent_log_match(&hits, Some(hit.range.start), false),
                (i + 1) % 3
            );
        }
        let between = Some(hits.matches[0].range.end);
        assert_eq!(adjacent_log_match(&hits, between, true), 0);
        assert_eq!(adjacent_log_match(&hits, between, false), 1);
    }

    #[test]
    fn the_last_search_result_reports_when_later_hits_are_outside_the_limit() {
        let mut engine = new_engine(true);
        engine.process_output("xx".repeat(5000).as_bytes());
        let all = Options::default().search(&engine, "x").unwrap();
        assert_eq!(all.matches.len(), 10000);
        assert!(!all.truncated);

        engine.process_output(b"\r\nx");
        let capped = Options::default().search(&engine, "x").unwrap();
        assert_eq!(capped.matches.len(), 10000);
        assert!(capped.truncated);
    }

    #[test]
    fn invalid_patterns_do_not_reuse_hits_or_break_korean_text_search() {
        let mut engine = new_engine(false);
        engine.process_output("[작업 1] 완료\r\n[작업 2] 대기\r\n".as_bytes());
        let pattern = Options {
            regex: true,
            ..Default::default()
        };
        assert_eq!(
            Options::default()
                .search(&engine, "[")
                .unwrap()
                .matches
                .len(),
            2
        );
        assert!(matches!(pattern.search(&engine, "["), Err("식 오류")));
        let result = pattern.search(&engine, r"작업 \d\] 완료").unwrap();
        assert_eq!(result.matches.len(), 1);
        assert_eq!(result.matches[0].range.start.column, 1);
        assert!(
            pattern
                .search(&engine, "미일치")
                .unwrap()
                .matches
                .is_empty()
        );
    }
}

#[cfg(test)]
mod map_tests {
    use super::*;

    fn map(engine: &mut TerminalEngine, query: &str) -> LogMap {
        let frame = engine.render_snapshot(Default::default());
        let matches = Options::default().search(engine, query).unwrap();
        LogMap {
            epoch: frame.grid_epoch,
            origin: frame.scroll_origin,
            hits: matches.matches,
        }
    }

    #[test]
    fn a_tie_uses_the_earlier_row_then_the_first_match_in_that_row() {
        let mut engine = new_engine(true);
        engine.process_output("검색 검색\r\n다른 줄\r\n검색".as_bytes());
        let hits = Options::default().search(&engine, "검색").unwrap();
        assert_eq!(nearest_match(&hits, 1), Some(0));
        assert_eq!(nearest_match(&hits, 2), Some(2));
        assert_eq!(nearest_match(&hits, -1), Some(0));
        let empty = Options::default().search(&engine, "없음").unwrap();
        assert_eq!(nearest_match(&empty, 0), None);
    }

    #[test]
    fn only_stable_lines_shift_as_output_arrives_and_the_history_rolls() {
        let mut engine = new_engine(true);
        engine.process_output(b"old hit\r\n");
        engine.process_output(&b"next\r\n".repeat(40));
        engine.process_output(b"new hit");
        let matches = map(&mut engine, "hit");
        let mut frame = engine.render_snapshot(Default::default());
        let initial = matches.positions(&frame, false).collect::<Vec<_>>();
        assert_eq!(initial.len(), 2);
        engine.scroll_to_offset(10);
        frame = engine.render_snapshot(Default::default());
        assert_eq!(
            matches.positions(&frame, false).collect::<Vec<_>>(),
            initial
        );
        engine.process_output(b"\r\nmore\r\n");
        frame = engine.render_snapshot(Default::default());
        let later = matches.positions(&frame, true).collect::<Vec<_>>();
        assert_eq!(later.len(), 1);
        assert_eq!(later[0].1.start.line, initial[0].1.start.line - 2);
        engine.process_output(&b"next\r\n".repeat(640));
        frame = engine.render_snapshot(Default::default());
        assert_eq!(matches.positions(&frame, true).count(), 0);
    }

    #[test]
    fn reflow_or_history_reset_discard_old_columns() {
        let mut engine = new_engine(true);
        engine.process_output("abc 한글 한글".as_bytes());
        let matches = map(&mut engine, "한글");
        let frame = engine.render_snapshot(Default::default());
        let mut hits = matches.positions(&frame, false);
        let first = hits.next().unwrap().1;
        assert_eq!((first.start.column, first.end.column), (4, 8));
        assert_eq!(hits.next().unwrap().1.start.column, 9);
        engine
            .resize(TerminalSize::new(10, 12, 0, 0).unwrap())
            .unwrap();
        let next = engine.render_snapshot(Default::default());
        assert!(matches.positions(&next, false).next().is_none());
    }
}
