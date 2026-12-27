//! 검색 입력은 PTY로 전송하지 않고 현재 패널의 스크롤 기록만 탐색한다.
use super::*;
use kerminal_terminal::TerminalSearchRequest;

pub(super) struct Find {
    pub field: Entity<Input>,
    query: String,
    index: usize,
    count: String,
}

impl Find {
    pub(super) fn reset_results(&mut self) {
        self.query.clear();
        self.index = 0;
        self.count.clear();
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
                index: 0,
                count: String::new(),
            });
        }
        w.focus(&self.input_focus(cx), cx);
        cx.notify();
    }

    pub(super) fn close_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.clear_selection();
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn find_match(&mut self, previous: bool, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let query = find.field.read(cx).text.clone();
        let changed = query != find.query;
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
        let Ok(result) = engine.search(&TerminalSearchRequest {
            query: find.query.clone(),
            case_sensitive: false,
            regex: false,
            backwards: false,
            max_matches: 10000,
        }) else {
            find.count = "검색 실패".into();
            return;
        };
        let total = result.matches.len();
        if total == 0 {
            find.count = "0/0".into();
            return;
        }
        find.index = if changed {
            total - 1
        } else if previous {
            (find.index + total - 1) % total
        } else {
            (find.index + 1) % total
        };
        find.count = format!(
            "{}/{}{}",
            find.index + 1,
            total,
            if result.truncated { "+" } else { "" }
        );
        let range = &result.matches[find.index].range;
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
            return bar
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
                .child(label(find.count.clone(), 11., colors.muted))
                .child(
                    control("find-prev", "↑")
                        .on_click(cx.listener(|p, _, _, cx| p.find_match(true, cx))),
                )
                .child(
                    control("find-next", "↓")
                        .on_click(cx.listener(|p, _, _, cx| p.find_match(false, cx))),
                )
                .child(
                    control("find-close", "×")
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
