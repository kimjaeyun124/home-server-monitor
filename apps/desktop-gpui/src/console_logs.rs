//! 데모 터미널의 로그 선택은 셸 탭과 독립적이며 서버가 바뀌면 함께 초기화한다.
use super::*;
use crate::monitor::Container;

const WIDTH: f32 = 0.43;

#[derive(Default)]
pub struct LogPanels {
    names: [String; 2],
    pub(super) collapsed: bool,
    picker: Option<Picker>,
}

struct Picker {
    slot: usize,
    cursor: usize,
    scroll: gpui::ScrollHandle,
}

impl LogPanels {
    pub(super) fn new(host: &Host, container: Option<&str>) -> Self {
        let first = container.unwrap_or("nginx");
        let second = if first == "postgres" {
            "nginx"
        } else {
            "postgres"
        };
        let mut panels = Self {
            names: [first.into(), second.into()],
            ..Default::default()
        };
        panels.sync(host);
        panels
    }

    // 삭제로 인덱스가 밀려도 다른 패널이 보고 있던 서비스는 유지한다.
    pub fn sync(&mut self, host: &Host) {
        for name in &mut self.names {
            if !host.docker || !host.containers.iter().any(|c| c.name == *name) {
                name.clear();
            }
        }
        if !host.docker {
            return;
        }
        if host.containers.len() == 1 && self.names[0].is_empty() {
            self.names.swap(0, 1);
        }
        for slot in 0..2 {
            if self.names[slot].is_empty()
                && let Some(next) = host
                    .containers
                    .iter()
                    .find(|c| c.name != self.names[1 - slot])
            {
                self.names[slot] = next.name.to_string();
            }
        }
    }

    fn select(&mut self, slot: usize, name: &str) {
        if self.names[1 - slot] == name {
            self.names.swap(0, 1);
        } else {
            self.names[slot] = name.into();
        }
    }

    pub fn dismiss(&mut self) {
        self.picker = None;
    }

    pub(super) fn picking(&self) -> bool {
        self.picker.is_some()
    }
}

impl Dashboard {
    pub(super) fn log_toggle(&self, colors: &'static Palette, cx: &Context<Self>) -> Stateful<Div> {
        let hidden = self.terminal_logs.collapsed;
        row()
            .id("toggle-logs")
            .cursor_pointer()
            .h(px(30.))
            .gap(px(6.))
            .px(px(8.))
            .rounded(px(6.))
            .hover(move |s| s.bg(rgb(colors.hover)))
            .child(icon(
                "M3 4h18v16H3z M14 4v16",
                if hidden { colors.muted } else { colors.accent },
                16.,
            ))
            .child(label(
                if hidden {
                    "로그 열기"
                } else {
                    "로그 접기"
                },
                13.,
                colors.output,
            ))
            .on_click(cx.listener(|this, _, w, cx| {
                this.terminal_logs.collapsed = !this.terminal_logs.collapsed;
                w.focus(&this.command.read(cx).focus.clone(), cx);
                cx.notify();
            }))
    }

