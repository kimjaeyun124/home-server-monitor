//! 현재 Proxmox 목록만 검색한다. 대상 전환과 작업 손실 확인은 서버 목록의 경로로 넘긴다.
use super::*;

pub(super) struct Jump {
    client: std::sync::Weak<Client>,
    search: Entity<Input>,
    list: GuestList,
    pub(super) previous: Option<FocusHandle>,
    scroll: gpui::ScrollHandle,
    reveal: std::cell::Cell<bool>,
}

fn shortcut(e: &KeyDownEvent) -> bool {
    let k = &e.keystroke;
    let m = k.modifiers;
    k.key == "j" && m.platform && !m.shift && !m.alt && !m.control
}

fn visible(list: &GuestList, items: &[Item], query: &str, target: &Guest) -> bool {
    let matches = list.select(items, query);
    matches[list.range(matches.len())]
        .iter()
        .any(|i| &i.guest == target)
}

fn reset_results(list: &mut GuestList, items: &[Item], query: &str, composing: bool) {
    list.search_changed(items, if composing { "" } else { query });
    // 빠른 찾기에서는 검색어 없이 필터만으로 대상을 하나로 좁힐 수도 있다.
    if !composing
        && query.trim().is_empty()
        && (!list.kind.is_empty() || list.state != StatusFilter::All)
        && let [only] = list.select(items, query).as_slice()
    {
        list.cursor = Some(only.guest.clone());
    }
}

impl Dashboard {
    pub(in crate::dashboard) fn can_find_guest(&self, m: &Monitor) -> bool {
        let p = &self.pve;
        m.pve.active
            && m.pve.client.is_some()
            && m.pve.updated.is_some()
            && !m.paused
            && m.pve.error.is_none()
            && self.form.is_none()
            && p.compare.is_none()
            && p.switch.is_none()
            && p.vm_change.is_none()
            && p.pending.is_none()
            && !p.editing_snapshot()
            && match self.page {
                Page::Hosts | Page::Proxmox | Page::Overview | Page::Storage => true,
                Page::Docker => !self.guest_tools.reviewing_control(),
                Page::Deployments => !self.delivery.api() && !self.projects.showing_form(),
                _ => false,
            }
    }

    pub(in crate::dashboard) fn guest_jump_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        row()
            .id("find-guest")
            .gap(px(3.))
            .rounded(px(5.))
            .h(px(24.))
            .px(px(5.))
            .role(gpui::Role::Button)
            .aria_label("게스트 빠른 찾기 ⌘J")
            .bg(rgb(0xffffff))
            .border_1()
            .border_color(rgb(LINE))
            .cursor_pointer()
            .hover(|s| s.bg(rgb(BLUE_BG)))
            .child(icon(
                "M17 17l5 5 M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0",
                MUTED,
                13.,
            ))
            .child(label("⌘J", 11., MUTED))
            .tooltip(|_, cx| cx.new(|_| ToolLabel("게스트 빠른 찾기  ⌘J".into())).into())
            .on_click(cx.listener(|this, _, w, cx| {
                cx.stop_propagation();
                this.open_jump(w, cx);
            }))
    }

    fn open_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let m = self.monitor.read(cx);
        if self.pve.jump.is_some() || !self.can_find_guest(m) {
            return;
        }
        let Some(client) = m.pve.client.as_ref().map(Arc::downgrade) else {
            return;
        };
        let search = Input::new(cx, "이름 · #번호 · 태그 · 노드", "", false);
        cx.observe(&search, |this, field, cx| {
            if let Some(jump) = &mut this.pve.jump
                && jump.search == field
            {
                jump.reset(&this.monitor.read(cx).pve.items, field.read(cx));
                cx.notify();
            }
        })
        .detach();
        let previous = w.focused(cx);
        w.focus(&search.read(cx).focus.clone(), cx);
        self.pve.jump = Some(Jump {
            client,
            search,
            previous,
            list: GuestList::default(),
            scroll: Default::default(),
            reveal: Default::default(),
        });
        cx.notify();
    }

    fn close_jump(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(jump) = self.pve.jump.take() {
            w.focus(jump.previous.as_ref().unwrap_or(&self.focus), cx);
            cx.notify();
        }
    }

    fn filter_jump(
        &mut self,
        update: impl FnOnce(&mut GuestList),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.monitor.read(cx);
        let Some(jump) = &mut self.pve.jump else {
            return;
        };
        if !jump.available(m) {
            return;
        }
        let input = jump.search.read(cx);
        update(&mut jump.list);
        jump.reset(&m.pve.items, input);
        w.focus(&input.focus.clone(), cx);
        cx.notify();
    }

    fn jump_to(&mut self, target: &Guest, w: &mut Window, cx: &mut Context<Self>) {
        let Some(jump) = &self.pve.jump else { return };
        let m = self.monitor.read(cx);
        let field = jump.search.read(cx);
        // 클릭 직전에 같은 번호가 재사용되거나 현재 검색 결과에서 빠진 경우 열지 않는다.
        if !jump.available(m)
            || !self.can_find_guest(m)
            || field.composing()
            || !visible(&jump.list, &m.pve.items, &field.text, target)
        {
            return;
        }
        // 전환 확인을 취소할 수 있도록 기존 탭과 입력 상태를 유지한다.
        self.choose_guest(target, w, cx);
    }

    pub(super) fn guest_jump_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if shortcut(e) && (self.pve.jump.is_some() || self.can_find_guest(self.monitor.read(cx))) {
            if !e.is_held {
                if self.pve.jump.is_some() {
                    self.close_jump(w, cx);
                } else {
                    self.open_jump(w, cx);
                }
            }
            cx.stop_propagation();
            return true;
        }
        let Some(jump) = &mut self.pve.jump else {
            return false;
        };
        let input = jump.search.read(cx);
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        // 조합과 일반 입력은 검색창에서 처리하고, 아래 화면의 단축키는 실행하지 않는다.
        if input.composing()
            || !input.focus.is_focused(w)
            || mods.alt
            || mods.platform
            || mods.control
            || mods.shift
        {
            return true;
        }
        match key {
            "escape" if !e.is_held => self.close_jump(w, cx),
            "up" | "down" => {
                let rows = jump
                    .list
                    .select(&self.monitor.read(cx).pve.items, &input.text);
                jump.list.step(&rows, key == "up");
                jump.reveal.set(true);
                cx.notify();
            }
            "enter" if !e.is_held => {
                let rows = jump
                    .list
                    .select(&self.monitor.read(cx).pve.items, &input.text);
                if let Some(i) = jump.list.pointed(&rows) {
                    let target = rows[i].guest.clone();
                    self.jump_to(&target, w, cx);
                }
            }
            "tab" | "enter" | "escape" => {}
            _ => return true,
        }
        cx.stop_propagation();
        true
    }
}

