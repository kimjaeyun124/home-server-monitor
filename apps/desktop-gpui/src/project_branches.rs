//! 조회 결과에서 이름을 선택하는 동안 실제 배포 입력은 유지한다.
use super::*;
use crate::dashboard::console::ToolLabel;
use gpui::{ScrollStrategy, UniformListScrollHandle};

pub(super) struct Picker {
    branches: Vec<String>,
    search: Entity<Input>,
    rows: Vec<usize>,
    cursor: usize,
    scroll: UniformListScrollHandle,
}

fn matches(branches: &[String], query: &str, selected: &str) -> Vec<usize> {
    let query = query.trim();
    let lower = query.to_lowercase();
    let terms = lower.split_whitespace().collect::<Vec<_>>();
    let mut rows = Vec::new();
    for (i, branch) in branches.iter().enumerate() {
        let rank = if query.is_empty() {
            usize::from(branch != selected)
        } else if branch == query {
            0
        } else {
            let word = branch.to_lowercase();
            if !terms.iter().all(|t| word.contains(t)) {
                continue;
            }
            if word == lower {
                1
            } else if word.starts_with(&lower) {
                2
            } else {
                3
            }
        };
        rows.push((rank, i));
    }
    // 응답의 순서를 유지하되 대소문자까지 같은 이름을 먼저 선택한다.
    rows.sort_unstable();
    rows.into_iter().map(|(_, i)| i).collect()
}

impl Editor {
    pub(in crate::dashboard::live_projects) fn offer_branches(
        &mut self,
        branches: Vec<String>,
        cx: &mut Context<Dashboard>,
    ) {
        if !self.kind.repository() || self.branch_source != text(&self.source, cx) {
            return;
        }
        let search = Input::new(cx, "브랜치 검색  ⌘F", "", false);
        cx.observe(&search, |this, query, cx| {
            let Some(edit) = &mut this.projects.edit else {
                return;
            };
            let Some(picker) = &mut edit.picker else {
                return;
            };
            if picker.search != query {
                return;
            }
            picker.rows = matches(
                &picker.branches,
                &query.read(cx).text,
                &text(&edit.branch, cx),
            );
            picker.cursor = 0;
            picker.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        })
        .detach();
        let rows = matches(&branches, "", &text(&self.branch, cx));
        self.picker = Some(Picker {
            branches,
            search,
            rows,
            cursor: 0,
            scroll: UniformListScrollHandle::new(),
        });
    }

    pub(super) fn branch_picker(&self, cx: &App) -> Option<&Picker> {
        self.picker
            .as_ref()
            .filter(|_| self.kind.repository() && self.branch_source == text(&self.source, cx))
    }
}

impl Dashboard {
    fn finish_branch(&mut self, chosen: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.projects.edit else {
            return;
        };
        let Some(picker) = edit.branch_picker(cx) else {
            return;
        };
        if let Some(i) = chosen {
            let Some(name) = picker.branches.get(i).filter(|_| picker.rows.contains(&i)) else {
                return;
            };
            edit.branch.update(cx, |b, cx| b.set(name.clone(), cx));
        }
        edit.picker = None;
        w.focus(&edit.branch.read(cx).focus.clone(), cx);
        cx.notify();
    }

