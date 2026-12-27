use super::*;
use crate::shell::Line;

#[path = "console_logs.rs"]
mod logs;
pub(super) use logs::LogPanels;

impl Dashboard {
    pub(super) fn open_shell(
        &mut self,
        container: Option<&str>,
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
        if tab == 0 {
            self.terminal_logs = LogPanels::new(h, container);
        }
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
        if self.terminal_logs.picking() {
            self.dismiss_log_picker(w, cx);
            return;
        }
        if self.quick_menu.is_some() {
            self.dismiss_quick_menu(w, cx);
            return;
        }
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
        if self.dns_search_key(e, w, cx) {
            return;
        }
        if self.terminal_logs.picking() {
            self.handle_log_picker_key(e, w, cx);
            return;
        }
        if let Some(index) = self.quick_menu {
            let count = self.quick_commands(cx).len();
            match key {
                "escape" => self.dismiss_quick_menu(w, cx),
                "up" | "down" => {
                    let step = if key == "up" { count - 1 } else { 1 };
                    self.quick_menu = Some((index + step) % count);
                    cx.notify();
                }
                "enter" if !e.is_held => self.insert_command(index, w, cx),
                _ => {}
            }
            return;
        }
        if self.page == Page::Storage
            && self
                .monitor
                .read(cx)
                .live
                .as_ref()
                .is_some_and(|l| l.latest.is_some())
            && self.files.browser_key(e, w, cx)
        {
            cx.stop_propagation();
            return;
        }
        if self.page == Page::Deployments
            && self
                .monitor
                .read(cx)
                .live
                .as_ref()
                .is_some_and(|l| l.latest.is_some())
            && self.project_key(e, w, cx)
        {
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            self.live_selected = None;
            self.pending_action = None;
            self.selected = None;
            self.deployment.targets = false;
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
        if self.selected.is_some() || self.live_selected.is_some() {
            return;
        }
        if e.keystroke.modifiers.platform && key == "f" && self.page == Page::Docker {
            w.focus(&self.search.read(cx).focus.clone(), cx);
            return;
        }
        if e.keystroke.modifiers.control && key == "`" {
            if self.monitor.read(cx).live.is_some() {
                self.live_navigate(Page::Terminal, w, cx);
            } else {
                self.prompt(Action::Console(None), w, cx);
            }
            return;
        }
        if self.page != Page::Terminal || self.monitor.read(cx).live.is_some() {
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
                    self.prompt(Action::Container(name.into(), op), w, cx);
                }
            }
            "tab" => {
                let h = self.monitor.read(cx).lab.current();
                let command = &self.command.read(cx).text;
                if let Some(text) = shell.complete(h, command) {
                    self.command.update(cx, |f, c| f.set(text, c));
                    shell.scroll.scroll_to_bottom();
                }
            }
            "up" | "down" => {
                let text = shell.recall(key == "up");
                self.command.update(cx, |f, c| f.set(text, c));
                shell.scroll.scroll_to_bottom();
            }
            "l" if e.keystroke.modifiers.control => shell.lines.clear(),
            "k" if e.keystroke.modifiers.platform => shell.lines.clear(),
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn terminal(&self, h: &Host, colors: &'static Palette, cx: &Context<Self>) -> Div {
        let Some(shell) = self.shells.get(self.tab) else {
            return col()
                .flex_1()
                .bg(rgb(colors.surface))
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(icon("M4 5l7 7-7 7 M12 18h8", colors.accent, 32.))
                .child(
                    label("열린 터미널이 없습니다", 17., colors.text)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label(
                    "로컬 데모에서만 명령을 실행합니다.",
                    13.,
                    colors.output,
                ))
                .child(
                    row()
                        .id("new-terminal")
                        .cursor_pointer()
                        .mt(px(6.))
                        .px(px(15.))
                        .h(px(34.))
                        .gap(px(9.))
                        .rounded(px(8.))
                        .bg(rgb(colors.tint))
                        .hover(move |s| s.bg(rgb(colors.hover)))
                        .child(label("새 탭 열기", 13., colors.text))
                        .child(label("⌘T", 12., colors.accent))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.prompt(Action::Console(None), w, cx)),
                        ),
                );
        };
        let target = shell.container.as_deref().unwrap_or(&h.name);
        let has_logs = h.docker && !h.containers.is_empty();
        let toolbar =
            row()
                .h(px(44.))
                .bg(rgb(colors.bar))
                .border_b_1()
                .border_color(rgb(colors.rule))
                .flex_shrink_0()
                .pr(px(10.))
                .gap(px(7.))
                .child(self.terminal_tabs(colors, h, cx))
                .child(tool(colors, "new-tab", "M12 5v14 M5 12h14", "새 탭  ⌘T").on_click(
                    cx.listener(|this, _, w, cx| this.prompt(Action::Console(None), w, cx)),
                ))
                .child(
                    row()
                        .ml_auto()
                        .flex_shrink_0()
                        .gap(px(4.))
                        .when(h.id==1,|r|r.child(row().id("g10-console").px(px(9.)).h(px(28.)).rounded(px(6.))
                            .bg(rgb(colors.tint)).cursor_pointer().child(label("G10 SSH",12.,colors.accent))
                            .on_click(cx.listener(|this,_,w,cx|this.open_ssh(None,w,cx)))))
                        .when(has_logs, |r| r.child(self.log_toggle(colors, cx)))
                        .child(
                            row()
                                .id("quick-input")
                                .cursor_pointer()
                                .gap(px(5.))
                                .px(px(8.))
                                .h(px(30.))
                                .rounded(px(7.))
                                .when(self.quick_menu.is_some(), |r| r.bg(rgb(colors.tint)))
                                .hover(move |s| s.bg(rgb(colors.hover)))
                                .child(icon("M13 2L4 14h7l-1 8 10-13h-8z", colors.output, 15.))
                                .child(label("빠른 입력", 13., colors.text))
                                .child(icon("M6 9l6 6 6-6", colors.muted, 13.))
                                .on_click(cx.listener(|this, _, w, cx| {
                                    if !this.command.read(cx).composing() {
                                        this.quick_menu = Some(0);
                                        w.focus(&this.focus, cx);
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(
                            tool(colors,
                                "clear-output",
                                "M4 19l-2-2 12-13a2 2 0 0 1 3 0l4 4a2 2 0 0 1 0 3l-9 9H5z M7 12l7 7 M11 20h10",
                                "화면 지우기  ⌘K",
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
                            tool(colors,
                                "terminal-size",
                                if self.fullscreen {
                                    "M9 3v6H3 M15 3v6h6 M3 15h6v6 M21 15h-6v6"
                                } else {
                                    "M3 9V3h6 M15 3h6v6 M3 15v6h6 M15 21h6v-6"
                                },
                                if self.fullscreen {
                                    "축소  Esc"
                                } else {
                                    "전체 화면"
                                },
                            )
                            .on_click(cx.listener(Self::toggle_terminal_size)),
                        ),
                );
        let input = self.command.read(cx);
        let can_recall = input.text.is_empty() && !input.composing();
        let body = col()
            .id("scrollback")
            .bg(rgb(colors.surface))
            .track_scroll(&shell.scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px(px(18.))
            .py(px(17.))
            .cursor_text()
            .font_family("Menlo")
            .text_size(px(15.))
            .line_height(px(24.))
            .text_color(rgb(colors.output))
            .on_click(
                cx.listener(|this, _, w, cx| w.focus(&this.command.read(cx).focus.clone(), cx)),
            )
            .children(shell.lines.iter().enumerate().map(|(i, line)| {
                match line {
                    Line::Welcome => label(
                        if let Some(container) = &shell.container {
                            format!("{}  /  Docker  /  {container}  ·  데모 셸", h.name)
                        } else {
                            format!("{}  ·  CPU {}코어  ·  RAM {} GiB", h.kind, h.cores, h.ram)
                        },
                        13.,
                        colors.muted,
                    )
                    .flex_shrink_0()
                    .truncate()
                    .when(shell.container.is_none() && has_logs, |r| r.mb(px(6.))),
                    Line::Command(cmd) => self.past_command(colors, target, i, cmd, can_recall, cx),
                    Line::Output(text) => div().flex_shrink_0().child(text.clone()),
                    Line::DockerHeader => docker_row(colors, "NAME", "STATUS", "PORTS", None),
                    Line::Container { name, status, port } => {
                        docker_row(colors, name, status.label(), port, Some(*status))
                    }
                }
            }))
            .when(
                shell.container.is_none()
                    && has_logs
                    && matches!(shell.lines.front(), Some(Line::Welcome)),
                |r| {
                    r.child(docker_row(colors, "NAME", "STATUS", "PORTS", None))
                        .children(h.containers.iter().take(6).map(|c| {
                            docker_row(colors, &c.name, c.status.label(), &c.port, Some(c.status))
                        }))
                        .when(h.containers.len() > 6, |r| {
                            r.child(label(
                                format!(
                                    "외 {}개  ·  전체 목록  docker ps -a",
                                    h.containers.len() - 6
                                ),
                                12.,
                                colors.muted,
                            ))
                        })
                },
            )
            .child(
                command_row(colors, target, !shell.lines.is_empty())
                    .child(div().flex_1().min_w_0().child(self.command.clone())),
            );
        let location = match &shell.container {
            Some(name) => format!("{}  /  Docker  /  {name}", h.name),
            None => format!("{}  /  {}", h.name, h.kind),
        };
        let session = col()
            .relative()
            .bg(rgb(colors.surface))
            .h_full()
            .min_w_0()
            .flex_1()
            .child(body)
            .child(
                row()
                    .h(px(34.))
                    .flex_shrink_0()
                    .gap(px(8.))
                    .px(px(14.))
                    .border_t_1()
                    .border_color(rgb(colors.rule))
                    .child(icon(
                        "M3 4h18v6H3z M3 14h18v6H3z M6 7h1M6 17h1",
                        colors.accent,
                        15.,
                    ))
                    .child(label(location, 12., colors.muted).truncate())
                    .child(
                        label("로컬 데모", 12., colors.success)
                            .ml_auto()
                            .flex_shrink_0(),
                    ),
            )
            .when(
                shell.scroll.max_offset().y + shell.scroll.offset().y > px(24.),
                |r| {
                    r.child(
                        row()
                            .id("jump-to-prompt")
                            .absolute()
                            .occlude()
                            .right(px(18.))
                            .bottom(px(46.))
                            .h(px(31.))
                            .px(px(11.))
                            .gap(px(6.))
                            .rounded_full()
                            .bg(rgb(colors.tint))
                            .shadow_sm()
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(colors.hover)))
                            .child(icon("M12 4v15m-6-6 6 6 6-6", colors.accent, 15.))
                            .child(label("입력 줄로", 12., colors.text))
                            .on_click(cx.listener(|this, _, w, cx| this.show_prompt(w, cx))),
                    )
                },
            );
        col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .child(
                row()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(session)
                    .when(has_logs && !self.terminal_logs.collapsed, |r| {
                        r.child(self.log_panels(colors, h, cx))
                    }),
            )
            .when(self.terminal_logs.picking(), |r| {
                r.child(self.log_picker(colors, h, cx))
            })
            .when_some(self.quick_menu, |r, index| {
                r.child(self.command_menu(colors, index, cx))
            })
    }

    fn show_prompt(&self, w: &mut Window, cx: &mut Context<Self>) {
        let scroll = &self.shells[self.tab].scroll;
        scroll.set_offset(gpui::point(px(0.), -scroll.max_offset().y));
        w.focus(&self.command.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn past_command(
        &self,
        colors: &'static Palette,
        target: &str,
        index: usize,
        command: &str,
        can_recall: bool,
        cx: &Context<Self>,
    ) -> Div {
        command_row(colors, target, index > 0)
            .group("past-command")
            .child(
                label(command.to_owned(), 15., colors.text)
                    .flex_1()
                    .min_w_0(),
            )
            .child(
                row()
                    .id(("recall", index))
                    // 입력을 시작해도 긴 명령의 줄바꿈과 스크롤 위치가 유지되어야 한다.
                    .when(!can_recall, |r| r.invisible())
                    .cursor_pointer()
                    .flex_shrink_0()
                    .opacity(0.)
                    .group_hover("past-command", |s| s.opacity(1.))
                    .h(px(24.))
                    .px(px(7.))
                    .gap(px(5.))
                    .rounded(px(5.))
                    .hover(move |s| s.bg(rgb(colors.hover)))
                    .child(icon(
                        "M3 10h12a5 5 0 0 1 0 10h-3 M9 4l-6 6 6 6",
                        colors.accent,
                        14.,
                    ))
                    .child(label("다시 입력", 12., colors.accent))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let field = this.command.read(cx);
                        if field.text.is_empty()
                            && !field.composing()
                            && let Some(Line::Command(text)) =
                                this.shells[this.tab].lines.get(index)
                        {
                            let text = text.clone();
                            this.command.update(cx, |field, c| field.set(text, c));
                            this.show_prompt(w, cx);
                            cx.stop_propagation();
                        }
                    })),
            )
    }

    fn quick_commands(&self, cx: &Context<Self>) -> [(&'static str, &'static str); 4] {
        let help = ("help", "명령어 목록");
        if self.shells[self.tab].container.is_some() {
            [
                help,
                ("pwd", "현재 경로"),
                ("ls -la", "파일 목록"),
                ("env", "환경 변수"),
            ]
        } else {
            let info = if self.monitor.read(cx).lab.current().docker {
                ("docker ps -a", "컨테이너 목록")
            } else {
                ("free -h", "메모리 사용량")
            };
            [
                help,
                info,
                ("df -h", "디스크 사용량"),
                ("uptime", "가동 시간"),
            ]
        }
    }

    fn dismiss_quick_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.quick_menu = None;
        w.focus(&self.command.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn accepts_quick_command(&self, commands: &[(&str, &str)], cx: &Context<Self>) -> bool {
        let input = self.command.read(cx);
        !input.composing()
            && (input.text.is_empty() || commands.iter().any(|(cmd, _)| *cmd == input.text))
    }

    fn insert_command(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let commands = self.quick_commands(cx);
        if self.accepts_quick_command(&commands, cx) {
            self.command
                .update(cx, |input, cx| input.set(commands[index].0.into(), cx));
            self.shells[self.tab].scroll.scroll_to_bottom();
        }
        self.dismiss_quick_menu(w, cx);
    }

    fn command_menu(&self, colors: &'static Palette, selected: usize, cx: &Context<Self>) -> Div {
        let commands = self.quick_commands(cx);
        let enabled = self.accepts_quick_command(&commands, cx);
        let menu = col()
            .absolute()
            .right(px(76.))
            .top(px(45.))
            .w(px(260.))
            .occlude()
            .bg(rgb(colors.surface))
            .border_1()
            .border_color(rgb(colors.rule))
            .rounded(px(11.))
            .shadow_lg()
            .p(px(5.))
            .when(!enabled, |r| {
                r.child(label("작성 중인 명령을 먼저 지워 주세요.", 12., colors.muted).p(px(9.)))
            })
            .children(
                commands
                    .into_iter()
                    .enumerate()
                    .map(|(i, (cmd, description))| {
                        row()
                            .id(("quick-command", i))
                            .h(px(35.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .child(label(cmd, 13., colors.text).font_family("Menlo"))
                            .child(label(description, 12., colors.muted).ml_auto())
                            .when(!enabled, |r| r.opacity(0.55))
                            .when(enabled, |r| {
                                r.cursor_pointer()
                                    .when(i == selected, |r| r.bg(rgb(colors.tint)))
                                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                        if this.quick_menu != Some(i) {
                                            this.quick_menu = Some(i);
                                            cx.notify();
                                        }
                                    }))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.insert_command(i, w, cx)
                                    }))
                            })
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                div()
                    .id("dismiss-menu")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, w, cx| this.dismiss_quick_menu(w, cx))),
            )
            .child(menu)
    }

