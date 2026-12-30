//! 관리 게스트나 VM SSH 대상을 바꾸기 전에 창에서 사라질 작업을 확인한다.
use super::*;

// 확인창을 띄운 뒤 배포 응답이 끊기는 등 새 주의 사항이 생기면 먼저 갱신한다.
pub(super) fn has_new_warnings(shown: &[SharedString], current: &[SharedString]) -> bool {
    current.iter().any(|message| !shown.contains(message))
}

pub(super) struct VmChange {
    guest: Guest,
    session: std::sync::Weak<()>,
    address: String,
    warnings: Vec<SharedString>,
}

impl VmChange {
    pub(super) fn matches(&self, current: Option<&GuestRoute>) -> bool {
        current.is_some_and(|route| {
            self.session.ptr_eq(&route.session)
                && self.guest == route.guest
                && route
                    .vm
                    .as_ref()
                    .is_some_and(|vm| vm.address() == self.address)
        })
    }

    pub(super) fn view(&self, cx: &Context<Dashboard>) -> Div {
        let cancel = || {
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.pve.vm_change = None;
                cx.notify();
            })
        };
        let pane = card()
            .w(px(484.))
            .max_w(relative(0.92))
            .max_h(relative(0.92))
            .overflow_hidden()
            .child(
                col()
                    .id("vm-change-body")
                    .overflow_y_scroll()
                    .p(px(20.))
                    .gap(px(10.))
                    .child(bold("SSH 대상을 변경할까요?", 17.))
                    .child(bold(self.guest.label(), 14.))
                    .child(label(self.address.clone(), 13., MUTED))
                    .child(
                        col()
                            .gap(px(6.))
                            .p(px(12.))
                            .rounded(px(8.))
                            .bg(rgb(0xfff5e9))
                            .children(
                                self.warnings
                                    .iter()
                                    .cloned()
                                    .map(|text| label(text, 13., 0x854015)),
                            ),
                    )
                    .child(label(
                        "이미 서버로 보낸 작업은 계속될 수 있습니다.",
                        12.,
                        MUTED,
                    )),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .justify_end()
                    .p(px(14.))
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(button("vm-retain", "취소  Esc", false).on_click(cancel()))
                    .child(button("vm-change", "대상 변경", true).on_click(cx.listener(
                        |this, event: &ClickEvent, w, cx| {
                            if event.click_count() == 1 {
                                this.finish_vm_change(w, cx);
                            }
                        },
                    ))),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x142133).alpha(0.35))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("vm-change-dismiss")
                    .absolute()
                    .inset_0()
                    .on_click(cancel()),
            )
            .child(pane.occlude())
    }
}

enum Origin {
    List(gpui::Point<gpui::Pixels>),
    Jump(FocusHandle),
    Overview(FocusHandle, guest_list::Browse),
}

pub(super) struct Review {
    source: Guest,
    session: std::sync::Weak<()>,
    target: Guest,
    origin: Origin,
    warnings: Vec<SharedString>,
    invalid: bool,
}

impl Review {
    pub(super) fn is_overlay(&self) -> bool {
        !matches!(self.origin, Origin::List(_))
    }

    fn browse(&self) -> Option<&guest_list::Browse> {
        match &self.origin {
            Origin::Overview(_, browse) => Some(browse),
            _ => None,
        }
    }

    fn observe(&mut self, current: Option<(&Guest, &Arc<()>)>, items: &[Item]) {
        // 같은 번호가 다시 나타나도 이전 확인을 되살리지 않는다.
        self.invalid |= !current.is_some_and(|(guest, session)| {
            guest == &self.source && self.session.ptr_eq(&Arc::downgrade(session))
        }) || !items.iter().any(|i| i.guest == self.target);
    }