    pub(super) fn log_panels(
        &self,
        colors: &'static Palette,
        host: &Host,
        cx: &Context<Self>,
    ) -> Div {
        let mut layout = col()
            .w(relative(WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(colors.panel))
            .border_l_1()
            .border_color(rgb(colors.rule));
        for (slot, name) in self.terminal_logs.names.iter().enumerate() {
            if let Some(index) = host.containers.iter().position(|c| c.name == *name) {
                layout = layout.child(self.log_panel(colors, slot, index, host, cx));
            }
        }
        layout
    }

    fn log_panel(
        &self,
        colors: &'static Palette,
        slot: usize,
        index: usize,
        host: &Host,
        cx: &Context<Self>,
    ) -> Div {
        let c = &host.containers[index];
        let name = c.name.to_string();
        let running = host.running && c.status == Status::Running;
        let picker = row()
            .id(("log-target", slot))
            .gap(px(7.))
            .min_w_0()
            .px(px(6.))
            .h(px(30.))
            .child(icon(BOX, colors.muted, 15.).flex_shrink_0())
            .child(
                label(name.clone(), 13., colors.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            );
        let picker = picker.when(host.containers.len() > 1, |r| {
            r.cursor_pointer()
                .rounded(px(6.))
                .hover(move |s| s.bg(rgb(colors.hover)))
                .child(icon("M6 9l6 6 6-6", colors.muted, 14.).flex_shrink_0())
                .on_click(cx.listener(move |this, _, w, cx| {
                    if this.command.read(cx).composing() {
                        return;
                    }
                    let scroll = gpui::ScrollHandle::new();
                    scroll.scroll_to_item(index);
                    this.terminal_logs.picker = Some(Picker {
                        slot,
                        cursor: index,
                        scroll,
                    });
                    w.focus(&this.focus, cx);
                    cx.notify();
                }))
        });
        let open = row()
            .id(("log-shell", slot))
            .ml_auto()
            .gap(px(6.))
            .h(px(30.))
            .flex_shrink_0()
            .px(px(6.))
            .rounded(px(6.))
            .when(running, |r| {
                let name = name.clone();
                r.cursor_pointer()
                    .hover(move |s| s.bg(rgb(colors.hover)))
                    .child(icon(
                        "M3 4h18v16H3z M7 9l3 3-3 3 M13 15h4",
                        colors.accent,
                        15.,
                    ))
                    .child(label("셸 열기", 12., colors.accent))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if this.command.read(cx).composing() {
                            return;
                        }
                        let h = this.monitor.read(cx).lab.current();
                        if let Some(i) = this
                            .shells
                            .iter()
                            .position(|s| s.container.as_deref() == Some(&name) && s.live(h))
                        {
                            this.select_tab(i, w, cx);
                        } else {
                            this.prompt(Action::Console(Some(name.clone())), w, cx);
                        }
                    }))
            })
            .when(!running, |r| {
                r.child(label(c.status.label(), 12., colors.muted))
            });
        let lab = &self.monitor.read(cx).lab;
        let mut events = lab.logs(&name).take(20).peekable();
        let samples = sample_lines(c);
        let show_examples = events.peek().is_none() && !samples.is_empty();
        let mut lines = col()
            .id(format!("logs-{slot}-{name}"))
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .px(px(17.))
            .pb(px(12.))
            .font_family("Menlo")
            .line_height(px(22.))
            .text_size(px(12.));
        if events.peek().is_none() {
            lines = lines.children(samples.iter().map(|&(time, tag, text)| {
                let color = match tag {
                    "502" => colors.warning,
                    "200" | "SAVE" => colors.success,
                    _ => colors.accent,
                };
                row()
                    .items_start()
                    .flex_shrink_0()
                    .gap(px(10.))
                    .child(label(time, 12., colors.muted).flex_shrink_0())
                    .child(label(tag, 12., color).w(px(32.)).flex_shrink_0())
                    .child(label(text, 12., colors.output).min_w_0().flex_1())
            }));
            if samples.is_empty() {
                lines = lines
                    .child(label(c.image.to_string(), 12., colors.output).truncate())
                    .child(label(
                        format!("{}  ·  포트 {}", c.status.label(), c.port),
                        12.,
                        colors.muted,
                    ))
                    .child(label("아직 기록된 작업이 없습니다.", 12., colors.muted));
            }
        } else {
            lines = lines.children(events.map(|e| {
                row()
                    .items_start()
                    .flex_shrink_0()
                    .gap(px(10.))
                    .child(label(e.age(), 12., colors.muted).flex_shrink_0())
                    .child(
                        label(e.detail.clone(), 12., colors.output)
                            .min_w_0()
                            .flex_1(),
                    )
            }));
        }
        col()
            .flex_1()
            .min_h_0()
            .when(slot == 1, |r| r.border_t_1().border_color(rgb(colors.rule)))
            .child(
                row()
                    .h(px(46.))
                    .px(px(11.))
                    .gap(px(5.))
                    .flex_shrink_0()
                    .child(picker)
                    .when(show_examples, |r| {
                        r.child(label("예시", 11., colors.muted).flex_shrink_0())
                    })
                    .child(open),
            )
            .child(lines)
    }

    pub(super) fn dismiss_log_picker(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.terminal_logs.dismiss();
        w.focus(&self.command.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn select_log(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = &self.terminal_logs.picker
            && let Some(c) = self.monitor.read(cx).lab.current().containers.get(index)
        {
            self.terminal_logs.select(picker.slot, &c.name);
        }
        self.dismiss_log_picker(w, cx);
    }

    pub(super) fn handle_log_picker_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = &mut self.terminal_logs.picker else {
            return;
        };
        let count = self.monitor.read(cx).lab.current().containers.len();
        let index = picker.cursor;
        match e.keystroke.key.as_str() {
            "escape" => self.dismiss_log_picker(w, cx),
            "enter" if !e.is_held => self.select_log(index, w, cx),
            key @ ("up" | "down") if count > 0 => {
                picker.cursor = (index + if key == "up" { count - 1 } else { 1 }) % count;
                picker.scroll.scroll_to_item(picker.cursor);
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn log_picker(&self, colors: &'static Palette, h: &Host, cx: &Context<Self>) -> Div {
        let Some(picker) = &self.terminal_logs.picker else {
            return div();
        };
        let mut choices = col()
            .id("log-choices")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .track_scroll(&picker.scroll)
            .gap(px(2.));
        for (i, c) in h.containers.iter().enumerate() {
            let selected = self.terminal_logs.names[picker.slot] == c.name;
            choices = choices.child(
                row()
                    .id(("log-option", i))
                    .flex_shrink_0()
                    .h(px(35.))
                    .px(px(9.))
                    .gap(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(i == picker.cursor, |r| r.bg(rgb(colors.tint)))
                    .hover(move |s| s.bg(rgb(colors.hover)))
                    .child(
                        icon(
                            if selected { "M4 12l5 5L20 6" } else { BOX },
                            if selected {
                                colors.accent
                            } else {
                                colors.muted
                            },
                            15.,
                        )
                        .flex_shrink_0(),
                    )
                    .child(label(c.name.to_string(), 13., colors.output).truncate())
                    .child(
                        label(c.status.label(), 12., colors.muted)
                            .ml_auto()
                            .flex_shrink_0(),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.select_log(i, w, cx))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .child(
                div()
                    .id("dismiss-log-picker")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, w, cx| this.dismiss_log_picker(w, cx))),
            )
            .child(
                col()
                    .absolute()
                    .occlude()
                    .top(px(44.))
                    .right_0()
                    .bottom_0()
                    .w(relative(WIDTH))
                    .bg(rgb(colors.bar))
                    .border_l_1()
                    .border_color(rgb(colors.rule))
                    .p(px(8.))
                    .child(
                        row()
                            .flex_shrink_0()
                            .pl(px(8.))
                            .pb(px(6.))
                            .child(label(
                                if picker.slot == 0 {
                                    "위쪽 로그 선택"
                                } else {
                                    "아래쪽 로그 선택"
                                },
                                13.,
                                colors.output,
                            ))
                            .child(
                                tool(
                                    colors,
                                    "close-log-picker",
                                    "M6 6l12 12 M18 6L6 18",
                                    "닫기  Esc",
                                )
                                .ml_auto()
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.dismiss_log_picker(w, cx)),
                                ),
                            ),
                    )
                    .child(choices),
            )
    }
}

// 실제 스트림이 없는 데모에서만, 작업 이력이 생기기 전까지 이미지별 예시를 표시한다.
fn sample_lines(c: &Container) -> &'static [(&'static str, &'static str, &'static str)] {
    if c.status != Status::Running {
        return &[];
    }
    match c.image.as_ref() {
        "nginx:alpine" => &[
            ("10:42:01", "200", "GET /"),
            ("10:42:02", "200", "GET /app.js"),
            ("10:42:03", "502", "GET /api/status"),
            ("10:42:04", "200", "GET /api/status"),
            ("10:42:05", "200", "GET /health"),
        ],
        "postgres:16" => &[
            ("10:42:01", "LOG", "connection received"),
            ("10:42:02", "LOG", "user authenticated"),
            ("10:42:03", "LOG", "checkpoint starting"),
            ("10:42:04", "LOG", "checkpoint complete"),
            ("10:42:05", "LOG", "connection closed"),
        ],
        "redis:7-alpine" => &[
            ("10:42:01", "INFO", "ready for connections"),
            ("10:42:02", "INFO", "client connected"),
            ("10:42:03", "SAVE", "snapshot started"),
            ("10:42:04", "SAVE", "snapshot complete"),
            ("10:42:05", "INFO", "cache warmed"),
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab::{Lab, Operation};

    #[test]
    fn selecting_the_other_panel_swaps_targets_without_duplicates() {
        let lab = Lab::demo();
        let mut panels = LogPanels::new(lab.current(), Some("postgres"));
        assert_eq!(panels.names, ["postgres", "nginx"]);
        panels.select(1, "redis");
        assert_eq!(panels.names, ["postgres", "redis"]);
        panels.select(0, "redis");
        assert_eq!(panels.names, ["redis", "postgres"]);
    }

    #[test]
    fn removing_a_container_keeps_the_other_log_and_handles_an_empty_host() {
        let mut lab = Lab::demo();
        let host = lab.current_mut();
        let mut panels = LogPanels::new(host, None);
        assert_eq!(panels.names, ["nginx", "postgres"]);
        host.containers.retain(|c| c.name != "nginx");
        panels.sync(host);
        assert_eq!(panels.names[1], "postgres");
        assert_ne!(panels.names[0], panels.names[1]);
        assert!(host.containers.iter().any(|c| c.name == panels.names[0]));
        host.containers.retain(|c| c.name == "postgres");
        panels.sync(host);
        assert_eq!(panels.names, ["postgres", ""]);
        host.containers.clear();
        panels.sync(host);
        assert_eq!(panels.names, ["", ""]);
    }

    #[test]
    fn available_log_targets_follow_the_guest_and_docker_setting() {
        let mut lab = Lab::demo();
        let mut panels = LogPanels::new(lab.host(101).unwrap(), None);
        assert_eq!(panels.names, ["homeassistant", "hassio_supervisor"]);
        panels.sync(lab.host(103).unwrap());
        assert_eq!(panels.names, ["jellyfin", ""]);
        lab.current_mut().docker = false;
        panels.sync(lab.current());
        assert_eq!(panels.names, ["", ""]);
    }

    #[test]
    fn stopping_a_container_keeps_its_log_target_but_hides_running_samples() {
        let mut lab = Lab::demo();
        let host = lab.current_mut();
        let mut panels = LogPanels::new(host, Some("nginx"));
        let index = host
            .containers
            .iter()
            .position(|c| c.name == "nginx")
            .unwrap();
        assert!(!sample_lines(&host.containers[index]).is_empty());
        host.control("nginx", Operation::Stop).unwrap();
        panels.sync(host);
        assert_eq!(panels.names[0], "nginx");
        assert!(sample_lines(&host.containers[index]).is_empty());
    }
}