    fn toggle_terminal_size(&mut self, _: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.fullscreen = !self.fullscreen;
        w.focus(&self.command.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn terminal_tabs(
        &self,
        colors: &'static Palette,
        h: &Host,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        row()
            .id("tabs")
            .track_scroll(&self.tabs_scroll)
            .overflow_x_scroll()
            .flex_initial()
            .min_w_0()
            .h_full()
            .children(self.shells.iter().enumerate().map(|(i, s)| {
                let on = self.tab == i;
                let color = if on { colors.text } else { colors.output };
                let title = s.container.as_deref().unwrap_or(&h.name).to_owned();
                let location: SharedString = match &s.container {
                    Some(name) => format!("{}  ›  Docker  ›  {name}", h.name),
                    None => format!("{}  ·  {}", h.name, h.kind),
                }
                .into();
                let duplicate = self.shells[..i]
                    .iter()
                    .filter(|other| other.container == s.container)
                    .count();
                row()
                    .id(("shell", i))
                    .group("terminal-tab")
                    .cursor_pointer()
                    .gap(px(7.))
                    .flex_initial()
                    .min_w(px(118.))
                    .max_w(px(220.))
                    .h_full()
                    .pl(px(11.))
                    .pr(px(6.))
                    .border_r_1()
                    .border_color(rgb(colors.rule))
                    .when(on, |r| {
                        r.relative().bg(rgb(colors.surface)).child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .w_full()
                                .h(px(2.))
                                .bg(rgb(colors.accent)),
                        )
                    })
                    .when(!on, |r| r.hover(move |r| r.bg(rgb(colors.hover))))
                    .child(
                        icon(
                            if s.container.is_some() {
                                BOX
                            } else {
                                "M4 5l7 7-7 7 M12 18h8"
                            },
                            if on { colors.accent } else { colors.muted },
                            16.,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        label(title, 13., color)
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .id(("shell-title", i))
                            .tooltip(move |_, cx| cx.new(|_| ToolLabel(location.clone())).into()),
                    )
                    .when(duplicate > 0, |r| {
                        r.child(
                            label(format!("({})", duplicate + 1), 12., colors.muted)
                                .flex_shrink_0(),
                        )
                    })
                    .child(
                        row()
                            .id(("close-shell", i))
                            .ml_auto()
                            .justify_center()
                            .size(px(21.))
                            .flex_shrink_0()
                            .rounded(px(5.))
                            .when(!on, |b| {
                                b.opacity(0.).group_hover("terminal-tab", |s| s.opacity(1.))
                            })
                            .hover(move |s| s.bg(rgb(colors.hover)))
                            .child(icon("M6 6l12 12 M18 6L6 18", color, 14.))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                if this.tab == i {
                                    this.close_tab(w, cx);
                                } else {
                                    this.shells.remove(i);
                                    if i < this.tab {
                                        this.tab -= 1;
                                    }
                                    this.tabs_scroll.scroll_to_item(this.tab);
                                    w.focus(&this.command.read(cx).focus.clone(), cx);
                                    cx.notify();
                                }
                            })),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.select_tab(i, w, cx)))
            }))
    }
}

