use super::*;
use crate::proxmox::State;
use crate::proxmox_keychain::{self, Profile};
use crate::proxmox_targets::{
    Guest,
    management::{Client, Item, Power},
};
use crate::ssh::{
    Destination,
    guest::{GuestRoute, Vm},
};

#[path = "guest_page.rs"]
mod guest_page;
#[path = "guest_recovery.rs"]
mod guest_recovery;
use guest_page::inside_allowed;
#[path = "guest_compare.rs"]
mod guest_compare;
#[path = "guest_facets.rs"]
mod guest_facets;
#[path = "guest_jump.rs"]
mod guest_jump;
#[path = "guest_list.rs"]
mod guest_list;
#[path = "guest_pause.rs"]
mod guest_pause;
#[path = "guest_switch.rs"]
mod guest_switch;
use super::console::ToolLabel;
use guest_list::{GuestList, Order, PAGE_SIZE, Resource, StatusFilter, UsageFilter};

struct Selection {
    client: std::sync::Weak<Client>,
    guest: Guest,
    session: Arc<()>,
    vm: Option<Vm>,
    enabled: bool,
    recovery: guest_recovery::Recovery,
}

pub(super) struct Panel {
    address: Entity<Input>,
    id: Entity<Input>,
    secret: Entity<Input>,
    search: Entity<Input>,
    tray_query: Option<String>,
    vm_input: Entity<Input>,
    recalled_vm: Option<String>,
    list: GuestList,
    jump: Option<guest_jump::Jump>,
    recent: guest_jump::Recent,
    facets: Option<guest_facets::Picker>,
    list_scroll: gpui::ScrollHandle,
    current_row: gpui::ScrollAnchor,
    reveal_cursor: std::cell::Cell<bool>,
    compare: Option<guest_compare::Comparison>,
    selected: Option<Selection>,
    switch: Option<guest_switch::Review>,
    pause: Option<guest_pause::Review>,
    vm_change: Option<guest_switch::VmChange>,
    pending: Option<(Arc<Client>, Guest, Power)>,
    reveal_power: std::cell::Cell<bool>,
    forget: bool,
}

fn same_guest(left: &Guest, right: &Guest) -> bool {
    left.vmid == right.vmid
        && left.kind == right.kind
        && left.node == right.node
        && left.name == right.name
}

impl Panel {
    pub fn new(cx: &mut Context<Dashboard>) -> Self {
        let search = Input::new(cx, "이름 · #번호 · 태그 · 노드", "", false);
        let vm_input = Input::new(cx, "사용자@IPv4 또는 사용자@IPv4:포트", "", false);
        cx.observe(&vm_input, |this, field, cx| {
            if this.pve.vm_input == field {
                let input = field.read(cx);
                this.pve
                    .recalled_vm
                    .take_if(|address| input.composing() || input.text != *address);
                cx.notify();
            }
        })
        .detach();
        let list_scroll = gpui::ScrollHandle::new();
        cx.observe(&search, |this, field, cx| {
            this.pve.pending = None;
            let input = field.read(cx);
            this.pve
                .tray_query
                .take_if(|q| input.composing() || input.text != *q);
            let query = if this.pve.compare.is_some() || input.composing() {
                ""
            } else {
                input.text.as_str()
            };
            this.pve
                .list
                .search_changed(&this.monitor.read(cx).pve.items, query);
            this.pve.list_scroll.set_offset(Default::default());
            cx.notify()
        })
        .detach();
        Self {
            address: Input::new(cx, "https://node:8006", "https://", false),
            id: Input::new(cx, "user@realm!token", "", false),
            secret: Input::secret(cx, "API 토큰 비밀 값"),
            search,
            tray_query: None,
            vm_input,
            recalled_vm: None,
            list: GuestList::default(),
            jump: None,
            recent: Default::default(),
            facets: None,
            reveal_cursor: Default::default(),
            current_row: gpui::ScrollAnchor::for_handle(list_scroll.clone()),
            list_scroll,
            compare: None,
            selected: None,
            switch: None,
            pause: None,
            vm_change: None,
            pending: None,
            reveal_power: Default::default(),
            forget: false,
        }
    }

    pub(super) fn has_overlay(&self) -> bool {
        self.jump.is_some()
            || self.pause.is_some()
            || self.vm_change.is_some()
            || self
                .switch
                .as_ref()
                .is_some_and(|review| review.is_overlay())
    }

    // 같은 번호가 다른 서버나 노드에서 다시 사용돼도 선택을 넘기지 않는다.
    pub(super) fn current<'a>(&self, m: &'a Monitor) -> Option<&'a Item> {
        let selected = self.selected.as_ref()?;
        if !m.pve.active
            || !selected
                .client
                .ptr_eq(&Arc::downgrade(m.pve.client.as_ref()?))
        {
            return None;
        }
        m.pve
            .items
            .iter()
            .find(|i| same_guest(&i.guest, &selected.guest))
    }

    pub fn sync_list_pages(&mut self, m: &Monitor, cx: &gpui::App) {
        let p = &m.pve;
        if !p.active || p.client.is_none() || !p.current_inventory(m.paused) {
            return;
        }
        let input = self.search.read(cx);
        if !input.composing() && self.list.clamp_after_refresh(&p.items, &input.text) {
            self.list_scroll.set_offset(Default::default());
            self.reveal_cursor.set(false);
        }
        if let Some(jump) = &mut self.jump {
            jump.sync_page(&p.items, cx);
        }
    }

    // 끊긴 뒤 같은 ID와 상태가 돌아와도 이전 확인을 되살리지 않는다.
    pub fn check_pending(&mut self, m: &Monitor) {
        self.recent.sync(&m.pve);
        self.check_switch(m);
        if self
            .pause
            .as_ref()
            .is_some_and(|review| !review.current(self, m))
        {
            self.pause = None;
        }
        if self
            .jump
            .as_mut()
            .is_some_and(|jump| !jump.sync_connection(m))
        {
            self.jump = None;
        }
        if self
            .vm_change
            .as_ref()
            .is_some_and(|change| !change.matches(self.route(m).as_ref()))
        {
            self.vm_change = None;
        }
        if self.compare.as_ref().is_some_and(|c| !c.same_server(m)) {
            self.compare = None;
        }
        if self.current(m).is_none() {
            self.pending = None;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|(client, target, action)| {
                m.paused
                    || !m.pve.valid(target, *action)
                    || !m
                        .pve
                        .client
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(active, client))
            })
        {
            self.pending = None;
        }
    }

    pub fn dismiss(&mut self, cx: &mut gpui::App) {
        self.list.cursor = None;
        self.jump = None;
        self.pause = None;
        self.dismiss_switch();
        self.vm_change = None;
        self.pending = None;
        self.compare = None;
        self.cancel_snapshot();
        self.forget = false;
        self.secret
            .update(cx, |input, c| input.set(String::new(), c));
    }
}

fn power_review_matches(
    shown: (&Guest, Power),
    pending: Option<(&Guest, Power)>,
    selected: Option<&Item>,
) -> bool {
    let (guest, action) = shown;
    pending == Some(shown)
        && selected.is_some_and(|item| &item.guest == guest && action.allowed(item))
}

fn power_notice(action: Power) -> &'static str {
    match action {
        Power::Start => "시작하면 본체의 CPU와 메모리를 사용합니다.",
        Power::Shutdown => "정상 종료하면 이 게스트의 서비스가 멈춥니다.",
        Power::Reboot => "재부팅하는 동안 이 게스트의 서비스가 중단됩니다.",
    }
}

fn guest_badge(g: &Guest) -> String {
    format!("{} {}", if g.kind == "qemu" { "VM" } else { "LXC" }, g.vmid)
}

pub(super) fn guest_name(g: &Guest) -> &str {
    if g.name.trim().is_empty() {
        "이름 없음"
    } else {
        &g.name
    }
}

pub(super) fn target_hint(host: &str, guest: Option<&Guest>) -> String {
    // 긴 호스트 이름은 공백이 없어 툴팁이 창 밖으로 이어질 수 있다.
    fn lines(s: &str) -> String {
        let mut out = String::new();
        for (i, c) in s.chars().enumerate() {
            if i > 0 && i % 42 == 0 {
                out.push('\n');
            }
            out.push(if c.is_control() { ' ' } else { c });
        }
        out
    }
    let server = format!("Proxmox   {}", lines(host));
    match guest {
        Some(g) => format!(
            "{}   {}\n노드   {}\n{}",
            guest_badge(g),
            lines(guest_name(g)),
            lines(&g.node),
            server
        ),
        None => server,
    }
}

