//! 현재 Proxmox 목록만 검색한다. 대상 전환과 작업 손실 확인은 서버 목록의 경로로 넘긴다.
use super::*;
use std::time::Instant;

// 대상 지정 시에는 부팅 연속성을 확인할 기준만 남긴다. 주소는 사용자가 따로 선택한다.
pub(super) struct VmVisit {
    guest: Guest,
    measured: Instant,
    uptime: u64,
    pub(super) address: Option<Vm>,
}

impl VmVisit {
    fn sample(item: &Item, measured: Instant) -> Option<Self> {
        let guest = &item.guest;
        if guest.kind != "qemu"
            || guest.status != "running"
            || guest.name.trim().is_empty()
            || item.lock.is_some()
        {
            return None;
        }
        Some(Self {
            guest: guest.clone(),
            measured,
            uptime: item.uptime.filter(|seconds| *seconds > 0)?,
            address: None,
        })
    }

    fn continued_uptime(&self, item: &Item, measured: Instant) -> Option<u64> {
        let elapsed = measured.checked_duration_since(self.measured)?;
        let uptime = item.uptime?;
        let advance = uptime.checked_sub(self.uptime)?;
        // 부팅 ID가 없으므로 두 조회 사이에 재부팅했을 수 있는 짧은 가동 시간도 제외한다.
        // 측정 간격과 증가량이 한 갱신 주기(5초) 이상 어긋나도 이전 주소를 신뢰하지 않는다.
        if self.guest != item.guest
            || item.lock.is_some()
            || uptime <= elapsed.as_secs()
            || advance.abs_diff(elapsed.as_secs()) >= 5
            || (elapsed.is_zero() && advance != 0)
        {
            return None;
        }
        Some(uptime)
    }
}

#[derive(Default)]
pub(super) struct Recent {
    client: std::sync::Weak<Client>,
    guests: Vec<Guest>,
    vms: Vec<VmVisit>,
}

impl Recent {
    pub(super) fn record(&mut self, client: std::sync::Weak<Client>, guest: &Guest) {
        if !self.client.ptr_eq(&client) {
            self.guests.clear();
            self.vms.clear();
            self.client = client;
        }
        self.guests.retain(|g| g.vmid != guest.vmid);
        self.guests.insert(0, guest.clone());
        self.guests.truncate(3);
        self.vms.retain(|vm| {
            if vm.guest.vmid == guest.vmid {
                return vm.guest == *guest;
            }
            vm.address.is_some() && self.guests.iter().any(|g| same_guest(g, &vm.guest))
        });
    }

    pub(super) fn sync(&mut self, state: &State) {
        if !state.active
            || !state
                .client
                .as_ref()
                .is_some_and(|c| self.client.ptr_eq(&Arc::downgrade(c)))
        {
            *self = Self::default();
            return;
        }
        // 한 번 사라진 게스트는 같은 번호와 이름으로 돌아와도 새로 열어야 한다.
        self.guests
            .retain(|g| state.items.iter().any(|i| same_guest(g, &i.guest)));
        self.vms.retain_mut(|vm| {
            if state.error.is_none()
                && let Some(at) = state.inventory_at()
                && let Some(item) = state.items.iter().find(|i| i.guest == vm.guest)
                && let Some(uptime) = vm.continued_uptime(item, at)
            {
                vm.uptime = uptime;
                vm.measured = at;
                return true;
            }
            false
        });
    }

    pub(super) fn remove_vm(&mut self, guest: &Guest) {
        self.vms.retain(|vm| vm.guest != *guest);
    }

    fn visit_time(&self, state: &State, item: &Item) -> Option<Instant> {
        if !state.active
            || state.error.is_some()
            || !self.client.ptr_eq(&Arc::downgrade(state.client.as_ref()?))
            || !self
                .guests
                .iter()
                .any(|guest| same_guest(guest, &item.guest))
        {
            return None;
        }
        state.inventory_at()
    }

