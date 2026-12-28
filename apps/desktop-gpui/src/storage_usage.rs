//! 현재 검색에 맞는 파일을 페이지로 자르기 전에 집계한다. 원본 목록과 파일 작업 대상은 바꾸지 않는다.
use super::*;
use crate::dashboard::console::ToolLabel;
use std::{collections::HashMap, path::Path};

const PAGE: usize = 4;

#[derive(Default)]
pub(super) struct Panel {
    pub page: usize,
    pub selected: Option<String>,
}

fn extension(name: &str) -> &str {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
}

fn caption(key: &str) -> String {
    if key.is_empty() {
        "확장자 없음".into()
    } else {
        format!(".{key}")
    }
}

impl Panel {
    pub(super) fn filter(&self, items: &mut Vec<&Entry>) {
        if let Some(selected) = &self.selected {
            items.retain(|item| {
                item.kind == Kind::File && extension(&item.name).eq_ignore_ascii_case(selected)
            });
        }
    }
}

struct Group {
    key: String,
    files: usize,
    bytes: u128,
}

fn groups(items: &[&Entry]) -> Vec<Group> {
    let mut totals = HashMap::new();
    for entry in items.iter().filter(|i| i.kind == Kind::File) {
        let key = extension(&entry.name).to_ascii_lowercase();
        let (count, bytes) = totals.entry(key).or_insert((0, 0));
        *count += 1;
        *bytes += u128::from(entry.size);
    }
    let mut groups: Vec<_> = totals
        .into_iter()
        .map(|(key, (files, bytes))| Group { key, files, bytes })
        .collect();
    groups.sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.key.cmp(&b.key)));
    groups
}

pub(super) fn file_total(items: &[&Entry]) -> String {
    // 기존 합계가 단일 파일 크기의 범위를 넘을 때만 확장자 집계와 같은 범위로 계산한다.
    let bytes = storage_sort::regular_bytes(items)
        .map(u128::from)
        .unwrap_or_else(|| {
            items
                .iter()
                .filter(|i| i.kind == Kind::File)
                .map(|i| u128::from(i.size))
                .sum()
        });
    display_size(bytes)
}

fn display_size(bytes: u128) -> String {
    match u64::try_from(bytes) {
        Ok(n) => list::size_label(n),
        Err(_) => format!("{:.1} EiB", bytes as f64 / (1_u64 << 60) as f64),
    }
}

fn share(bytes: u128, total: u128) -> (f32, String) {
    if total == 0 {
        return (0., "—".into());
    }
    let fraction = bytes as f64 / total as f64;
    let percent = if bytes > 0 && fraction < 0.001 {
        "<0.1%".into()
    } else if bytes < total && fraction > 0.999 {
        ">99.9%".into()
    } else {
        format!("{:.1}%", fraction * 100.)
    };
    (fraction as f32, percent)
}

