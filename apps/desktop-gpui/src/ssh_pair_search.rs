//! 한 번 확인한 문구를 기존 두 로그의 독립적인 검색창에 전달한다.
use super::*;

fn pair_shortcut(k: &gpui::Keystroke) -> bool {
    let m = k.modifiers;
    m.platform && m.shift && !m.control && !m.alt && k.key == "f"
}

impl Workspace {
    pub(super) fn can_search_pair(&self) -> bool {
        self.logs.iter().all(Option::is_some)
            && !self.collapsed
            && !self.expanded
            && self.tree.picking.is_none()
            && self.tree.incoming.is_none()
            && self.exit_review.is_none()
    }

    fn start_pair_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.can_search_pair() {
            return;
        }
        if let Some(slot) = self.logs.iter().position(|p| {
            p.as_ref()
                .is_some_and(|p| p.read(cx).focus.contains_focused(w, cx))
        }) {
            self.tree.slot = slot;
        }
        let field = self
            .pair_query
            .get_or_insert_with(|| Input::new(cx, "두 로그에서 찾기", "", true));
        w.focus(&field.read(cx).focus.clone(), cx);
        cx.notify();
    }

    pub(super) fn dismiss_pair_query(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // 검색창을 제거한 뒤에도 터미널 단축키를 받을 수 있게 한다.
        if let Some(field) = self.pair_query.take()
            && field.read(cx).focus.is_focused(w)
        {
            w.focus(&self.focus, cx);
        }
    }

    pub(super) fn cancel_pair_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.pair_query = None;
        if let Some(pane) = &self.logs[self.tree.slot] {
            w.focus(&pane.read(cx).input_focus(cx), cx);
        }
        cx.notify();
    }

    fn apply_pair_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = &self.pair_query else {
            return;
        };
        let input = field.read(cx);
        if !self.can_search_pair() || input.composing() || input.text.trim().is_empty() {
            w.focus(&input.focus.clone(), cx);
            return;
        }
        let query = input.text.clone();
        self.pair_query = None;
        // 마지막으로 보던 로그의 검색창에서 바로 다음 결과를 찾을 수 있다.
        for slot in [1 - self.tree.slot, self.tree.slot] {
            if let Some(pane) = &self.logs[slot] {
                pane.update(cx, |p, cx| p.search_log_text(&query, w, cx));
            }
        }
        cx.notify();
    }

    pub(super) fn pair_search_keys(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if pair_shortcut(&e.keystroke) && self.can_search_pair() {
            self.start_pair_search(w, cx);
            return true;
        }
        let Some(field) = &self.pair_query else {
            return false;
        };
        let input = field.read(cx);
        if !input.focus.is_focused(w) || input.composing() {
            return false;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.cancel_pair_search(w, cx),
            "enter" if !e.is_held => self.apply_pair_search(w, cx),
            _ => return false,
        }
        true
    }

    pub(super) fn pair_button(
        &self,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let hint = "같은 문구를 두 로그에서 찾기  ⇧⌘F";
        action(colors, "pair-search", "함께 찾기", false)
            .aria_label(hint)
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.into())).into())
            .on_mouse_down(gpui::MouseButton::Left, |_, w, _| w.prevent_default())
            .on_click(cx.listener(|this, _, w, cx| this.start_pair_search(w, cx)))
    }

    pub(super) fn pair_bar(
        &self,
        field: &Entity<Input>,
        colors: &'static Palette,
        cx: &Context<Self>,
    ) -> Div {
        row()
            .h(px(if self.tree.open { 47. } else { 39. }))
            .px(px(8.))
            .flex_shrink_0()
            .gap(px(5.))
            .bg(rgb(colors.bar))
            .child(
                row()
                    .h(px(29.))
                    .min_w_0()
                    .flex_1()
                    .px(px(7.))
                    .rounded(px(6.))
                    .bg(rgb(colors.surface))
                    .border_1()
                    .border_color(rgb(colors.accent))
                    .child(field.clone()),
            )
            .child(
                action(colors, "apply-pair-search", "찾기", true)
                    .aria_label("두 로그에서 같은 문자열 찾기")
                    .on_click(cx.listener(|this, _, w, cx| this.apply_pair_search(w, cx))),
            )
            .child(
                action(colors, "cancel-pair-search", "취소", false)
                    .aria_label("함께 찾기 취소")
                    .on_click(cx.listener(|this, _, w, cx| this.cancel_pair_search(w, cx))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paired_search_leaves_terminal_and_individual_find_keys_alone() {
        let matches = |key| pair_shortcut(&gpui::Keystroke::parse(key).unwrap());
        assert!(matches("cmd-shift-f"));
        for key in [
            "cmd-f",
            "ctrl-f",
            "shift-f",
            "cmd-shift-alt-f",
            "cmd-ctrl-shift-f",
            "cmd-shift-l",
        ] {
            assert!(!matches(key), "{key}");
        }
    }
}
