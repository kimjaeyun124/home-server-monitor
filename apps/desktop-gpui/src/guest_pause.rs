//! 갱신을 멈추면 선택한 게스트의 작업 세션도 닫히므로 정지 전에 잃을 작업을 먼저 알린다.
use super::*;

pub(super) struct Review {
    guest: Guest,
    session: std::sync::Weak<()>,
    warnings: Vec<SharedString>,
    focus: FocusHandle,
    previous: Option<FocusHandle>,
}

fn same_guest(
    source: &Guest,
    session: &std::sync::Weak<()>,
    current: Option<(&Guest, &Arc<()>)>,
) -> bool {
    current
        .is_some_and(|(guest, active)| source == guest && session.ptr_eq(&Arc::downgrade(active)))
}

impl Review {
    pub(super) fn current(&self, panel: &Panel, m: &Monitor) -> bool {
        let current = panel
            .current(m)
            .zip(panel.selected.as_ref())
            .filter(|_| !m.paused && m.pve.error.is_none())
            .map(|(item, selected)| (&item.guest, &selected.session));
        same_guest(&self.guest, &self.session, current)
    }
}

impl Dashboard {
    fn pause_warnings(&self, cx: &Context<Self>) -> Vec<SharedString> {
        let mut warnings = self.switch_warnings(cx);
        if self.pve.editing_snapshot() {
            warnings.push("스냅샷 작성과 검토 화면이 닫힙니다.".into());
        }
        warnings
    }

    // true면 메뉴 막대에서도 확인할 수 있도록 대시보드를 앞으로 가져온다.
    pub(crate) fn request_pve_pause(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(review) = &self.pve.pause {
            w.focus(&review.focus, cx);
            return true;
        }
        let m = self.monitor.read(cx);
        if !m.paused
            && let Some(item) = self.pve.current(m)
            && let Some(selected) = &self.pve.selected
        {
            let warnings = self.pause_warnings(cx);
            if !warnings.is_empty() {
                let review = Review {
                    guest: item.guest.clone(),
                    session: Arc::downgrade(&selected.session),
                    warnings,
                    focus: cx.focus_handle(),
                    previous: w.focused(cx),
                };
                w.focus(&review.focus, cx);
                self.pve.pause = Some(review);
                cx.notify();
                return true;
            }
        }
        run_command(Command::Pause, cx);
        false
    }

    fn cancel_pause(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(review) = self.pve.pause.take() {
            w.focus(review.previous.as_ref().unwrap_or(&self.focus), cx);
            cx.notify();
        }
    }

    fn confirm_pause(&mut self, event: &ClickEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut review) = take_confirmed(&mut self.pve.pause, event) else {
            return;
        };
        // 확인 중 전송이 끝났거나 게스트 세션이 바뀌면 기존 확인으로 정지하지 않는다.
        let valid = review.current(&self.pve, self.monitor.read(cx));
        let warnings = self.pause_warnings(cx);
        if valid && guest_switch::has_new_warnings(&review.warnings, &warnings) {
            review.warnings = warnings;
            w.focus(&review.focus, cx);
            self.pve.pause = Some(review);
            cx.notify();
            return;
        }
        w.focus(review.previous.as_ref().unwrap_or(&self.focus), cx);
        cx.notify();
        if valid && review.warnings == warnings {
            run_command(Command::Pause, cx);
        }
    }
}

impl Panel {
    pub(in crate::dashboard) fn pause_dialog(
        &self,
        page: Page,
        w: &Window,
        cx: &Context<Dashboard>,
    ) -> Option<Div> {
        let review = self.pause.as_ref()?;
        let colors = if page == Page::Terminal {
            terminal_theme::colors(w, cx)
        } else {
            &terminal_theme::LIGHT
        };
        let cancel = || cx.listener(|this, _: &ClickEvent, w, cx| this.cancel_pause(w, cx));
        let action = |id: &'static str, title: &'static str, primary: bool| {
            row()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(title)
                .cursor_pointer()
                .rounded(px(7.))
                .h(px(30.))
                .px(px(11.))
                .bg(rgb(if primary { colors.tint } else { colors.button }))
                .hover(|s| s.bg(rgb(colors.hover)))
                .child(label(
                    title,
                    12.,
                    if primary {
                        colors.accent
                    } else {
                        colors.output
                    },
                ))
        };
        let impact = col()
            .gap(px(7.))
            .rounded(px(8.))
            .p(px(12.))
            .bg(rgb(colors.warning).alpha(0.09))
            .children(
                review
                    .warnings
                    .iter()
                    .map(|message| label(message.clone(), 13., colors.warning)),
            );
        let help = "이미 서버로 보낸 작업은 계속될 수 있습니다. 갱신을 재개해도 닫힌 작업은 복구되지 않습니다.";
        let panel = card()
            .w(px(468.))
            .max_w(relative(0.92))
            .max_h(relative(0.92))
            .overflow_hidden()
            .bg(rgb(colors.panel))
            .border_color(rgb(colors.rule))
            .child(
                col()
                    .id("pause-warning-body")
                    .overflow_y_scroll()
                    .p(px(20.))
                    .gap(px(12.))
                    .child(bold("갱신을 일시 정지할까요?", 17.).text_color(rgb(colors.text)))
                    .child(label(review.guest.label(), 14., colors.accent))
                    .child(impact)
                    .child(label(help, 12., colors.muted)),
            )
            .child(
                row()
                    .gap(px(8.))
                    .p(px(14.))
                    .border_t_1()
                    .border_color(rgb(colors.rule))
                    .flex_shrink_0()
                    .justify_end()
                    .child(action("keep-pve-running", "취소  Esc", false).on_click(cancel()))
                    .child(
                        action("confirm-pve-pause", "일시 정지", true)
                            .on_click(cx.listener(Dashboard::confirm_pause)),
                    ),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgb(0x142133).alpha(0.35))
                .flex()
                .items_center()
                .justify_center()
                .track_focus(&review.focus)
                .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" && !e.is_held {
                        this.cancel_pause(w, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(
                    div()
                        .id("dismiss-pause")
                        .absolute()
                        .inset_0()
                        .on_click(cancel()),
                )
                .child(panel.occlude()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest() -> Guest {
        serde_json::from_value(serde_json::json!({
            "node":"lab","type":"qemu","name":"worker","vmid":110,"status":"running"
        }))
        .unwrap()
    }

    #[test]
    fn previous_review_cannot_pause_a_new_session_on_the_same_guest() {
        let source = guest();
        let session = Arc::new(());
        let review = Arc::downgrade(&session);
        assert!(same_guest(&source, &review, Some((&source, &session))));
        assert!(!same_guest(&source, &review, None));
        drop(session);
        assert!(!same_guest(
            &source,
            &review,
            Some((&source, &Arc::new(())))
        ));
    }

    #[test]
    fn review_cannot_pause_another_guest_or_a_changed_power_state() {
        let source = guest();
        let session = Arc::new(());
        let review = Arc::downgrade(&session);
        let mut other = guest();
        other.vmid = 111;
        let mut renamed = guest();
        renamed.name = "new-worker".into();
        let mut moved = guest();
        moved.node = "other".into();
        let mut stopped = guest();
        stopped.status = "stopped".into();
        for target in [other, renamed, moved, stopped] {
            assert!(!same_guest(&source, &review, Some((&target, &session))));
        }
    }
}
