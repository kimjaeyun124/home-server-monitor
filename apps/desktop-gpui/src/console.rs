use super::*;

impl Dashboard {
    pub(super) fn open_shell(
        &mut self,
        container: Option<&'static str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let h = self.monitor.read(cx).lab.current();
        let shell = Shell::new(h.id, container);
        if !shell.live(h) || self.shells.len() >= 8 {
            self.fullscreen = false;
            self.selected = None;
            if self.page == Page::Terminal {
                w.focus(&self.command.read(cx).focus.clone(), cx);
            }
            self.notice = "실행 중인 대상에만 최대 8개 탭까지 열 수 있습니다.".into();
            cx.notify();
            return;
        }
        let tab = self.shells.len();
        self.shells.push(shell);
        self.navigate(Page::Terminal, cx);
        if tab == 0 {
            self.focus_command(w, cx);
        } else {
            self.select_tab(tab, w, cx);
        }
    }
    fn select_tab(&mut self, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab != tab {
            if let Some(old) = self.shells.get_mut(self.tab) {
                old.draft = self.command.read(cx).text.clone();
            }
            self.tab = tab;
            self.focus_command(w, cx);
        } else {
            w.focus(&self.command.read(cx).focus.clone(), cx);
        }
    }
    fn focus_command(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let draft = std::mem::take(&mut self.shells[self.tab].draft);
        self.command.update(cx, |input, c| input.set(draft, c));
        w.focus(&self.command.read(cx).focus.clone(), cx);
        cx.notify();
    }
    pub(super) fn close_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab < self.shells.len() {
            self.shells.remove(self.tab);
        }
        self.tab = self.tab.min(self.shells.len().saturating_sub(1));
        if self.shells.is_empty() {
            self.fullscreen = false;
            w.focus(&self.focus, cx);
        } else {
            self.focus_command(w, cx);
        }
        cx.notify();
    }
    pub(super) fn handle_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if let Some(d) = &self.form {
            match key {
                "escape" => self.cancel_dialog(w, cx),
                "tab" => d.next_field(w, cx),
                "enter" if !e.is_held && !d.composing(cx) && !d.fields.is_empty() => {
                    self.submit(w, cx)
                }
                _ => {}
            }
            return;
        }
        if key == "escape" {
            self.selected = None;
            self.chart.reset();
            self.fullscreen = false;
            self.notice.clear();
            if self.page == Page::Docker && self.search.read(cx).focus.is_focused(w) {
                self.search.update(cx, |f, c| f.set(String::new(), c));
                w.focus(&self.focus, cx);
            }
            cx.notify();
            return;
        }
        if self.page == Page::Chat {
            if key == "enter" && !e.is_held && self.chat.ready(w, cx) {
                self.send_message(w, cx);
            }
            return;
        }
        if self.selected.is_some() {
            return;
        }
        if e.keystroke.modifiers.platform && key == "f" && self.page == Page::Docker {
            w.focus(&self.search.read(cx).focus.clone(), cx);
            return;
        }
        if e.keystroke.modifiers.control && key == "`" {
            self.prompt(Action::Console(None), w, cx);
            return;
        }
        if self.page != Page::Terminal {
            return;
        }
        if key == "t" && e.keystroke.modifiers.platform && !e.is_held {
            self.prompt(Action::Console(None), w, cx);
            return;
        }
        if key == "tab" && e.keystroke.modifiers.control && self.shells.len() > 1 {
            let n = self.shells.len();
            let step = if e.keystroke.modifiers.shift {
                n - 1
            } else {
                1
            };
            self.select_tab((self.tab + step) % n, w, cx);
            return;
        }
        let Some(shell) = self.shells.get_mut(self.tab) else {
            return;
        };
        if !self.command.read(cx).focus.is_focused(w) || self.command.read(cx).composing() {
            return;
        }
        match key {
            "enter" if !e.is_held => {
                let command = self.command.read(cx).text.clone();
                self.command.update(cx, |f, c| f.set(String::new(), c));
                if command.trim() == "exit" {
                    self.close_tab(w, cx);
                    return;
                }
                let lab = &self.monitor.read(cx).lab;
                if let Some((name, op)) = shell.run(lab, &command) {
                    self.prompt(Action::Container(name, op), w, cx);
                }
            }
            "tab" => {
                let h = self.monitor.read(cx).lab.current();
                let command = &self.command.read(cx).text;
                if let Some(text) = shell.complete(h, command) {
                    self.command.update(cx, |f, c| f.set(text, c));
                }
            }
            "up" | "down" => {
                let text = shell.recall(key == "up");
                self.command.update(cx, |f, c| f.set(text, c));
            }
            "l" if e.keystroke.modifiers.control => shell.lines.clear(),
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn terminal(&self, h: &Host, cx: &Context<Self>) -> Div {
        let Some(shell) = self.shells.get(self.tab) else {
            return card()
                .p(px(20.))
                .gap(px(12.))
                .child(bold("터미널 세션이 없습니다.", 15.))
                .child(label(
                    "데모 명령은 로컬에서만 해석됩니다. 실제 SSH 연결은 시작되지 않습니다.",
                    13.,
                    MUTED,
                ))
                .child(row().child(self.act(
                    "new-terminal",
                    "터미널 열기",
                    Action::Console(None),
                    cx,
                )));
        };
        let tabbar =
            row()
                .gap(px(6.))
                .flex_shrink_0()
                .px(px(10.))
                .py(px(6.))
                .bg(rgb(0x303136))
                .child(
                    row()
                        .id("tabs")
                        .overflow_x_scroll()
                        .flex_1()
                        .min_w_0()
                        .gap(px(5.))
                        .children(self.shells.iter().enumerate().map(|(i, s)| {
                            row()
                                .id(("shell", i))
                                .h(px(30.))
                                .flex_shrink_0()
                                .cursor_pointer()
                                .px(px(10.))
                                .rounded(px(6.))
                                .when(i == self.tab, |r| r.bg(rgb(0x505158)))
                                .child(label(
                                    format!("{}  {}", i + 1, s.container.unwrap_or(&h.name)),
                                    12.,
                                    0xffffff,
                                ))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.select_tab(i, w, cx);
                                }))
                        })),
                )
                .child(button("new-tab", "＋", false).on_click(
                    cx.listener(|this, _, w, cx| this.prompt(Action::Console(None), w, cx)),
                ))
                .child(
                    button(
                        "zoom",
                        if self.fullscreen {
                            "축소"
                        } else {
                            "전체 화면"
                        },
                        false,
                    )
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.fullscreen = !this.fullscreen;
                        w.focus(&this.command.read(cx).focus.clone(), cx);
                        cx.notify();
                    })),
                )
                .child(
                    button("exit", "탭 닫기", false)
                        .on_click(cx.listener(|this, _, w, cx| this.close_tab(w, cx))),
                );
        let body = col()
            .id("scrollback")
            .track_scroll(&shell.scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p(px(15.))
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(21.))
            .text_color(rgb(0xe8e9ed))
            .on_click(
                cx.listener(|this, _, w, cx| w.focus(&this.command.read(cx).focus.clone(), cx)),
            )
            .children(
                shell
                    .lines
                    .iter()
                    .map(|line| div().flex_shrink_0().child(line.clone())),
            )
            .child(
                row()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(label(
                        format!("{} ~ %", shell.container.unwrap_or(&h.name)),
                        13.,
                        0xb3dcff,
                    ))
                    .child(div().flex_1().min_w_0().child(self.command.clone())),
            );
        col()
            .flex_1()
            .min_h_0()
            .rounded(px(11.))
            .overflow_hidden()
            .bg(rgb(0x1c1c1e))
            .child(tabbar)
            .child(body)
    }
}