fn target_status_color(p: &State, node: bool, paused: bool) -> u32 {
    if paused || p.error.is_some() || (node && p.node.error.is_some()) {
        ORANGE
    } else if p.updated.is_none() {
        MUTED
    } else if p.previous_inventory(paused) || (node && p.node.latest.is_none()) {
        // 서버 목록을 먼저 받아도 본체의 첫 SSH 측정은 아직 진행 중일 수 있다.
        CPU
    } else {
        GREEN
    }
}

fn target_status(host: &str, guest: Option<&Guest>, status: &'static str, color: u32) -> Div {
    let tip = target_hint(host, guest);
    // 포인터가 고정돼 있어도 이전 대상의 툴팁을 새 대상에 재사용하지 않는다.
    let target = row()
        .id((gpui::ElementId::from("pve-target"), tip.clone()))
        .min_w_0()
        .gap(px(7.))
        .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into());
    let target = if let Some(g) = guest {
        target
            .child(
                label(guest_badge(g), 12., CPU)
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(rgb(BLUE_BG))
                    .px(px(7.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .flex_shrink_0(),
            )
            .child(
                label(guest_name(g).to_owned(), 14., INK)
                    .min_w_0()
                    .truncate(),
            )
    } else {
        target.child(label(host.to_owned(), 14., MUTED).min_w_0().truncate())
    };
    let status = if guest.is_some() {
        format!("PVE {status}")
    } else {
        status.to_owned()
    };
    row()
        .flex_1()
        .min_w_0()
        .gap(px(9.))
        .child(target)
        .child(dot(color).flex_shrink_0())
        .child(label(status, 12., color).flex_shrink_0())
}

fn field(title: &'static str, input: &Entity<Input>) -> Div {
    col()
        .gap(px(4.))
        .flex_1()
        .min_w_0()
        .child(label(title, 12., MUTED))
        .child(input.clone())
}
pub(super) fn memory(bytes: u64) -> String {
    let mib = bytes as f64 / 1048576.;
    if mib >= 1024. {
        format!("{:.1} GiB", mib / 1024.)
    } else {
        format!("{mib:.0} MiB")
    }
}

pub(super) fn guest_root(item: &Item) -> Option<(u64, u64)> {
    guest_list::root(item)
}

pub(super) fn guest_root_line(item: &Item) -> Div {
    guest_page::root_line(item, false)
}

// 새 페이지의 행은 레이아웃 후에 위치가 정해진다. 방향키 입력 때만 잘린 만큼 이동한다.
pub(super) fn reveal_row(scroll: gpui::ScrollHandle) -> impl IntoElement {
    gpui::canvas(
        move |item, w, _| {
            let view = scroll.bounds();
            let shift =
                (view.top() - item.top()).max(px(0.)) + (view.bottom() - item.bottom()).min(px(0.));
            if shift != px(0.) {
                scroll.set_offset(scroll.offset() + gpui::point(px(0.), shift));
                w.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

fn metric(title: &'static str, ratio: Option<f64>, detail: String, color: u32) -> Div {
    let value = ratio.map_or_else(
        || "—".into(),
        |v| {
            let percent = guest_list::displayed_percent(v);
            if v > 0. && percent == 0. {
                "<0.1%".into()
            } else {
                format!("{percent:.1}%")
            }
        },
    );
    col()
        .gap(px(4.))
        .flex_shrink_0()
        .child(
            row()
                .gap(px(4.))
                .child(label(title, 11., MUTED))
                .child(bold(value, 13.).ml_auto().truncate()),
        )
        .child(
            div()
                .h(px(4.))
                .w_full()
                .rounded_full()
                .bg(rgb(LINE))
                .when_some(ratio, |bar, n| {
                    bar.child(
                        div()
                            .w(relative(n.clamp(0., 1.) as f32))
                            .h_full()
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                }),
        )
        .child(label(detail, 11., MUTED).truncate())
}

fn guest_size(bytes: u64) -> String {
    if bytes > 0 && bytes < 1 << 20 {
        return "<1 MiB".into();
    }
    // 1024 MiB로 반올림되는 구간도 1 GiB와 같은 단위로 비교해야 잔여·초과량을 구분한다.
    if bytes < (1 << 30) - (1 << 19) {
        return memory(bytes);
    }
    let gib = format!("{:.2}", bytes as f64 / (1u64 << 30) as f64);
    format!("{} GiB", gib.trim_end_matches('0').trim_end_matches('.'))
}

pub(super) fn ram_caption(item: &Item) -> String {
    let usage = guest_list::ram(item);
    let limit = item.maxmem.filter(|v| *v > 0);
    match (usage, limit) {
        (Some(used), Some(max)) => {
            let (amount, limit) = (guest_size(used), guest_size(max));
            // 두 수치가 반올림으로 같아지면 작은 차이를 직접 보여 준다.
            if amount == limit && used != max {
                let status = if used < max { "남음" } else { "초과" };
                format!("{limit} · {} {status}", guest_size(used.abs_diff(max)))
            } else {
                format!("{amount} / {limit}")
            }
        }
        (None, Some(max)) => format!("할당 {}", guest_size(max)),
        (Some(used), None) => format!("{} 사용", guest_size(used)),
        (None, None) => "측정값 없음".into(),
    }
}

fn network_caption(order: Order, item: &Item, previous: bool) -> Option<String> {
    let direction = match order {
        Order::Receive => "수신",
        Order::Send => "송신",
        _ => return None,
    };
    let speed = order
        .rate(item, previous)
        .map_or_else(|| "—".into(), crate::dashboard::node_page::guest_speed);
    Some(format!("{direction} 평균 {speed}"))
}

impl Dashboard {
    pub(super) fn return_from_guest(&mut self, cx: &mut Context<Self>) {
        let page = if self.pve.current(self.monitor.read(cx)).is_some() {
            Page::Overview
        } else {
            Page::Hosts
        };
        // 끊긴 게스트 화면의 입력란으로 포커스를 돌려보내지 않는다.
        let mut search = self.pve.jump.take().filter(|j| j.recovering());
        if let Some(jump) = &mut search {
            jump.previous = None;
        }
        self.navigate(page, cx);
        self.pve.jump = search;
    }

    pub(super) fn pve_entry(&self, cx: &Context<Self>) -> Div {
        let state = &self.monitor.read(cx).pve;
        if !proxmox_keychain::available() {
            return div();
        }
        card().p(px(16.)).child(
            row()
                .gap(px(10.))
                .child(icon(DRIVE, CPU, 18.))
                .child(bold("Proxmox VE", 15.))
                .child(label(
                    if state.client.is_some() {
                        state.name()
                    } else {
                        "VM · LXC"
                    },
                    13.,
                    MUTED,
                ))
                .child(
                    button(
                        "pve-enter",
                        if state.client.is_some() {
                            "서버 보기"
                        } else {
                            "Proxmox 연결"
                        },
                        true,
                    )
                    .ml_auto()
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.reset_inside(cx);
                        this.monitor.update(cx, |m, c| {
                            m.pve.active = true;
                            m.pve_refresh(c);
                            c.notify()
                        });
                        this.navigate(Page::Hosts, cx);
                        w.focus(&this.focus, cx)
                    })),
                ),
        )
    }
    fn pve_connection(&self, p: &State, cx: &Context<Self>) -> Div {
        let fields = &self.pve;
        let hint = "신뢰할 수 있는 HTTPS 주소를 사용하세요. 조회에 성공하면 이 Mac의 키체인에 저장하고 앱을 열 때 자동으로 연결합니다.";
        let mut view = card()
            .p(px(18.))
            .gap(px(12.))
            .child(bold("기본 서버 연결", 16.))
            .child(label(hint, 13., MUTED));
        if let Some(client) = &p.client {
            view =
                view.child(
                    row()
                        .gap(px(8.))
                        .child(icon(DRIVE, CPU, 16.))
                        .child(bold(client.host.clone(), 14.).truncate())
                        .child(label(client.id.clone(), 12., MUTED))
                        .child(button("pve-list", "서버 보기", true).ml_auto().on_click(
                            cx.listener(|this, _, _, cx| this.navigate(Page::Hosts, cx)),
                        )),
                );
        }
        view = view
            .child(field("Proxmox 주소", &fields.address))
            .child(field("토큰 ID", &fields.id))
            .child(field("비밀 값", &fields.secret));
        if p.busy.is_none() && p.snapshot_job.is_none() {
            view = view.child(
                row()
                    .gap(px(8.))
                    .when(p.client.is_some() || p.error.is_some(), |r| {
                        r.child(button("forget-pve", "저장 정보 삭제", false).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.pve.forget = true;
                                cx.notify()
                            }),
                        ))
                    })
                    .child(
                        button(
                            "save-pve",
                            if p.client.is_some() {
                                "연결 정보 교체"
                            } else {
                                "저장하고 연결"
                            },
                            true,
                        )
                        .ml_auto()
                        .on_click(cx.listener(|this, _, w, cx| {
                            if this.monitor.read(cx).pve.busy.is_some() {
                                return;
                            }
                            let state = &this.pve;
                            let profile = Profile::new(
                                &state.address.read(cx).text,
                                &state.id.read(cx).text,
                                &state.secret.read(cx).text,
                            );
                            this.pve.dismiss(cx);
                            this.monitor.update(cx, |m, c| m.pve_save(profile, c));
                            w.focus(&this.focus, cx);
                        })),
                    ),
            );
            if fields.forget {
                view =
                    view.child(
                        row()
                            .gap(px(8.))
                            .child(
                                label(
                                    "이 Mac에서만 저장 정보를 삭제하고 자동 연결을 끕니다.",
                                    12.,
                                    ORANGE,
                                )
                                .flex_1(),
                            )
                            .child(button("keep-pve", "취소", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.pve.forget = false;
                                    cx.notify()
                                },
                            )))
                            .child(button("confirm-forget", "삭제 확인", true).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.pve = Panel::new(cx);
                                    this.monitor.update(cx, |m, c| m.pve_forget(c));
                                }),
                            )),
                    );
            }
        }
        view
    }

    pub(crate) fn find_tray_guest(
        &mut self,
        target: &crate::tray_panel::GuestTarget,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let m = self.monitor.read(cx);
        let guest = target.validate(m)?;
        let p = &self.pve;
        let vm = p.vm_input.read(cx);
        let editing_vm = p.selected.as_ref().is_some_and(|s| s.vm.is_none())
            && (vm.composing() || !vm.text.is_empty());
        if !self.can_find_guest(m)
            || !matches!(self.page, Page::Hosts | Page::Proxmox | Page::Overview)
            || self.node_capacity.is_some()
            || self.codex_open
            || p.pause.is_some()
            || p.jump.is_some()
            || p.forget
            || (p.selected.is_some() && p.current(m).is_none())
            || editing_vm
            || !self.switch_warnings(cx).is_empty()
        {
            return Err("대시보드의 작업을 먼저 확인하세요.");
        }
        // 메뉴 막대가 넣은 번호만 연속으로 바꿀 수 있다. 사용자가 만든 검색 조건은 유지한다.
        let search = p.search.read(cx);
        if search.composing() || search.focus.is_focused(w) || p.facets.is_some() {
            return Err("서버 검색을 먼저 마쳐 주세요.");
        }
        if (!search.text.is_empty() && p.tray_query.as_ref() != Some(&search.text))
            || !p.list.kind.is_empty()
            || p.list.state != StatusFilter::All
            || p.list.usage.is_some()
            || p.list.order != Order::Id
        {
            return Err("서버 검색과 필터를 먼저 해제하세요.");
        }
        self.find_node_guest(Some(guest), w, cx);
        self.pve.tray_query = Some(self.pve.search.read(cx).text.clone());
        Ok(())
    }

    pub(super) fn find_node_guest(
        &mut self,
        target: Option<&Guest>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = &self.monitor.read(cx).pve;
        if !p.active
            || p.client.is_none()
            || target.is_some_and(|g| !p.items.iter().any(|i| i.guest == *g))
        {
            return;
        }
        if let Some(guest) = target {
            // 순위가 바뀌어도 클릭한 번호만 찾는다. 실제 대상 전환은 서버 행을 명시적으로 선택할 때 한다.
            let query = format!("#{}", guest.vmid);
            self.pve.list = GuestList::default();
            self.pve.facets = None;
            self.pve.search.update(cx, |f, cx| f.set(query, cx));
        }
        self.guest_navigate(Page::Hosts, w, cx);
    }

    fn pve_pages(
        &self,
        region: &'static str,
        items: &[&Item],
        current: Option<u32>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let range = self.pve.list.range(items.len());
        let page = range.start / PAGE_SIZE;
        let last = items.len().saturating_sub(1) / PAGE_SIZE;
        let selected = current.and_then(|id| {
            items
                .iter()
                .position(|i| i.guest.vmid == id)
                .map(|i| (id, i / PAGE_SIZE))
        });
        let go = |title: &'static str, to: usize| {
            button(title, title, false)
                .when(to == page, |b| b.opacity(0.45).cursor_default())
                .when(to != page, |b| {
                    b.on_click(cx.listener(move |this, _, _, cx| {
                        this.pve.list.page = to;
                        this.pve.list.cursor = None;
                        this.pve.pending = None;
                        this.pve.list_scroll.set_offset(Default::default());
                        cx.notify();
                    }))
                })
        };
        row()
            .id(region)
            .gap(px(6.))
            .flex_wrap()
            .child(label(
                format!("{}–{} / {}대", range.start + 1, range.end, items.len()),
                12.,
                MUTED,
            ))
            .when_some(selected, |r, (id, index)| {
                r.child(
                    button("find-managed", "관리 대상", false)
                        .child(label(format!("#{id}"), 12., CPU))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if this
                                .pve
                                .current(this.monitor.read(cx))
                                .is_none_or(|it| it.guest.vmid != id)
                            {
                                return;
                            }
                            this.pve.list.page = index;
                            this.pve.list.cursor = None;
                            this.pve.pending = None;
                            this.pve.list_scroll.set_offset(Default::default());
                            // 다른 페이지의 행은 레이아웃을 마친 후에야 실제 위치를 알 수 있다.
                            let row = this.pve.current_row.clone();
                            w.on_next_frame(move |w, cx| row.scroll_to(w, cx));
                            cx.notify();
                        })),
                )
            })
            .child(div().ml_auto())
            .when(last > 1, |r| r.child(go("처음", 0)))
            .child(go("이전", page.saturating_sub(1)))
            .child(label(format!("{} / {}쪽", page + 1, last + 1), 12., INK).px(px(4.)))
            .child(go("다음", (page + 1).min(last)))
            .when(last > 1, |r| r.child(go("끝", last)))
    }

    fn guest_result_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke.key;
        let mods = event.keystroke.modifiers;
        let input = self.pve.search.read(cx);
        if self.pve.compare.is_some()
            || !input.focus.is_focused(w)
            || input.composing()
            || mods.platform
            || mods.shift
            || mods.alt
            || mods.control
            || !matches!(key.as_str(), "up" | "down" | "enter" | "escape")
        {
            return false;
        }
        if key == "escape" {
            if !input.text.is_empty() {
                return false;
            }
            self.pve.list.cursor = None;
            w.focus(&self.focus, cx);
        } else {
            let m = self.monitor.read(cx);
            let shown = self.pve.list.select_inventory(
                &m.pve.items,
                &input.text,
                m.pve.previous_inventory(m.paused),
            );
            if key == "enter" {
                if !event.is_held
                    && let Some(i) = self.pve.list.pointed(&shown)
                {
                    let target = shown[i].guest.clone();
                    self.choose_guest(&target, w, cx);
                }
            } else {
                self.pve.list.step(&shown, key == "up");
                self.pve.reveal_cursor.set(true);
            }
        }
        cx.notify();
        true
    }

    fn guest_filter_changed(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let input = self.pve.search.read(cx);
        let query = if self.pve.compare.is_some() || input.composing() {
            ""
        } else {
            input.text.as_str()
        };
        self.pve
            .list
            .search_changed(&self.monitor.read(cx).pve.items, query);
        self.pve.pending = None;
        // 필터 클릭 직후에도 검색창에서 방향키와 Enter를 이어서 처리한다.
        if !query.trim().is_empty() {
            w.focus(&input.focus.clone(), cx);
        }
        cx.notify();
    }

    fn guest_usage_filter(
        &mut self,
        usage: Option<UsageFilter>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pve.list.usage = usage;
        self.guest_filter_changed(w, cx);
    }

    fn usage_picker(&self, filter: UsageFilter, cx: &Context<Self>) -> Div {
        let resources = [
            (Resource::Either, "CPU 또는 메모리"),
            (Resource::Cpu, "CPU"),
            (Resource::Memory, "메모리"),
            (Resource::Both, "둘 다"),
            (Resource::Root, "LXC 루트"),
        ];
        let thresholds = [
            (50, "50%"),
            (70, "70%"),
            (80, "80%"),
            (90, "90%"),
            (95, "95%"),
        ];
        row()
            .gap(px(4.))
            .flex_wrap()
            .px(px(7.))
            .py(px(5.))
            .bg(rgb(0xf6f8fc))
            .rounded(px(8.))
            .child(
                row()
                    .gap(px(3.))
                    .flex_shrink_0()
                    .children(
                        resources
                            .into_iter()
                            .enumerate()
                            .map(|(i, (resource, title))| {
                                button(("usage-resource", i), title, resource == filter.resource)
                                    .px(px(8.))
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        this.guest_usage_filter(
                                            Some(UsageFilter { resource, ..filter }),
                                            w,
                                            cx,
                                        );
                                    }))
                            }),
                    ),
            )
            .child(
                row()
                    .gap(px(3.))
                    .ml_auto()
                    .flex_shrink_0()
                    .children(thresholds.into_iter().map(|(percent, title)| {
                        button(
                            ("usage-limit", usize::from(percent)),
                            title,
                            percent == filter.percent,
                        )
                        .px(px(8.))
                        .aria_label(format!("사용률 {percent}% 이상"))
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.guest_usage_filter(Some(UsageFilter { percent, ..filter }), w, cx);
                        }))
                    }))
                    .child(label("이상", 12., MUTED).ml(px(3.))),
            )
    }

    fn pve_list(&self, m: &Monitor, w: &Window, cx: &Context<Self>) -> Div {
        if let Some(choice) = &self.pve.switch
            && !choice.is_overlay()
        {
            return choice.view(cx);
        }
        let p = &m.pve;
        let compare = self.pve.compare.as_ref().filter(|c| c.same_server(m));
        if let Some(c) = compare.filter(|c| c.viewing) {
            return c.summary(m, cx);
        }
        let picking = compare.is_some();
        let keyboard = !picking && self.pve.search.read(cx).focus.is_focused(w);
        let reveal = self.pve.reveal_cursor.take();
        let (vm, lxc, running) = p.counts();
        let previous = p.previous_inventory(m.paused);
        let query = self.pve.search.read(cx).text.trim();
        let list = &self.pve.list;
        let items = list.select_inventory(&p.items, query, previous);
        let root_filter = list.usage.is_some_and(|u| u.resource == Resource::Root);
        let show_root = list.order == Order::Root || root_filter;
        let filtered = !query.is_empty()
            || !list.kind.is_empty()
            || list.state != StatusFilter::All
            || list.usage.is_some();
        let filters = [("", "전체"), ("qemu", "VM"), ("lxc", "LXC")];
        let mut body = card()
            .p(px(16.))
            .gap(px(10.))
            .child(
                row()
                    .gap(px(10.))
                    .child(bold("가상 머신 및 컨테이너", 16.))
                    .child(label(
                        if p.updated.is_none() {
                            if p.error.is_none() && !m.paused {
                                "조회 중".into()
                            } else {
                                "조회 전".into()
                            }
                        } else if previous && filtered {
                            format!("이전 기록  ·  {} / {}대", items.len(), p.items.len())
                        } else if previous {
                            format!("이전 기록  ·  {}대 중 {running}대 실행", p.items.len())
                        } else if filtered {
                            format!("{}대 표시  /  전체 {}대", items.len(), p.items.len())
                        } else {
                            format!("{}대 중 {running}대 실행 중", p.items.len())
                        },
                        12.,
                        MUTED,
                    ))
                    .child(div().ml_auto())
                    .when(keyboard, |r| r.child(label("↑↓ 탐색   ↵ 열기", 11., MUTED)))
                    .when(w.viewport_size().width < px(865.) && !keyboard && self.can_find_guest(m), |r| {
                        r.child(self.guest_jump_button(cx))
                    })
                    .when(p.items.len() >= 2 || picking, |r| {
                        r.child(self.compare_button(picking, cx))
                    })
                    .child(button("open-node", "전체 개요", true).on_click(
                        cx.listener(|this, _, w, cx| this.guest_navigate(Page::Proxmox, w, cx)),
                    )),
            )
            .when_some(compare, |body, c| body.child(c.picker(cx)))
            .child(
                row()
                    .gap(px(6.))
                    .children(filters.into_iter().map(|(kind, title)| {
                        let count = match kind {
                            "qemu" => vm,
                            "lxc" => lxc,
                            _ => vm + lxc,
                        };
                        button(title, title, list.kind == kind)
                            .when(p.updated.is_some(), |b| b.child(label(count.to_string(), 11., MUTED)))
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.pve.list.kind = kind;
                                this.guest_filter_changed(w, cx);
                            }))
                    }))
                    .child(
                        button(
                            "guest-usage-filter",
                            if list.usage.is_some() { "사용률 해제 ×" } else { "사용률 필터" },
                            list.usage.is_some(),
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            let next = this.pve.list.usage.is_none().then_some(UsageFilter::INITIAL);
                            this.guest_usage_filter(next, w, cx);
                        })),
                    )
                    .child(self.facet_toggle(cx))
                    .when(filtered || list.order != Order::Id, |r| {
                        r.child(button("pve-reset", "초기화", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.pve.list = GuestList::default();
                                this.pve.pending = None;
                                this.pve
                                    .search
                                    .update(cx, |input, c| input.set(String::new(), c));
                                cx.notify();
                            },
                        )))
                    })
                    .child(
                        div().id("pve-search-help").ml_auto().w(px(210.)).min_w(px(118.)).child(self.pve.search.clone())
                            .tooltip(|_,cx|{
                                let tip="공백으로 조건을 조합하세요.  예시  node:lab tag:prod web  ·  #110";
                                cx.new(|_| ToolLabel(tip.into())).into()
                            })
                    )
                    .child(label("⌘F", 11., MUTED)),
            )
            .child(
                row()
                    .gap(px(4.))
                    .flex_wrap()
                    .child(row().gap(px(3.)).children(StatusFilter::OPTIONS.into_iter().map(|(state, title)| {
                        button(title, title, list.state == state).px(px(8.)).on_click(cx.listener(
                            move |this, _, w, cx| {
                                this.pve.list.state = state;
                                this.guest_filter_changed(w, cx);
                            },
                        ))
                    })))
                    .child(
                        row()
                            .gap(px(3.))
                            .ml_auto()
                            .max_w_full()
                            .flex_wrap()
                            .justify_end()
                            .children(Order::OPTIONS.into_iter().map(|(order, title)| {
                                button(title, title, list.order == order)
                                    .px(px(8.))
                                    .flex_shrink_0()
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        let previous = this.pve.list.cursor.take();
                                        this.pve.list.order = order;
                                        this.guest_filter_changed(w, cx);
                                        // 정렬 직전에 목록이 갱신돼 다른 게스트만 남은 경우 자동으로 열지 않는다.
                                        if this.pve.list.cursor != previous {
                                            this.pve.list.cursor = None;
                                        }
                                    }))
                            })),
                    ),
            )
            .when_some(list.usage, |b, filter| b.child(self.usage_picker(filter, cx)))
            .when_some(self.pve.facets.as_ref(), |b, picker| b.child(picker.view(&p.items,query,cx)));
        if items.is_empty() {
            let message = if p.updated.is_none() {
                "아직 목록을 받지 못했습니다."
            } else if list.usage.is_some() && list.state == StatusFilter::Stopped {
                "정지한 게스트에는 사용률이 없습니다. 사용률 필터를 해제하거나 상태를 변경하세요."
            } else if root_filter && list.kind == "qemu" {
                "VM 내부 디스크 사용률은 제공되지 않습니다. 전체 또는 LXC를 선택하세요."
            } else if root_filter {
                "기준 이상인 LXC가 없습니다. 루트 사용량과 한도가 확인된 실행 중 LXC만 포함됩니다."
            } else if list.usage.is_some() {
                "기준 이상인 게스트가 없습니다. 측정값이 있는 실행 중 게스트만 포함됩니다."
            } else if filtered {
                "조건에 맞는 게스트가 없습니다. 검색어나 필터를 변경하세요."
            } else {
                "조회 가능한 게스트가 없습니다. VM.Audit 권한을 확인하세요."
            };
            return body.child(label(message, 13., MUTED).py(px(18.)));
        }
        let current_id = self.pve.current(m).map(|i| i.guest.vmid);
        if matches!(list.order, Order::Receive | Order::Send) {
            body = body.child(label(
                "최근 두 번의 목록 조회 사이 평균 속도입니다. 연속 측정값이 없으면 —로 표시합니다.",
                12.,
                MUTED,
            ));
        }
        let paged = items.len() > PAGE_SIZE;
        if paged {
            body = body.child(self.pve_pages("guest-pages-top", &items, current_id, cx));
        }
        for item in &items[list.range(items.len())] {
            let guest = &item.guest;
            let id = guest.vmid;
            let selected = compare.map_or(current_id == Some(id), |c| c.contains(guest));
            let pointed = keyboard && list.cursor.as_ref() == Some(guest);
            let full = compare.is_some_and(|c| c.full() && !selected);
            let target = guest.clone();
            let running = guest.status == "running";
            let color = if previous {
                MUTED
            } else if item.lock.is_some() {
                ORANGE
            } else if running {
                GREEN
            } else {
                MUTED
            };
            let state = match guest.status.as_str() {
                "running" if previous => "조회 시 실행",
                "stopped" if previous => "조회 시 정지",
                "running" => "실행 중",
                "stopped" => "정지",
                other => other,
            };
            let kind = if guest.kind == "qemu" { "VM" } else { "LXC" };
            let name = if guest.name.is_empty() {
                format!("{kind} {id}")
            } else {
                guest.name.clone()
            };
            let cores = item
                .maxcpu
                .filter(|v| *v > 0)
                .map_or_else(|| "할당량 미확인".into(), |n| format!("할당 {n}코어"));
            let usage = ram_caption(item);
            let network = network_caption(list.order, item, previous);
            let mut info = format!("{kind} {id}   ·   {}", guest.node);
            if let Some(tags) = item.tags.as_deref().filter(|s| !s.is_empty()) {
                info.push_str("   ·   ");
                info.push_str(&tags.replace(';', " · "));
            }
            let mut tip = format!("{name}   ·   {info}   ·   {cores}   ·   메모리 {usage}");
            if show_root && let Some(root) = guest_page::root_tip(item) {
                tip.push_str("   ·   ");
                tip.push_str(&root);
            }
            body = body.child(
                row()
                    .id(("pve-item", id))
                    .when(current_id == Some(id), |r| {
                        r.anchor_scroll(Some(self.pve.current_row.clone()))
                    })
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into())
                    .gap(px(11.))
                    .when(network.is_none(), |r| {
                        r.h(px(if show_root { 78. } else { 62. }))
                    })
                    .when(network.is_some(), |r| r.py(px(7.)))
                    .px(px(10.))
                    .rounded(px(8.))
                    .when(!full, |r| r.cursor_pointer())
                    .when(selected, |r| r.bg(rgb(BLUE_BG)))
                    .when(pointed && reveal, |r| {
                        r.relative().child(reveal_row(self.pve.list_scroll.clone()))
                    })
                    .when(pointed, |r| {
                        r.border_1().border_color(rgb(CPU)).bg(rgb(0xf4f8ff))
                    })
                    .hover(|r| r.bg(rgb(0xf0f5ff)))
                    .child(icon(
                        if kind == "VM" {
                            "M3 4h18v13H3z M12 17v4 M7 21h10"
                        } else {
                            BOX
                        },
                        CPU,
                        18.,
                    ))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(bold(name, 14.).truncate())
                            .child(label(info, 12., MUTED).truncate())
                            .when_some(network, |c, text| {
                                c.child(label(text, 12., if previous { MUTED } else { CPU }))
                            })
                            .when(show_root, |c| {
                                c.child(guest_page::root_line(item, previous))
                            }),
                    )
                    .child(
                        col()
                            .w(px(89.))
                            .gap(px(2.))
                            .child(
                                row()
                                    .gap(px(6.))
                                    .child(dot(color))
                                    .child(label(state.to_string(), 12., color).truncate()),
                            )
                            .when_some(item.lock.as_ref(), |c, lock| {
                                c.child(label(format!("잠금 · {lock}"), 11., ORANGE).truncate())
                            }),
                    )
                    .child(
                        metric(
                            "CPU",
                            guest_list::cpu(item),
                            cores,
                            if previous { MUTED } else { CPU },
                        )
                        .w(px(88.)),
                    )
                    .child(
                        metric(
                            "메모리",
                            guest_list::ram_ratio(item),
                            usage,
                            if previous { MUTED } else { MEMORY },
                        )
                        .w(px(136.)),
                    )
                    .child(label(
                        if picking {
                            if selected {
                                "✓ 선택됨"
                            } else if full {
                                "선택 한도"
                            } else {
                                "＋ 비교"
                            }
                        } else if pointed {
                            if selected {
                                "선택됨  ↵"
                            } else {
                                "열기  ↵"
                            }
                        } else if selected {
                            "선택됨  ›"
                        } else {
                            "관리  ›"
                        },
                        12.,
                        if full { MUTED } else { CPU },
                    ))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        let m = this.monitor.read(cx);
                        if picking || this.pve.compare.is_some() {
                            if picking
                                && let Some(c) = &mut this.pve.compare
                                && c.same_server(m)
                                && !c.viewing
                                && !full
                                && m.pve.items.iter().any(|i| i.guest == target)
                            {
                                c.toggle(&target);
                                cx.notify();
                            }
                            return;
                        }
                        this.choose_guest(&target, w, cx);
                    })),
            );
        }
        body.when(paged, |b| {
            b.child(self.pve_pages("guest-pages-bottom", &items, current_id, cx))
        })
    }
    fn power_warnings(&self, action: Power, cx: &Context<Self>) -> Vec<SharedString> {
        match action {
            Power::Start => Vec::new(),
            Power::Shutdown | Power::Reboot => self.switch_warnings(cx),
        }
    }

    fn pve_detail(&self, m: &Monitor, item: &Item, cx: &Context<Self>) -> Div {
        let p = &m.pve;
        let guest = &item.guest;
        let body = card().p(px(16.)).gap(px(13.));
        if p.snapshot_job
            .as_ref()
            .is_some_and(|g| g.vmid == guest.vmid)
        {
            return body.child(label(
                "스냅샷 작업 중에는 전원 관리가 잠깐 중지됩니다.",
                12.,
                MUTED,
            ));
        }
        if let Some(lock) = &item.lock {
            if p.previous_inventory(m.paused) {
                return body.child(label(format!("조회 시 잠금 · {lock}"), 12., MUTED));
            }
            return body.child(label(format!("작업 중 · {lock}"), 12., ORANGE));
        }
        if !item.power {
            return body.child(label("조회 전용 · 전원 관리 권한이 없습니다.", 12., MUTED));
        }
        if !p.current_inventory(m.paused) {
            return body.child(label(
                "실시간 조회가 정상일 때 전원을 관리할 수 있습니다.",
                12.,
                ORANGE,
            ));
        }
        if let Some((client, target, action)) = &self.pve.pending {
            if guest != target
                || !p.valid(target, *action)
                || !p.client.as_ref().is_some_and(|a| Arc::ptr_eq(a, client))
            {
                return body.child(label("대상이 변경됐습니다. 다시 선택하세요.", 12., ORANGE));
            }
            let (action, expected) = (*action, target.clone());
            let warnings = self.power_warnings(action, cx);
            let notices = warnings.clone();
            let hint = target_hint(p.name(), Some(target));
            let confirm = button("power-confirm", "실행 확인", true)
                .aria_label(format!("{} {} 실행 확인", target.label(), action.title()))
                .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                    // 화면을 그린 뒤 새 위험이 생기면 새 안내를 먼저 볼 수 있게 한다.
                    let pending = this.pve.pending.as_ref().map(|(_, g, a)| (g, *a));
                    let selected = this.pve.current(this.monitor.read(cx));
                    if !power_review_matches((&expected, action), pending, selected)
                        || guest_switch::has_new_warnings(
                            &warnings,
                            &this.power_warnings(action, cx),
                        )
                    {
                        this.pve.reveal_power.set(true);
                        cx.notify();
                        return;
                    }
                    if let Some((client, target, action)) =
                        take_confirmed(&mut this.pve.pending, event)
                    {
                        this.pve.recent.remove_vm(&target);
                        this.clear_stale_vm_input(cx);
                        this.monitor
                            .update(cx, |m, c| m.pve_power(client, target, action, c));
                        cx.notify();
                    }
                }));
            return body
                .when(self.pve.reveal_power.take(), |v| {
                    v.when_some(self.pve.selected.as_ref(), |v, s| {
                        v.relative().child(reveal_row(s.recovery.scroll.clone()))
                    })
                })
                .child(
                    row()
                        .id((gpui::ElementId::from("power-target"), hint.clone()))
                        .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone().into())).into())
                        .gap(px(9.))
                        .child(
                            label(guest_badge(target), 12., CPU)
                                .font_weight(FontWeight::SEMIBOLD)
                                .bg(rgb(BLUE_BG))
                                .px(px(8.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .flex_shrink_0(),
                        )
                        .child(
                            bold(guest_name(target).to_owned(), 15.)
                                .truncate()
                                .min_w_0(),
                        )
                        .child(
                            label(format!("노드  {}", target.node), 12., MUTED)
                                .ml_auto()
                                .truncate()
                                .min_w_0(),
                        ),
                )
                .when(!notices.is_empty(), |v| {
                    v.child(
                        col()
                            .gap(px(5.))
                            .rounded(px(8.))
                            .p(px(10.))
                            .bg(rgb(0xfff5e9))
                            .child(bold("게스트 연결이 끊기면 영향을 받는 작업", 12.))
                            .children(notices.into_iter().map(|text| label(text, 12., 0x854015))),
                    )
                })
                .child(
                    row()
                        .gap(px(8.))
                        .child(
                            label(
                                power_notice(action),
                                13.,
                                if action == Power::Start { INK } else { ORANGE },
                            )
                            .flex_1(),
                        )
                        .child(
                            button("power-cancel", "취소  Esc", false)
                                .flex_shrink_0()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pve.pending = None;
                                    cx.notify()
                                })),
                        )
                        .when(p.busy.is_none(), |v| v.child(confirm.flex_shrink_0()))
                        .when(p.busy.is_some(), |v| {
                            v.child(label("다른 작업 처리 중", 12., MUTED))
                        }),
                );
        }
        let mut actions = row()
            .gap(px(8.))
            .child(label("전원 관리", 12., MUTED).mr_auto());
        if let Some(client) = &p.client {
            for power in [Power::Start, Power::Shutdown, Power::Reboot]
                .into_iter()
                .filter(|a| a.allowed(item))
            {
                let target = guest.clone();
                let session = client.clone();
                actions = actions.child(
                    button(power.title(), power.title(), power == Power::Start).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.pve.cancel_snapshot();
                            this.pve.reveal_power.set(true);
                            this.pve.pending = Some((session.clone(), target.clone(), power));
                            cx.notify();
                        }),
                    ),
                );
            }
        }
        body.child(actions)
    }

    pub(super) fn pve_dashboard(&self, m: &Monitor, w: &Window, cx: &Context<Self>) -> Div {
        let p = &m.pve;
        let settings = self.page == Page::Settings;
        let node = self.page == Page::Proxmox && p.client.is_some();
        let current = self.pve.current(m).filter(|_| {
            matches!(
                self.page,
                Page::Overview | Page::Storage | Page::Terminal | Page::Docker | Page::Deployments
            )
        });
        let dns = self.page == Page::Dns;
        let narrow = w.viewport_size().width < px(865.);
        let mut content = col()
            .gap(px(14.))
            .flex_1()
            .min_w_0()
            .h_full()
            .p(px(18.))
            .when(narrow, |v| {
                v.child(self.navigation(true, &terminal_theme::LIGHT, cx))
            });
        if current.is_some()
            && self.page == Page::Terminal
            && let Some(space) = &self.ssh
        {
            // SSH 주소를 지정하는 동안은 터미널 메뉴를 선택해도 일반 양식이 보인다.
            let colors = terminal_theme::colors(w, cx);
            return row()
                .size_full()
                .bg(rgb(colors.surface))
                .when(!narrow, |r| r.child(self.sidebar(colors, cx)))
                .child(
                    col()
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .when(narrow, |r| {
                            r.child(
                                self.navigation(true, colors, cx)
                                    .p(px(8.))
                                    .bg(rgb(colors.bar)),
                            )
                        })
                        .child(div().flex_1().min_h_0().child(space.clone())),
                );
        }
        let scroll_area = if self.page == Page::Deployments
            && self.delivery.api()
            && self.dokploy.viewing_service()
        {
            "dokploy-detail"
        } else {
            "pve-body"
        };
        let mut body = col()
            .id((scroll_area, self.page as usize))
            .when(self.dashboard_covered(), Self::hide_background)
            .overflow_y_scroll()
            .when(dns, |v| v.track_scroll(&self.cloud.scroll))
            .when(node, |v| v.track_scroll(&self.node_scroll))
            .when(self.page == Page::Overview, |v| {
                v.when_some(self.pve.selected.as_ref(), |v, guest| {
                    v.track_scroll(&guest.recovery.scroll)
                })
            })
            .when(self.page == Page::Hosts, |v| {
                v.track_scroll(&self.pve.list_scroll)
            })
            .when(self.page == Page::Docker, |v| {
                v.track_scroll(&self.guest_tools.scroll)
            })
            .when(self.page == Page::Storage, |v| {
                v.track_scroll(&self.files.scroll)
            })
            .when(self.page == Page::Settings, |v| {
                v.track_scroll(&self.settings_scroll)
            })
            .when(
                self.page == Page::Deployments && self.delivery.native(),
                |v| v.track_scroll(&self.projects.scroll),
            )
            .when(
                self.page == Page::Deployments && self.delivery.runtime(),
                |v| v.track_scroll(&self.delivery.scroll),
            )
            .min_h_0()
            .flex_1()
            .gap(px(12.))
            .pb(px(12.));
        if dns {
            content = content.child(bold("도메인 · DNS", 21.));
            body = body.child(self.dns_page(m, cx));
        } else {
            let status = if node {
                p.node_status(m.paused)
            } else {
                p.status(m.paused)
            };
            let color = target_status_color(p, node, m.paused);
            content =
                content.child(
                    row()
                        .gap(px(10.))
                        .child(bold(
                            if node {
                                "전체 개요"
                            } else if settings {
                                "설정"
                            } else if current.is_some() && self.page == Page::Deployments {
                                "배포 관리"
                            } else if current.is_some() && self.page == Page::Docker {
                                "Docker"
                            } else if current.is_some() && self.page == Page::Terminal {
                                "터미널"
                            } else if current.is_some() && self.page == Page::Storage {
                                "저장 공간"
                            } else if current.is_some() {
                                "개요"
                            } else {
                                "서버"
                            },
                            21.,
                        ))
                        .child(target_status(
                            p.name(),
                            current.map(|i| &i.guest),
                            status,
                            color,
                        ))
                        .child(
                            label(
                                (if node {
                                    p.node.updated.as_ref()
                                } else {
                                    p.updated.as_ref()
                                })
                                .map_or_else(String::new, |v| {
                                    if p.previous_inventory(m.paused) {
                                        format!("마지막 성공 {v}")
                                    } else {
                                        format!("{v} 갱신")
                                    }
                                }),
                                12.,
                                MUTED,
                            )
                            .ml_auto(),
                        )
                        .when(p.client.is_some() && !settings, |r| {
                            r.child(
                                button(
                                    "pve-pause",
                                    if m.paused { "재개" } else { "일시 정지" },
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, event: &ClickEvent, w, cx| {
                                        if event.click_count() == 1 {
                                            this.request_pve_pause(w, cx);
                                        }
                                    },
                                )),
                            )
                            .when(!m.paused, |r| {
                                r.child(button("pve-refresh", "새로고침", false).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.monitor.update(cx, |m, c| m.pve_refresh(c));
                                        if this.page == Page::Deployments
                                            && this
                                                .pve
                                                .new_ssh_route(this.monitor.read(cx))
                                                .is_some()
                                        {
                                            this.refresh_guest_deployments(cx);
                                        }
                                        this.refresh_guest_tools(true, cx)
                                    }),
                                ))
                            })
                        }),
                );
            if matches!(self.page, Page::Docker | Page::Deployments)
                && current.is_some()
                && let Some(target) = self.vm_target_row(m, cx)
            {
                content = content.child(target);
            }
            if let Some(busy) = p.busy.filter(|s| *s != "목록 갱신 중") {
                body = body.child(label(busy, 13., CPU))
            }
            if let Some(guest) = &p.snapshot_job {
                body = body.child(
                    label(
                        format!("{} · 스냅샷 생성 결과 확인 중", guest.label()),
                        13.,
                        CPU,
                    )
                    .truncate(),
                )
            }
            if let Some((title, detail)) = p.inventory_notice(m.paused) {
                let resuming = p.resuming_inventory(m.paused);
                let mut warning = card()
                    .p(px(14.))
                    .gap(px(6.))
                    .border_color(rgb(if resuming { LINE } else { 0xf3dab8 }))
                    .child(
                        row()
                            .gap(px(8.))
                            .flex_wrap()
                            .child(icon(TIMER, if resuming { CPU } else { ORANGE }, 16.))
                            .child(bold(title, 14.))
                            .child(label(detail, 12., MUTED))
                            .when(node && p.updated.is_some(), |r| {
                                r.child(
                                    button("pve-last-list", "이전 목록 보기", false)
                                        .ml_auto()
                                        .on_click(cx.listener(|this, _, w, cx| {
                                            this.guest_navigate(Page::Hosts, w, cx)
                                        })),
                                )
                            })
                            .when(
                                !m.paused
                                    && p.error.is_some()
                                    && !settings
                                    && (node || self.page == Page::Hosts),
                                |r| {
                                    r.child(
                                        button("pve-check-settings", "연결 설정", true)
                                            .when(!node || p.updated.is_none(), |b| b.ml_auto())
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.settings(cx)),
                                            ),
                                    )
                                },
                            ),
                    );
                if let Some(error) = p.error {
                    warning = warning.child(label(error, 13., 0x954807));
                }
                body = body.child(warning);
            } else if let Some(error) = p.error {
                body = body.child(label(error, 13., ORANGE))
            }
            if let Some(note) = &p.notice {
                body = body.child(label(note.clone(), 13., INK))
            }
            if settings || p.client.is_none() {
                if settings {
                    body = body.child(self.connection_card(m, cx));
                }
                body = body.child(self.pve_connection(p, cx));
                if settings {
                    body = body.child(self.preferences(m, cx));
                }
                body = body.child(
                    card().p(px(16.)).child(
                        row()
                            .gap(px(8.))
                            .child(bold(
                                if m.live.is_some() {
                                    "G10 · Ubuntu Server"
                                } else {
                                    "로컬 미리보기"
                                },
                                14.,
                            ))
                            .child(label("현재 창에서 전환", 12., MUTED))
                            .when(p.busy.is_none() && p.snapshot_job.is_none(), |r| {
                                r.child(button("back-ubuntu", "전환", false).ml_auto().on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.monitor.update(cx, |m, c| {
                                            m.pve.active = false;
                                            m.pve.stop_node();
                                            c.notify()
                                        });
                                        this.navigate(Page::Hosts, cx)
                                    }),
                                ))
                            }),
                    ),
                );
            } else if node {
                if !m.paused && p.error.is_none() && !p.resuming_inventory(m.paused) {
                    body = body.child(self.node_overview(m, cx));
                }
            } else if let Some(item) = current {
                let ssh_ready = self.pve.new_ssh_route(m).is_some();
                body = if self.page == Page::Terminal {
                    body.child(self.guest_access(m, item, cx))
                } else if self.page == Page::Deployments {
                    if ssh_ready {
                        body.child(self.guest_deployments(&item.guest, w, cx))
                    } else {
                        body.child(self.guest_access(m, item, cx))
                    }
                } else if self.page == Page::Docker {
                    if ssh_ready {
                        body.child(self.guest_docker(m, w.viewport_size().width < px(1010.), cx))
                    } else {
                        body.child(self.guest_access(m, item, cx))
                    }
                } else if self.page == Page::Storage {
                    body.child(self.guest_storage(item))
                        .when(ssh_ready, |r| {
                            r.child(self.guest_volumes(cx))
                                .child(self.storage_files(cx))
                        })
                        .child(self.guest_access(m, item, cx))
                } else {
                    body.child(self.guest_overview(
                        m,
                        item,
                        w.viewport_size().width < px(1060.),
                        cx,
                    ))
                    .child(self.guest_access(m, item, cx))
                };
            } else {
                body = body.child(self.pve_list(m, w, cx))
            }
        }
        row()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xfafbfd))
            .text_size(px(13.))
            .text_color(rgb(INK))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if this
                    .pve
                    .switch
                    .as_ref()
                    .is_some_and(|review| review.is_overlay())
                {
                    if e.keystroke.key == "escape" && !e.is_held {
                        this.cancel_guest_switch(w, cx);
                    }
                    cx.stop_propagation();
                    return;
                }
                if this.guest_jump_key(e, w, cx) {
                    return;
                }
                if this.pve.vm_change.is_some() {
                    if e.keystroke.key == "escape" {
                        this.pve.vm_change = None;
                        cx.notify();
                    }
                    cx.stop_propagation();
                    return;
                }
                if this.form.is_some() {
                    this.handle_key(e, w, cx);
                    return;
                }
                if this.dns_search_key(e, w, cx) {
                    return;
                }
                if this.page == Page::Hosts && this.monitor.read(cx).pve.client.is_some() {
                    let k = &e.keystroke;
                    if this.pve.switch.is_some() {
                        if k.key == "escape" {
                            this.pve.dismiss_switch();
                            cx.notify();
                        }
                        if matches!(k.key.as_str(), "escape" | "enter")
                            || (k.modifiers.platform && k.key == "f")
                        {
                            cx.stop_propagation();
                        }
                        return;
                    }
                    if this.guest_result_key(e, w, cx) {
                        cx.stop_propagation();
                        return;
                    }
                    let m = k.modifiers;
                    let field = this.pve.search.read(cx);
                    if m.platform && !m.alt && !m.shift && !m.control && k.key == "f" {
                        if let Some(c) = &mut this.pve.compare {
                            c.viewing = false;
                        } else if this.pve.list.cursor.is_some()
                            && this
                                .pve
                                .list
                                .select(&this.monitor.read(cx).pve.items, &field.text)
                                .len()
                                != 1
                        {
                            // 검색창으로 돌아가면 화면 밖에 남은 선택을 Enter로 열지 않는다.
                            this.pve.list.cursor = None;
                        }
                        this.pve.list_scroll.set_offset(Default::default());
                        w.focus(&field.focus.clone(), cx);
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if k.key == "escape" && field.focus.is_focused(w) && !field.text.is_empty() {
                        if !field.composing() {
                            this.pve.search.update(cx, |s, cx| s.set(String::new(), cx));
                        }
                        cx.stop_propagation();
                        return;
                    }
                    if k.key == "enter"
                        && this.pve.compare.is_some()
                        && !m.platform
                        && !m.control
                        && !m.alt
                        && !m.shift
                        && !field.composing()
                        && !e.is_held
                    {
                        this.show_comparison(w, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if k.key == "escape"
                        && this.pve.compare.is_some()
                        && !e.is_held
                        && !field.composing()
                    {
                        this.back_from_comparison(w, cx);
                        cx.stop_propagation();
                        return;
                    }
                }
                if this.page == Page::Deployments
                    && this.delivery.native()
                    && this.pve.new_ssh_route(this.monitor.read(cx)).is_some()
                    && this.project_key(e, w, cx)
                {
                    cx.stop_propagation();
                    return;
                }
                if this.page == Page::Deployments
                    && this.pve.new_ssh_route(this.monitor.read(cx)).is_some()
                    && this.runtime_key(e, w, cx)
                {
                    cx.stop_propagation();
                    return;
                }
                if this.page == Page::Storage
                    && this.pve.new_ssh_route(this.monitor.read(cx)).is_some()
                    && this.storage_key(e, w, cx)
                {
                    cx.stop_propagation();
                    return;
                }
                if this.page == Page::Docker
                    && this.pve.new_ssh_route(this.monitor.read(cx)).is_some()
                    && this.guest_tools.search_key(e, w, cx)
                {
                    cx.stop_propagation();
                    return;
                }
                if e.keystroke.key == "escape" {
                    this.pve.pending = None;
                    this.pve.cancel_snapshot();
                    this.dokploy.dismiss(cx);
                    this.projects.cancel_confirmation();
                    this.pve.forget = false;
                    this.guest_tools.cancel();
                    w.focus(&this.focus, cx);
                    cx.notify()
                }
                if e.keystroke.key == "tab"
                    && this.page != Page::Dns
                    && (this.page == Page::Settings || this.monitor.read(cx).pve.client.is_none())
                {
                    let fields = [&this.pve.address, &this.pve.id, &this.pve.secret];
                    let i = fields
                        .iter()
                        .position(|f| f.read(cx).focus.is_focused(w))
                        .map_or(0, |i| {
                            (i + if e.keystroke.modifiers.shift { 2 } else { 1 }) % 3
                        });
                    w.focus(&fields[i].read(cx).focus.clone(), cx)
                }
            }))
            .when(!narrow, |r| {
                r.child(self.sidebar(&terminal_theme::LIGHT, cx))
            })
            .child(content.child(body))
            .when_some(self.form.as_ref(), |r, d| r.child(self.dialog(d, cx)))
            .when_some(self.pve.jump.as_ref(), |r, jump| {
                r.child(jump.view(m, &self.pve, w, cx))
            })
            .when_some(
                self.pve
                    .switch
                    .as_ref()
                    .filter(|review| review.is_overlay()),
                |r, review| r.child(review.overlay(cx)),
            )
            .when_some(self.pve.vm_change.as_ref(), |r, change| {
                r.child(change.view(cx))
            })
    }
}

