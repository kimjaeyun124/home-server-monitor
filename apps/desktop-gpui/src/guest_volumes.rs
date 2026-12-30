//! 게스트의 파일시스템은 같은 장치를 여러 경로에서 볼 수 있어 합산하지 않는다.
use super::*;
use crate::dashboard::{console::ToolLabel, proxmox_page::memory};

const PAGE: usize = 4;

#[derive(Clone, Copy, Default, PartialEq)]
enum Sort {
    #[default]
    Usage,
    Free,
    Path,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    High,
    NoFree,
    UnknownFree,
}

impl Filter {
    fn matches(self, v: &Volume) -> bool {
        match self {
            Self::All => true,
            Self::High => high(v),
            Self::NoFree => v.available == Some(0),
            Self::UnknownFree => v.available.is_none(),
        }
    }

    fn count(self, volumes: &[Volume]) -> usize {
        volumes.iter().filter(|v| self.matches(v)).count()
    }
}

#[derive(Default)]
pub(super) struct View {
    order: Sort,
    filter: Filter,
    page: usize,
}

fn high(v: &Volume) -> bool {
    u128::from(v.used) * 100 >= u128::from(v.total) * 85
}

fn capacity(n: u64) -> String {
    if n < 1 << 20 {
        format!("{} KiB", n / 1024)
    } else if n >= 1 << 40 {
        format!("{:.2} TiB", n as f64 / (1u64 << 40) as f64)
    } else {
        memory(n)
    }
}

impl View {
    fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
        self.page = 0;
    }

    fn rows<'a>(&self, volumes: &'a [Volume]) -> Vec<&'a Volume> {
        let mut items: Vec<_> = volumes.iter().filter(|v| self.filter.matches(v)).collect();
        items.sort_by(|a, b| {
            match self.order {
                Sort::Usage => (u128::from(b.used) * u128::from(a.total))
                    .cmp(&(u128::from(a.used) * u128::from(b.total))),
                Sort::Free => {
                    (a.available.is_none(), a.available).cmp(&(b.available.is_none(), b.available))
                }
                Sort::Path => a.mount.cmp(&b.mount),
            }
            .then_with(|| a.mount.cmp(&b.mount))
        });
        items
    }

    fn page(&self, count: usize) -> usize {
        self.page.min(count.saturating_sub(1) / PAGE)
    }
}

fn volume_notice(volumes: &[Volume]) -> Option<String> {
    let mut notes = Vec::new();
    if volumes.len() == ops::VOLUME_LIMIT {
        notes.push(format!(
            "조회한 {}개 기준, 추가 경로가 있을 수 있음",
            ops::VOLUME_LIMIT
        ));
    }
    let unknown = Filter::UnknownFree.count(volumes);
    if unknown > 0 {
        notes.push(format!("필터 전 여유 미확인 {unknown}개"));
    }
    (!notes.is_empty()).then(|| notes.join(" · "))
}

fn volume_row(index: usize, v: &Volume) -> Div {
    let ratio = v.used as f64 / v.total as f64;
    let percent = if !high(v) && ratio >= 0.8495 {
        "<85.0%".to_owned()
    } else if v.used < v.total && ratio >= 0.9995 {
        "<100%".to_owned()
    } else {
        format!("{:.1}%", ratio * 100.)
    };
    let color = if high(v) { ORANGE } else { CPU };
    let path = v.mount.clone();
    row()
        .gap(px(10.))
        .min_h(px(32.))
        .child(
            div()
                .id(("mount", index))
                .min_w_0()
                .flex_1()
                .child(bold(v.mount.clone(), 13.).truncate())
                .tooltip(move |_, cx| cx.new(|_| ToolLabel(path.clone().into())).into()),
        )
        .child(
            row()
                .w(px(152.))
                .gap(px(9.))
                .child(
                    div().h(px(5.)).rounded_full().flex_1().bg(rgb(LINE)).child(
                        div()
                            .h_full()
                            .w(relative(ratio.min(1.) as f32))
                            .rounded_full()
                            .bg(rgb(color)),
                    ),
                )
                .child(label(percent, 12., color).w(px(55.)).text_right()),
        )
        .child(
            label(
                format!("{} / {}", capacity(v.used), capacity(v.total)),
                12.,
                MUTED,
            )
            .w(px(170.))
            .text_right(),
        )
        .child(
            label(
                v.available.map(capacity).unwrap_or_else(|| "—".into()),
                13.,
                if Filter::NoFree.matches(v) {
                    ORANGE
                } else {
                    INK
                },
            )
            .w(px(102.))
            .text_right(),
        )
}