    pub(super) fn view(&self, cx: &Context<Dashboard>) -> Div {
        let identity = |title: &'static str, guest: &Guest| {
            row()
                .gap(px(14.))
                .child(label(title, 12., MUTED).w(px(62.)).flex_shrink_0())
                .child(bold(guest.label(), 14.).flex_1().min_w_0())
        };
        let mut body = col()
            .flex_shrink_0()
            .gap(px(12.))
            .child(bold("관리할 게스트 전환", 16.))
            .child(identity("현재", &self.source))
            .child(identity("전환 대상", &self.target));
        if self.invalid {
            body = body.child(label(
                if self.browse().is_some() {
                    "서버 목록이나 연결 상태가 바뀌어 전환할 수 없습니다. 개요에서 다시 선택하세요."
                } else if self.is_overlay() {
                    "게스트 또는 연결 상태가 바뀌어 전환할 수 없습니다. 빠른 찾기에서 다시 선택하세요."
                } else {
                    "게스트 또는 연결 상태가 바뀌어 전환할 수 없습니다. 목록에서 다시 선택하세요."
                },
                13.,
                ORANGE,
            ));
        } else {
            body = body
                .child(
                    col()
                        .p(px(12.))
                        .gap(px(6.))
                        .rounded(px(8.))
                        .bg(rgb(0xfff5e9))
                        .children(
                            self.warnings
                                .iter()
                                .cloned()
                                .map(|msg| label(msg, 13., 0x854015)),
                        ),
                )
                .child(label(
                    "이미 서버로 보낸 작업은 전환한 뒤에도 계속될 수 있습니다.",
                    12.,
                    MUTED,
                ));
        }
        let pane = card().p(px(18.)).gap(px(12.));
        let view = if self.is_overlay() {
            pane.w(px(530.))
                .max_w(relative(0.92))
                .max_h(relative(0.92))
                .overflow_hidden()
                .child(
                    col()
                        .id("guest-switch-body")
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(body),
                )
        } else {
            pane.child(body)
        };
        view.child(
            row()
                .flex_shrink_0()
                .justify_end()
                .gap(px(8.))
                .child(
                    button(
                        "keep-guest",
                        if self.invalid && self.is_overlay() {
                            "닫기  Esc"
                        } else if self.invalid {
                            "목록으로"
                        } else {
                            "취소  Esc"
                        },
                        false,
                    )
                    .border_1()
                    .border_color(rgb(LINE))
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.cancel_guest_switch(w, cx);
                    })),
                )
                .when(!self.invalid, |r| {
                    r.child(
                        button("switch-guest", "게스트 전환", true).on_click(cx.listener(
                            |this, event: &ClickEvent, w, cx| {
                                if event.click_count() == 1 {
                                    this.confirm_guest_switch(w, cx);
                                }
                            },
                        )),
                    )
                }),
        )
    }

    pub(super) fn overlay(&self, cx: &Context<Dashboard>) -> Div {
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x142133).alpha(0.35))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("dismiss-guest-switch")
                    .absolute()
                    .inset_0()
                    .on_click(cx.listener(|this, _, w, cx| this.cancel_guest_switch(w, cx))),
            )
            .child(self.view(cx).occlude())
    }
}

impl Panel {
    pub(super) fn check_switch(&mut self, m: &Monitor) {
        if self.switch.is_none() {
            return;
        }
        let current = self
            .current(m)
            .zip(self.selected.as_ref())
            .filter(|_| m.pve.error.is_none())
            .map(|(item, selected)| (&item.guest, &selected.session));
        if let Some(review) = &mut self.switch {
            review.observe(current, &m.pve.items);
            if !review.invalid
                && let Some(browse) = review.browse()
            {
                review.invalid = m.paused
                    || m.pve.updated.is_none()
                    || !browse.matches(&self.list, &m.pve.items, &review.source, &review.target);
            }
        }
    }

    pub(super) fn dismiss_switch(&mut self) -> Option<FocusHandle> {
        match self.switch.take()?.origin {
            Origin::List(offset) => {
                self.list_scroll.set_offset(offset);
                None
            }
            Origin::Jump(previous) | Origin::Overview(previous, _) => Some(previous),
        }
    }
}