#[cfg(test)]
mod target_tests {
    use super::*;

    #[test]
    fn overview_waits_for_first_node_measurement_after_inventory_connects() {
        let mut p = State::default();
        assert_eq!(target_status_color(&p, true, false), MUTED);
        p.set_test_inventory_time("09:15");
        assert_eq!(p.node_status(false), "측정 중");
        assert_eq!(target_status_color(&p, true, false), CPU);
        assert_eq!(target_status_color(&p, false, false), GREEN);
        assert_eq!(target_status_color(&p, true, true), ORANGE);

        p.node.error = Some("SSH");
        assert_eq!(target_status_color(&p, true, false), ORANGE);
        assert_eq!(target_status_color(&p, false, false), GREEN);
        p.node.accept(
            serde_json::from_value(serde_json::json!({
                "node":"lab","uptime":60,"cores":4,"load":[0.1,0.2,0.3],
                "ram":8192,"available":4096,"swap":0,"swap_free":0,
                "disks":[],"stores":[],"filesystems":[],
                "counters":{"at":1.0,"ticks":1200,"idle":700,"network":{}}
            }))
            .unwrap(),
        );
        assert_eq!(p.node_status(false), "연결됨");
        assert_eq!(target_status_color(&p, true, false), GREEN);
        p.error = Some("API");
        assert_eq!(target_status_color(&p, true, false), ORANGE);
        assert_eq!(target_status_color(&p, false, false), ORANGE);
    }

