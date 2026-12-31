//! 선택한 VM·LXC의 상태와 할당량은 SSH 접속 여부와 무관하게 표시한다.
use super::*;

#[path = "guest_memory_card.rs"]
mod guest_memory_card;

pub(super) fn power_status(status: &str, previous: bool) -> (String, u32) {
    match status {
        "running" if previous => ("조회 시 실행".into(), MUTED),
        "running" => ("실행 중".into(), GREEN),
        "stopped" if previous => ("조회 시 정지".into(), MUTED),
        "stopped" => ("정지".into(), MUTED),
        other if previous => (format!("조회 시 {other}"), MUTED),
        other => (other.into(), MUTED),
    }
}

pub(super) fn quantity(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1048576 => format!("{:.1} KiB", bytes as f64 / 1024.),
        n if n < 1 << 40 => guest_size(n),
        n if n < 1 << 50 => format!("{:.2} TiB", n as f64 / (1u64 << 40) as f64),
        n if n < 1 << 60 => format!("{:.2} PiB", n as f64 / (1u64 << 50) as f64),
        n => format!("{:.2} EiB", n as f64 / (1u64 << 60) as f64),
    }
}

fn percentage(ratio: f64) -> String {
    let shown = guest_list::displayed_percent(ratio);
    if ratio > 0. && shown == 0. {
        "<0.1%".into()
    } else {
        format!("{shown:.1}%")
    }
}

pub(super) fn headroom(used: u64, limit: u64) -> String {
    if used == limit {
        return "여유 없음".into();
    }
    let note = if used < limit { "남음" } else { "초과" };
    format!("{} {note}", quantity(used.abs_diff(limit)))
}

fn stat(
    path: &str,
    title: &'static str,
    value: String,
    hint: String,
    ratio: Option<f64>,
    remaining: Option<String>,
) -> Stateful<Div> {
    let high = ratio.is_some_and(|n| guest_list::displayed_percent(n) >= 85.);
    let color = if high { ORANGE } else { CPU };
    let mut tip = format!("{title}  ·  {value}  ·  {hint}");
    if let Some(n) = &remaining {
        tip.push_str(&format!("  ·  할당량 기준 {n}"));
    }
    card()
        .id(title)
        .p(px(14.))
        .gap(px(8.))
        .flex_1()
        .min_w_0()
        .child(
            row()
                .gap(px(6.))
                .child(icon(path, CPU, 16.))
                .child(label(title, 13., MUTED)),
        )
        .child(
            row()
                .gap(px(5.))
                .child(
                    bold(value, 20.)
                        .truncate()
                        .min_w_0()
                        .max_w_full()
                        .flex_shrink_0(),
                )
                .when_some(remaining, |r, n| {
                    r.child(
                        label(n, 11., if high { ORANGE } else { MUTED })
                            .ml_auto()
                            .min_w_0()
                            .truncate(),
                    )
                }),
        )
        .child(div().h(px(5.)).rounded_full().when_some(ratio, |r, n| {
            r.bg(rgb(LINE)).child(
                div()
                    .rounded_full()
                    .h_full()
                    .w(relative(n.clamp(0., 1.) as f32))
                    .bg(rgb(color)),
            )
        }))
        .child(label(hint, 12., MUTED).truncate())
        .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into())
}

// QEMU는 게스트 내부의 실제 사용량이 없어도 disk가 0인 경우가 있다.
fn disk_usage(item: &Item) -> Option<u64> {
    item.disk
        .filter(|_| item.guest.kind == "lxc" && item.guest.status == "running")
}

pub(super) fn root_line(item: &Item, previous: bool) -> Div {
    let Some((used, limit)) = guest_list::root(item) else {
        return label(
            if item.guest.kind == "qemu" {
                "VM 내부 사용량 미제공"
            } else {
                "루트 사용률 미확인"
            },
            11.,
            MUTED,
        )
        .truncate();
    };
    let ratio = used as f64 / limit as f64;
    let ink = if previous {
        MUTED
    } else if guest_list::displayed_percent(ratio) >= 85. {
        ORANGE
    } else {
        GREEN
    };
    row()
        .gap(px(5.))
        .child(label(format!("루트 {}", percentage(ratio)), 11., ink).flex_shrink_0())
        .child(
            label(headroom(used, limit), 11., MUTED)
                .truncate()
                .min_w_0(),
        )
        .child(
            div()
                .min_w_0()
                .max_w(px(130.))
                .flex_1()
                .h(px(4.))
                .rounded_full()
                .bg(rgb(LINE))
                .child(
                    div()
                        .w(relative(ratio.min(1.) as f32))
                        .h_full()
                        .rounded_full()
                        .bg(rgb(ink)),
                ),
        )
}

pub(super) fn root_tip(item: &Item) -> Option<String> {
    let (used, limit) = guest_list::root(item)?;
    Some(format!(
        "루트 {} / {}  ·  {}",
        quantity(used),
        quantity(limit),
        headroom(used, limit)
    ))
}

fn capacity(
    path: &str,
    title: &'static str,
    used: Option<u64>,
    limit: Option<u64>,
) -> Stateful<Div> {
    let limit = limit.filter(|n| *n > 0);
    let (value, detail, ratio, remaining) = match (used, limit) {
        (Some(used), Some(max)) => {
            let ratio = used as f64 / max as f64;
            (
                percentage(ratio),
                format!("{} / {}", quantity(used), quantity(max)),
                Some(ratio),
                Some(headroom(used, max)),
            )
        }
        (Some(n), None) => (quantity(n), "사용량  ·  할당량 미확인".into(), None, None),
        (None, Some(n)) => (quantity(n), "할당 용량".into(), None, None),
        _ => ("—".into(), "측정값 없음".into(), None, None),
    };
    stat(path, title, value, detail, ratio, remaining)
}

