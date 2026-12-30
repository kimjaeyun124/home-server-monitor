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
pub(super) struct Group<'a> {
    pub(super) name: Option<&'a str>,
    running: usize,
    count: usize,
    cpu: Metric,
    memory: Metric,
    highest: Option<f64>,
    min_headroom: Option<f64>,
    with_limit: usize,
}

impl Group<'_> {
    fn total(&self, order: Order) -> Option<f64> {
        match order {
            Order::Cpu => self.cpu.value(),
            Order::Memory => self.memory.value(),
            Order::Limit => self.highest,
            Order::Headroom => self.min_headroom,
            _ => None,
        }
    }
}

pub(super) fn summarize<'a>(rows: &[Row<'a>], order: Order) -> Vec<Group<'a>> {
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
            if let Some(limit) = entry.limit {
                // 분모가 같은 호스트 메모리일 수 있어 한도를 더하지 않는다.
                group.highest = Some(limit.percent.max(group.highest.unwrap_or(0.)));
                group.min_headroom = Some(
                    group
                        .min_headroom
                        .map_or(limit.headroom, |v| v.min(limit.headroom)),
                );
                group.with_limit += 1;
            }
        }
    }
    let mut result: Vec<_> = groups.into_values().collect();
    result.sort_by(|a, b| {
        if order == Order::Default && (a.running == 0) != (b.running == 0) {
            return (a.running == 0).cmp(&(b.running == 0));
        }
        order
            .compare(a.total(order), b.total(order))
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

pub(super) fn headroom_text(bytes: f64) -> String {
    let amount = if bytes != 0. && bytes.abs() < 1. {
        "<1 B".into()
    } else {
        memory(bytes.abs())
    };
    if bytes < 0. {
        format!("초과 {amount}")
    } else {
        amount
    }
}

fn cpu(percent: f64) -> String {
    if percent > 0. && percent < 0.005 {
        "<0.01%".into()
    } else {
        format!("{percent:.2}%")
    }
}

impl Dashboard {
    fn select_docker_view(&mut self, view: View, w: &mut Window, cx: &mut Context<Self>) {
        let tools = &mut self.guest_tools;
        if tools.view != view {
            let back = matches!(tools.view, View::Members(_)) && view == View::Groups;
            tools.change_view(view);
            // 그룹 복귀 시 change_view가 복원한 커서와 스크롤을 유지한다.
            if !back {
                tools.mark_only_result(cx);
            }
            cx.notify();
        }
        tools.resume_search(w, cx);
    }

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
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.select_docker_view(choice.clone(), w, cx);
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
                    .on_click(cx.listener(|this, _, w, cx| {
                        this.select_docker_view(View::Groups, w, cx);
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
        let by_limit = self.guest_tools.list.order == Order::Limit;
        let by_headroom = self.guest_tools.list.order == Order::Headroom;
        let pressure = self.guest_tools.list.scope == Scope::MemoryPressure;
        let memory_title = match self.guest_tools.list.order {
            Order::Headroom => "최소 여유",
            Order::Limit => "한도 대비 최고",
            _ => "메모리 합계",
        };
        let mut table = col()
            .child(
                label(
                    if self.guest_tools.list.scope == Scope::MemoryUnknown {
                        "메모리 사용량이나 한도를 확인할 수 없는 실행 중 컨테이너만 집계합니다."
                    } else if by_headroom {
                        "검색과 필터를 적용한 뒤 그룹별로 메모리 여유가 가장 적은 컨테이너를 비교합니다."
                    } else if by_limit {
                        "그룹마다 메모리 한도 대비 사용률이 가장 높은 컨테이너를 기준으로 비교합니다."
                    } else if pressure {
                        "필터 결과만 합산합니다. ‘최고’는 그룹 내 가장 높은 메모리 한도 대비 사용률입니다."
                    } else {
                        "검색 결과에서 실행 중인 컨테이너의 측정값만 합산합니다."
                    },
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
                    .child(label(memory_title, 12., MUTED).w(px(108.)).text_right())
                    .child(div().w(px(20.))),
            );
        for group in groups {
            let project = group.name.map(str::to_owned);
            let cursor = &self.guest_tools.cursor;
            let highlighted = cursor.group(group.name);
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
                    .relative()
                    .when(highlighted, |r| {
                        r.bg(rgb(BLUE_BG)).when(cursor.reveal(), |r| {
                            r.child(guest_docker_keys::reveal(self.guest_tools.scroll.clone()))
                        })
                    })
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
                    .child(
                        if by_limit || by_headroom {
                            let value = if by_headroom {
                                group.min_headroom.map(headroom_text)
                            } else {
                                group.highest.map(ratio_text)
                            };
                            col()
                                .w(px(108.))
                                .items_end()
                                .flex_shrink_0()
                                .child(
                                    bold(value.unwrap_or_else(|| "—".into()), 13.)
                                        .max_w_full()
                                        .truncate(),
                                )
                                .when(
                                    group.with_limit > 0 && group.with_limit < group.running,
                                    |r| {
                                        r.child(label(
                                            format!(
                                                "{}/{}개 측정",
                                                group.with_limit, group.running
                                            ),
                                            11.,
                                            ORANGE,
                                        ))
                                    },
                                )
                        } else {
                            group.memory.cell(group.running, memory)
                        }
                        .when_some(
                            group.highest.filter(|_| pressure && !by_limit),
                            |r, highest| {
                                r.child(
                                    label(format!("최고 {}", ratio_text(highest)), 11., MUTED)
                                        .max_w_full()
                                        .truncate(),
                                )
                            },
                        ),
                    )
                    .child(
                        label("›", 18., MUTED)
                            .flex_shrink_0()
                            .w(px(20.))
                            .text_right(),
                    )
                    .tooltip(move |_, cx| cx.new(|_| ToolLabel(title.clone().into())).into())
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.select_docker_view(View::Members(project.clone()), w, cx);
                    })),
            );
        }
        table
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Docker {
        let mut docker = Docker::default();
        for (n, project, state, cpu, mem) in [
            ("api", Some("shop"), "running", "101%", "1024KiB"),
            ("db", Some("shop"), "running", "1%", "1MiB"),
            ("web", Some("shop"), "running", "—", "0B"),
            ("old", Some("shop"), "exited", "40%", "1TiB"),
            ("preview", Some("shop-dev"), "running", "0%", "1GB"),
            ("other", None, "running", "4%", "--"),
            ("zombie", Some("archive"), "dead", "5%", "128MiB"),
        ] {
            let id = format!("{:064x}", docker.items.len() + 1);
            let data = serde_json::from_value(serde_json::json!({
                "id":id,"name":n,"image":"demo","state":state
            }))
            .unwrap();
            let mut c = Container::from_snapshot(&data).unwrap();
            c.project = project.map(str::to_owned);
            docker.usage.insert(id, (cpu.into(), mem.into()));
            docker.items.push(c);
        }
        docker
    }

    #[test]
    fn unknown_memory_counts_only_matching_project_members_after_refresh() {
        let mut docker = snapshot();
        docker.items[2].image = "other".into();
        let api = docker.items[0].identifier().to_owned();
        let db = docker.items[1].identifier().to_owned();
        docker.usage.get_mut(&api).unwrap().1 = "9MiB / 10MiB".into();
        let view = View::Members(Some("shop".into()));
        let mut list = List {
            scope: Scope::MemoryUnknown,
            order: Order::Name,
        };
        // 검색어에는 shop-dev도 일치하지만, 선택한 그룹과 이미지가 모두 맞아야 한다.
        let (rows, counts) = list.select_with_counts(&docker, "SHOP demo", |c| view.matches(c));
        assert_eq!((counts.high, counts.below, counts.unknown), (1, 0, 1));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].item.identifier(), db);

        docker.usage.get_mut(&db).unwrap().1 = "4MiB / 10MiB".into();
        let (rows, counts) = list.select_with_counts(&docker, "SHOP demo", |c| view.matches(c));
        assert!(rows.is_empty());
        assert_eq!((counts.high, counts.below, counts.unknown), (1, 1, 0));
        list.scope = Scope::MemoryPressure;
        let (rows, counts) = list.select_with_counts(&docker, "SHOP demo", |c| view.matches(c));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].item.identifier(), api);
        assert_eq!((counts.high, counts.below, counts.unknown), (1, 1, 0));
    }

    #[test]
    fn headroom_ranks_projects_by_the_tightest_measured_member_after_filtering() {
        let mut docker = snapshot();
        for (idx, value) in [
            (0, "990MiB / 1000MiB"),
            (1, "2MiB / 3MiB"),
            (2, "1MiB / --"),
            (3, "2GiB / 1GiB"),
            (4, "11MiB / 10MiB"),
        ] {
            docker
                .usage
                .get_mut(docker.items[idx].identifier())
                .unwrap()
                .1 = value.into();
        }
        let list = List {
            order: Order::Headroom,
            ..Default::default()
        };
        let rows = list.select(&docker, "");
        let all = summarize(&rows, Order::Headroom);
        assert_eq!(all[0].name, Some("shop-dev"));
        assert_eq!(all[0].min_headroom, Some(-1_048_576.));
        assert_eq!(all[1].name, Some("shop"));
        assert_eq!(all[1].min_headroom, Some(1_048_576.));
        assert_eq!((all[1].with_limit, all[1].running), (2, 3));
        assert!(all[2..].iter().all(|group| group.min_headroom.is_none()));
        let filtered = list.select(&docker, "api");
        assert_eq!(
            summarize(&filtered, Order::Headroom)[0].min_headroom,
            Some(10_485_760.)
        );
        assert_eq!(headroom_text(-1536.), "초과 1.50 KiB");
        assert_eq!(headroom_text(-0.125), "초과 <1 B");
        assert_eq!(headroom_text(0.), "0 B");
        assert_eq!(headroom_text(0.75), "<1 B");
        assert_eq!(headroom_text(1536.), "1.50 KiB");
    }

    #[test]
    fn compares_the_highest_measured_member_instead_of_summing_shared_limits() {
        let mut d = snapshot();
        for (idx, value) in [
            (0, "6MiB / 8MiB"),
            (1, "1MiB / 8MiB"),
            (2, "1MiB"),
            (3, "1GiB / 1GiB"),
            (4, "1GiB / 2GiB"),
        ] {
            d.usage.get_mut(d.items[idx].identifier()).unwrap().1 = value.into();
        }
        let rows = List::default().select(&d, "");
        let groups = summarize(&rows, Order::Limit);
        assert_eq!(groups[0].name, Some("shop"));
        assert_eq!(groups[0].highest, Some(75.));
        assert_eq!((groups[0].with_limit, groups[0].running), (2, 3));
        assert_eq!(groups[1].highest, Some(50.));
        assert_eq!(groups[2].highest, None);
        let filtered = List::default().select(&d, "db");
        assert_eq!(summarize(&filtered, Order::Limit)[0].highest, Some(12.5));
    }

    #[test]
    fn totals_keep_independent_sample_counts_and_skip_stale_stopped_stats() {
        let d = snapshot();
        let rows = List::default().select(&d, "");
        let g = summarize(&rows, Order::Cpu);
        assert_eq!(
            g.iter().map(|g| g.name).collect::<Vec<_>>(),
            vec![Some("shop"), None, Some("shop-dev"), Some("archive")]
        );
        assert_eq!((g[0].running, g[0].count), (3, 4));
        assert_eq!((g[0].cpu.measured, g[0].memory.measured), (2, 3));
        assert_eq!(g[0].cpu.value(), Some(102.));
        assert_eq!(g[0].memory.value(), Some(2097152.));
        assert_eq!(g[1].memory.value(), None);
        assert_eq!(g[2].cpu.value(), Some(0.));
        assert_eq!(g[3].cpu.value(), None);
        assert_eq!(summarize(&rows, Order::Memory)[0].name, Some("shop-dev"));
        assert_eq!(
            summarize(&rows, Order::Default).last().unwrap().name,
            Some("archive")
        );
    }

    #[test]
    fn label_match_and_status_narrow_the_same_set_as_the_members_view() {
        let d = snapshot();
        let list = List {
            scope: Scope::Running,
            order: Order::Name,
        };
        let rows = list.select(&d, "shop");
        let all = summarize(&rows, Order::Name);
        assert_eq!(all.len(), 2);
        let members = View::Members(Some("shop".into()));
        let names: Vec<_> = rows
            .iter()
            .filter(|r| members.matches(r.item))
            .map(|r| r.item.name.as_str())
            .collect();
        assert_eq!(names, ["api", "db", "web"]);
        assert_eq!(all[0].count, names.len());
        assert_eq!(
            d.items
                .iter()
                .filter(|c| View::Members(None).matches(c))
                .count(),
            1
        );
        assert!(summarize(&list.select(&d, "missing"), Order::Cpu).is_empty());
        assert_eq!(
            summarize(&list.select(&d, "shop db"), Order::Cpu)[0]
                .cpu
                .value(),
            Some(1.0)
        );
    }

    #[test]
    fn measured_zero_and_small_activity_are_distinct_from_unavailable() {
        assert_eq!(cpu(0.), "0.00%");
        assert_eq!(cpu(0.001), "<0.01%");
        assert_eq!(memory(0.), "0 B");
        assert_eq!(memory(1536.), "1.50 KiB");
        assert_eq!(memory(2147483648.), "2.00 GiB");
        assert_eq!(Metric::default().value(), None);
    }
}