impl Dashboard {
    pub(super) fn review_vm_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pve.vm_change.is_some() || self.form.is_some() {
            return;
        }
        let Some(GuestRoute {
            guest,
            session,
            vm: Some(vm),
            ..
        }) = self.pve.route(self.monitor.read(cx))
        else {
            return;
        };
        let warnings = self.switch_warnings(cx);
        let needs_review = !warnings.is_empty();
        self.pve.vm_change = Some(VmChange {
            guest,
            session,
            address: vm.address(),
            warnings,
        });
        if needs_review {
            w.focus(&self.focus, cx);
            cx.notify();
        } else {
            self.finish_vm_change(w, cx);
        }
    }

    fn finish_vm_change(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut change) = self.pve.vm_change.take() else {
            return;
        };
        if !change.matches(self.pve.route(self.monitor.read(cx)).as_ref()) {
            cx.notify();
            return;
        }
        let warnings = self.switch_warnings(cx);
        if has_new_warnings(&change.warnings, &warnings) {
            change.warnings = warnings;
            self.pve.vm_change = Some(change);
        } else if let Some(selected) = &mut self.pve.selected {
            selected.vm = None;
            selected.session = Arc::new(());
            self.reset_inside(cx);
            w.focus(&self.pve.vm_input.read(cx).focus.clone(), cx);
        }
        cx.notify();
    }

    pub(super) fn switch_warnings(&self, cx: &Context<Self>) -> Vec<SharedString> {
        let ssh = self
            .ssh
            .as_ref()
            .and_then(|space| space.read(cx).open_summary());
        [
            ssh.map(|summary| format!("SSH {summary}가 닫히고 입력과 기록이 사라집니다.").into()),
            self.projects.switch_warning().map(Into::into),
            self.files.switch_warning().map(Into::into),
            self.dokploy
                .connected()
                .then(|| "이 창의 Dokploy 연결이 해제됩니다.".into()),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    pub(super) fn choose_guest(&mut self, target: &Guest, w: &mut Window, cx: &mut Context<Self>) {
        self.choose_guest_from(target, None, w, cx);
    }

    fn can_browse(&self, browse: &guest_list::Browse, cx: &Context<Self>) -> bool {
        let p = &self.pve;
        let input = p.search.read(cx);
        self.page == Page::Overview
            && p.jump.is_none()
            && p.pause.is_none()
            && p.pending.is_none()
            && p.vm_change.is_none()
            && p.compare.is_none()
            && self.form.is_none()
            && !p.editing_snapshot()
            && !input.composing()
            && input.text == browse.query
    }

    fn guest_switch_warnings(&self, from_overview: bool, cx: &Context<Self>) -> Vec<SharedString> {
        let mut warnings = self.switch_warnings(cx);
        if from_overview
            && self
                .pve
                .selected
                .as_ref()
                .is_some_and(|s| s.guest.kind == "qemu" && s.vm.is_none())
        {
            let input = self.pve.vm_input.read(cx);
            if input.composing() || !input.text.is_empty() {
                warnings.push("입력 중인 VM SSH 주소가 지워집니다.".into());
            }
        }
        warnings
    }

    pub(super) fn choose_guest_from(
        &mut self,
        target: &Guest,
        browse: Option<&guest_list::Browse>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.monitor.read(cx);
        if let Some(browse) = browse {
            if !self.can_browse(browse, cx)
                || m.paused
                || m.pve.error.is_some()
                || m.pve.updated.is_none()
                || self.pve.current(m).is_none_or(|item| {
                    !browse.matches(&self.pve.list, &m.pve.items, &item.guest, target)
                })
            {
                return;
            }
        } else if self.page != Page::Hosts && self.pve.jump.is_none() {
            return;
        }
        if self.pve.switch.is_some()
            || self.pve.compare.is_some()
            || !m.pve.items.iter().any(|i| &i.guest == target)
        {
            return;
        }
        if let Some(current) = self.pve.current(m)
            && current.guest != *target
            && let Some(selected) = &self.pve.selected
        {
            let warnings = self.guest_switch_warnings(browse.is_some(), cx);
            if !warnings.is_empty() {
                let origin = if let Some(browse) = browse {
                    Origin::Overview(
                        w.focused(cx).unwrap_or_else(|| self.focus.clone()),
                        browse.clone(),
                    )
                } else if let Some(jump) = self.pve.jump.take() {
                    Origin::Jump(jump.previous.unwrap_or_else(|| self.focus.clone()))
                } else {
                    let offset = self.pve.list_scroll.offset();
                    self.pve.list_scroll.set_offset(Default::default());
                    Origin::List(offset)
                };
                self.pve.switch = Some(Review {
                    source: current.guest.clone(),
                    session: Arc::downgrade(&selected.session),
                    target: target.clone(),
                    origin,
                    warnings,
                    invalid: m.pve.error.is_some(),
                });
                w.focus(&self.focus, cx);
                cx.notify();
                return;
            }
        }
        self.open_guest_overview(target, w, cx);
    }

    pub(super) fn cancel_guest_switch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(previous) = self.pve.dismiss_switch() {
            w.focus(&previous, cx);
        }
        cx.notify();
    }

    fn confirm_guest_switch(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.pve.check_switch(self.monitor.read(cx));
        let browse = self.pve.switch.as_ref().and_then(Review::browse);
        if browse.is_some_and(|b| !self.can_browse(b, cx)) {
            self.cancel_guest_switch(w, cx);
            return;
        }
        let warnings = self.guest_switch_warnings(browse.is_some(), cx);
        if let Some(review) = &mut self.pve.switch
            && (review.is_overlay() || self.page == Page::Hosts)
            && !review.invalid
        {
            if has_new_warnings(&review.warnings, &warnings) {
                review.warnings = warnings;
            } else {
                let target = review.target.clone();
                self.pve.dismiss_switch();
                self.open_guest_overview(&target, w, cx);
            }
        }
        cx.notify();
    }

    fn open_guest_overview(&mut self, target: &Guest, w: &mut Window, cx: &mut Context<Self>) {
        let m = self.monitor.read(cx);
        let Some(client) = m.pve.client.as_ref() else {
            return;
        };
        if !m.pve.items.iter().any(|i| i.guest == *target) {
            return;
        }
        let client = Arc::downgrade(client);
        if self
            .pve
            .current(m)
            .is_none_or(|i| i.guest.vmid != target.vmid)
        {
            let enabled = inside_allowed(m, target);
            self.reset_inside(cx);
            self.pve.recalled_vm = None;
            self.pve
                .vm_input
                .update(cx, |input, c| input.set(String::new(), c));
            self.pve.selected = Some(Selection {
                client: client.clone(),
                guest: target.clone(),
                session: Arc::new(()),
                vm: None,
                enabled,
                recovery: guest_recovery::Recovery::new(cx),
            });
        }
        self.navigate(Page::Overview, cx);
        self.pve.recent.record(client, target);
        w.focus(&self.focus, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32) -> Item {
        serde_json::from_value(serde_json::json!({
            "type": "qemu", "node": "lab", "vmid": id, "name": "worker", "status": "running"
        }))
        .unwrap()
    }

    fn review(session: &Arc<()>) -> Review {
        Review {
            source: item(701).guest,
            session: Arc::downgrade(session),
            target: item(702).guest,
            origin: Origin::List(Default::default()),
            warnings: vec![],
            invalid: false,
        }
    }

    #[test]
    fn new_risks_require_review_even_when_the_number_of_warnings_stays_the_same() {
        let shown = ["배포 진행 중".into(), "SSH 종료".into()];
        assert!(has_new_warnings(
            &shown,
            &["결과 미확인".into(), "SSH 종료".into()]
        ));
        assert!(has_new_warnings(&[], &shown));
        assert!(!has_new_warnings(
            &shown,
            &["SSH 종료".into(), "배포 진행 중".into()]
        ));
        assert!(!has_new_warnings(&shown, &["SSH 종료".into()]));
        assert!(!has_new_warnings(&shown, &[]));
    }

    #[test]
    fn changing_vm_address_requires_the_same_session_guest_and_endpoint() {
        let active = Arc::new(());
        let other = Arc::new(());
        let route = GuestRoute {
            client: std::sync::Weak::new(),
            guest: item(701).guest,
            vm: Some(Vm::parse("user@192.0.2.1").unwrap()),
            session: Arc::downgrade(&active),
        };
        let change = VmChange {
            session: route.session.clone(),
            guest: route.guest.clone(),
            address: "user@192.0.2.1:22".into(),
            warnings: vec![],
        };
        assert!(change.matches(Some(&route)));
        assert!(!change.matches(None));
        for changed in [
            GuestRoute {
                session: Arc::downgrade(&other),
                ..route.clone()
            },
            GuestRoute {
                guest: item(702).guest,
                ..route.clone()
            },
            GuestRoute {
                vm: Some(Vm::parse("user@192.0.2.1:2222").unwrap()),
                ..route.clone()
            },
            GuestRoute { vm: None, ..route },
        ] {
            assert!(!change.matches(Some(&changed)));
        }
    }

    #[test]
    fn usage_change_is_safe_but_reusing_a_guest_number_cancels_the_review() {
        let session = Arc::new(());
        let mut pending = review(&session);
        let current = item(701);
        let mut target = item(702);
        let observe = |p: &mut Review, other: &Item| {
            p.observe(
                Some((&current.guest, &session)),
                std::slice::from_ref(other),
            );
        };
        target.mem = Some(123456);
        observe(&mut pending, &target);
        assert!(!pending.invalid);
        target.guest.name = "other".into();
        observe(&mut pending, &target);
        assert!(pending.invalid);
        observe(&mut pending, &item(702));
        assert!(pending.invalid);
    }

    #[test]
    fn switch_confirmation_expires_if_source_or_target_changes_before_acceptance() {
        let session = Arc::new(());
        let source = item(701).guest;
        let items = [item(702)];
        for change_target in [false, true] {
            for field in ["kind", "node", "status"] {
                let mut pending = review(&session);
                let mut candidate = item(702);
                let mut current = source.clone();
                let changed = if change_target {
                    &mut candidate.guest
                } else {
                    &mut current
                };
                match field {
                    "kind" => changed.kind = "lxc".into(),
                    "node" => changed.node = "other".into(),
                    _ => changed.status = "stopped".into(),
                }
                pending.observe(Some((&current, &session)), &[candidate]);
                assert!(pending.invalid, "target={change_target}, {field}");
                pending.observe(Some((&source, &session)), &items);
                assert!(pending.invalid);
            }
        }
    }

    #[test]
    fn new_session_or_interrupted_connection_needs_a_new_decision() {
        let session = Arc::new(());
        let other = Arc::new(());
        let source = item(701).guest;
        let items = [item(702)];
        for current in [Some((&source, &other)), None] {
            let mut pending = review(&session);
            pending.observe(current, &items);
            pending.observe(Some((&source, &session)), &items);
            assert!(pending.invalid);
        }
    }
}