    fn sample(kind: &str, name: &str) -> Guest {
        serde_json::from_value(serde_json::json!({
            "type":kind,"name":name,"node":"lab-1","vmid":711,"status":"running"
        }))
        .unwrap()
    }

    #[test]
    fn power_review_requires_the_same_guest_and_action_at_click_time() {
        let selected: Item = serde_json::from_str(
            r#"{"type":"qemu","node":"lab-1","vmid":711,"name":"api","status":"running"}"#,
        )
        .unwrap();
        let selected = Item {
            power: true,
            ..selected
        };
        let shown = (&selected.guest, Power::Shutdown);
        assert!(power_review_matches(shown, Some(shown), Some(&selected)));
        assert!(!power_review_matches(shown, None, Some(&selected)));
        assert!(!power_review_matches(shown, Some(shown), None));
        assert!(!power_review_matches(
            shown,
            Some((&selected.guest, Power::Reboot)),
            Some(&selected)
        ));
        for other in [sample("qemu", "new-api"), sample("lxc", "api")] {
            assert!(!power_review_matches(
                shown,
                Some((&other, Power::Shutdown)),
                Some(&selected)
            ));
            let replaced = Item {
                guest: other,
                ..selected.clone()
            };
            assert!(!power_review_matches(shown, Some(shown), Some(&replaced)));
        }
    }