    pub(in crate::dashboard::live_projects) fn branch_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = &mut self.projects.edit else {
            return false;
        };
        if edit.branch_picker(cx).is_none() {
            return false;
        }
        let Some(p) = &mut edit.picker else {
            return false;
        };
        let k = &e.keystroke;
        let field = p.search.read(cx);
        if field.composing() {
            return false;
        }
        match (k.modifiers.platform, k.key.as_str()) {
            (true, "f") => w.focus(&field.focus.clone(), cx),
            (false, "escape") => {
                if e.is_held {
                    return true;
                }
                if field.text.is_empty() {
                    self.finish_branch(None, w, cx);
                } else {
                    p.search.update(cx, |f, cx| f.set(String::new(), cx));
                }
            }
            (false, "up" | "down") => {
                if k.key == "up" {
                    p.cursor = p.cursor.saturating_sub(1);
                } else {
                    p.cursor = (p.cursor + 1).min(p.rows.len().saturating_sub(1));
                }
                p.scroll.scroll_to_item(p.cursor, ScrollStrategy::Center);
            }
            (false, "enter") => {
                if !e.is_held
                    && let Some(&i) = p.rows.get(p.cursor)
                {
                    self.finish_branch(Some(i), w, cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

impl Picker {
    fn line(&self, index: usize, current: &str, cx: &Context<Dashboard>) -> Stateful<Div> {
        let i = self.rows[index];
        let name = &self.branches[i];
        let full = name.clone();
        let selected = self.cursor == index;
        let field = self.search.clone();
        row().id(("branch",i)).w_full().h(px(32.)).gap(px(8.)).px(px(9.)).rounded(px(6.)).cursor_pointer()
            .when(selected,|r|r.bg(rgb(BLUE_BG))).hover(|r|r.bg(rgb(0xe2ebff)))
            .tooltip(move|_,cx|cx.new(|_|ToolLabel(full.clone().into())).into())
            .child(icon("M6 3v12 M18 9a6 6 0 0 1-6 6H6 M6 21a3 3 0 1 0 0-6 3 3 0 1 0 0 6 M18 9a3 3 0 1 0 0-6 3 3 0 1 0 0 6",if selected{CPU}else{MUTED},15.))
            .child(label(name.clone(),13.,if selected{CPU}else{INK}).flex_1().min_w_0().truncate())
            .when(current==name,|r|r.child(label("현재 입력",11.,GREEN).flex_shrink_0()))
            .when(selected,|r|r.child(label("↵",13.,CPU).flex_shrink_0()))
            .on_click(cx.listener(move|this,_,w,cx|{
                if this.projects.edit.as_ref().and_then(|e|e.branch_picker(cx)).is_some_and(|p|p.search==field){
                    this.finish_branch(Some(i),w,cx);
                }
            }))
    }

    pub(super) fn view(&self, edit: &Editor, w: &Window, cx: &Context<Dashboard>) -> Div {
        let n = self.rows.len();
        let count = self.branches.len();
        let mut view =
            card()
                .p(px(15.))
                .gap(px(10.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(bold("브랜치 선택", 15.))
                        .child(
                            label(edit.branch_source.clone(), 12., MUTED)
                                .min_w_0()
                                .flex_1()
                                .truncate(),
                        )
                        .child(control("branch-cancel", "취소", false).on_click(
                            cx.listener(|this, _, w, cx| this.finish_branch(None, w, cx)),
                        )),
                )
                .child(
                    row()
                        .gap(px(9.))
                        .child(div().flex_1().min_w_0().child(self.search.clone()))
                        .child(label(format!("{n} / {count}개"), 12., MUTED))
                        .child(label("↑↓ 이동   ↵ 선택   Esc 돌아가기", 12., MUTED)),
                );
        if count >= 1000 {
            view = view.child(label(
                "이름순으로 처음 1,000개만 보입니다. 다른 브랜치는 취소 후 직접 입력하세요.",
                12.,
                MUTED,
            ));
        }
        if n == 0 {
            return view.child(label(
                "일치하는 브랜치가 없습니다. 검색어를 바꾸거나 취소 후 브랜치를 직접 입력하세요.",
                13.,
                MUTED,
            ));
        }
        let height = (w.viewport_size().height - px(if count >= 1000 { 335. } else { 305. }))
            .clamp(px(126.), px(480.))
            .min(px(n as f32 * 32.));
        view.child(
            gpui::uniform_list(
                "available-branches",
                n,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let Some(edit) = &this.projects.edit else {
                        return vec![];
                    };
                    let Some(p) = edit.branch_picker(cx) else {
                        return vec![];
                    };
                    let current = text(&edit.branch, cx);
                    range.map(|i| p.line(i, &current, cx)).collect()
                }),
            )
            .w_full()
            .h(height)
            .track_scroll(&self.scroll),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_exact_case_before_similar_names_and_preserves_the_actual_ref() {
        let names = ["feature/main", "Main", "maint", "main", "main-2"].map(str::to_string);
        assert_eq!(matches(&names, " main ", "feature/main"), [3, 1, 2, 4, 0]);
        assert_eq!(matches(&names, "Main", "main"), [1, 3, 2, 4, 0]);
        assert_eq!(matches(&names, " maIN feat ", "main"), [0]);
        assert_eq!(names[0], "feature/main");
    }

    #[test]
    fn retains_server_order_around_current_input_without_inventing_missing_branches() {
        let names = ["a", "b", "c", "릴리스/한글-기능"].map(str::to_string);
        assert_eq!(matches(&names, "", "b"), [1, 0, 2, 3]);
        assert_eq!(matches(&names, "  ", "main"), [0, 1, 2, 3]);
        assert_eq!(matches(&names, "한글 기능", "a"), [3]);
        assert!(matches(&names, "not-in-repo", "c").is_empty());
        assert!(matches(&[], "", "").is_empty());
    }

    #[test]
    fn search_includes_the_last_name_at_the_server_limit() {
        let names = (1..=1000)
            .map(|n| format!("release/{n:04}"))
            .collect::<Vec<_>>();
        assert_eq!(matches(&names, "lease 1000", "release/0011"), [999]);
        let rows = matches(&names, "", "release/1000");
        assert_eq!(rows[0], 999);
        assert_eq!(rows.len(), 1000);
    }
}
