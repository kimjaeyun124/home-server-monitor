//! 확대 화면은 기존 패널 하나만 다시 배치한다. 숨긴 셸에는 키 입력을 전달하지 않는다.
use super::*;

const EXPAND: &str = "M4 9V4h5 M15 4h5v5 M20 15v5h-5 M9 20H4v-5";
const BACK: &str = "M19 12H5 M11 6l-6 6 6 6";

#[derive(Debug, PartialEq, Eq)]
enum LogKey {
    Restore,
    Switch,
}

impl LogKey {
    fn for_key(k: &gpui::Keystroke, on_output: bool) -> Option<Self> {
        let m = k.modifiers;
        match k.key.as_str() {
            "tab" if m.control && !m.alt && !m.platform => Some(Self::Switch),
            "escape" if on_output => Some(Self::Restore),
            "enter" if on_output && m.platform && !m.shift && !m.alt && !m.control => {
                Some(Self::Restore)
            }
            _ => None,
        }
    }
}

impl Workspace {
    pub(super) fn expand_button(
        &self,
        slot: usize,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let hint = "로그 크게 보기  ⌘Enter";
        row()
            .id(("expand-log", slot))
            .role(gpui::Role::Button)
            .aria_label(format!("{}번째 로그 크게 보기", slot + 1))
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.into())).into())
            .size(px(27.))
            .justify_center()
            .rounded(px(6.))
            .flex_shrink_0()
            .cursor_pointer()
            .hover(move |r| r.bg(rgb(colors.hover)))
            .child(icon(EXPAND, colors.muted, 15.))
            .on_click(cx.listener(move |this, _, w, cx| this.expand_log(slot, w, cx)))
    }

    pub(super) fn expand_log(&mut self, slot: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(pane) = self.logs[slot].as_ref() else {
            return;
        };
        if self.tree.incoming.is_some() || self.tree.picking.is_some() || self.collapsed {
            return;
        }
        self.log_layout.cancel();
        self.pair_query = None;
        self.tree.slot = slot;
        self.expanded = true;
        w.focus(&pane.read(cx).input_focus(cx), cx);
        cx.notify();
    }

    fn restore_logs(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.expanded = false;
        // 복귀 직후의 입력도 화면에 보이던 읽기 전용 로그가 받는다.
        if let Some(pane) = &self.logs[self.tree.slot] {
            w.focus(&pane.read(cx).input_focus(cx), cx);
        }
        cx.notify();
    }

    fn expanded_keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let on_output = self.logs[self.tree.slot]
            .as_ref()
            .is_some_and(|p| p.read(cx).focus.is_focused(w));
        let Some(key) = LogKey::for_key(&e.keystroke, on_output) else {
            return;
        };
        cx.stop_propagation();
        if !e.is_held {
            match key {
                LogKey::Switch => self.expand_log(1 - self.tree.slot, w, cx),
                LogKey::Restore => self.restore_logs(w, cx),
            }
        }
    }

    pub(super) fn expanded_log(
        &self,
        pane: &Entity<Pane>,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> Div {
        let mut tabs = row().flex_1().min_w_0().gap(px(6.));
        for (slot, item) in self.logs.iter().enumerate() {
            let Some(item) = item else { continue };
            let Target::Logs(c) = &item.read(cx).target else {
                continue;
            };
            let active = slot == self.tree.slot;
            let detail: SharedString = format!("{}  ·  {}", c.name, &c.identifier()[..12]).into();
            tabs = tabs.child(
                row()
                    .id(("read-log", slot))
                    .role(gpui::Role::Button)
                    .aria_label(detail.clone())
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(detail.clone())).into())
                    .px(px(10.))
                    .gap(px(7.))
                    .min_w_0()
                    .h(px(32.))
                    .rounded(px(7.))
                    .bg(rgb(if active { colors.tint } else { colors.bar }))
                    .cursor_pointer()
                    .when(!active, |r| r.hover(move |r| r.bg(rgb(colors.hover))))
                    .child(label((slot + 1).to_string(), 11., colors.accent).flex_shrink_0())
                    .child(
                        label(
                            c.name.clone(),
                            13.,
                            if active { colors.accent } else { colors.text },
                        )
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .text_ellipsis_middle()
                        .min_w_0(),
                    )
                    .child(
                        label(c.identifier()[..12].to_string(), 11., colors.muted).flex_shrink_0(),
                    )
                    .on_click(cx.listener(move |this, _, w, cx| this.expand_log(slot, w, cx))),
            );
        }
        let back = if self.tree.open {
            "목록으로"
        } else {
            "분할로"
        };
        col()
            .size_full()
            .bg(rgb(colors.surface))
            .text_color(rgb(colors.text))
            .track_focus(&self.focus)
            .key_context("SshWorkspace")
            .on_key_down(cx.listener(Self::expanded_keys))
            .on_action(cx.listener(|this, _: &crate::Close, w, cx| {
                this.restore_logs(w, cx);
                cx.stop_propagation();
            }))
            .child(
                row()
                    .h(px(50.))
                    .flex_shrink_0()
                    .px(px(12.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(colors.rule))
                    .child(icon("M3 5h18M3 12h14M3 19h10", colors.muted, 16.).flex_shrink_0())
                    .child(
                        label(self.endpoint.label(), 13., colors.text)
                            .max_w(px(105.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .flex_shrink_0(),
                    )
                    .child(tabs)
                    .child(
                        row()
                            .id("return-to-logs")
                            .role(gpui::Role::Button)
                            .aria_label("원래 로그 화면으로 돌아가기")
                            .cursor_pointer()
                            .rounded(px(6.))
                            .h(px(30.))
                            .px(px(9.))
                            .gap(px(6.))
                            .flex_shrink_0()
                            .bg(rgb(colors.button))
                            .hover(move |r| r.bg(rgb(colors.hover)))
                            .child(icon(BACK, colors.text, 15.))
                            .child(label(back, 12., colors.text))
                            .child(label("Esc", 11., colors.muted))
                            .on_click(cx.listener(|this, _, w, cx| this.restore_logs(w, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(pane.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &'static str, on_output: bool) -> Option<LogKey> {
        LogKey::for_key(&gpui::Keystroke::parse(k).unwrap(), on_output)
    }

    #[test]
    fn find_field_keeps_enter_and_escape_before_the_expanded_log() {
        for k in ["escape", "cmd-enter"] {
            assert_eq!(key(k, false), None);
            assert_eq!(key(k, true), Some(LogKey::Restore));
        }
        for k in [
            "enter",
            "shift-enter",
            "cmd-shift-enter",
            "alt-enter",
            "cmd-f",
            "cmd-d",
        ] {
            assert_eq!(key(k, true), None);
        }
    }

    #[test]
    fn only_control_tab_cycles_the_two_logs() {
        for k in ["ctrl-tab", "ctrl-shift-tab"] {
            assert_eq!(key(k, false), Some(LogKey::Switch));
            assert_eq!(key(k, true), Some(LogKey::Switch));
        }
        for k in ["tab", "shift-tab", "cmd-tab", "ctrl-alt-tab"] {
            assert_eq!(key(k, true), None);
        }
    }
}