    #[test]
    fn power_review_requires_available_controls_even_if_the_id_is_unchanged() {
        let mut item: Item = serde_json::from_str(
            r#"{"type":"lxc","node":"lab-1","vmid":711,"name":"job","status":"stopped"}"#,
        )
        .unwrap();
        let guest = item.guest.clone();
        let shown = (&guest, Power::Start);
        assert!(!power_review_matches(shown, Some(shown), Some(&item)));
        item.power = true;
        assert!(power_review_matches(shown, Some(shown), Some(&item)));
        item.lock = Some("snapshot".into());
        assert!(!power_review_matches(shown, Some(shown), Some(&item)));
        item.lock = None;
        item.guest.status = "running".into();
        assert!(!power_review_matches(shown, Some(shown), Some(&item)));
    }

    #[test]
    fn memory_caption_distinguishes_nearly_full_from_full_and_stopped() {
        let gib = 1u64 << 30;
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "type":"lxc","node":"lab","vmid":117,"status":"running","mem":2*gib,"maxmem":2*gib
        }))
        .unwrap();
        assert_eq!(ram_caption(&item), "2 GiB / 2 GiB");
        item.mem = Some(2 * gib - 32 * 1024 * 1024);
        assert_eq!(ram_caption(&item), "1.97 GiB / 2 GiB");
        item.mem = Some(2 * gib - 1);
        assert_eq!(ram_caption(&item), "2 GiB · <1 MiB 남음");
        item.mem = Some(2 * gib + (1 << 20));
        assert_eq!(ram_caption(&item), "2 GiB · 1 MiB 초과");
        item.guest.status = "stopped".into();
        assert_eq!(ram_caption(&item), "할당 2 GiB");
        item.maxmem = None;
        assert_eq!(ram_caption(&item), "측정값 없음");
    }

    #[test]
    fn network_caption_shows_only_the_selected_direction_and_current_rate() {
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "type":"qemu","node":"lab","vmid":117,"status":"running","netin":9000,"netout":2000
        }))
        .unwrap();
        let caption =
            |order, item: &Item, previous| network_caption(order, item, previous).unwrap();
        assert_eq!(caption(Order::Receive, &item, false), "수신 평균 —");
        item.receive_rate = Some(0.);
        item.send_rate = Some(0.3);
        assert_eq!(caption(Order::Receive, &item, false), "수신 평균 0 B/s");
        assert_eq!(caption(Order::Send, &item, false), "송신 평균 1 B/s 미만");
        assert!(network_caption(Order::Id, &item, false).is_none());
        item.send_rate = Some(1_500_000.);
        assert_eq!(caption(Order::Send, &item, false), "송신 평균 1.5 MB/s");
        assert_eq!(caption(Order::Send, &item, true), "송신 평균 —");
        item.guest.status = "stopped".into();
        assert_eq!(caption(Order::Send, &item, false), "송신 평균 —");
    }

    #[test]
    fn target_preserves_type_id_node_and_host_even_if_no_guest_name_is_set() {
        let vm = sample("qemu", "  ");
        let host = "192.0.2.105";
        assert_eq!(guest_badge(&vm), "VM 711");
        assert_eq!(guest_name(&vm), "이름 없음");
        assert_eq!(target_hint(host, None), "Proxmox   192.0.2.105");
        let container = sample("lxc", "workshop");
        let hint = target_hint(host, Some(&container));
        assert!(hint.contains("LXC 711") && hint.contains("workshop"));
        assert!(hint.contains("lab-1") && hint.contains(host));
    }

    #[test]
    fn long_names_wrap_without_loss_or_extra_control_lines() {
        let host = format!("{}.lab.test", "pve".repeat(18));
        let name = "가".repeat(86);
        let hint = target_hint(&host, Some(&sample("qemu", &name)));
        let joined = hint.replace('\n', "");
        assert!(joined.contains(&name) && joined.contains(&host));
        assert!(hint.lines().all(|row| row.chars().count() <= 56));
        let hint = target_hint("lab.test", Some(&sample("lxc", "lab\nserver")));
        assert_eq!(hint.lines().count(), 3);
        assert!(hint.contains("lab server"));
    }
}
