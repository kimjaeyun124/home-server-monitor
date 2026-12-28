//! 경로 버튼은 현재 목록의 시작 폴더부터 현재 폴더까지의 깊이만 사용한다.
use super::*;
use crate::dashboard::console::ToolLabel;

#[derive(Debug, PartialEq)]
enum Part {
    Folder(usize),
    Toggle(usize),
}

fn parts(depth: usize, expanded: bool) -> Vec<Part> {
    let mut path = vec![Part::Folder(0)];
    let mut start = 1;
    if depth > 3 {
        path.push(Part::Toggle(depth - 2));
        if !expanded {
            start = depth - 1;
        }
    }
    path.extend((start..=depth).map(Part::Folder));
    path
}

fn ancestor(expected: &Folder, current: Option<&Folder>, depth: usize) -> Option<Vec<String>> {
    (current == Some(expected) && depth < expected.path.len())
        .then(|| expected.path[..depth].to_vec())
}

impl Dashboard {
    pub(super) fn folder_path(&self, folder: &Folder, active: bool, cx: &Context<Self>) -> Div {
        let depth = folder.path.len();
        let source = Arc::new(folder.clone());
        let jump = |target: usize| {
            let source = source.clone();
            cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 1
                    && this.files.busy.is_none()
                    && let Some(path) = ancestor(&source, this.files.folder(), target)
                {
                    this.files.clear_messages();
                    this.browse_folder(path, cx);
                }
            })
        };
        let expanded = self.files.path_expanded;
        row()
            .flex_1()
            .items_start()
            .min_w(px(226.))
            .gap(px(5.))
            .when(active && depth > 0, |r| {
                r.child(
                    button("parent-folder", "상위 폴더", false)
                        .flex_shrink_0()
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(jump(depth - 1)),
                )
            })
            .child(row().flex_1().min_w_0().flex_wrap().gap(px(3.)).children(
                parts(depth, expanded).into_iter().map(|part| match part {
                    Part::Toggle(count) => {
                        let hint = if expanded {
                            "중간 폴더 접기".to_string()
                        } else {
                            format!("중간 폴더 {count}개 펼치기")
                        };
                        row().child(
                            button("more-folders", if expanded { "접기" } else { "…" }, false)
                                .aria_label(hint.clone())
                                .tooltip(move |_, cx| {
                                    cx.new(|_| ToolLabel(hint.clone().into())).into()
                                })
                                .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                                    if e.click_count() == 1 {
                                        this.files.path_expanded = !this.files.path_expanded;
                                        cx.notify();
                                    }
                                })),
                        )
                    }
                    Part::Folder(index) => {
                        let title = if index == 0 {
                            &folder.root
                        } else {
                            &folder.path[index - 1]
                        };
                        let target = active && index != depth;
                        let hint = if index == 0 {
                            format!("시작 폴더  ·  {title}")
                        } else {
                            title.clone()
                        };
                        row()
                            .max_w_full()
                            .gap(px(3.))
                            .when(index > 0, |r| {
                                r.child(icon("M9 5l7 7-7 7", MUTED, 12.).flex_shrink_0())
                            })
                            .child(
                                row()
                                    .id(("path-part", index))
                                    .min_w_0()
                                    .max_w(px(174.))
                                    .h(px(28.))
                                    .px(px(4.))
                                    .rounded(px(5.))
                                    .tooltip(move |_, cx| {
                                        cx.new(|_| ToolLabel(hint.clone().into())).into()
                                    })
                                    .when(target, |r| {
                                        r.role(gpui::Role::Button)
                                            .aria_label(format!("{title} 폴더로 이동"))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgb(BLUE_BG)))
                                            .on_click(jump(index))
                                    })
                                    .child(
                                        label(title.clone(), 12., if target { CPU } else { INK })
                                            .truncate()
                                            .when(index == depth, |s| {
                                                s.font_weight(FontWeight::SEMIBOLD)
                                            }),
                                    ),
                            )
                    }
                }),
            ))
    }
}

pub(super) fn move_paths(
    item: &Entry,
    source: &Folder,
    destination: &Folder,
    conflict: bool,
) -> Div {
    let location = |title: &'static str, folder: &Folder| {
        row()
            .items_start()
            .gap(px(8.))
            .child(label(title, 12., MUTED).w(px(58.)).flex_shrink_0())
            .child(label(folder.display(), 12.5, INK).flex_1().min_w_0())
    };
    let same = source == destination;
    col()
        .gap(px(6.))
        .p(px(12.))
        .rounded(px(8.))
        .bg(rgb(0xf6f8fc))
        .child(bold(
            format!(
                "{} 이동  ·  {}",
                if item.kind == Kind::Folder {
                    "폴더"
                } else {
                    "파일"
                },
                item.name
            ),
            13.,
        ))
        .child(location("원래 위치", source))
        .when(!same, |v| v.child(location("이동할 곳", destination)))
        .when(same, |v| {
            v.child(label(
                "위 경로나 아래 목록에서 다른 폴더를 선택하세요.",
                12.,
                CPU,
            ))
        })
        .when(conflict, |v| {
            v.child(label(
                "같은 이름이 있습니다. 다른 폴더를 선택하세요.",
                12.,
                0xb22e36,
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::{Part::*, ancestor, parts};

    #[test]
    fn only_hides_middle_components_beyond_three_levels() {
        assert_eq!(parts(0, false), [Folder(0)]);
        assert_eq!(
            parts(3, false),
            [Folder(0), Folder(1), Folder(2), Folder(3)]
        );
        assert_eq!(
            parts(7, false),
            [Folder(0), Toggle(5), Folder(6), Folder(7)]
        );
        assert_eq!(
            parts(4, true),
            [
                Folder(0),
                Toggle(2),
                Folder(1),
                Folder(2),
                Folder(3),
                Folder(4)
            ]
        );
    }

    #[test]
    fn repeated_names_resolve_by_depth_within_the_same_open_folder() {
        let original: super::Folder = serde_json::from_value(serde_json::json!({
            "root":"/data","root_id":"r1","path":["백업","12월","백업","archive"],"id":"f1"
        }))
        .unwrap();
        assert_eq!(ancestor(&original, Some(&original), 1).unwrap(), ["백업"]);
        assert_eq!(
            ancestor(&original, Some(&original), 3).unwrap(),
            ["백업", "12월", "백업"]
        );
        assert!(ancestor(&original, Some(&original), 0).unwrap().is_empty());
        assert!(ancestor(&original, Some(&original), 4).is_none());
        assert!(ancestor(&original, Some(&original), usize::MAX).is_none());
        let mut other = original.clone();
        other.root = "/other".into();
        assert!(ancestor(&original, Some(&other), 1).is_none());
        assert!(ancestor(&original, None, 0).is_none());
    }
}