    pub(super) fn bind_vm(&mut self, state: &State, item: &Item, target: &Vm) {
        // 다른 주소를 지정하면 이전 주소의 기억 선택을 새 주소에 넘기지 않는다.
        if self
            .vm_visit(state, item)
            .and_then(|visit| visit.address.as_ref())
            .is_some_and(|vm| vm.address() == target.address())
        {
            return;
        }
        self.remove_vm(&item.guest);
        if let Some(at) = self.visit_time(state, item)
            && let Some(visit) = VmVisit::sample(item, at)
        {
            self.vms.push(visit);
        }
    }

    pub(super) fn vm_visit(&self, state: &State, item: &Item) -> Option<&VmVisit> {
        let at = self.visit_time(state, item)?;
        self.vms
            .iter()
            .find(|vm| vm.continued_uptime(item, at).is_some())
    }

    pub(super) fn remember_vm(&mut self, guest: &Guest, address: Option<Vm>) {
        if let Some(vm) = self.vms.iter_mut().find(|vm| &vm.guest == guest) {
            vm.address = address;
        }
    }

    // 현재 목록의 행만 이동해 페이지 크기와 총개수, 키보드 이동 순서를 일치시킨다.
    fn promote(&self, rows: &mut [&Item], current: Option<&Item>) -> usize {
        let mut count = 0;
        for guest in self.guests.iter().rev() {
            if let Some(i) = rows.iter().position(|item| same_guest(&item.guest, guest)) {
                rows[..=i].rotate_right(1);
                count += 1;
            }
        }
        if let Some(current) = current
            && let Some(i) = rows[..count]
                .iter()
                .position(|item| item.guest == current.guest)
        {
            rows[i..count].rotate_left(1);
        }
        count
    }
}

