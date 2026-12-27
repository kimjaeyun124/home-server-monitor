//! 변수의 이름만 검색하고, 이동할 때 원래 입력 칸을 다시 사용한다.
use super::*;
use gpui::{ScrollStrategy, UniformListScrollHandle};

pub(super) struct Finder {
    query: Entity<Input>,
    results: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    previous: gpui::Point<gpui::Pixels>,
    focus: Option<FocusHandle>,
}

// 이름 칸에 실수로 붙여넣은 KEY=VALUE 전체가 검색 결과로 노출되지 않게 한다.
fn display_key(input: &str) -> &str {
    let name = input.trim();
    if name.len() <= 128 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        name
    } else {
        ""
    }
}

fn matches<'a>(names: impl Iterator<Item = &'a str>, query: &str) -> Vec<usize> {
    let query = query.trim();
    if let Some(number) = query.strip_prefix('#') {
        return number
            .parse::<usize>()
            .ok()
            .and_then(|i| i.checked_sub(1))
            .filter(|&i| i < names.count())
            .into_iter()
            .collect();
    }
    let lower = query.to_ascii_lowercase();
    let terms = lower.split_whitespace().collect::<Vec<_>>();
    let mut rows = Vec::new();
    for (index, name) in names.enumerate() {
        let name = display_key(name);
        let rank = if query.is_empty() || name == query {
            0
        } else if name.eq_ignore_ascii_case(query) {
            1
        } else {
            let key = name.to_ascii_lowercase();
            if !terms.iter().all(|word| key.contains(word)) {
                continue;
            }
            2
        };
        rows.push((rank, index));
    }
    rows.sort_unstable();
    rows.into_iter().map(|(_, i)| i).collect()
}

impl Dashboard {
    pub(super) fn find_variable(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.projects;
        let Some(edit) = &mut state.edit else { return };
        if edit.variables.is_empty() || edit.discard.is_some() || edit.branch_picker(cx).is_some() {
            return;
        }
        let query = Input::new(cx, "변수 이름 또는 #행 번호", "", false);
        cx.observe(&query, |this, field, cx| {
            let Some(edit) = &mut this.projects.edit else {
                return;
            };
            let Some(finder) = &mut edit.finder else {
                return;
            };
            if field != finder.query {
                return;
            }
            finder.results = matches(
                edit.variables.iter().map(|v| v.key.read(cx).text.as_str()),
                &field.read(cx).text,
            );
            finder.selected = 0;
            finder.scroll.scroll_to_item(0, ScrollStrategy::Top);
            cx.notify();
        })
        .detach();
        let finder = Finder {
            query: query.clone(),
            results: (0..edit.variables.len()).collect(),
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            previous: state.scroll.offset(),
            focus: w.focused(cx),
        };
        edit.finder = Some(finder);
        state.scroll.set_offset(Default::default());
        w.focus(&query.read(cx).focus.clone(), cx);
        cx.notify();
    }

    fn finish_variable_find(
        &mut self,
        chosen: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.projects;
        let Some(edit) = &mut state.edit else { return };
        let Some(finder) = edit.finder.take() else {
            return;
        };
        state.scroll.set_offset(finder.previous);
        if let Some(row) = chosen
            .filter(|i| finder.results.contains(i))
            .and_then(|i| edit.variables.get(i))
        {
            let input = if row.saved { &row.value } else { &row.key };
            w.focus(&input.read(cx).focus.clone(), cx);
            edit.reveal_focus.set(true);
        } else {
            w.focus(finder.focus.as_ref().unwrap_or(&self.focus), cx);
        }
        cx.notify();
    }