impl Jump {
    fn reset(&mut self, items: &[Item], input: &Input) {
        reset_results(&mut self.list, items, &input.text, input.composing());
        self.scroll.set_offset(Default::default());
        self.reveal.set(false);
    }

    pub(super) fn available(&self, m: &Monitor) -> bool {
        m.pve.active
            && m.pve.updated.is_some()
            && !m.paused
            && m.pve.error.is_none()
            && m.pve
                .client
                .as_ref()
                .is_some_and(|client| self.client.ptr_eq(&Arc::downgrade(client)))
    }

    fn filters(&self, cx: &Context<Dashboard>) -> Div {
        let option = |id: (&'static str, usize), title, active| {
            button(id, title, active)
                .h(px(26.))
                .px(px(9.))
                .role(gpui::Role::Button)
                .aria_label(title)
        };
        let kinds = [("", "전체"), ("qemu", "VM"), ("lxc", "LXC")];
        let kind_buttons = kinds.into_iter().enumerate().map(|(i, (kind, title))| {
            option(("jump-kind", i), title, self.list.kind == kind).on_click(cx.listener(
                move |this, _, w, cx| {
                    this.filter_jump(|list| list.kind = kind, w, cx);
                },
            ))
        });
        let state_buttons =
            StatusFilter::OPTIONS
                .into_iter()
                .enumerate()
                .map(|(i, (state, title))| {
                    option(("jump-state", i), title, self.list.state == state).on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.filter_jump(|list| list.state = state, w, cx);
                        }),
                    )
                });
        row()
            .flex_shrink_0()
            .gap(px(4.))
            .children(kind_buttons)
            .child(row().ml_auto().gap(px(4.)).children(state_buttons))
    }

    fn result(
        &self,
        item: &Item,
        current: bool,
        pointed: bool,
        reveal: bool,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let g = &item.guest;
        let target = g.clone();
        let (status, color) = match g.status.as_str() {
            _ if item.lock.is_some() => ("잠금", ORANGE),
            "running" => ("실행 중", GREEN),
            "stopped" => ("정지", MUTED),
            state => (state, MUTED),
        };
        let full = g.label();
        row()
            .id((gpui::ElementId::from("jump-result"), full.clone()))
            .role(gpui::Role::Button)
            .aria_label(format!("{full}  {status}"))
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(full.clone().into())).into())
            .gap(px(10.))
            .rounded(px(7.))
            .h(px(47.))
            .flex_shrink_0()
            .px(px(10.))
            .cursor_pointer()
            .when(pointed, |r| {
                r.bg(rgb(BLUE_BG)).border_1().border_color(rgb(CPU))
            })
            .when(pointed && reveal, |r| {
                r.relative().child(reveal_row(self.scroll.clone()))
            })
            .when(!pointed, |r| r.hover(|s| s.bg(rgb(0xf1f5fb))))
            .child(
                label(guest_badge(g), 12., CPU)
                    .w(px(76.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .child(bold(guest_name(g).to_owned(), 14.).truncate())
                    .child(label(g.node.clone(), 11., MUTED).truncate()),
            )
            .when(current, |r| r.child(label("현재", 11., CPU)))
            .child(dot(color))
            .child(label(status.to_owned(), 12., color).w(px(52.)).truncate())
            .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                if event.click_count() == 1 {
                    this.jump_to(&target, w, cx);
                }
            }))
    }

    pub(super) fn sync_page(&mut self, items: &[Item], cx: &gpui::App) {
        let input = self.search.read(cx);
        if !input.composing() && self.list.clamp_after_refresh(items, &input.text) {
            self.scroll.set_offset(Default::default());
            self.reveal.set(false);
        }
    }

    fn page(&self, title: &'static str, page: usize, cx: &Context<Dashboard>) -> Stateful<Div> {
        button(title, title, false).on_click(cx.listener(move |this, _, w, cx| {
            if let Some(jump) = &mut this.pve.jump {
                jump.list.page = page;
                jump.list.cursor = None;
                jump.scroll.set_offset(Default::default());
                w.focus(&jump.search.read(cx).focus.clone(), cx);
                cx.notify();
            }
        }))
    }

    pub(super) fn view(
        &self,
        m: &Monitor,
        current: Option<&Item>,
        w: &Window,
        cx: &Context<Dashboard>,
    ) -> Div {
        let rows = self.list.select(&m.pve.items, &self.search.read(cx).text);
        let range = self.list.range(rows.len());
        let page = range.start / PAGE_SIZE;
        let pointed = self.list.pointed(&rows);
        let reveal = self.reveal.take();
        let close = || cx.listener(|this, _: &ClickEvent, w, cx| this.close_jump(w, cx));
        // 검색 결과가 줄어도 입력란과 첫 행의 위치를 유지한다.
        let top = ((w.viewport_size().height - px(484.)) / 2.).max(px(16.));
        let panel = card()
            .w(px(530.))
            .max_w(relative(0.92))
            .max_h(relative(1.))
            .overflow_hidden()
            .p(px(14.))
            .gap(px(8.))
            .child(
                row()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .child(bold("게스트 빠른 찾기", 16.))
                    .child(label(format!("{}대", rows.len()), 12., MUTED))
                    .child(
                        label(m.pve.name().to_owned(), 12., MUTED)
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        button("close-guest-jump", "닫기  Esc", false)
                            .ml_auto()
                            .on_click(close()),
                    ),
            )
            .child(self.search.clone())
            .child(self.filters(cx))
            .child(
                col()
                    .id("guest-jump-results")
                    .max_h(px(297.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .gap(px(3.))
                    .when(rows.is_empty(), |r| {
                        let message = if m.pve.items.is_empty() {
                            "조회 가능한 게스트가 없습니다."
                        } else if !self.list.kind.is_empty() || self.list.state != StatusFilter::All
                        {
                            "검색 결과가 없습니다. ‘전체’와 ‘모든 상태’로 필터를 해제하세요."
                        } else {
                            "일치하는 게스트가 없습니다. 검색어를 확인하세요."
                        };
                        r.child(label(message, 13., MUTED).p(px(18.)))
                    })
                    .children(range.clone().map(|i| {
                        let item = rows[i];
                        self.result(
                            item,
                            current.is_some_and(|c| c.guest == item.guest),
                            Some(i) == pointed,
                            reveal,
                            cx,
                        )
                    })),
            )
            .child(
                row()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .pt(px(5.))
                    .flex_shrink_0()
                    .child(label("↑↓ 선택", 12., MUTED).flex_shrink_0())
                    .when_some(pointed, |bar, idx| {
                        let g = &rows[idx].guest;
                        bar.child(
                            label(
                                format!("↵ {}  ·  {}", guest_badge(g), guest_name(g)),
                                12.,
                                CPU,
                            )
                            .ml(px(12.))
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                        )
                    })
                    .child(div().ml_auto())
                    .when(page > 0, |el| {
                        el.child(self.page("이전", page.saturating_sub(1), cx))
                    })
                    .when(rows.len() > PAGE_SIZE, |el| {
                        el.child(label(
                            format!("{}–{} / {}", range.start + 1, range.end, rows.len()),
                            12.,
                            INK,
                        ))
                    })
                    .when(range.end < rows.len(), |el| {
                        el.child(self.page("다음", page + 1, cx))
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x142133).alpha(0.35))
            .flex()
            .items_start()
            .pt(top)
            .pb(px(16.))
            .justify_center()
            .child(
                div()
                    .id("dismiss-guest-jump")
                    .absolute()
                    .inset_0()
                    .on_click(close()),
            )
            .child(panel.occlude())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u32) -> Item {
        serde_json::from_value(serde_json::json!({
            "node":"lab", "vmid":id, "name":"api","type":"qemu",
            "status":"running","tags":"web;prod"
        }))
        .unwrap()
    }

    #[test]
    fn narrowing_with_filters_alone_marks_only_a_unique_guest() {
        let mut items = [item(110), item(111), item(112)];
        items[1].guest.kind = "lxc".into();
        items[2].guest.kind = "lxc".into();
        items[2].guest.status = "stopped".into();
        let mut list = GuestList {
            kind: "lxc",
            state: StatusFilter::Stopped,
            page: 1,
            cursor: Some(items[0].guest.clone()),
            ..Default::default()
        };
        reset_results(&mut list, &items, "  ", false);
        assert_eq!(list.page, 0);
        assert!(list.cursor.as_ref() == Some(&items[2].guest));
        list.state = StatusFilter::All;
        reset_results(&mut list, &items, "", false);
        assert!(list.cursor.is_none());
        list.kind = "qemu";
        reset_results(&mut list, &items, "", false);
        assert!(list.cursor.as_ref() == Some(&items[0].guest));
        list.kind = "";
        reset_results(&mut list, &items[..1], "", false);
        assert!(list.cursor.is_none());
    }

    #[test]
    fn jump_respects_composition_and_rechecks_the_lock_on_refresh() {
        let mut items = [item(110), item(111)];
        items[0].lock = Some("backup".into());
        let mut list = GuestList {
            state: StatusFilter::Locked,
            ..Default::default()
        };
        for query in ["", "node:lab tag:web"] {
            reset_results(&mut list, &items, query, true);
            assert!(list.cursor.is_none());
        }
        reset_results(&mut list, &items, "tag:dev", false);
        assert!(list.cursor.is_none());
        let query = "node:lab tag:web";
        reset_results(&mut list, &items, query, false);
        let target = list.cursor.as_ref().unwrap();
        assert_eq!(target.vmid, 110);
        assert!(visible(&list, &items, query, target));
        items[0].lock = None;
        items[1].lock = Some("backup".into());
        assert!(!visible(&list, &items, query, target));
        assert_eq!(list.pointed(&list.select(&items, query)), None);
    }

    #[test]
    fn jump_requires_a_target_on_the_current_page_that_still_matches() {
        let mut items: Vec<_> = (0..=PAGE_SIZE as u32).map(item).collect();
        let target = items.last().unwrap().guest.clone();
        let mut list = GuestList::default();
        assert!(!visible(&list, &items, "api", &target));
        list.page = 1;
        assert!(visible(&list, &items, "api tag:prod", &target));
        items.last_mut().unwrap().tags = Some("dev".into());
        assert!(!visible(&list, &items, "api tag:prod", &target));
        items.pop();
        assert!(!visible(&list, &items, "api", &target));
    }

    #[test]
    fn changes_in_resource_usage_do_not_move_a_jump_to_a_replacement_guest() {
        let list = GuestList::default();
        let mut items = [item(110)];
        let target = items[0].guest.clone();
        items[0].cpu = Some(0.22);
        assert!(visible(&list, &items, "#110", &target));
        for property in [0, 1, 2, 3] {
            items[0] = item(110);
            let guest = &mut items[0].guest;
            match property {
                0 => guest.node = "other".into(),
                1 => guest.kind = "lxc".into(),
                2 => guest.name = "new".into(),
                _ => guest.status = "stopped".into(),
            }
            assert!(!visible(&list, &items, "#110", &target));
        }
    }

    #[test]
    fn regular_text_and_other_shortcuts_are_not_guest_jump_requests() {
        let is_jump = |key| {
            shortcut(&KeyDownEvent {
                keystroke: gpui::Keystroke::parse(key).unwrap(),
                is_held: false,
                prefer_character_input: false,
            })
        };
        assert!(is_jump("cmd-j"));
        for key in ["j", "ctrl-j", "cmd-shift-j", "alt-cmd-j", "cmd-f"] {
            assert!(!is_jump(key));
        }
    }
}