pub(super) struct Jump {
    client: std::sync::Weak<Client>,
    results: Option<Arc<()>>,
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

fn visible(list: &GuestList, matches: &[&Item], target: &Guest) -> bool {
    matches[list.range(matches.len())]
        .iter()
        .any(|i| &i.guest == target)
}

fn show_recent(list: &GuestList, query: &str, composing: bool) -> bool {
    !composing && query.trim().is_empty() && list.kind.is_empty() && list.state == StatusFilter::All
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
            && m.pve.current_inventory(m.paused)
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
                let m = this.monitor.read(cx);
                if jump.available(m) {
                    jump.reset(&m.pve.items, field.read(cx));
                }
                cx.notify();
            }
        })
        .detach();
        let previous = w.focused(cx);
        w.focus(&search.read(cx).focus.clone(), cx);
        self.pve.jump = Some(Jump {
            client,
            results: Some(Arc::new(())),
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
        results: &std::sync::Weak<()>,
        update: impl FnOnce(&mut GuestList),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.monitor.read(cx);
        let Some(jump) = &mut self.pve.jump else {
            return;
        };
        if results.upgrade().is_none() || !jump.available(m) {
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
        if !jump.available(m) || !self.can_find_guest(m) || field.composing() {
            return;
        }
        let (rows, _) = jump.rows(m, &self.pve, field);
        if !visible(&jump.list, &rows, target) {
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
        let Some(jump) = &self.pve.jump else {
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
            "up" | "down" | "enter" => {
                let (rows, _) = jump.rows(self.monitor.read(cx), &self.pve, input);
                if key == "enter" {
                    if !e.is_held
                        && let Some(i) = jump.list.pointed(&rows)
                    {
                        let target = rows[i].guest.clone();
                        self.jump_to(&target, w, cx);
                    }
                } else if let Some(jump) = &mut self.pve.jump {
                    jump.list.step(&rows, key == "up");
                    jump.reveal.set(true);
                    cx.notify();
                }
            }
            "tab" | "escape" => {}
            _ => return true,
        }
        cx.stop_propagation();
        true
    }
}

impl Jump {
    fn rows<'a>(&self, m: &'a Monitor, panel: &Panel, input: &Input) -> (Vec<&'a Item>, usize) {
        if !self.available(m) {
            return (Vec::new(), 0);
        }
        let mut rows = self.list.select(&m.pve.items, &input.text);
        let recent = if show_recent(&self.list, &input.text, input.composing())
            && self.client.ptr_eq(&panel.recent.client)
        {
            panel.recent.promote(&mut rows, panel.current(m))
        } else {
            0
        };
        (rows, recent)
    }

    fn reset(&mut self, items: &[Item], input: &Input) {
        reset_results(&mut self.list, items, &input.text, input.composing());
        self.scroll.set_offset(Default::default());
        self.reveal.set(false);
    }

    fn same_connection(&self, m: &Monitor) -> bool {
        m.pve.active
            && !m.paused
            && m.pve
                .client
                .as_ref()
                .is_some_and(|client| self.client.ptr_eq(&Arc::downgrade(client)))
    }

    fn available(&self, m: &Monitor) -> bool {
        self.results.is_some() && self.same_connection(m) && m.pve.current_inventory(m.paused)
    }

    pub(super) fn recovering(&self) -> bool {
        self.results.is_none()
    }

    pub(super) fn sync_connection(&mut self, m: &Monitor) -> bool {
        if !self.same_connection(m) {
            return false;
        }
        if m.pve.current_inventory(m.paused) {
            self.results.get_or_insert_with(Arc::default);
            return true;
        }
        if m.pve.error != Some(crate::proxmox_targets::management::CONNECTION_ERROR) {
            return false;
        }
        // 주소·번호가 같아도 재연결 전에 선택한 대상과 이전 행의 클릭은 무효다.
        if self.results.take().is_some() {
            self.list.cursor = None;
            self.list.page = 0;
            self.scroll.set_offset(Default::default());
            self.reveal.set(false);
        }
        true
    }

    fn result_lifetime(&self) -> std::sync::Weak<()> {
        self.results
            .as_ref()
            .map(Arc::downgrade)
            .unwrap_or_default()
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
            let results = self.result_lifetime();
            option(("jump-kind", i), title, self.list.kind == kind).on_click(cx.listener(
                move |this, _, w, cx| {
                    this.filter_jump(&results, |list| list.kind = kind, w, cx);
                },
            ))
        });
        let state_buttons =
            StatusFilter::OPTIONS
                .into_iter()
                .enumerate()
                .map(|(i, (state, title))| {
                    let results = self.result_lifetime();
                    option(("jump-state", i), title, self.list.state == state).on_click(
                        cx.listener(move |this, _, w, cx| {
                            this.filter_jump(&results, |list| list.state = state, w, cx);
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
        recent: bool,
        pointed: bool,
        reveal: bool,
        cx: &Context<Dashboard>,
    ) -> Stateful<Div> {
        let g = &item.guest;
        let target = g.clone();
        let results = self.result_lifetime();
        let (status, color) = match g.status.as_str() {
            _ if item.lock.is_some() => ("잠금", ORANGE),
            "running" => ("실행 중", GREEN),
            "stopped" => ("정지", MUTED),
            state => (state, MUTED),
        };
        let full = g.label();
        let prefix = if recent { "최근  " } else { "" };
        row()
            .id((gpui::ElementId::from("jump-result"), full.clone()))
            .role(gpui::Role::Button)
            .aria_label(format!("{prefix}{full}  {status}"))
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
                col()
                    .w(px(76.))
                    .flex_shrink_0()
                    .child(label(guest_badge(g), 12., CPU).font_weight(FontWeight::SEMIBOLD))
                    .when(recent, |r| r.child(label("최근", 11., MUTED))),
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
                if event.click_count() == 1 && results.upgrade().is_some() {
                    this.jump_to(&target, w, cx);
                }
            }))
    }

    pub(super) fn sync_page(&mut self, items: &[Item], cx: &gpui::App) {
        let input = self.search.read(cx);
        if self
            .list
            .cursor
            .as_ref()
            .is_some_and(|target| !items.iter().any(|i| &i.guest == target))
        {
            self.list.cursor = None;
        }
        if !input.composing() && self.list.clamp_after_refresh(items, &input.text) {
            self.scroll.set_offset(Default::default());
            self.reveal.set(false);
        }
    }

    fn page(&self, title: &'static str, page: usize, cx: &Context<Dashboard>) -> Stateful<Div> {
        let results = self.result_lifetime();
        button(title, title, false).on_click(cx.listener(move |this, _, w, cx| {
            if results.upgrade().is_some()
                && let Some(jump) = &mut this.pve.jump
            {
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
        panel: &Panel,
        w: &Window,
        cx: &Context<Dashboard>,
    ) -> Div {
        let current = panel.current(m);
        let ready = self.available(m);
        let (rows, recent) = self.rows(m, panel, self.search.read(cx));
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
                    .when(ready, |r| {
                        r.child(label(format!("{}대", rows.len()), 12., MUTED))
                    })
                    .when(!ready, |r| {
                        r.child(
                            label("목록 재조회 중", 12., ORANGE)
                                .id("guest-jump-recovery")
                                .role(gpui::Role::Status)
                                .aria_label("목록 재조회 중"),
                        )
                    })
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
            .when(ready, |v| v.child(self.filters(cx)))
            .child(
                col()
                    .id("guest-jump-results")
                    .max_h(px(297.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .gap(px(3.))
                    .when(rows.is_empty(), |r| {
                        let message = if !ready {
                            "서버에 다시 연결하면 입력한 검색어와 필터로 새 목록을 표시합니다."
                        } else if m.pve.items.is_empty() {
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
                            i < recent,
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
                    .child(
                        label(if ready { "↑↓ 선택" } else { "Esc 닫기" }, 12., MUTED)
                            .flex_shrink_0(),
                    )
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
    use std::time::Duration;

    fn item(id: u32) -> Item {
        serde_json::from_value(serde_json::json!({
            "node":"lab", "vmid":id, "name":"api","type":"qemu",
            "status":"running","tags":"web;prod"
        }))
        .unwrap()
    }

    fn client() -> Arc<Client> {
        let profile = Profile::new(
            "https://lab.invalid:8006",
            "viewer@pve!sample",
            "00000000-0000-0000-0000-000000000000",
        );
        Arc::new(Client::new(&profile).unwrap())
    }

    fn vm_selection() -> (State, Recent, Vm) {
        let client = client();
        let mut state = State::default();
        state.active = true;
        state.client = Some(client.clone());
        let mut items: Vec<_> = (110..114).map(item).collect();
        for item in &mut items {
            item.uptime = Some(100);
        }
        state.accept_test_inventory(items, Instant::now());
        let mut recent = Recent::default();
        recent.record(Arc::downgrade(&client), &state.items[0].guest);
        let vm = Vm::parse("dev@192.0.2.23").unwrap();
        recent.bind_vm(&state, &state.items[0], &vm);
        (state, recent, vm)
    }

    fn remembered(recent: &Recent, state: &State) -> Option<String> {
        recent
            .vm_visit(state, &state.items[0])?
            .address
            .as_ref()
            .map(Vm::address)
    }

    #[test]
    fn remembering_a_vm_requires_consent_for_each_bound_address() {
        let (state, mut recent, vm) = vm_selection();
        let item = &state.items[0];
        assert!(recent.vm_visit(&state, item).unwrap().address.is_none());
        let client = Arc::downgrade(state.client.as_ref().unwrap());
        recent.record(client.clone(), &state.items[1].guest);
        recent.record(client, &item.guest);
        assert!(recent.vm_visit(&state, item).is_none());
        recent.bind_vm(&state, item, &vm);
        recent.remember_vm(&item.guest, Some(vm));
        let same = Vm::parse("dev@192.0.2.23:22").unwrap();
        recent.bind_vm(&state, item, &same);
        assert_eq!(remembered(&recent, &state), Some(same.address()));

        let other = Vm::parse("dev@192.0.2.23:2222").unwrap();
        recent.bind_vm(&state, item, &other);
        assert_eq!(remembered(&recent, &state), None);
        recent.remember_vm(&item.guest, Some(other.clone()));
        assert_eq!(remembered(&recent, &state), Some(other.address()));
        recent.remember_vm(&item.guest, None);
        recent.bind_vm(&state, item, &other);
        assert_eq!(remembered(&recent, &state), None);
    }

    #[test]
    fn remembered_address_follows_only_the_same_vm_while_it_remains_recent() {
        let (mut state, mut recent, vm) = vm_selection();
        let client = Arc::downgrade(state.client.as_ref().unwrap());
        recent.remember_vm(&state.items[0].guest, Some(vm.clone()));
        for index in [1, 2, 1] {
            let other = &state.items[index];
            recent.record(client.clone(), &other.guest);
            assert!(recent.vm_visit(&state, other).is_none());
        }
        let mut next = state.items.clone();
        next[0].uptime = Some(105);
        next[0].mem = Some(4096);
        state.accept_test_inventory(next, state.inventory_at().unwrap() + Duration::from_secs(5));
        recent.sync(&state);
        recent.record(client.clone(), &state.items[0].guest);
        assert_eq!(remembered(&recent, &state), Some(vm.address()));
        for index in [1, 2, 3, 0] {
            recent.record(client.clone(), &state.items[index].guest);
        }
        assert!(recent.vm_visit(&state, &state.items[0]).is_none());
    }

    #[test]
    fn a_replaced_or_unverifiable_vm_cannot_recover_its_old_address() {
        type Change = fn(&mut State);
        let changes: &[(&str, Change)] = &[
            ("name", |s| s.items[0].guest.name = "replacement".into()),
            ("node", |s| s.items[0].guest.node = "west".into()),
            ("kind", |s| s.items[0].guest.kind = "lxc".into()),
            ("id", |s| s.items[0].guest.vmid = 109),
            ("missing", |s| {
                s.items.remove(0);
            }),
            ("stopped", |s| s.items[0].guest.status = "stopped".into()),
            ("locked", |s| s.items[0].lock = Some("backup".into())),
            ("reboot", |s| s.items[0].uptime = Some(2)),
            ("no uptime", |s| s.items[0].uptime = None),
            ("paused", State::stop_node),
            ("error", |s| s.error = Some("목록 조회 실패")),
            ("new client", |s| s.client = Some(client())),
        ];
        for (reason, change) in changes {
            let (mut state, mut recent, vm) = vm_selection();
            let original = state.items.clone();
            let at = state.inventory_at().unwrap();
            let connection = state.client.clone();
            recent.remember_vm(&original[0].guest, Some(vm));
            assert!(remembered(&recent, &state).is_some());
            let mut next = original.clone();
            next[0].uptime = Some(105);
            state.accept_test_inventory(next, at + Duration::from_secs(5));
            change(&mut state);
            assert_eq!(remembered(&recent, &state), None, "{reason}");
            recent.sync(&state);
            state.client = connection;
            let mut restored = original;
            restored[0].uptime = Some(110);
            state.accept_test_inventory(restored, at + Duration::from_secs(10));
            recent.sync(&state);
            recent.record(
                Arc::downgrade(state.client.as_ref().unwrap()),
                &state.items[0].guest,
            );
            assert_eq!(remembered(&recent, &state), None, "{reason}");
        }
    }

    #[test]
    fn vm_visits_require_a_named_running_vm_and_a_positive_uptime() {
        let at = Instant::now();
        let changes: &[fn(&mut Item)] = &[
            |i| i.guest.name = " ".into(),
            |i| i.guest.status = "stopped".into(),
            |i| i.guest.kind = "lxc".into(),
            |i| i.lock = Some("backup".into()),
            |i| i.uptime = None,
            |i| i.uptime = Some(0),
        ];
        for change in changes {
            let mut candidate = item(110);
            candidate.uptime = Some(100);
            change(&mut candidate);
            assert!(VmVisit::sample(&candidate, at).is_none());
        }
    }

    #[test]
    fn boot_continuity_checks_both_elapsed_time_and_uptime() {
        let start = Instant::now();
        let at = start + Duration::from_secs(1);
        let later = at + Duration::from_secs(5);
        let mut current = item(110);
        current.uptime = Some(100);
        let visit = VmVisit::sample(&current, at).unwrap();
        assert_eq!(visit.continued_uptime(&current, at), Some(100));
        assert_eq!(visit.continued_uptime(&current, start), None);
        for uptime in [0, 99, 100, 110, u64::MAX] {
            current.uptime = Some(uptime);
            assert_eq!(visit.continued_uptime(&current, later), None, "{uptime}");
        }
        current.uptime = Some(105);
        assert_eq!(visit.continued_uptime(&current, at), None);
        assert_eq!(visit.continued_uptime(&current, later), Some(105));

        // 직전 가동 시간보다 길어도 두 조회 사이에 다시 시작했을 수 있다.
        current.uptime = Some(1);
        let just_started = VmVisit::sample(&current, at).unwrap();
        current.uptime = Some(5);
        assert_eq!(just_started.continued_uptime(&current, later), None);
        current.uptime = Some(6);
        assert_eq!(just_started.continued_uptime(&current, later), Some(6));
    }

    #[test]
    fn recent_keeps_three_distinct_visits_and_puts_the_current_guest_last_among_them() {
        let client = client();
        let mut items = [item(110), item(111), item(112), item(113), item(114)];
        items[4].guest.kind = "lxc".into();
        let mut recent = Recent::default();
        let list = GuestList::default();
        let mut rows = list.select(&items, "");
        let ids = |rows: &[&Item]| rows.iter().map(|i| i.guest.vmid).collect::<Vec<_>>();
        assert_eq!(recent.promote(&mut rows, Some(&items[3])), 0);
        assert_eq!(ids(&rows), [110, 111, 112, 113, 114]);

        for index in [1, 3, 2, 4, 3, 3] {
            recent.record(Arc::downgrade(&client), &items[index].guest);
        }
        assert_eq!(recent.promote(&mut rows, None), 3);
        assert_eq!(ids(&rows), [113, 114, 112, 110, 111]);
        assert_eq!(recent.promote(&mut rows, Some(&items[3])), 3);
        assert_eq!(ids(&rows), [114, 112, 113, 110, 111]);
    }

    #[test]
    fn recent_uses_live_status_but_a_previous_selection_cannot_open_it() {
        let client = client();
        let mut state = State::default();
        state.active = true;
        state.client = Some(client.clone());
        state.items = vec![item(110), item(111)];
        let mut recent = Recent::default();
        let target = state.items[1].guest.clone();
        recent.record(Arc::downgrade(&client), &target);
        let list = GuestList {
            cursor: Some(target.clone()),
            ..Default::default()
        };

        state.items[1].guest.status = "stopped".into();
        recent.sync(&state);
        let mut rows = list.select(&state.items, "");
        assert_eq!(recent.promote(&mut rows, None), 1);
        assert_eq!(rows[0].guest.status, "stopped");
        assert_eq!(list.pointed(&rows), None);
        assert!(!visible(&list, &rows, &target));
        assert!(visible(&list, &rows, &rows[0].guest));
    }

    #[test]
    fn recent_forgets_replaced_or_missing_guests_even_if_the_original_identity_returns() {
        let client = client();
        let mut state = State::default();
        state.active = true;
        state.client = Some(client.clone());
        let mut recent = Recent::default();
        let list = GuestList::default();
        for change in ["node", "kind", "name", "vmid", "missing"] {
            recent.record(Arc::downgrade(&client), &item(110).guest);
            state.items = vec![item(110)];
            match change {
                "node" => state.items[0].guest.node = "west".into(),
                "kind" => state.items[0].guest.kind = "lxc".into(),
                "name" => state.items[0].guest.name = "other".into(),
                "vmid" => state.items[0].guest.vmid = 111,
                _ => state.items.clear(),
            }
            assert_eq!(
                recent.promote(&mut list.select(&state.items, ""), None),
                0,
                "{change}"
            );
            recent.sync(&state);
            state.items = vec![item(110)];
            recent.sync(&state);
            assert_eq!(
                recent.promote(&mut list.select(&state.items, ""), None),
                0,
                "{change}"
            );
        }
    }

    #[test]
    fn recent_is_scoped_to_one_active_connection_even_for_the_same_server() {
        let first = client();
        let next = client();
        let mut state = State::default();
        state.items = vec![item(110), item(111)];
        state.client = Some(first.clone());
        let mut recent = Recent::default();
        recent.record(Arc::downgrade(&first), &state.items[0].guest);
        recent.sync(&state);
        assert!(recent.guests.is_empty());

        state.active = true;
        recent.record(Arc::downgrade(&first), &state.items[0].guest);
        state.client = Some(next.clone());
        recent.sync(&state);
        assert!(recent.guests.is_empty());

        recent.record(Arc::downgrade(&first), &state.items[0].guest);
        recent.record(Arc::downgrade(&next), &state.items[1].guest);
        assert_eq!(recent.guests.len(), 1);
        assert_eq!(recent.guests[0].vmid, 111);
    }

    #[test]
    fn search_filters_and_composition_keep_the_normal_order() {
        let mut list = GuestList::default();
        assert!(show_recent(&list, "  ", false));
        assert!(!show_recent(&list, "", true));
        assert!(!show_recent(&list, "tag:web", false));
        list.kind = "qemu";
        assert!(!show_recent(&list, "", false));
        list.kind = "";
        list.state = StatusFilter::Running;
        assert!(!show_recent(&list, "", false));
    }

    #[test]
    fn recent_and_displaced_rows_follow_the_same_page_for_arrows_and_clicks() {
        let client = client();
        let items: Vec<_> = (100..=100 + PAGE_SIZE as u32).map(item).collect();
        let promoted = &items[PAGE_SIZE].guest;
        let displaced = &items[PAGE_SIZE - 1].guest;
        let mut recent = Recent::default();
        recent.record(Arc::downgrade(&client), promoted);
        let mut list = GuestList::default();
        let mut rows = list.select(&items, "");
        assert_eq!(recent.promote(&mut rows, None), 1);
        assert_eq!(list.pointed(&rows), None);
        list.step(&rows, false);
        assert!(list.cursor.as_ref() == Some(promoted));
        assert!(visible(&list, &rows, promoted));
        assert!(!visible(&list, &rows, displaced));

        for _ in 0..PAGE_SIZE {
            list.step(&rows, false);
        }
        assert_eq!(list.page, 1);
        assert!(list.cursor.as_ref() == Some(displaced));
        assert!(visible(&list, &rows, displaced));
        assert!(!visible(&list, &rows, promoted));
        list.step(&rows, true);
        assert_eq!(list.page, 0);
        assert_eq!(list.pointed(&rows), Some(PAGE_SIZE - 1));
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
        assert!(visible(&list, &list.select(&items, query), target));
        items[0].lock = None;
        items[1].lock = Some("backup".into());
        assert!(!visible(&list, &list.select(&items, query), target));
        assert_eq!(list.pointed(&list.select(&items, query)), None);
    }

    #[test]
    fn jump_requires_a_target_on_the_current_page_that_still_matches() {
        let mut items: Vec<_> = (0..=PAGE_SIZE as u32).map(item).collect();
        let target = items.last().unwrap().guest.clone();
        let mut list = GuestList::default();
        assert!(!visible(&list, &list.select(&items, "api"), &target));
        list.page = 1;
        assert!(visible(
            &list,
            &list.select(&items, "api tag:prod"),
            &target
        ));
        items.last_mut().unwrap().tags = Some("dev".into());
        assert!(!visible(
            &list,
            &list.select(&items, "api tag:prod"),
            &target
        ));
        items.pop();
        assert!(!visible(&list, &list.select(&items, "api"), &target));
    }

    #[test]
    fn changes_in_resource_usage_do_not_move_a_jump_to_a_replacement_guest() {
        let list = GuestList::default();
        let mut items = [item(110)];
        let target = items[0].guest.clone();
        items[0].cpu = Some(0.22);
        assert!(visible(&list, &list.select(&items, "#110"), &target));
        for property in [0, 1, 2, 3] {
            items[0] = item(110);
            let guest = &mut items[0].guest;
            match property {
                0 => guest.node = "other".into(),
                1 => guest.kind = "lxc".into(),
                2 => guest.name = "new".into(),
                _ => guest.status = "stopped".into(),
            }
            assert!(!visible(&list, &list.select(&items, "#110"), &target));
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