    pub(in crate::dashboard::live_projects) fn variable_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(edit) = &mut self.projects.edit else {
            return false;
        };
        if edit.discard.is_some() || edit.branch_picker(cx).is_some() || edit.variables.is_empty() {
            return false;
        }
        let k = &e.keystroke;
        let find = k.modifiers.platform && k.key == "f";
        let Some(f) = &mut edit.finder else {
            if find && !e.is_held {
                self.find_variable(w, cx)
            }
            return find;
        };
        let query = f.query.read(cx);
        if query.composing() {
            return false;
        }
        match (k.modifiers.platform, k.key.as_str()) {
            (true, "f") => w.focus(&query.focus.clone(), cx),
            (false, "escape") if !e.is_held => {
                if query.text.is_empty() {
                    self.finish_variable_find(None, w, cx);
                } else {
                    f.query.update(cx, |v, cx| v.set(String::new(), cx));
                }
            }
            (false, "up" | "down") => {
                f.selected = if k.key == "up" {
                    f.selected.saturating_sub(1)
                } else {
                    (f.selected + 1).min(f.results.len().saturating_sub(1))
                };
                f.scroll.scroll_to_item(f.selected, ScrollStrategy::Center);
            }
            (false, "enter") if !e.is_held => {
                if let Some(&i) = f.results.get(f.selected) {
                    self.finish_variable_find(Some(i), w, cx)
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

impl Finder {
    pub(super) fn view(&self, count: usize, w: &Window, cx: &Context<Dashboard>) -> Div {
        let n = self.results.len();
        let view =
            card()
                .p(px(15.))
                .gap(px(10.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(bold("환경 변수 찾기", 15.))
                        .child(label("이름과 행 번호만 검색합니다.", 12., MUTED))
                        .child(
                            control("cancel-variable-find", "취소", false)
                                .ml_auto()
                                .on_click(cx.listener(|this, _, w, cx| {
                                    this.finish_variable_find(None, w, cx)
                                })),
                        ),
                )
                .child(
                    row()
                        .gap(px(9.))
                        .child(div().flex_1().min_w_0().child(self.query.clone()))
                        .child(label(format!("{n} / {count}개"), 12., MUTED))
                        .child(label("↑↓ 이동   ↵ 선택   Esc 돌아가기", 12., MUTED)),
                );
        if n == 0 {
            return view.child(label(
                "일치하는 변수가 없습니다. 이름을 바꾸거나 #3처럼 행 번호를 입력하세요.",
                13.,
                MUTED,
            ));
        }
        let height = (w.viewport_size().height - px(305.))
            .clamp(px(126.), px(480.))
            .min(px(n as f32 * 34.));
        view.child(
            gpui::uniform_list(
                "variable-matches",
                n,
                cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                    let Some(edit) = &this.projects.edit else {
                        return Vec::new();
                    };
                    let Some(f) = &edit.finder else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|idx| {
                            let &i = f.results.get(idx)?;
                            let field = edit.variables.get(i)?;
                            let key = field.key.read(cx).text.trim();
                            let name = match display_key(key) {
                                "" if key.is_empty() => "이름 미입력",
                                "" => "이름 확인 필요",
                                name => name,
                            };
                            let query = f.query.clone();
                            let selected = f.selected == idx;
                            Some(
                                row()
                                    .id(("field-match", i))
                                    .w_full()
                                    .h(px(34.))
                                    .gap(px(9.))
                                    .px(px(9.))
                                    .cursor_pointer()
                                    .rounded(px(6.))
                                    .when(selected, |v| v.bg(rgb(BLUE_BG)))
                                    .hover(|v| v.bg(rgb(0xe2ebff)))
                                    .child(label(format!("#{}", i + 1), 12., MUTED).w(px(38.)))
                                    .child(
                                        label(
                                            name.to_owned(),
                                            13.,
                                            if selected { CPU } else { INK },
                                        )
                                        .min_w_0()
                                        .flex_1()
                                        .truncate(),
                                    )
                                    .child(
                                        label(
                                            if field.saved {
                                                "저장됨"
                                            } else {
                                                "새 변수"
                                            },
                                            12.,
                                            MUTED,
                                        )
                                        .flex_shrink_0(),
                                    )
                                    .when(selected, |r| {
                                        r.child(
                                            label(
                                                if field.saved {
                                                    "값으로 이동  ↵"
                                                } else {
                                                    "이름으로 이동  ↵"
                                                },
                                                12.,
                                                CPU,
                                            )
                                            .flex_shrink_0(),
                                        )
                                    })
                                    .on_click(cx.listener(move |this, _, w, cx| {
                                        if this
                                            .projects
                                            .edit
                                            .as_ref()
                                            .and_then(|e| e.finder.as_ref())
                                            .is_some_and(|f| f.query == query)
                                        {
                                            this.finish_variable_find(Some(i), w, cx);
                                        }
                                    })),
                            )
                        })
                        .collect()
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
    fn name_lookup_keeps_row_numbers_and_prioritizes_exact_case() {
        let keys = [
            "DATABASE_URL",
            "DB_URL_OLD",
            "db_url",
            "DB_URL",
            "",
            "DB_URL",
        ];
        assert_eq!(matches(keys.into_iter(), ""), [0, 1, 2, 3, 4, 5]);
        assert_eq!(matches(keys.into_iter(), "DB_URL"), [3, 5, 2, 1]);
        assert_eq!(matches(keys.into_iter(), "  url  DB "), [1, 2, 3, 5]);
        assert_eq!(matches(keys.into_iter(), "#5"), [4]);
        assert_eq!(matches(keys.into_iter(), "#6"), [5]);
        for wrong in ["#0", "#7", "#-1", "#3x", "#999999999999999999999999"] {
            assert!(matches(keys.into_iter(), wrong).is_empty());
        }
    }
    #[test]
    fn accidental_value_in_a_key_field_is_hidden_and_unsearchable() {
        let keys = [" APP_NAME ", "PASSWORD=sample", "API KEY", "X\nY"];
        assert_eq!(display_key(keys[0]), "APP_NAME");
        assert!(keys[1..].iter().all(|s| display_key(s).is_empty()));
        assert!(matches(keys.into_iter(), "sample").is_empty());
        assert!(matches(keys.into_iter(), "PASSWORD").is_empty());
        assert_eq!(matches(keys.into_iter(), "#2"), [1]);
        assert_eq!(display_key(&"a".repeat(128)).len(), 128);
        assert!(display_key(&"b".repeat(129)).is_empty());
    }
}