fn command_row(colors: &'static Palette, target: &str, spaced: bool) -> Div {
    row()
        .items_start()
        .flex_shrink_0()
        .gap(px(8.))
        .when(spaced, |r| r.mt(px(12.)))
        .child(
            label(format!("demo@{target}"), 15., colors.success)
                .max_w(relative(0.4))
                .flex_shrink_0()
                .truncate(),
        )
        .child(label("~ %", 15., colors.accent).flex_shrink_0())
}

fn docker_row(
    colors: &'static Palette,
    name: &str,
    status: &'static str,
    port: &str,
    state: Option<Status>,
) -> Div {
    let color = if state.is_some() {
        colors.output
    } else {
        colors.muted
    };
    let state_color = match state {
        Some(Status::Running) => colors.success,
        Some(Status::Restarting) => colors.warning,
        Some(Status::Stopped) => colors.danger,
        None => color,
    };
    row()
        .flex_shrink_0()
        .max_w(px(500.))
        .gap(px(8.))
        .child(
            label(name.to_owned(), 14., color)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(label(status, 14., state_color).w(px(86.)).flex_shrink_0())
        .child(
            label(port.to_owned(), 14., color)
                .w(px(90.))
                .flex_shrink_0()
                .truncate(),
        )
}

pub(super) struct ToolLabel(pub(super) SharedString);

impl Render for ToolLabel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = terminal_theme::colors(w, cx);
        label(self.0.clone(), 12., colors.text)
            .bg(rgb(colors.button))
            .rounded(px(6.))
            .px(px(9.))
            .py(px(5.))
            .shadow_sm()
    }
}

fn tool(
    colors: &'static Palette,
    id: &'static str,
    path: &'static str,
    title: &'static str,
) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .justify_center()
        .size(px(29.))
        .flex_shrink_0()
        .rounded(px(7.))
        .hover(move |s| s.bg(rgb(colors.hover)))
        .tooltip(move |_, cx| cx.new(|_| ToolLabel(title.into())).into())
        .child(icon(path, colors.output, 17.))
}