fn network_values(item: &Item, previous: bool) -> [(String, String); 2] {
    [(Order::Receive, item.netin), (Order::Send, item.netout)].map(|(direction, total)| {
        let speed = direction
            .rate(item, previous)
            .map_or_else(|| "—".into(), crate::dashboard::node_page::guest_speed);
        let bytes = total
            .filter(|_| item.guest.status == "running")
            .map_or_else(|| "—".into(), quantity);
        (speed, bytes)
    })
}

fn network_note(item: &Item, previous: bool) -> (String, &'static str) {
    if previous {
        return (
            "이전 목록".into(),
            "이전 목록에서는 현재 속도를 확인할 수 없습니다.",
        );
    }
    if item.guest.status != "running" {
        let state = if item.guest.status == "stopped" {
            "게스트 정지"
        } else {
            "실행 미확인"
        };
        return (
            state.into(),
            "실행 중인 게스트만 네트워크 사용량을 표시합니다.",
        );
    }

    let status =
        |direction: Order, total: Option<u64>| match (direction.rate(item, previous), total) {
            (_, None) => Some("누적량 미확인"),
            (None, _) => Some("연속 측정 대기"),
            _ => None,
        };
    let note = match (
        status(Order::Receive, item.netin),
        status(Order::Send, item.netout),
    ) {
        (None, None) => "최근 평균 속도".into(),
        (Some(rx), Some(tx)) if rx == tx => rx.into(),
        (Some(rx), Some(tx)) => format!("↓ {rx} · ↑ {tx}"),
        (Some(rx), None) => format!("수신 {rx}"),
        (None, Some(tx)) => format!("송신 {tx}"),
    };
    (
        note,
        "속도를 계산하려면 누적량을 두 번 연속 측정하고\n두 측정 사이에 가동 시간이 늘어야 합니다.",
    )
}

fn network_card(item: &Item, previous: bool) -> Stateful<Div> {
    let [(rx, received), (tx, sent)] = network_values(item, previous);
    let (note, detail) = network_note(item, previous);
    let cumulative = if previous { "이전 누적" } else { "누적" };
    let tip = format!(
        "{note}\n수신 {rx}  ·  {cumulative} {received}\n송신 {tx}  ·  {cumulative} {sent}\n{detail}"
    );
    let line = |arrow: &str, speed: String, total: String| {
        row()
            .gap(px(5.))
            .child(bold(format!("{arrow} {speed}"), 14.).min_w_0().truncate())
            .child(label(total, 11.5, MUTED).ml_auto().flex_shrink_0())
    };
    card()
        .id("guest-traffic")
        .p(px(14.))
        .gap(px(4.))
        .flex_1()
        .min_w_0()
        .child(
            row()
                .gap(px(6.))
                .child(icon(TRAFFIC, CPU, 16.))
                .child(label("네트워크", 13., MUTED))
                .child(label(cumulative, 11., MUTED).ml_auto()),
        )
        .child(line("↓", rx, received))
        .child(line("↑", tx, sent))
        .child(label(note, 11., MUTED).truncate())
        .tooltip(move |_, cx| cx.new(|_| ToolLabel(tip.clone().into())).into())
}

fn host_available(m: &Monitor, guest: &Guest) -> Option<u64> {
    let p = &m.pve;
    if !p.active
        || p.updated.is_none()
        || p.previous_inventory(m.paused)
        || p.node.error.is_some()
        || p.node.expired()
    {
        return None;
    }
    let sample = p.node.latest.as_deref()?;
    (sample.node == guest.node).then_some(sample.available)
}

fn resource_cards(item: &Item, narrow: bool, previous: bool, available: Option<u64>) -> Div {
    let cpu = guest_list::cpu(item);
    let cores = item
        .maxcpu
        .filter(|n| *n > 0)
        .map_or("할당량 미확인".into(), |n| format!("가상 CPU {n}개"));
    let memory = capacity(
        MEMORY_ICON,
        "게스트 메모리",
        guest_list::ram(item),
        item.maxmem,
    )
    .child(label(format!("본체 가용 {}", amount(available)), 12., MUTED).truncate());
    let pair = || {
        row()
            .items_stretch()
            .gap(px(10.))
            .min_w_0()
            .when(!narrow, |r| r.flex_1())
    };
    (if narrow { col() } else { row().items_stretch() })
        .gap(px(10.))
        .child(
            pair()
                .child(stat(
                    CHIP,
                    "CPU",
                    cpu.map_or("—".into(), percentage),
                    cores,
                    cpu,
                    None,
                ))
                .child(memory),
        )
        .child(
            pair()
                .child(capacity(
                    DRIVE,
                    if item.guest.kind == "lxc" {
                        "루트 디스크"
                    } else {
                        "디스크"
                    },
                    disk_usage(item),
                    item.maxdisk,
                ))
                .child(network_card(item, previous)),
        )
}

fn amount(bytes: Option<u64>) -> String {
    bytes.map(quantity).unwrap_or_else(|| "미확인".into())
}

fn vm_address_preview(text: &str, composing: bool) -> Result<Option<String>, &'static str> {
    let address = text.trim();
    if composing || address.is_empty() {
        return Ok(None);
    }
    // 실제 대상 지정과 동일한 파서가 허용한 주소만 미리 보기에 노출한다.
    match Vm::parse(address) {
        Ok(vm) => Ok(Some(vm.address())),
        Err(_) if address.starts_with("ssh ") => {
            Err("ssh 명령을 빼고 사용자@IPv4 또는 사용자@IPv4:포트만 입력하세요.")
        }
        Err(_) if !address.contains('@') => Err("사용자 이름과 IPv4 주소 사이에 @를 넣으세요."),
        Err(_) if address.matches(':').count() > 1 => {
            Err("이 연결에는 VM의 IPv4 주소를 사용하세요.")
        }
        Err(_)
            if address.split_once('@').is_some_and(|(_, host)| {
                host.split_once(':')
                    .is_some_and(|(_, port)| !matches!(port.parse::<u16>(), Ok(1..)))
            }) =>
        {
            Err("포트는 1에서 65535 사이로 입력하거나 콜론과 포트를 함께 빼세요.")
        }
        Err(_) => Err("VM의 사용자 이름과 IPv4 주소를 확인하세요. 예시  dev@192.0.2.10"),
    }
}

