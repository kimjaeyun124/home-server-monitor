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
        let keep_fullscreen = self.fullscreen;
        self.navigate(Page::Terminal, cx);
        self.fullscreen = keep_fullscreen;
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
        self.tabs_scroll.scroll_to_item(self.tab);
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
            "k" if e.keystroke.modifiers.platform => shell.lines.clear(),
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
        let target = shell.container.unwrap_or(&h.name);
        let title = if let Some(container) = shell.container {
            format!("{}   ›   Docker   ›   {container}", h.name)
        } else {
            format!("{}   —   {}", h.name, h.kind)
        };
        let controls = row()
            .group("lights")
            .gap(px(8.))
            .w(px(92.))
            .flex_shrink_0()
            .child(
                light("close-tab", 0xff605c, "×")
                    .on_click(cx.listener(|this, _, w, cx| this.close_tab(w, cx))),
            )
            .child(
                light("hide-terminal", 0xffbd44, "−").on_click(cx.listener(|this, _, w, cx| {
                    this.navigate(Page::Overview, cx);
                    w.focus(&this.focus, cx);
                })),
            )
            .child(light("zoom", 0x28c840, "+").on_click(cx.listener(Self::toggle_terminal_size)));
        let titlebar = row()
            .flex_shrink_0()
            .h(px(41.))
            .px(px(16.))
            .bg(rgb(0x343538))
            .border_b_1()
            .border_color(rgb(0x17181b))
            .child(controls)
            .child(
                row()
                    .justify_center()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .child(
                        icon("M3 5h18v14H3z M6 9l3 3-3 3 M12 15h5", 0xbfc2cb, 16.).flex_shrink_0(),
                    )
                    .child(
                        label(title, 13., 0xefeff2)
                            .truncate()
                            .font_weight(FontWeight::MEDIUM),
                    ),
            )
            .child(row().justify_end().w(px(92.)).flex_shrink_0().child(
                tool("new-tab", "M12 5v14 M5 12h14", "새 탭").on_click(
                    cx.listener(|this, _, w, cx| this.prompt(Action::Console(None), w, cx)),
                ),
            ));
        let prefix = format!("{target} ~ % ");
        let body = col()
            .id("scrollback")
            .track_scroll(&shell.scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px(px(20.))
            .py(px(16.))
            .font_family("Menlo")
            .text_size(px(13.))
            .line_height(px(22.))
            .text_color(rgb(0xd5d7df))
            .on_click(
                cx.listener(|this, _, w, cx| w.focus(&this.command.read(cx).focus.clone(), cx)),
            )
            .children(shell.lines.iter().map(|line| {
                if let Some(cmd) = line.strip_prefix(&prefix) {
                    row()
                        .items_start()
                        .flex_shrink_0()
                        .gap(px(8.))
                        .child(prompt(target))
                        .child(label(cmd.to_owned(), 13., 0xf3f4f6).flex_1().min_w_0())
                } else {
                    div()
                        .flex_shrink_0()
                        .when(line.starts_with("Home Server ·"), |r| {
                            r.text_color(rgb(0x969ba9)).mb(px(9.))
                        })
                        .child(line.clone())
                }
            }))
            .child(
                row()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(prompt(target))
                    .child(div().flex_1().min_w_0().child(self.command.clone())),
            );
        let footer = row()
            .h(px(34.))
            .px(px(12.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(0x393a3f))
            .bg(rgb(0x26272b))
            .gap(px(7.))
            .child(dot(0x61c799))
            .child(label("모의 셸", 12., 0xc6c9d0))
            .child(label(
                format!("·  탭 {} / {}", self.tab + 1, self.shells.len()),
                12.,
                0xa6aab6,
            ))
            .child(
                row()
                    .ml_auto()
                    .gap(px(3.))
                    .child(
                        tool(
                            "clear-output",
                            "M4 6h16 M5 11h10 M5 16h6 M15 15l5 5 M20 15l-5 5",
                            "지우기",
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            if let Some(shell) = this.shells.get_mut(this.tab) {
                                shell.lines.clear();
                            }
                            w.focus(&this.command.read(cx).focus.clone(), cx);
                            cx.notify();
                        })),
                    )
                    .child(
                        tool(
                            "terminal-size",
                            if self.fullscreen {
                                "M9 3v6H3 M15 3v6h6 M3 15h6v6 M21 15h-6v6"
                            } else {
                                "M3 9V3h6 M15 3h6v6 M3 15v6h6 M15 21h6v-6"
                            },
                            if self.fullscreen {
                                "축소"
                            } else {
                                "전체 화면"
                            },
                        )
                        .on_click(cx.listener(Self::toggle_terminal_size)),
                    ),
            );
        col()
            .flex_1()
            .min_h_0()
            .when(!self.fullscreen, |r| {
                r.rounded(px(12.))
                    .shadow_sm()
                    .border_1()
                    .border_color(rgb(0x25262c))
            })
            .overflow_hidden()
            .bg(rgb(0x1b1c20))
            .child(titlebar)
            .when(self.shells.len() > 1, |r| {
                r.child(self.terminal_tabs(h, cx))
            })
            .child(body)
            .child(footer)
    }

    fn toggle_terminal_size(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.fullscreen = !self.fullscreen;
        w.focus(&self.command.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn terminal_tabs(&self, h: &Host, cx: &Context<Self>) -> Stateful<Div> {
        row()
            .id("tabs")
            .track_scroll(&self.tabs_scroll)
            .overflow_x_scroll()
            .flex_shrink_0()
            .h(px(34.))
            .bg(rgb(0x26272a))
            .children(self.shells.iter().enumerate().map(|(i, s)| {
                let on = self.tab == i;
                let color = if on { 0xeff0f5 } else { 0xafb3bf };
                row()
                    .id(("shell", i))
                    .cursor_pointer()
                    .gap(px(7.))
                    .flex_1()
                    .min_w(px(138.))
                    .h_full()
                    .justify_center()
                    .px(px(12.))
                    .border_r_1()
                    .border_color(rgb(0x18191c))
                    .when(on, |r| r.bg(rgb(0x424348)))
                    .when(!on, |r| r.hover(|r| r.bg(rgb(0x34363d))))
                    .child(
                        icon(
                            if s.container.is_some() {
                                BOX
                            } else {
                                "M4 5l7 7-7 7 M12 18h8"
                            },
                            color,
                            14.,
                        )
                        .flex_shrink_0(),
                    )
                    .child(label(s.container.unwrap_or(&h.name).to_string(), 12., color).truncate())
                    .child(label(format!("{}", i + 1), 11., 0xb1b4c1))
                    .on_click(cx.listener(move |this, _, w, cx| this.select_tab(i, w, cx)))
            }))
    }
}

fn prompt(target: &str) -> Div {
    row()
        .gap(px(7.))
        .max_w(relative(0.5))
        .flex_shrink_0()
        .child(
            label(target.to_string(), 13., 0x92def0)
                .font_weight(FontWeight::SEMIBOLD)
                .truncate(),
        )
        .child(label("~", 13., 0xc7b5ff))
        .child(label("%", 13., 0xe7e9f0))
}

fn light(id: &'static str, color: u32, glyph: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .size(px(13.))
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .bg(rgb(color))
        .child(
            label(glyph, 11., 0x302521)
                .line_height(px(12.))
                .font_weight(FontWeight::BOLD)
                .opacity(0.)
                .group_hover("lights", |s| s.opacity(0.8)),
        )
}

fn tool(id: &'static str, path: &'static str, title: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .gap(px(5.))
        .px(px(8.))
        .h(px(25.))
        .rounded(px(6.))
        .hover(|s| s.bg(rgb(0x474950)))
        .child(icon(path, 0xc4c7cf, 15.))
        .child(label(title, 12., 0xd9dbe2))
}
