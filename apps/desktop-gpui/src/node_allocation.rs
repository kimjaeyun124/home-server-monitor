//! 게스트별 설정 상한의 합계를 본체와 비교한다. 실측 부하나 추가 생성 가능량을 추정하지 않는다.
use super::*;
use crate::proxmox_targets::{Guest, management::Client};
use std::{collections::BTreeMap, sync::Weak};

#[derive(Clone, Default)]
struct Resource {
    total: u128,
    unknown: usize,
}

impl Resource {
    fn add(&mut self, value: Option<u64>) {
        if let Some(n) = value.filter(|n| *n > 0) {
            self.total += u128::from(n);
        } else {
            self.unknown += 1;
        }
    }

    fn describe(&self, physical: u64, format: fn(u64) -> String) -> (String, String) {
        let Ok(n) = u64::try_from(self.total) else {
            return ("—".into(), "합계 범위 초과".into());
        };
        // 일부 항목만 알 때 전체 비율을 표시하면 여유 공간으로 오해할 수 있다.
        if self.unknown != 0 {
            let known = if n == 0 {
                "—".into()
            } else {
                format!("{} 이상", format(n))
            };
            return (known, format!("{}대 미확인", self.unknown));
        }
        let ratio = match physical {
            0 => "본체 정보 없음".into(),
            _ if n == 0 => "할당 없음".into(),
            _ => {
                let x = n as f64 / physical as f64;
                if x < 0.01 {
                    "본체의 0.01배 미만".into()
                } else {
                    format!("본체의 {x:.2}배")
                }
            }
        };
        (format(n), ratio)
    }
}

#[derive(Clone, Default)]
struct Group {
    vms: usize,
    containers: usize,
    cpu: Resource,
    ram: Resource,
}

impl Group {
    fn add(&mut self, item: &Item) {
        match item.guest.kind.as_str() {
            "qemu" => self.vms += 1,
            "lxc" => self.containers += 1,
            _ => return,
        }
        self.cpu.add(item.maxcpu.map(u64::from));
        self.ram.add(item.maxmem);
    }

    fn row(&self, title: &str, host: &Snapshot) -> Div {
        let (cpu, cpu_ratio) = self.cpu.describe(host.cores.into(), |n| format!("{n}개"));
        let (ram, ram_ratio) = self.ram.describe(host.ram, memory);
        row()
            .gap(px(12.))
            .child(
                col()
                    .w(px(144.))
                    .gap(px(2.))
                    .child(bold(
                        format!("{title}  {}대", self.vms + self.containers),
                        13.,
                    ))
                    .child(label(
                        format!("VM {}  ·  LXC {}", self.vms, self.containers),
                        12.,
                        MUTED,
                    )),
            )
            .child(cell(cpu, cpu_ratio))
            .child(cell(ram, ram_ratio))
    }
}

fn cell(amount: String, hint: String) -> Div {
    col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(bold(amount, 14.))
        .child(label(hint, 12., MUTED))
}

fn groups(items: &[Item], node: &str) -> (Group, Group) {
    let (mut running, mut total) = (Group::default(), Group::default());
    for item in items.iter().filter(|i| i.guest.node == node) {
        total.add(item);
        if item.guest.status == "running" {
            running.add(item);
        }
    }
    (running, total)
}

const PER_PAGE: usize = 4;

pub(super) struct Preview {
    client: Weak<Client>,
    node: String,
    chosen: BTreeMap<u32, Guest>,
    page: usize,
}

fn stopped<'a>(items: &'a [Item], node: &'a str) -> impl Iterator<Item = &'a Item> {
    items.iter().filter(move |item| {
        item.guest.status == "stopped"
            && item.guest.node == node
            && matches!(item.guest.kind.as_str(), "qemu" | "lxc")
    })
}

impl Preview {
    pub(super) fn open(m: &Monitor) -> Option<Self> {
        Some(Self {
            client: Arc::downgrade(m.pve.client.as_ref()?),
            node: m.pve.node.latest.as_ref()?.node.clone(),
            chosen: BTreeMap::new(),
            page: 0,
        })
    }

    pub(super) fn refresh(&mut self, m: &Monitor) -> bool {
        if !m.pve.active
            || m.pve.error.is_some()
            || !m
                .pve
                .client
                .as_ref()
                .is_some_and(|client| self.client.ptr_eq(&Arc::downgrade(client)))
            || m.pve
                .node
                .latest
                .as_ref()
                .is_none_or(|host| host.node != self.node)
        {
            return false;
        }
        self.reconcile(&m.pve.items);
        true
    }