impl Dashboard {
    pub(super) fn file_usage(
        &self,
        panel: &Panel,
        items: &[&Entry],
        searching: bool,
        cx: &Context<Self>,
    ) -> Div {
        let wrap = col()
            .mt(px(4.))
            .mb(px(6.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(rgb(0xf6f8fc))
            .gap(px(3.));
        if let Some(key) = &panel.selected {
            let name = caption(key);
            return wrap.child(
                row()
                    .gap(px(8.))
                    .child(label("선택한 확장자", 12., MUTED))
                    .child(
                        bold(name.clone(), 13.)
                            .text_color(rgb(CPU))
                            .min_w_0()
                            .truncate()
                            .id("usage-selected")
                            .tooltip(move |_, cx| {
                                cx.new(|_| ToolLabel(name.clone().into())).into()
                            }),
                    )
                    .child(
                        button("usage-back", "확장자 목록", false)
                            .ml_auto()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(p) = &mut this.files.usage {
                                    p.selected = None;
                                }
                                this.files.page = 0;
                                cx.notify();
                            })),
                    ),
            );
        }
        let groups = groups(items);
        if groups.is_empty() {
            return wrap.child(label("집계할 일반 파일이 없습니다.", 12., MUTED));
        }
        let total = groups.iter().map(|g| g.bytes).sum();
        let pages = groups.len().div_ceil(PAGE);
        let page = panel.page.min(pages - 1);
        let to = |index| {
            cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 1
                    && let Some(p) = &mut this.files.usage
                {
                    p.page = index;
                    cx.notify();
                }
            })
        };
        let scope = if searching {
            "검색 결과"
        } else {
            "현재 폴더"
        };
        wrap.child(
            row()
                .gap(px(6.))
                .flex_wrap()
                .child(bold(format!("{scope}  ·  {}", display_size(total)), 13.))
                .child(label("일반 파일만 집계", 11.5, MUTED))
                .child(div().flex_1())
                .when(page > 0, |r| {
                    r.child(button("usage-prev", "이전", false).on_click(to(page - 1)))
                })
                .when(pages > 1, |r| {
                    r.child(label(format!("확장자  {} / {pages}", page + 1), 12., MUTED))
                })
                .when(page + 1 < pages, |r| {
                    r.child(button("usage-next", "다음", false).on_click(to(page + 1)))
                }),
        )
        .children(
            groups
                .into_iter()
                .enumerate()
                .skip(page * PAGE)
                .take(PAGE)
                .map(|(i, g)| {
                    let name = caption(&g.key);
                    let size = display_size(g.bytes);
                    let (fraction, percent) = share(g.bytes, total);
                    row()
                        .id(("file-extension", i))
                        .role(gpui::Role::Button)
                        .aria_label(format!("{name} 파일 {}개, {size}, {percent} 보기", g.files))
                        .tooltip(move |_, cx| {
                            cx.new(|_| ToolLabel(format!("{name} 파일만 보기").into()))
                                .into()
                        })
                        .gap(px(8.))
                        .h(px(30.))
                        .px(px(7.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BLUE_BG)))
                        .child(
                            bold(caption(&g.key), 12.5)
                                .text_color(rgb(CPU))
                                .w(px(105.))
                                .truncate(),
                        )
                        .child(
                            label(format!("{}개", g.files), 12., MUTED)
                                .w(px(58.))
                                .text_right(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h(px(5.))
                                .bg(rgb(LINE))
                                .rounded_full()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(fraction))
                                        .bg(rgb(CPU))
                                        .rounded_full(),
                                ),
                        )
                        .child(label(percent, 12., MUTED).w(px(58.)).text_right())
                        .child(bold(size, 12.5).w(px(90.)).text_right())
                        .child(icon("M9 5l7 7-7 7", MUTED, 13.))
                        .on_click(cx.listener(move |this, event: &ClickEvent, w, cx| {
                            if event.click_count() == 1
                                && let Some(p) = &mut this.files.usage
                            {
                                p.selected = Some(g.key.clone());
                                this.files.page = 0;
                                this.files.path_anchor.scroll_to(w, cx);
                                cx.notify();
                            }
                        }))
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, kind: Kind, size: u64) -> Entry {
        serde_json::from_value(
            serde_json::json!({"name":name,"kind":kind,"size":size,"modified":0,"version":"demo"}),
        )
        .unwrap()
    }

    #[test]
    fn aggregates_only_regular_files_with_last_extension() {
        let items = [
            entry("사진.tar.gz", Kind::File, 7),
            entry("backup.GZ", Kind::File, 3),
            entry("archive.gz", Kind::Folder, u64::MAX),
            entry("latest.gz", Kind::Link, 50),
            entry("pipe", Kind::Other, 8),
            entry(".env", Kind::File, 10),
            entry("test.", Kind::File, 0),
            entry(".env.local", Kind::File, 1),
        ];
        let rows = groups(&items.iter().collect::<Vec<_>>());
        assert_eq!(
            rows.iter()
                .map(|g| (g.key.as_str(), g.files, g.bytes))
                .collect::<Vec<_>>(),
            [("", 2, 10), ("gz", 2, 10), ("local", 1, 1)]
        );
    }

    #[test]
    fn selection_uses_exact_suffix_and_keeps_the_source_order() {
        let files = [
            entry("a.txt.md", Kind::File, 14),
            entry("B.TXT", Kind::File, 7),
            entry("c.txt", Kind::Link, 90),
            entry("d.txt", Kind::File, 80),
            entry("etxt", Kind::File, 60),
        ];
        let mut items: Vec<_> = files.iter().rev().collect();
        Panel {
            selected: Some("txt".into()),
            page: 3,
        }
        .filter(&mut items);
        assert_eq!(items.len(), 2);
        assert!(std::ptr::eq(items[0], &files[3]) && std::ptr::eq(items[1], &files[1]));
    }

    #[test]
    fn distributes_all_pages_and_agrees_with_total_beyond_one_file_limit() {
        let huge = entry("archive.disk", Kind::File, u64::MAX);
        let items = vec![&huge; 20_000];
        let rows = groups(&items);
        assert_eq!(rows[0].files, 20_000);
        assert_eq!(rows[0].bytes, u128::from(u64::MAX) * 20_000);
        assert_eq!(storage_sort::regular_bytes(&items), None);
        assert_eq!(file_total(&items), display_size(rows[0].bytes));
    }

    #[test]
    fn no_percent_when_total_is_zero_and_no_rounding_to_zero_or_full_for_a_partial_share() {
        assert_eq!(share(0, 0), (0., "—".into()));
        assert_eq!(share(1, 20000).1, "<0.1%");
        assert_eq!(share(19999, 20000).1, ">99.9%");
        assert_eq!(share(20000, 20000).1, "100.0%");
    }
}
