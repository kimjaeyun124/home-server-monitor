//! 검색 입력은 PTY로 전송하지 않고 현재 패널의 스크롤 기록만 탐색한다.
use super::super::console::ToolLabel;
use super::*;
use kerminal_terminal::{TerminalEngineError, TerminalSearchRequest, TerminalSearchResult};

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

pub(super) struct Find {
    pub field: Entity<Input>,
    query: String,
    index: Option<usize>,
    count: String,
    options: Options,
    error: Option<&'static str>,
}

impl Find {
    pub(super) fn reset_results(&mut self) {
        self.query.clear();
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
        if self.find.is_none() {
            let field = Input::new(cx, "터미널 검색", "", true);
            cx.observe(&field, |this, field, cx| {
                if !field.read(cx).composing()
                    && this
                        .find
                        .as_ref()
                        .is_some_and(|f| f.query != field.read(cx).text)
                {
                    this.find_match(false, cx);
                }
            })
            .detach();
            self.find = Some(Find {
                field,
                query: String::new(),
                index: None,
                count: String::new(),
                options: Options::default(),
                error: None,
            });
        }
        w.focus(&self.input_focus(cx), cx);
        cx.notify();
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

    pub(super) fn find_match(&mut self, previous: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        if find.field.read(cx).composing() {
            return;
        }
        let query = find.field.read(cx).text.clone();
        let current = find.index.take().filter(|_| query == find.query);
        find.error = None;
        find.query = query;
        self.selection = None;
        self.anchor = None;
        let engine = self.engine.get_mut();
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
        let index = match current {
            None => total - 1,
            Some(index) if previous => (index + total - 1) % total,
            Some(index) => (index + 1) % total,
        };
        find.index = Some(index);
        find.count = format!(
            "{}/{}{}",
            index + 1,
            total,
            if result.truncated { "+" } else { "" }
        );
        let range = &result.matches[index].range;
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

    pub(super) fn status_bar(&self, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let bar = row()
            .h(px(35.))
            .px(px(8.))
            .gap(px(6.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(colors.rule));
        let control = |id: &'static str, title: &'static str| {
            row()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(title)
                .cursor_pointer()
                .rounded(px(5.))
                .px(px(6.))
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
            return bar
                .gap(px(2.))
                .px(px(5.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px(px(7.))
                        .rounded(px(5.))
                        .border_1()
                        .border_color(rgb(colors.rule))
                        .bg(rgb(colors.surface))
                        .child(find.field.clone()),
                )
                .child(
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
                    .flex_shrink_0(),
                )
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
        let status = match self.retry {
            Some(Retry::Waiting(delay)) => format!("SSH 연결 끊김 · {delay}초 후 자동 재연결"),
            Some(Retry::Connecting) => "SSH 재연결 중…".into(),
            None => self.warning.unwrap_or(self.status).to_owned(),
        };
        bar.child(dot(if self.retry.is_some() {
            colors.warning
        } else if self.ready {
            colors.success
        } else {
            colors.muted
        }))
        .child(
            label(status, 11., colors.muted)
                .truncate()
                .min_w_0()
                .flex_1(),
        )
        .when(self.target.read_only(), |bar| {
            bar.child(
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