    // 번호를 재사용하거나 실제로 시작한 게스트는 다음 정지 시 선택을 되살리지 않는다.
    fn reconcile(&mut self, items: &[Item]) {
        let candidates = stopped(items, &self.node);
        let mut count = 0usize;
        let mut previous = std::mem::take(&mut self.chosen);
        for item in candidates {
            count += 1;
            let id = item.guest.vmid;
            if let Some(guest) = previous.remove(&id)
                && guest == item.guest
            {
                self.chosen.insert(id, guest);
            }
        }
        self.page = self.page.min(count.saturating_sub(1) / PER_PAGE);
    }

    fn includes(&self, guest: &Guest) -> bool {
        self.chosen.get(&guest.vmid) == Some(guest)
    }

    fn projected(&self, running: &Group, candidates: &[&Item]) -> (Group, Group) {
        let mut extra = Group::default();
        let mut result = running.clone();
        for item in candidates {
            if self.includes(&item.guest) {
                result.add(item);
                extra.add(item);
            }
        }
        (result, extra)
    }

    fn toolbar(&self, available: usize, page: usize, pages: usize, cx: &Context<Dashboard>) -> Div {
        let count = self.chosen.len();
        let mut bar = row()
            .gap(px(7.))
            .child(bold("정지 게스트 더해 보기", 13.))
            .child(label(
                format!("{}대 중 {count}대 선택", available),
                12.,
                CPU,
            ))
            .child(div().flex_1());
        if pages > 1 {
            for (i, title, target) in [
                (0usize, "이전", page.checked_sub(1)),
                (1, "다음", (page + 1 < pages).then_some(page + 1)),
            ] {
                if i == 1 {
                    bar = bar.child(label(format!("{} / {pages}", page + 1), 12., MUTED));
                }
                bar = bar.child(
                    button(("allocation-page", i), title, false)
                        .when(target.is_none(), |b| b.opacity(0.4).cursor_default())
                        .when_some(target, |b, n| {
                            b.on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(active) = &mut this.node_guests.allocation {
                                    active.page = n;
                                    cx.notify();
                                }
                            }))
                        }),
                );
            }
        }
        bar.child(
            button("allocation-reset", "선택 해제", false)
                .when(count == 0, |b| b.opacity(0.4).cursor_default())
                .when(count > 0, |b| {
                    b.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(active) = &mut this.node_guests.allocation {
                            active.chosen.clear();
                            cx.notify();
                        }
                    }))
                }),
        )
    }

    fn candidate(&self, item: &Item, cx: &Context<Dashboard>) -> Stateful<Div> {
        let guest = &item.guest;
        let selected = self.includes(guest);
        let kind = if guest.kind == "qemu" { "VM" } else { "LXC" };
        let title = if guest.name.is_empty() {
            format!("{kind} {}", guest.vmid)
        } else {
            format!("{kind} {}  ·  {}", guest.vmid, guest.name)
        };
        let cpu = item
            .maxcpu
            .filter(|n| *n > 0)
            .map_or_else(|| "미확인".into(), |n| format!("{n}개"));
        let ram = item
            .maxmem
            .filter(|n| *n > 0)
            .map_or_else(|| "미확인".into(), memory);
        let target = guest.clone();
        let full = guest.label();
        row()
            .id(("allocation-candidate", guest.vmid))
            .aria_label(format!(
                "{title} 가상 CPU {cpu} 메모리 {ram} {}",
                if selected { "선택됨" } else { "미선택" }
            ))
            .w_full()
            .h(px(32.))
            .px(px(10.))
            .gap(px(9.))
            .rounded(px(6.))
            .cursor_pointer()
            .bg(rgb(if selected { BLUE_BG } else { 0xffffff }))
            .hover(|s| s.bg(rgb(0xe2ebff)))
            .tooltip(move |_, cx| cx.new(|_| console::ToolLabel(full.clone().into())).into())
            .child(
                div()
                    .flex()
                    .justify_center()
                    .items_center()
                    .size(px(15.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(if selected { CPU } else { MUTED }))
                    .when(selected, |s| {
                        s.bg(rgb(CPU)).child(label("✓", 11., 0xffffff))
                    }),
            )
            .child(bold(title, 12.).flex_1().min_w_0().truncate())
            .child(
                label(format!("가상 CPU  {cpu}"), 12., MUTED)
                    .w(px(128.))
                    .text_right(),
            )
            .child(label(ram, 12., MUTED).w(px(100.)).text_right())
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(active) = &mut this.node_guests.allocation
                    && stopped(&this.monitor.read(cx).pve.items, &active.node)
                        .any(|i| i.guest == target)
                {
                    if active.includes(&target) {
                        active.chosen.remove(&target.vmid);
                    } else {
                        active.chosen.insert(target.vmid, target.clone());
                    }
                    cx.notify();
                }
            }))
    }

    fn controls(
        &self,
        running: &Group,
        candidates: &[&Item],
        host: &Snapshot,
        cx: &Context<Dashboard>,
    ) -> Div {
        let pages = candidates.len().div_ceil(PER_PAGE);
        let page = self.page.min(pages.saturating_sub(1));
        let (projected, extra) = self.projected(running, candidates);
        let note = if extra.vms + extra.containers == 0 {
            "실행 중인 게스트에 선택한 설정 상한을 더합니다. 전원은 바뀌지 않습니다.".to_owned()
        } else {
            let (cpu, _) = extra.cpu.describe(host.cores.into(), |n| format!("{n}개"));
            let (ram, _) = extra.ram.describe(host.ram, memory);
            format!("추가분   가상 CPU {cpu}  ·  메모리 {ram}     전원은 바뀌지 않습니다.")
        };
        let mut panel = col()
            .gap(px(5.))
            .child(self.toolbar(candidates.len(), page, pages, cx));
        for item in candidates.iter().skip(page * PER_PAGE).take(PER_PAGE) {
            panel = panel.child(self.candidate(item, cx));
        }
        panel
            .child(
                div()
                    .mt(px(5.))
                    .pt(px(9.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(projected.row("예상 합계", host)),
            )
            .child(label(note, 12., MUTED))
    }
}

pub(super) fn view(
    items: &[Item],
    host: &Snapshot,
    preview: &Preview,
    cx: &Context<Dashboard>,
) -> Div {
    let candidates = stopped(items, &host.node).collect::<Vec<_>>();
    let (running, total) = groups(items, &host.node);
    let panel = col()
        .bg(rgb(0xf5f8fd))
        .rounded(px(9.))
        .p(px(13.))
        .gap(px(9.))
        .flex_shrink_0();
    if total.vms + total.containers == 0 {
        return panel.child(label(
            "이 노드에서 할당량을 비교할 게스트가 없습니다.",
            13.,
            MUTED,
        ));
    }
    panel
        .child(
            row()
                .gap(px(12.))
                .child(label("게스트 할당량", 12., MUTED).w(px(144.)))
                .child(
                    label(
                        format!("가상 CPU  ·  본체 논리 코어 {}개", host.cores),
                        12.,
                        MUTED,
                    )
                    .flex_1(),
                )
                .child(label(format!("메모리  ·  본체 {}", memory(host.ram)), 12., MUTED).flex_1()),
        )
        .child(running.row("실행 중", host))
        .child(div().h(px(1.)).bg(rgb(LINE)))
        .child(total.row("전체", host))
        .child(label(
            "이 노드에서 조회되는 게스트의 설정 상한 합계입니다. 실제 사용량은 달라질 수 있습니다.",
            12.,
            MUTED,
        ))
        .when(!candidates.is_empty(), |p| {
            p.child(div().h(px(1.)).bg(rgb(LINE)))
                .child(preview.controls(&running, &candidates, host, cx))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_only_visible_local_guests_and_keeps_stopped_limits_separate() {
        let items: Vec<Item> = serde_json::from_value(serde_json::json!([
            {"type":"qemu","vmid":102,"node":"lab","status":"running","maxcpu":4,"mem":77,"maxmem":200},
            {"type":"lxc","vmid":103,"node":"lab","status":"running","maxcpu":2,"mem":55,"maxmem":300},
            {"type":"lxc","vmid":104,"node":"lab","status":"stopped","maxcpu":2,"maxmem":100},
            {"type":"qemu","vmid":105,"node":"other","status":"running","maxcpu":50,"maxmem":999},
            {"type":"storage","vmid":106,"node":"lab","status":"running","maxcpu":50,"maxmem":999}
        ])).unwrap();
        let (running, total) = groups(&items, "lab");
        assert_eq!(
            (
                running.vms,
                running.containers,
                running.cpu.total,
                running.ram.total
            ),
            (1, 1, 6, 500)
        );
        assert_eq!(
            (
                total.vms,
                total.containers,
                total.cpu.total,
                total.ram.total
            ),
            (1, 2, 8, 600)
        );
        assert_eq!(
            total.cpu.describe(4, |cpu| cpu.to_string()).1,
            "본체의 2.00배"
        );
        let (missing, empty) = groups(&items, "no-node");
        assert_eq!((missing.cpu.total, empty.ram.total), (0, 0));
    }

    fn scenario() -> (Preview, Vec<Item>) {
        let items: Vec<Item> = serde_json::from_value(serde_json::json!([
            {"type":"qemu","vmid":1,"node":"lab","status":"running","maxcpu":4,"maxmem":4096},
            {"type":"lxc","vmid":2,"node":"lab","status":"stopped","maxcpu":2,"maxmem":512},
            {"type":"qemu","vmid":3,"node":"lab","status":"stopped","maxcpu":1},
            {"type":"qemu","vmid":4,"node":"west","status":"stopped","maxcpu":12},
            {"type":"qemu","vmid":5,"node":"lab","status":"unknown","maxcpu":12},
            {"type":"storage","vmid":6,"node":"lab","status":"stopped"}
        ]))
        .unwrap();
        let preview = Preview {
            node: "lab".into(),
            client: Weak::new(),
            page: 0,
            chosen: items[1..3]
                .iter()
                .map(|item| (item.guest.vmid, item.guest.clone()))
                .collect(),
        };
        (preview, items)
    }

    #[test]
    fn previews_current_limits_and_keeps_incomplete_ram_distinct_from_cpu() {
        let (mut preview, mut items) = scenario();
        items[1].maxcpu = Some(6);
        preview.reconcile(&items);
        let (running, _) = groups(&items, "lab");
        let options = stopped(&items, "lab").collect::<Vec<_>>();
        assert_eq!(options.len(), 2);
        let (total, added) = preview.projected(&running, &options);
        assert_eq!(
            (running.vms, running.containers, running.cpu.total),
            (1, 0, 4)
        );
        assert_eq!(
            (
                total.vms,
                total.containers,
                total.cpu.total,
                total.ram.total,
                total.ram.unknown
            ),
            (2, 1, 11, 4608, 1)
        );
        assert_eq!(
            (added.cpu.total, added.ram.total, added.ram.unknown),
            (7, 512, 1)
        );
    }

    #[test]
    fn starting_a_choice_never_counts_it_twice_or_restores_it_on_stop() {
        let (mut preview, mut items) = scenario();
        items[1].guest.status = "running".into();
        let current = |preview: &Preview, items: &[Item]| {
            preview
                .projected(
                    &groups(items, "lab").0,
                    &stopped(items, "lab").collect::<Vec<_>>(),
                )
                .0
                .cpu
                .total
        };
        assert_eq!(current(&preview, &items), 7);
        preview.reconcile(&items);
        assert_eq!(current(&preview, &items), 7);
        items[1].guest.status = "stopped".into();
        preview.reconcile(&items);
        assert_eq!(current(&preview, &items), 5);
    }

    #[test]
    fn removing_or_reusing_an_id_discards_the_choice_and_clamps_the_last_page() {
        let (mut preview, mut items) = scenario();
        preview.page = 2;
        items[1].guest.name = "replacement".into();
        items.remove(2);
        preview.reconcile(&items);
        assert!(preview.chosen.is_empty());
        assert_eq!(preview.page, 0);
        preview.reconcile(&[]);
        assert_eq!(preview.page, 0);
    }

    #[test]
    fn reports_known_lower_bound_and_omits_partial_ratios() {
        let mut ram = Resource::default();
        ram.add(None);
        ram.add(Some(0));
        assert_eq!(
            ram.describe(1024, memory),
            ("—".into(), "2대 미확인".into())
        );
        ram.add(Some(2 << 30));
        assert_eq!(
            ram.describe(4 << 30, memory),
            ("2.0 GiB 이상".into(), "2대 미확인".into())
        );
        ram.add(Some(u64::MAX));
        assert_eq!(ram.describe(4 << 30, memory).1, "합계 범위 초과");
    }
}
