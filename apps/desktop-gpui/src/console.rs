use super::*;
use crate::shell::Line;

const SURFACE: u32 = 0x14171d;
const OUTPUT: u32 = 0xbcc6d6;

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
            return col()
                .flex_1()
                .rounded(px(12.))
                .bg(rgb(SURFACE))
                .items_center()
                .justify_center()
                .gap(px(12.))
                .child(icon("M4 5l7 7-7 7 M12 18h8", 0x8db9ff, 32.))
                .child(
                    label("열린 터미널이 없습니다", 17., 0xf1f4fa)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(label("로컬 데모에서만 명령을 실행합니다.", 13., OUTPUT))
                .child(
                    row()
                        .id("new-terminal")
                        .cursor_pointer()
                        .mt(px(6.))
                        .px(px(15.))
                        .h(px(34.))
                        .gap(px(9.))
                        .rounded(px(8.))
                        .bg(rgb(0x2b3951))
                        .hover(|s| s.bg(rgb(0x364a6b)))
                        .child(label("새 탭 열기", 13., 0xe1ebff))
                        .child(label("⌘T", 12., 0xaac9ff))
                        .on_click(
                            cx.listener(|this, _, w, cx| this.prompt(Action::Console(None), w, cx)),
                        ),
                );
        };
        let target = shell.container.unwrap_or(&h.name);
        let radius = px(if self.fullscreen { 0. } else { 12. });
        let controls = row()
            .group("lights")
            .gap(px(8.))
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
            .h(px(46.))
            .pl(px(16.))
            .pr(px(10.))
            .gap(px(12.))
            .rounded_t(radius)
            .bg(rgb(0x282b32))
            .child(controls)
            .child(self.terminal_tabs(h, cx))
            .child(
                row()
                    .flex_shrink_0()
                    .gap(px(3.))
                    .child(tool("new-tab", "M12 5v14 M5 12h14", "새 탭  ⌘T").on_click(
                        cx.listener(|this, _, w, cx| this.prompt(Action::Console(None), w, cx)),
                    ))
                    .child(
                        tool(
                            "clear-output",
                            "M4 6h16 M4 11h11 M4 16h6 M15 15l5 5 M20 15l-5 5",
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
                        tool(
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
        let body = col()
            .id("scrollback")
            .track_scroll(&shell.scroll)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px(px(22.))
            .py(px(19.))
            .cursor_text()
            .font_family("Menlo")
            .text_size(px(14.))
            .line_height(px(22.))
            .text_color(rgb(OUTPUT))
            .on_click(
                cx.listener(|this, _, w, cx| w.focus(&this.command.read(cx).focus.clone(), cx)),
            )
            .children(shell.lines.iter().enumerate().map(|(i, line)| {
                match line {
                    Line::Welcome => self.command_hints(h.docker, shell.container.is_some(), cx),
                    Line::Command(cmd) => command_row(target, i > 0)
                        .child(label(cmd.clone(), 14., 0xf2f4f8).flex_1().min_w_0()),
                    Line::Output(text) => div().flex_shrink_0().child(text.clone()),
                    Line::DockerHeader => docker_row("NAME", "STATUS", "PORTS", None),
                    Line::Container { name, status, port } => {
                        docker_row(name, status.label(), port, Some(*status))
                    }
                }
            }))
            .child(
                command_row(target, !shell.lines.is_empty())
                    .child(div().flex_1().min_w_0().child(self.command.clone())),
            );
        let footer = row()
            .h(px(35.))
            .px(px(17.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(0x2b3039))
            .rounded_b(radius)
            .bg(rgb(0x1b1e25))
            .gap(px(9.))
            .child(dot(0x89b4ff).flex_shrink_0())
            .child(label("로컬 데모", 12., 0xc1ccde).flex_shrink_0())
            .child(icon("M15 4L9 20", 0x687388, 13.).flex_shrink_0())
            .child(label(h.name.clone(), 12., 0xbcc6d6).truncate())
            .child(icon("M9 6l6 6-6 6", 0x788396, 13.).flex_shrink_0())
            .child(
                label(
                    if let Some(name) = shell.container {
                        format!("Docker · {name}")
                    } else {
                        h.kind.to_string()
                    },
                    12.,
                    0xbcc6d6,
                )
                .truncate(),
            )
            .child(
                row()
                    .ml_auto()
                    .gap(px(16.))
                    .flex_shrink_0()
                    .child(if self.shells.len() > 2 {
                        shortcut("⌃Tab", "탭 전환")
                    } else {
                        shortcut("↑ ↓", "기록")
                    })
                    .child(shortcut("⌘K", "지우기"))
                    .child(shortcut("⌘T", "새 탭")),
            );
        col()
            .flex_1()
            .min_h_0()
            .rounded(radius)
            .when(!self.fullscreen, |r| r.shadow_sm())
            .overflow_hidden()
            .bg(rgb(SURFACE))
            .child(titlebar)
            .child(body)
            .child(footer)
    }

    fn command_hints(&self, docker: bool, inside: bool, cx: &Context<Self>) -> Div {
        let commands = if inside {
            ["help", "pwd", "ls -la", "env"]
        } else if docker {
            ["help", "docker ps -a", "df -h", "uptime"]
        } else {
            ["help", "free -h", "df -h", "uptime"]
        };
        let field = self.command.read(cx);
        let enabled = !field.composing()
            && (field.text.is_empty() || commands.contains(&field.text.as_str()));
        row()
            .gap(px(8.))
            .flex_shrink_0()
            .mb(px(5.))
            .child(label("빠른 입력", 12., 0x9ba7bc).mr(px(4.)))
            .children(commands.into_iter().map(|cmd| {
                label(cmd, 12., 0xc3d7fa)
                    .id(cmd)
                    .px(px(9.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .bg(rgb(0x242d3d))
                    .when(!enabled, |r| r.opacity(0.55))
                    .when(enabled, |r| {
                        r.cursor_pointer()
                            .hover(|s| s.bg(rgb(0x314666)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.command.update(cx, |f, c| f.set(cmd.to_owned(), c));
                                w.focus(&this.command.read(cx).focus.clone(), cx);
                            }))
                    })
            }))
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
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .h_full()
            .pt(px(7.))
            .children(self.shells.iter().enumerate().map(|(i, s)| {
                let on = self.tab == i;
                let color = if on { 0xf1f4fa } else { 0xb5bdcb };
                let title: SharedString = s.container.unwrap_or(&h.name).to_owned().into();
                let duplicate = self.shells[..i]
                    .iter()
                    .filter(|other| other.container == s.container)
                    .count();
                row()
                    .id(("shell", i))
                    .group("terminal-tab")
                    .cursor_pointer()
                    .gap(px(9.))
                    .flex_1()
                    .min_w(px(153.))
                    .max_w(px(216.))
                    .h_full()
                    .pl(px(14.))
                    .pr(px(8.))
                    .rounded_t(px(9.))
                    .when(on, |r| r.bg(rgb(SURFACE)))
                    .when(!on, |r| r.hover(|r| r.bg(rgb(0x333841))))
                    .child(
                        icon(
                            if s.container.is_some() {
                                BOX
                            } else {
                                "M4 5l7 7-7 7 M12 18h8"
                            },
                            if on { 0x8db9ff } else { color },
                            16.,
                        )
                        .flex_shrink_0(),
                    )
                    .child(
                        label(title.clone(), 13., color)
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .id(("shell-title", i))
                            .tooltip(move |_, cx| cx.new(|_| ToolLabel(title.clone())).into()),
                    )
                    .when(duplicate > 0, |r| {
                        r.child(
                            label(format!("({})", duplicate + 1), 12., 0xb5bdcb).flex_shrink_0(),
                        )
                    })
                    .when(self.shells.len() > 1, |r| {
                        r.child(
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
                                .hover(|s| s.bg(rgb(0x424852)))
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
                    })
                    .on_click(cx.listener(move |this, _, w, cx| this.select_tab(i, w, cx)))
            }))
    }
}

fn command_row(target: &str, spaced: bool) -> Div {
    row()
        .items_start()
        .flex_shrink_0()
        .gap(px(9.))
        .when(spaced, |r| r.mt(px(12.)))
        .child(
            label(target.to_string(), 14., 0x74dbc1)
                .max_w(relative(0.4))
                .flex_shrink_0()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate(),
        )
        .child(label("~", 14., 0xbba6ff))
        .child(label("%", 14., 0xa8b5ca))
}

fn docker_row(
    name: &'static str,
    status: &'static str,
    port: &'static str,
    state: Option<Status>,
) -> Div {
    let color = if state.is_some() { OUTPUT } else { 0x8d9db5 };
    let state_color = match state {
        Some(Status::Running) => 0x77d6ae,
        Some(Status::Restarting) => 0xf4bd76,
        Some(Status::Stopped) => 0xf49a9e,
        None => color,
    };
    row()
        .flex_shrink_0()
        .child(label(name, 14., color).w(px(210.)))
        .child(label(status, 14., state_color).w(px(126.)))
        .child(label(port, 14., color))
}

fn shortcut(keys: &'static str, text: &'static str) -> Div {
    row()
        .gap(px(5.))
        .child(label(keys, 12., 0xc4cede))
        .child(label(text, 12., 0x99a5b9))
}

struct ToolLabel(SharedString);

impl Render for ToolLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(self.0.clone(), 12., 0xf6f7fb)
            .bg(rgb(0x363b46))
            .rounded(px(6.))
            .px(px(9.))
            .py(px(5.))
            .shadow_sm()
    }
}

fn tool(id: &'static str, path: &'static str, title: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .cursor_pointer()
        .justify_center()
        .size(px(29.))
        .rounded(px(7.))
        .hover(|s| s.bg(rgb(0x414751)))
        .tooltip(move |_, cx| cx.new(|_| ToolLabel(title.into())).into())
        .child(icon(path, 0xcdd3de, 17.))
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