impl Dashboard {
    pub(in crate::dashboard) fn guest_volumes(&self, cx: &Context<Self>) -> Div {
        let tools = &self.guest_tools;
        let view = &tools.mounts;
        let volumes = &tools.volumes;
        let mut panel = self.tools_card("파일시스템", DRIVE, cx);
        if volumes.is_empty() {
            return panel;
        }
        if let Some(notice) = volume_notice(volumes) {
            panel = panel.child(label(notice, 12., MUTED).line_height(px(16.)));
        }
        let rows = view.rows(volumes);
        let count = rows.len();
        let page = view.page(count);
        let no_free_count = Filter::NoFree.count(volumes);
        let unknown_count = Filter::UnknownFree.count(volumes);
        if volumes.len() > 1 || view.filter != Filter::All || no_free_count > 0 || unknown_count > 0
        {
            let mut line = row().gap(px(7.)).flex_wrap();
            for (value, title, n) in [
                (Filter::All, "전체", volumes.len()),
                (Filter::High, "85% 이상", Filter::High.count(volumes)),
                (Filter::NoFree, "여유 없음", no_free_count),
                (Filter::UnknownFree, "여유 미확인", unknown_count),
            ] {
                let selected = view.filter == value;
                let state = if selected { " · 선택됨" } else { "" };
                line = line.child(
                    button(title, title, selected)
                        .role(gpui::Role::Button)
                        .aria_label(format!("파일시스템 {title} {n}개{state}"))
                        .aria_selected(selected)
                        .flex_shrink_0()
                        .child(label(
                            n.to_string(),
                            12.,
                            if value != Filter::All && n > 0 {
                                ORANGE
                            } else {
                                MUTED
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.guest_tools.mounts.set_filter(value);
                            cx.notify()
                        })),
                );
            }
            if view.filter != Filter::All {
                line = line.child(
                    label(
                        format!("필터 결과 {count} / {}개", volumes.len()),
                        12.,
                        MUTED,
                    )
                    .flex_shrink_0(),
                );
            }
            if count > PAGE {
                let last = count.div_ceil(PAGE);
                let turn = |title: &'static str, dest: usize| {
                    button(title, title, false)
                        .when(dest == page, |b| b.opacity(0.4).cursor_default())
                        .when(dest != page, |b| {
                            b.role(gpui::Role::Button)
                                .aria_label(format!("파일시스템 {title} 쪽"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.guest_tools.mounts.page = dest;
                                    cx.notify()
                                }))
                        })
                };
                line = line.child(
                    row()
                        .ml_auto()
                        .gap(px(7.))
                        .flex_shrink_0()
                        .child(turn("이전", page.saturating_sub(1)))
                        .child(label(format!("{} / {last}쪽", page + 1), 12., MUTED))
                        .child(turn("다음", (page + 1).min(last - 1))),
                );
            }
            panel = panel.child(line.id("mount-controls"));
        }
        if count == 0 {
            let message = match view.filter {
                Filter::NoFree => "여유 공간이 0으로 확인된 파일시스템이 없습니다.",
                Filter::UnknownFree => "조회한 모든 경로에서 여유 공간을 확인했습니다.",
                Filter::High => "사용률이 85% 이상인 파일시스템이 없습니다.",
                Filter::All => return panel,
            };
            return panel.child(label(message, 13., MUTED));
        }
        let sort = |order: Sort, title: &'static str, active: &'static str| {
            let chosen = view.order == order;
            label(
                if chosen { active } else { title },
                12.,
                if chosen { CPU } else { MUTED },
            )
            .id(title)
            .cursor_pointer()
            .py(px(4.))
            .hover(|r| r.text_color(rgb(CPU)))
            .on_click(cx.listener(move |this, _, _, cx| {
                let v = &mut this.guest_tools.mounts;
                v.order = order;
                v.page = 0;
                cx.notify()
            }))
        };
        let table = col()
            .gap(px(5.))
            .child(
                row()
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .pb(px(4.))
                    .child(
                        sort(Sort::Path, "마운트 경로", "마운트 경로 ↑")
                            .min_w_0()
                            .flex_1(),
                    )
                    .child(
                        sort(Sort::Usage, "사용률", "사용률 ↓")
                            .w(px(152.))
                            .text_right(),
                    )
                    .child(label("사용 중 / 전체", 12., MUTED).w(px(170.)).text_right())
                    .child(sort(Sort::Free, "여유", "여유 ↑").w(px(102.)).text_right()),
            )
            .children(
                rows.into_iter()
                    .enumerate()
                    .skip(page * PAGE)
                    .take(PAGE)
                    .map(|(i, v)| volume_row(i, v)),
            );
        panel.child(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vol(path: &str, total: u64, used: u64, available: Option<u64>) -> Volume {
        Volume {
            mount: path.into(),
            total,
            used,
            available,
        }
    }

    #[test]
    fn no_free_filter_uses_user_available_space_and_keeps_mount_rows_separate() {
        let volumes = [
            vol("/reserved", 100, 82, Some(0)),
            vol("/unknown", 100, 100, None),
            vol("/still-free", 100, 99, Some(1)),
            vol("/full", 100, 100, Some(0)),
            vol("/reserved", 100, 81, Some(0)),
        ];
        let mut view = View {
            order: Sort::Path,
            page: 1,
            ..Default::default()
        };
        view.set_filter(Filter::NoFree);
        assert_eq!(view.page, 0);
        assert!(view.order == Sort::Path);
        let paths = view
            .rows(&volumes)
            .into_iter()
            .map(|v| v.mount.as_str())
            .collect::<Vec<_>>();
        assert_eq!(paths, ["/full", "/reserved", "/reserved"]);
        assert!(view.rows(&volumes[1..3]).is_empty());

        view.set_filter(Filter::High);
        let high = view
            .rows(&volumes)
            .into_iter()
            .map(|v| v.mount.as_str())
            .collect::<Vec<_>>();
        assert_eq!(high, ["/full", "/still-free", "/unknown"]);
        view.set_filter(Filter::All);
        assert_eq!(view.rows(&volumes).len(), volumes.len());
    }

    #[test]
    fn unknown_free_space_excludes_zero_and_keeps_the_selected_order() {
        let volumes = [
            vol("/reserved", 100, 80, Some(0)),
            vol("/full", 100, 100, None),
            vol("/data", 100, 10, None),
            vol("/free", 100, 99, Some(1)),
            vol("/backup", 200, 20, None),
        ];
        let paths = |view: &View| {
            view.rows(&volumes)
                .into_iter()
                .map(|v| v.mount.as_str())
                .collect::<Vec<_>>()
        };
        let mut view = View {
            page: 1,
            ..Default::default()
        };
        view.set_filter(Filter::UnknownFree);
        assert_eq!(view.page, 0);
        assert_eq!(Filter::UnknownFree.count(&volumes), 3);
        assert_eq!(paths(&view), ["/full", "/backup", "/data"]);
        view.order = Sort::Free;
        assert_eq!(paths(&view), ["/backup", "/data", "/full"]);
        view.set_filter(Filter::NoFree);
        assert_eq!(paths(&view), ["/reserved"]);
        view.set_filter(Filter::All);
        assert_eq!(
            paths(&view),
            ["/reserved", "/free", "/backup", "/data", "/full"]
        );
    }

    #[test]
    fn refreshed_space_readings_shrink_the_filtered_page_and_allow_return_to_all() {
        let mut volumes = (0..ops::VOLUME_LIMIT)
            .map(|i| vol(&format!("/data-{i:02}"), 100, 50, (i > PAGE).then_some(1)))
            .collect::<Vec<_>>();
        let mut view = View {
            filter: Filter::UnknownFree,
            order: Sort::Path,
            page: 1,
        };
        let rows = view.rows(&volumes);
        assert_eq!(rows.len(), PAGE + 1);
        assert_eq!(view.page(rows.len()), 1);
        assert!(
            volume_notice(&volumes)
                .unwrap()
                .contains("조회한 64개 기준")
        );

        volumes[0].available = Some(0);
        assert_eq!(view.page(view.rows(&volumes).len()), 0);
        assert_eq!(Filter::NoFree.count(&volumes), 1);
        volumes.truncate(1);
        assert!(view.rows(&volumes).is_empty());
        assert!(volume_notice(&volumes).is_none());
        view.set_filter(Filter::All);
        assert_eq!(view.page, 0);
        assert!(view.order == Sort::Path);
        assert_eq!(view.rows(&volumes)[0].mount, "/data-00");
    }

    #[test]
    fn high_usage_uses_exact_values_including_large_totals() {
        let disks = [
            vol("/near", 100000, 84999, Some(0)),
            vol("/high", 100, 85, None),
            vol("/big", u64::MAX, u64::MAX - 1, Some(1)),
        ];
        let mut view = View {
            filter: Filter::High,
            ..Default::default()
        };
        let paths = |v: &View| {
            v.rows(&disks)
                .into_iter()
                .map(|r| r.mount.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(paths(&view), ["/big", "/high"]);
        view.filter = Filter::All;
        view.order = Sort::Free;
        assert_eq!(paths(&view), ["/near", "/big", "/high"]);
        view.order = Sort::Path;
        assert_eq!(paths(&view), ["/big", "/high", "/near"]);
    }

    #[test]
    fn clamps_when_mounts_disappear_and_keeps_small_capacities_readable() {
        let view = View {
            page: 15,
            ..Default::default()
        };
        for (count, page) in [(64, 15), (5, 1), (4, 0), (0, 0)] {
            assert_eq!(view.page(count), page);
        }
        assert_eq!(capacity(1024), "1 KiB");
        assert_eq!(capacity(0), "0 KiB");
        assert_eq!(capacity(1 << 40), "1.00 TiB");
    }

    #[test]
    fn coverage_notice_counts_unknowns_before_filtering_without_assuming_more_mounts() {
        let mut items = (0..63)
            .map(|_| vol("/data", 100, 20, Some(0)))
            .collect::<Vec<_>>();
        assert!(volume_notice(&items).is_none());
        items[1].available = None;
        assert_eq!(volume_notice(&items).unwrap(), "필터 전 여유 미확인 1개");
        items.push(vol("/other", 100, 90, None));
        let notice = volume_notice(&items).unwrap();
        assert!(notice.contains("64개 기준"));
        assert!(notice.contains("미확인 2개"));
        items[1].available = Some(0);
        items[63].available = Some(3);
        let notice = volume_notice(&items).unwrap();
        assert!(notice.contains("64개 기준") && !notice.contains("미확인"));
    }
}