// 계정 이름이나 경유 노드가 길어도 실제 목적지인 IP와 포트는 항상 남긴다.
fn vm_address_line(value: String, size: f32, color: u32) -> Stateful<Div> {
    let (prefix, destination) = value.split_at(value.rfind('@').unwrap_or(0));
    row()
        .min_w_0()
        .child(label(prefix.to_owned(), size, color).min_w_0().truncate())
        .child(label(destination.to_owned(), size, color).flex_shrink_0())
        .id("vm-ssh-address")
        .tooltip(move |_, cx| cx.new(|_| ToolLabel(value.clone().into())).into())
}

#[derive(Clone, Copy)]
enum VmAddressAction {
    Remember,
    Recall,
    Forget,
}

#[derive(Clone, PartialEq)]
struct VmAddressChoice {
    address: String,
    remembered: bool,
    bound: bool,
}

fn can_recall(text: &str, composing: bool) -> bool {
    text.is_empty() && !composing
}

impl Dashboard {
    pub(super) fn guest_storage(&self, item: &Item) -> Div {
        let g = &item.guest;
        let limit = item.maxdisk.filter(|n| *n > 0);
        let mut disk = card()
            .p(px(16.))
            .gap(px(14.))
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(DRIVE, CPU, 18.))
                    .child(bold(g.label(), 14.).truncate()),
            )
            .child(
                row()
                    .child(label("할당된 디스크", 13., MUTED))
                    .child(bold(amount(limit), 14.).ml_auto()),
            );
        if let Some(used) = disk_usage(item) {
            let ratio = limit.map(|max| used as f64 / max as f64);
            let detail = match ratio {
                Some(n) => format!("{}   ·   {} 사용", percentage(n), quantity(used)),
                None => format!("{} 사용", quantity(used)),
            };
            disk = disk.child(
                row()
                    .gap(px(14.))
                    .child(bold("/", 14.))
                    .when_some(ratio, |r, n| {
                        let high = guest_list::displayed_percent(n) >= 85.;
                        r.child(
                            div().flex_1().h(px(6.)).rounded_full().bg(rgb(LINE)).child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .w(relative(n.min(1.) as f32))
                                    .bg(rgb(if high { ORANGE } else { CPU })),
                            ),
                        )
                    })
                    .child(label(detail, 13., INK).ml_auto()),
            );
        }
        disk
    }

    fn guest_neighbors(&self, m: &Monitor, guest: &Guest, narrow: bool, cx: &Context<Self>) -> Div {
        let p = &self.pve;
        let input = p.search.read(cx);
        let note = |text: &'static str| label(text, 12., MUTED);
        if !m.pve.current_inventory(m.paused) {
            return note("서버 목록을 다시 조회한 뒤 이전·다음 결과로 이동할 수 있습니다.");
        }
        if input.composing() || p.editing_snapshot() || p.pending.is_some() {
            return note("진행 중인 입력이나 확인을 마친 뒤 이전·다음 결과로 이동하세요.");
        }
        let Some(selected) = &p.selected else {
            return div();
        };
        let Some(results) = p.list.neighbors(&m.pve.items, &input.text, guest) else {
            return note(
                "현재 게스트가 결과에 없습니다. 서버 목록에서 검색어나 필터를 확인하세요.",
            );
        };
        let link = |previous: bool, target: Option<&Guest>| {
            let (id, title) = if previous {
                ("guest-previous", "이전")
            } else {
                ("guest-next", "다음")
            };
            let slot = row().flex_1().min_w_0().justify_center();
            let Some(target) = target else {
                return slot.child(label(format!("{title} 결과 없음"), 12., MUTED));
            };
            let hint = target_hint(m.pve.name(), Some(target));
            let session = Arc::downgrade(&selected.session);
            let source = guest.clone();
            let target = target.clone();
            let browse = p.list.browse(&input.text, previous);
            // 누르고 있는 동안 갱신된 행이 이전 버튼의 클릭 상태를 이어받지 않게 한다.
            let pair = format!(
                "{} {} {hint} {}",
                source.label(),
                source.status,
                target.status
            );
            slot.child(
                button((gpui::ElementId::from(id), pair), title, true)
                    .role(gpui::Role::Button)
                    .aria_label(format!("{title} {}", target.label()))
                    .w_full()
                    .min_w_0()
                    .child(bold(guest_badge(&target), 12.).flex_shrink_0())
                    .child(
                        label(guest_name(&target).to_owned(), 12., MUTED)
                            .min_w_0()
                            .truncate(),
                    )
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.clone().into())).into())
                    .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                        if event.click_count() == 1
                            && this
                                .pve
                                .selected
                                .as_ref()
                                .is_some_and(|s| session.ptr_eq(&Arc::downgrade(&s.session)))
                            && this
                                .pve
                                .current(this.monitor.read(cx))
                                .is_some_and(|i| i.guest == source)
                        {
                            this.choose_guest_from(&target, Some(&browse), w, cx);
                        }
                    })),
            )
        };
        let order = Order::OPTIONS
            .into_iter()
            .find(|(o, _)| *o == p.list.order)
            .map_or("", |(_, label)| label);
        let summary = label(
            format!(
                "서버 목록  ·  {} / {}  ·  {order}",
                results.number, results.total
            ),
            12.,
            MUTED,
        )
        .flex_shrink_0();
        let links = row()
            .gap(px(12.))
            .child(link(true, results.previous))
            .child(link(false, results.next));
        if narrow {
            col().gap(px(6.)).child(summary).child(links)
        } else {
            row()
                .gap(px(12.))
                .child(summary)
                .child(links.flex_1().min_w_0())
        }
    }

    pub(super) fn guest_overview(
        &self,
        m: &Monitor,
        item: &Item,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Div {
        let g = &item.guest;
        let previous = m.pve.previous_inventory(m.paused);
        let (state, color) = power_status(&g.status, previous);
        let running = g.status == "running";
        let uptime = item.uptime.filter(|_| running).map_or("—".into(), |s| {
            format!("{}일 {}시간 {}분", s / 86400, s / 3600 % 24, s / 60 % 60)
        });
        let uptime_title = if previous {
            "조회 시 가동 시간"
        } else {
            "가동 시간"
        };
        col()
            .gap(px(12.))
            .flex_shrink_0()
            .child(
                card()
                    .p(px(16.))
                    .gap(px(12.))
                    .child(
                        row()
                            .gap(px(10.))
                            .child(icon(if g.kind == "lxc" { BOX } else { DRIVE }, CPU, 21.))
                            .child(
                                bold(
                                    if g.name.is_empty() {
                                        format!("게스트 {}", g.vmid)
                                    } else {
                                        g.name.clone()
                                    },
                                    18.,
                                )
                                .truncate()
                                .min_w_0(),
                            )
                            .child(dot(color).flex_shrink_0())
                            .child(
                                label(state, 12., color)
                                    .max_w(px(145.))
                                    .truncate()
                                    .flex_shrink_0(),
                            )
                            .child(
                                button("guest-list", "서버 목록", false)
                                    .flex_shrink_0()
                                    .ml_auto()
                                    .on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.navigate(Page::Hosts, cx)
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        row()
                            .gap(px(12.))
                            .child(
                                label(
                                    format!(
                                        "{} {}   ·   {}",
                                        if g.kind == "lxc" { "LXC" } else { "VM" },
                                        g.vmid,
                                        g.node
                                    ),
                                    13.,
                                    MUTED,
                                )
                                .min_w_0()
                                .truncate(),
                            )
                            .child(
                                label(format!("{uptime_title}   {uptime}"), 12., MUTED)
                                    .flex_shrink_0()
                                    .ml_auto(),
                            ),
                    )
                    .child(self.guest_neighbors(m, g, narrow, cx)),
            )
            .child(resource_cards(item, narrow, previous, host_available(m, g)))
            .when(
                !previous
                    && inside_allowed(m, g)
                    && GuestRoute::vm_name_conflict(g, &m.pve.items).is_none(),
                |c| c.child(self.guest_memory_card(m, narrow, cx)),
            )
            .child(self.pve_detail(m, item, cx))
            .child(self.recovery_card(m, item, cx))
    }
}

fn guest_ready(m: &Monitor, g: &Guest) -> bool {
    m.pve.active
        && m.pve.current_inventory(m.paused)
        && g.status == "running"
        && m.pve
            .items
            .iter()
            .any(|i| i.guest == *g && i.lock.is_none())
}

fn needs_node_change(m: &Monitor, g: &Guest) -> bool {
    m.pve
        .client
        .as_ref()
        .is_some_and(|client| GuestRoute::node_mismatch(&client.host, &g.node) == Ok(true))
}

pub(super) fn inside_allowed(m: &Monitor, g: &Guest) -> bool {
    guest_ready(m, g) && !needs_node_change(m, g)
}

impl Panel {
    fn vm_address_choice(&self, m: &Monitor) -> Option<VmAddressChoice> {
        let item = self.current(m)?;
        let selected = self.selected.as_ref()?;
        if !selected.enabled || !inside_allowed(m, &item.guest) {
            return None;
        }
        let visit = self.recent.vm_visit(&m.pve, item)?;
        let bound = selected.vm.as_ref();
        Some(VmAddressChoice {
            address: visit.address.as_ref().or(bound)?.address(),
            remembered: visit.address.is_some(),
            bound: bound.is_some(),
        })
    }

    fn recalled_vm_current(&self, m: &Monitor) -> bool {
        self.recalled_vm.as_ref().is_none_or(|address| {
            self.vm_address_choice(m).is_some_and(|choice| {
                choice.remembered && !choice.bound && choice.address == *address
            })
        })
    }

    // 전원 상태가 바뀌어도 개요는 유지하되 내부 명령과 대기 중인 파일 전송의 수명은 끝낸다.
    pub(in crate::dashboard) fn sync_guest(&mut self, m: &Monitor) -> bool {
        if self.selected.is_none() {
            return false;
        }
        let Some(i) = self.current(m) else {
            self.selected = None;
            return true;
        };
        let active = inside_allowed(m, &i.guest);
        let selected = self.selected.as_mut().unwrap();
        selected
            .recovery
            .sync(m, i, selected.guest.status != i.guest.status);
        selected.guest.status.clone_from(&i.guest.status);
        if selected.enabled == active {
            return false;
        }
        selected.enabled = active;
        selected.session = Arc::new(());
        !active
    }
    pub(in crate::dashboard) fn route(&self, m: &Monitor) -> Option<GuestRoute> {
        let i = self.current(m)?;
        let selected = self.selected.as_ref()?;
        if !selected.enabled
            || !inside_allowed(m, &i.guest)
            || (i.guest.kind == "qemu" && selected.vm.is_none())
        {
            return None;
        }
        Some(GuestRoute {
            client: selected.client.clone(),
            guest: i.guest.clone(),
            vm: selected.vm.clone(),
            session: Arc::downgrade(&selected.session),
        })
    }

    // 이미 연 셸과 전송 결과의 귀속은 유지하고 새 연결만 보류한다.
    pub(in crate::dashboard) fn new_ssh_route(&self, m: &Monitor) -> Option<GuestRoute> {
        self.route(m)
            .filter(|route| GuestRoute::vm_name_conflict(&route.guest, &m.pve.items).is_none())
    }
}

impl Dashboard {
    pub(in crate::dashboard) fn clear_stale_vm_input(&mut self, cx: &mut Context<Self>) {
        if self.pve.recalled_vm_current(self.monitor.read(cx)) {
            return;
        }
        // 사용자가 수정한 초안이나 조합 중인 입력은 이 창에서 기억한 주소와 구별한다.
        if let Some(address) = self.pve.recalled_vm.take() {
            self.pve.vm_input.update(cx, |input, c| {
                if !input.composing() && input.text == address {
                    input.set(String::new(), c);
                }
            });
        }
    }

    pub(in crate::dashboard) fn reset_inside(&mut self, cx: &mut Context<Self>) {
        self.ssh = None;
        self.guest_tools = guest_tools::Tools::new(cx);
        self.delivery = guest_deployments::Panel::new(cx);
        self.projects = live_projects::State::new(cx);
        self.dokploy.disconnect(cx);
        self.files = storage_files::State::new(cx);
    }

    pub(in crate::dashboard) fn guest_navigate(
        &mut self,
        page: Page,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if page == Page::Terminal
            && let Some(route) = self.pve.new_ssh_route(self.monitor.read(cx))
        {
            self.start_workspace(Destination::Guest(route), None, w, cx);
            return;
        }
        self.navigate(page, cx);
        if page == Page::Deployments && self.pve.new_ssh_route(self.monitor.read(cx)).is_some() {
            self.open_guest_deployments(cx);
        }
        self.refresh_guest_tools(true, cx);
        w.focus(&self.focus, cx);
    }

    pub(super) fn vm_target_row(&self, m: &Monitor, cx: &Context<Self>) -> Option<Div> {
        let route = self.pve.new_ssh_route(m)?;
        let address = route.vm.as_ref()?.address();
        let path = format!("{} 경유   →   {address}", route.guest.node);
        let name = format!("{} SSH 대상 변경", guest_badge(&route.guest));
        let page = self.page;
        let activate = std::rc::Rc::new(cx.listener(move |this, _: &(), w, cx| {
            // 화면을 그린 뒤 다른 VM이나 같은 VM의 새 세션으로 바뀐 경우에는 닫지 않는다.
            if this.page == page
                && !this.dashboard_covered()
                && let Some(now) = this.pve.new_ssh_route(this.monitor.read(cx))
                && route.session.ptr_eq(&now.session)
                && route.guest == now.guest
                && now.vm.is_some_and(|vm| vm.address() == address)
            {
                this.review_vm_change(w, cx);
            }
        }));
        let press = activate.clone();
        let change = button("vm-unbind", "SSH 대상 변경", false)
            .flex_shrink_0()
            .ml_auto()
            .when(!self.dashboard_covered(), |b| {
                b.role(gpui::Role::Button)
                    .aria_label(name)
                    .aria_description(path.clone())
                    .on_a11y_action(gpui::AccessibleAction::Click, move |_, w, cx| {
                        press(&(), w, cx)
                    })
                    .on_click(move |event, w, cx| {
                        if event.click_count() == 1 {
                            activate(&(), w, cx);
                        }
                    })
            });
        Some(
            row()
                .min_w_0()
                .flex_shrink_0()
                .gap(px(8.))
                .child(icon("M4 5l7 7-7 7 M13 18h7", CPU, 16.))
                .child(vm_address_line(path, 13., INK).flex_1())
                .child(change),
        )
    }

    pub(super) fn guest_access(&self, m: &Monitor, item: &Item, cx: &Context<Self>) -> Div {
        let g = &item.guest;
        let mut card = card().p(px(16.)).gap(px(10.)).child(
            row()
                .gap(px(8.))
                .child(icon("M4 5l7 7-7 7 M13 18h7", CPU, 18.))
                .child(bold("게스트 연결", 15.))
                .child(label(g.label(), 12., MUTED).min_w_0().truncate().ml_auto()),
        );
        if !guest_ready(m, g) {
            return card.child(label(
                if g.status != "running" {
                    "게스트가 실행 중일 때 배포 관리, Docker, 터미널과 파일 관리를 사용할 수 있습니다."
                } else if item.lock.is_some() {
                    "진행 중인 작업이 끝나면 다시 선택하세요."
                } else if m.pve.resuming_inventory(m.paused) {
                    "새 목록에서 실행 상태를 확인한 뒤 게스트에 연결할 수 있습니다."
                } else {
                    "서버 연결과 실시간 갱신을 확인하세요."
                },
                13.,
                MUTED,
            ));
        }
        if needs_node_change(m, g) {
            return card.child(label(
                format!(
                    "이 게스트는 다른 노드에 있어 SSH 작업을 사용할 수 없습니다. 설정에서 Proxmox를 {} 노드에 다시 연결하세요.",
                    g.node
                ),
                13.,
                MUTED,
            ));
        }
        if let Some(other) = GuestRoute::vm_name_conflict(g, &m.pve.items) {
            let title = "SSH 대상 확인 필요";
            let detail = format!(
                "{}에서도 같은 짧은 호스트 이름을 사용합니다. 이름을 구분할 수 있을 때까지 새 SSH 연결을 보류합니다.",
                guest_badge(other)
            );
            return card.child(
                col()
                    .gap(px(6.))
                    .id("vm-name-conflict")
                    .role(gpui::Role::Status)
                    .aria_label(format!("{title} · {detail}"))
                    .child(bold(title, 14.).text_color(rgb(ORANGE)))
                    .child(label(detail, 13., MUTED)),
            );
        }
        if g.kind == "qemu" {
            if self.page == Page::Deployments {
                card = card.child(label(
                    "이 VM에 SSH로 연결하면 Dokploy API 키 없이 프로젝트를 배포할 수 있습니다.",
                    13.,
                    INK,
                ));
            }
            let target = self.vm_target_row(m, cx);
            let bound = target.is_some();
            card = card.child(target.unwrap_or_else(|| self.vm_address_form(g, cx)));
            if let Some(controls) = self.vm_address_controls(m, cx) {
                card = card.child(controls);
            }
            if !bound {
                return card;
            }
        } else {
            card = card.child(label(
                format!(
                    "{} SSH 경유   →   LXC {}   ·   컨테이너 내부 관리자 권한",
                    g.node, g.vmid
                ),
                12.,
                MUTED,
            ));
        }
        card.child(
            row().gap(px(8.)).children(
                [
                    (Page::Deployments, "배포 관리"),
                    (Page::Docker, "Docker"),
                    (Page::Terminal, "터미널 열기"),
                    (Page::Storage, "저장 공간"),
                ]
                .into_iter()
                .filter(|(page, _)| *page != self.page)
                .map(|(page, title)| {
                    button(title, title, page == Page::Terminal).on_click(
                        cx.listener(move |this, _, w, cx| this.guest_navigate(page, w, cx)),
                    )
                }),
            ),
        )
    }
    fn vm_address_controls(&self, m: &Monitor, cx: &Context<Self>) -> Option<Div> {
        let shown = self.pve.vm_address_choice(m)?;
        let session = &self.pve.selected.as_ref()?.session;
        let control = |id: &'static str, title, action| {
            let shown = shown.clone();
            let session = Arc::downgrade(session);
            button(id, title, false)
                .flex_shrink_0()
                .role(gpui::Role::Button)
                .aria_label(title)
                .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                    let Some(selected) = &this.pve.selected else {
                        return;
                    };
                    if event.click_count() != 1
                        || !session.ptr_eq(&Arc::downgrade(&selected.session))
                        || this.pve.vm_address_choice(this.monitor.read(cx)).as_ref()
                            != Some(&shown)
                    {
                        return;
                    }
                    match action {
                        VmAddressAction::Remember => {
                            this.pve
                                .recent
                                .remember_vm(&selected.guest, selected.vm.clone());
                        }
                        VmAddressAction::Forget => {
                            this.pve.recent.remember_vm(&selected.guest, None);
                            this.clear_stale_vm_input(cx);
                        }
                        VmAddressAction::Recall => {
                            let input = this.pve.vm_input.read(cx);
                            if !can_recall(&input.text, input.composing()) {
                                return;
                            }
                            this.pve.recalled_vm = Some(shown.address.clone());
                            this.pve
                                .vm_input
                                .update(cx, |input, c| input.set(shown.address.clone(), c));
                            w.focus(&this.pve.vm_input.read(cx).focus.clone(), cx);
                        }
                    }
                    cx.notify();
                }))
        };
        let input = self.pve.vm_input.read(cx);
        let recall = !shown.bound && can_recall(&input.text, input.composing());
        let hint = if !shown.remembered {
            "다른 게스트로 이동하면 주소가 지워집니다."
        } else if shown.bound {
            "이 창의 최근 게스트에 주소를 기억했습니다."
        } else if recall {
            "이 창에서 기억한 주소가 있습니다."
        } else if self.pve.recalled_vm.is_some() {
            "불러온 주소를 확인한 뒤 대상을 지정하세요."
        } else {
            "입력란을 비우면 기억한 주소를 불러올 수 있습니다."
        };
        Some(
            row()
                .gap(px(8.))
                .child(label(hint, 12., MUTED).flex_1().min_w_0())
                .when(recall, |r| {
                    r.child(control(
                        "vm-recall",
                        "주소 불러오기",
                        VmAddressAction::Recall,
                    ))
                })
                .child(if shown.remembered {
                    control("vm-forget", "기억 지우기", VmAddressAction::Forget)
                } else {
                    control("vm-remember", "이 창에서 기억", VmAddressAction::Remember)
                }),
        )
    }

    fn vm_address_form(&self, guest: &Guest, cx: &Context<Self>) -> Div {
        let input = self.pve.vm_input.read(cx);
        let preview = vm_address_preview(&input.text, input.composing());
        let bind = if let Ok(Some(expected)) = &preview
            && let Some(selected) = &self.pve.selected
        {
            let expected = expected.clone();
            let target = guest.clone();
            let session = Arc::downgrade(&selected.session);
            button("vm-bind", "대상 지정", true)
                .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                    let input = this.pve.vm_input.read(cx);
                    let monitor = this.monitor.read(cx);
                    if e.click_count() != 1
                        || input.composing()
                        || !inside_allowed(monitor, &target)
                        || GuestRoute::vm_name_conflict(&target, &monitor.pve.items).is_some()
                        || !this.pve.recalled_vm_current(monitor)
                    {
                        return;
                    }
                    if let Ok(vm) = Vm::parse(&input.text)
                        && vm.address() == expected
                        && let Some(item) = this.pve.current(monitor)
                        && let Some(selected) = &mut this.pve.selected
                        && selected.guest == target
                        && session.ptr_eq(&Arc::downgrade(&selected.session))
                        && selected.vm.is_none()
                    {
                        this.pve.recent.bind_vm(&monitor.pve, item, &vm);
                        this.pve.recalled_vm = None;
                        selected.vm = Some(vm);
                        this.guest_navigate(this.page, w, cx);
                    }
                }))
                .into_any_element()
        } else {
            row()
                .h(px(30.))
                .px(px(11.))
                .rounded(px(7.))
                .bg(rgb(0xf2f5f9))
                .child(label("대상 지정", 12., MUTED))
                .into_any_element()
        };
        let hint = match preview {
            Ok(Some(address)) => {
                vm_address_line(format!("지정할 주소  ·  {address}"), 12., CPU).into_any_element()
            }
            Ok(None) => label(
                "예시  dev@192.0.2.10:2222   ·   포트를 생략하면 22를 사용합니다.",
                12.,
                MUTED,
            )
            .into_any_element(),
            Err(message) => label(message, 12., 0xa5480c).into_any_element(),
        };
        let short = guest.name.split('.').next().unwrap_or_default();
        let route = format!(
            "{} 경유   →   VM {}   ·   hostname -s   {short}",
            guest.node, guest.vmid
        );
        col()
            .gap(px(8.))
            .child(
                row()
                    .gap(px(8.))
                    .p(px(10.))
                    .bg(rgb(0xf5f8fc))
                    .rounded(px(7.))
                    .child(label("경유 노드", 12., MUTED).flex_shrink_0())
                    .child(bold(guest.node.clone(), 13.).min_w_0().truncate())
                    .child(label("→   VM 호스트 이름 (hostname -s)", 12., MUTED).flex_shrink_0())
                    .child(bold(short.to_owned(), 13.).min_w_0().truncate())
                    .id("vm-preview-route")
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(route.clone().into())).into()),
            )
            .child(
                row()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(self.pve.vm_input.clone()))
                    .child(bind),
            )
            .child(hint)
            .child(label(
                "이 Mac에서 두 호스트의 SSH 키를 먼저 확인하세요.",
                12.,
                MUTED,
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest_with_node_memory(available: u64) -> (Monitor, Guest) {
        let mut m = Monitor::demo();
        m.pve.active = true;
        m.pve.set_test_inventory_time("12:00:00");
        m.pve.node.accept(
            serde_json::from_value(serde_json::json!({
                "node":"lab","uptime":60,"cores":4,"load":[0.1,0.2,0.3],
                "ram":8192,"available":available,"swap":0,"swap_free":0,
                "disks":[],"stores":[],"filesystems":[],
                "counters":{"at":1.0,"ticks":1200,"idle":700,"network":{}}
            }))
            .unwrap(),
        );
        let guest = serde_json::from_value(serde_json::json!({
            "vmid":105,"node":"lab","type":"qemu","status":"running"
        }))
        .unwrap();
        (m, guest)
    }

    #[test]
    fn host_memory_distinguishes_zero_from_missing_or_another_node() {
        let (mut m, mut guest) = guest_with_node_memory(0);
        assert_eq!(amount(host_available(&m, &guest)), "0 B");
        guest.node = "lab-2".into();
        assert_eq!(host_available(&m, &guest), None);
        guest.node = "lab".into();
        m.pve.stop_node();
        assert_eq!(amount(host_available(&m, &guest)), "미확인");
    }

    #[test]
    fn host_memory_requires_current_inventory_and_node_readings() {
        let (mut m, guest) = guest_with_node_memory(4096);
        assert_eq!(host_available(&m, &guest), Some(4096));
        m.paused = true;
        assert_eq!(host_available(&m, &guest), None);
        m.paused = false;
        m.pve.error = Some("목록 조회 실패");
        assert_eq!(host_available(&m, &guest), None);
        m.pve.error = None;
        m.pve.node.error = Some("본체 측정 실패");
        assert_eq!(host_available(&m, &guest), None);
        m.pve.node.error = None;
        m.pve.updated = None;
        assert_eq!(host_available(&m, &guest), None);
    }

    #[test]
    fn network_card_keeps_measured_zero_and_independent_counters() {
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "vmid": 105, "node":"lab", "name":"worker", "type":"qemu",
            "status":"running", "netin":0, "netout":1536
        }))
        .unwrap();
        assert_eq!(
            network_values(&item, false),
            [("—".into(), "0 B".into()), ("—".into(), "1.5 KiB".into()),]
        );
        item.receive_rate = Some(0.);
        item.send_rate = Some(0.5);
        assert_eq!(
            network_values(&item, false),
            [
                ("0 B/s".into(), "0 B".into()),
                ("1 B/s 미만".into(), "1.5 KiB".into()),
            ]
        );
        item.netin = None;
        item.receive_rate = None;
        item.send_rate = Some(1500.);
        assert_eq!(
            network_values(&item, false),
            [
                ("—".into(), "—".into()),
                ("1.5 KB/s".into(), "1.5 KiB".into()),
            ]
        );
    }

    #[test]
    fn network_note_distinguishes_missing_counters_from_waiting_for_a_second_sample() {
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "vmid": 105, "node":"lab", "type":"qemu", "status":"running"
        }))
        .unwrap();
        assert_eq!(network_note(&item, false).0, "누적량 미확인");
        item.netin = Some(0);
        assert_eq!(
            network_note(&item, false).0,
            "↓ 연속 측정 대기 · ↑ 누적량 미확인"
        );
        item.netout = Some(4096);
        let (note, detail) = network_note(&item, false);
        assert_eq!(note, "연속 측정 대기");
        assert!(detail.contains("두 번 연속"));
        assert!(detail.contains("가동 시간"));
    }

    #[test]
    fn network_note_only_flags_the_missing_direction_when_the_other_measures_zero() {
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "vmid": 106, "node":"lab", "type":"lxc", "status":"running", "netout":0
        }))
        .unwrap();
        item.send_rate = Some(0.);
        assert_eq!(network_note(&item, false).0, "수신 누적량 미확인");
        assert_eq!(network_values(&item, false)[1].0, "0 B/s");
        item.netin = Some(8192);
        item.receive_rate = Some(0.);
        assert_eq!(network_note(&item, false).0, "최근 평균 속도");
        for missing in [None, Some(f64::NAN), Some(-1.), Some(f64::INFINITY)] {
            item.send_rate = missing;
            assert_eq!(network_note(&item, false).0, "송신 연속 측정 대기");
            assert_eq!(network_values(&item, false)[0].0, "0 B/s");
        }
    }

    #[test]
    fn network_note_prioritizes_previous_inventory_over_cached_power_state() {
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "vmid": 107, "node":"lab", "type":"qemu", "status":"stopped"
        }))
        .unwrap();
        assert_eq!(network_note(&item, false).0, "게스트 정지");
        assert_eq!(network_note(&item, true).0, "이전 목록");
        item.guest.status = "unknown".into();
        assert_eq!(network_note(&item, false).0, "실행 미확인");
        item.guest.status = "running".into();
        assert_eq!(network_note(&item, true).0, "이전 목록");
    }

    #[test]
    fn network_card_hides_stale_rates_and_counters_after_stop() {
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "vmid": 106, "node":"lab", "name":"worker", "type":"lxc",
            "status":"running", "netin":1024, "netout":0
        }))
        .unwrap();
        item.receive_rate = Some(720.);
        item.send_rate = Some(0.);
        let last = [("—".into(), "1.0 KiB".into()), ("—".into(), "0 B".into())];
        assert_eq!(network_values(&item, true), last);
        for invalid in [-1., f64::NAN, f64::INFINITY] {
            item.receive_rate = Some(invalid);
            item.send_rate = Some(invalid);
            assert_eq!(network_values(&item, false), last);
        }
        item.receive_rate = Some(720.);
        item.send_rate = Some(0.);
        item.guest.status = "stopped".into();
        for previous in [false, true] {
            assert_eq!(
                network_values(&item, previous),
                [("—".into(), "—".into()), ("—".into(), "—".into()),]
            );
        }
    }

    #[test]
    fn vm_disk_and_inactive_guests_never_report_root_usage() {
        let mut item: Item = serde_json::from_value(serde_json::json!({
            "vmid": 101, "node":"lab", "name":"web",
            "type":"qemu", "status":"running", "disk":0, "maxdisk":1048576
        }))
        .unwrap();
        assert_eq!(disk_usage(&item), None);
        item.disk = Some(100);
        assert_eq!(disk_usage(&item), None);
        item.guest.kind = "lxc".into();
        assert_eq!(disk_usage(&item), Some(100));
        item.disk = Some(0);
        assert_eq!(disk_usage(&item), Some(0));
        item.guest.status = "stopped".into();
        assert_eq!(disk_usage(&item), None);
        item.guest.status = "running".into();
        item.disk = None;
        assert_eq!(disk_usage(&item), None);
    }

    #[test]
    fn small_transfers_and_remaining_capacity_keep_their_significance() {
        assert_eq!(quantity(0), "0 B");
        assert_eq!(quantity(123), "123 B");
        assert_eq!(quantity(1536), "1.5 KiB");
        assert_eq!(quantity(1 << 20), "1 MiB");
        assert_eq!(quantity(1 << 40), "1.00 TiB");
        assert_eq!(quantity(u64::MAX), "16.00 EiB");
        let max = 8 << 30;
        assert_eq!(headroom(max - 5, max), "5 B 남음");
        assert_eq!(headroom(max, max), "여유 없음");
        assert_eq!(headroom(max + 2048, max), "2.0 KiB 초과");
    }

    #[test]
    fn guest_meter_keeps_low_nonzero_and_excess_usage_visible() {
        assert_eq!(percentage(0.), "0.0%");
        assert_eq!(percentage(0.00001), "<0.1%");
        assert_eq!(percentage(0.8496), "85.0%");
        assert_eq!(percentage(1.02), "102.0%");
    }

    #[test]
    fn recalling_a_vm_address_never_overwrites_text_or_composition() {
        assert!(can_recall("", false));
        assert!(!can_recall("", true));
        for text in [" ", "ㄱ", "dev@", "dev@192.0.2.23:2222"] {
            assert!(!can_recall(text, false));
            assert!(!can_recall(text, true));
        }
    }

    #[test]
    fn preview_shows_only_the_address_of_an_applicable_vm() {
        assert_eq!(vm_address_preview(" ", false), Ok(None));
        assert_eq!(vm_address_preview("dev@192.0.2.23", true), Ok(None));
        for entry in [
            " dev@192.0.2.23 ",
            "dev@192.0.2.23:2222",
            "dev@192.0.2.23:65535",
        ] {
            let expected = Vm::parse(entry).unwrap().address();
            assert_eq!(vm_address_preview(entry, false), Ok(Some(expected)));
        }
        assert_eq!(
            vm_address_preview("dev@192.0.2.23", false)
                .unwrap()
                .as_deref(),
            Some("dev@192.0.2.23:22")
        );
    }

    #[test]
    fn invalid_input_is_never_echoed_as_a_target_or_an_error() {
        for entry in [
            "ssh dev@192.0.2.10",
            "dev:secret@192.0.2.10",
            "dev@127.0.0.1",
            "dev@192.0.2.10:0",
            "dev@192.0.2.10:65536",
            "dev@2001:db8::1",
            "dev@192.0.2.10;pwd",
        ] {
            let error = vm_address_preview(entry, false).unwrap_err();
            assert!(!error.contains(entry) && !error.contains("secret"));
        }
    }
}
