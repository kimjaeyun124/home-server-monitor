//! Compose 라벨별로 현재 검색 결과만 합산한다. 게스트 조회나 제어 요청은 만들지 않는다.
use super::{guest_docker_list::Row, *};
use crate::dashboard::console::ToolLabel;
use std::collections::BTreeMap;

#[derive(Default, Clone, PartialEq)]
pub(super) enum View {
    #[default]
    Containers,
    Groups,
    Members(Option<String>),
}

const UNASSIGNED: &str = "프로젝트 미지정";

impl View {
    pub fn matches(&self, item: &Container) -> bool {
        match self {
            Self::Members(project) => project == &item.project,
            _ => true,
        }
    }
}

#[derive(Default)]
struct Metric {
    total: f64,
    measured: usize,
}

impl Metric {
    fn add(&mut self, value: Option<(&str, f64)>) {
        if let Some((_, n)) = value {
            self.total += n;
            self.measured += 1;
        }
    }

    fn value(&self) -> Option<f64> {
        (self.measured != 0 && self.total.is_finite()).then_some(self.total)
    }

    fn cell(&self, running: usize, format: fn(f64) -> String) -> Div {
        let partial = self.measured > 0 && self.measured < running;
        col()
            .items_end()
            .w(px(108.))
            .flex_shrink_0()
            .child(
                bold(self.value().map_or_else(|| "—".into(), format), 13.)
                    .max_w_full()
                    .truncate(),
            )
            .when(partial, |r| {
                r.child(label(
                    format!("{}/{}개 측정", self.measured, running),
                    11.,
                    ORANGE,
                ))
            })
    }
}

#[derive(Default)]
struct Group<'a> {
    name: Option<&'a str>,
    running: usize,
    count: usize,
    cpu: Metric,
    memory: Metric,
}

impl Group<'_> {
    fn total(&self, order: Order) -> Option<f64> {
        match order {
            Order::Cpu => self.cpu.value(),
            Order::Memory => self.memory.value(),
            _ => None,
        }
    }
}

fn summarize<'a>(rows: &[Row<'a>], order: Order) -> Vec<Group<'a>> {
    let mut groups = BTreeMap::new();
    for entry in rows {
        let name = entry.item.project.as_deref();
        let group = groups.entry(name).or_insert_with(|| Group {
            name,
            ..Default::default()
        });
        group.count += 1;
        if entry.item.running() {
            group.running += 1;
            group.cpu.add(entry.cpu);
            group.memory.add(entry.memory);
        }
    }
    let mut result: Vec<_> = groups.into_values().collect();
    result.sort_by(|a, b| {
        if order == Order::Default && (a.running == 0) != (b.running == 0) {
            return (a.running == 0).cmp(&(b.running == 0));
        }
        b.total(order)
            .partial_cmp(&a.total(order))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.name.is_none().cmp(&b.name.is_none()))
            .then_with(|| a.name.cmp(&b.name))
    });
    result
}

fn memory(mut bytes: f64) -> String {
    if bytes < 1024. {
        return format!("{bytes:.0} B");
    }
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB"] {
        bytes /= 1024.;
        if bytes < 1024. {
            return format!("{bytes:.2} {unit}");
        }
    }
    format!("{:.2} EiB", bytes / 1024.)
}

fn cpu(percent: f64) -> String {
    if percent > 0. && percent < 0.005 {
        "<0.01%".into()
    } else {
        format!("{percent:.2}%")
    }
}

impl Dashboard {
    pub(super) fn docker_view_switch(&self, cx: &Context<Self>) -> Div {
        let view = &self.guest_tools.view;
        let mut switch = row().gap(px(3.)).flex_shrink_0();
        for (id, label, choice) in [
            ("docker-individual", "컨테이너", View::Containers),
            ("docker-by-group", "프로젝트별", View::Groups),
        ] {
            let selected =
                *view == choice || (choice == View::Groups && matches!(view, View::Members(_)));
            switch = switch.child(
                button(id, label, selected)
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.guest_tools.view != choice {
                            this.guest_tools.change_view(choice.clone());
                            cx.notify();
                        }
                    })),
            );
        }
        switch
    }

    pub(super) fn member_bar(&self, name: Option<&str>, cx: &Context<Self>) -> Div {
        let title = name.unwrap_or(UNASSIGNED).to_owned();
        row()
            .gap(px(10.))
            .child(
                button("docker-back-groups", "‹ 그룹 목록", false)
                    .flex_shrink_0()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.guest_tools.change_view(View::Groups);
                        cx.notify();
                    })),
            )
            .child(
                bold(title.clone(), 13.)
                    .id("docker-group-title")
                    .min_w_0()
                    .truncate()
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(title.clone().into())).into()),
            )
            .child(label("Esc", 11., MUTED).flex_shrink_0())
    }

    pub(super) fn docker_groups(&self, entries: &[Row<'_>], cx: &Context<Self>) -> Div {
        let groups = summarize(entries, self.guest_tools.list.order);
        let mut table = col()
            .child(
                label(
                    "검색 결과에서 실행 중인 컨테이너의 측정값만 합산합니다.",
                    12.,
                    MUTED,
                )
                .pb(px(8.)),
            )
            .child(
                row()
                    .gap(px(10.))
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .bg(rgb(0xf5f7fb))
                    .child(label(format!("그룹 {}개", groups.len()), 12., MUTED).flex_1())
                    .child(label("실행 / 전체", 12., MUTED).w(px(86.)).text_center())
                    .child(label("CPU 합계", 12., MUTED).w(px(108.)).text_right())
                    .child(label("메모리 합계", 12., MUTED).w(px(108.)).text_right())
                    .child(div().w(px(20.))),
            );
        for group in groups {
            let project = group.name.map(str::to_owned);
            let title = group.name.unwrap_or(UNASSIGNED).to_owned();
            let state = if group.running == group.count {
                GREEN
            } else if group.running == 0 {
                MUTED
            } else {
                ORANGE
            };
            table = table.child(
                row()
                    .id(SharedString::from(format!("docker-group-{title}")))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{title} 컨테이너 보기"))
                    .cursor_pointer()
                    .hover(|r| r.bg(rgb(0xf5f8fd)))
                    .gap(px(10.))
                    .h(px(58.))
                    .px(px(10.))
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        row()
                            .gap(px(8.))
                            .flex_1()
                            .min_w_0()
                            .child(
                                icon(BOX, if project.is_some() { CPU } else { MUTED }, 16.)
                                    .flex_shrink_0(),
                            )
                            .child(bold(title.clone(), 13.).min_w_0().truncate()),
                    )
                    .child(
                        row()
                            .w(px(86.))
                            .justify_center()
                            .gap(px(6.))
                            .flex_shrink_0()
                            .child(dot(state))
                            .child(label(
                                format!("{} / {}", group.running, group.count),
                                12.,
                                state,
                            )),
                    )
                    .child(group.cpu.cell(group.running, cpu))
                    .child(group.memory.cell(group.running, memory))
                    .child(
                        label("›", 18., MUTED)
                            .flex_shrink_0()
                            .w(px(20.))
                            .text_right(),
                    )
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(title.clone().into())).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.guest_tools.change_view(View::Members(project.clone()));
                        cx.notify();
                    })),
            );
        }
        table
    }
}
