//! 실제 SSH의 로컬 조작 안내. 검색어는 셸로 전송하거나 설정에 저장하지 않는다.
use super::*;

type Section = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);
const HELP: &[Section] = &[
    (
        "셸 편집",
        "기본 셸의 키 설정에 따라 결과가 달라질 수 있습니다. 전체 화면 편집기는 자체 키를 사용합니다.",
        &[
            ("커서 앞에서 줄 처음까지 삭제", "⌘Backspace"),
            ("앞 단어 삭제", "⌥Backspace"),
            ("줄 처음·끝으로 이동", "⌘←  /  ⌘→"),
            ("앞·뒤 단어로 이동", "⌥←  /  ⌥→"),
            ("글자 확대·축소", "⌘+  /  ⌘−"),
            ("글자 크기 초기화", "⌘0"),
        ],
    ),
    (
        "선택·복사",
        "화면에서 선택한 텍스트는 복사에 사용하며 원격 명령줄은 바뀌지 않습니다.",
        &[
            ("방향키로 범위 선택", "⇧방향키"),
            ("단어 단위로 선택", "⇧⌥←  /  ⇧⌥→"),
            ("줄 처음·끝까지 선택", "⇧⌘←  /  ⇧⌘→"),
            ("단어 선택·한 줄 선택", "두 번 클릭  /  세 번 클릭"),
            ("전체 선택·선택 영역 복사", "⌘A  /  ⌘C"),
            ("셸에 한 줄 붙여넣기", "⌘V"),
            ("현재 패널의 스크롤 기록 지우기", "⌘K"),
        ],
    ),
    (
        "탭·분할",
        "분할은 새 셸을 엽니다. 같은 단축키를 다시 누르면 두 탭을 유지하며 분할을 해제합니다.",
        &[
            ("새 서버 셸 열기", "⌘T"),
            ("탭·로그 닫기 또는 확대 화면에서 복귀", "⌘W"),
            ("번호로 셸 탭 이동", "⌘1~8"),
            (
                "다음·이전 탭 이동 또는 확대 중인 로그 전환",
                "⌃Tab  /  ⇧⌃Tab",
            ),
            ("같은 대상의 셸 좌우 분할", "⌘D"),
            ("같은 대상의 셸 상하 분할", "⇧⌘D"),
            ("셸 옆에서 로그 선택·접기·펼치기", "⇧⌘L"),
        ],
    ),
    (
        "검색·로그",
        "Aa는 대소문자 구분, .*는 정규식 검색입니다. 검색은 패널별로 적용되며 로그 이동 키는 검색창을 닫고 사용하세요.",
        &[
            ("셸 또는 로그 본문 검색", "⌘F"),
            ("두 로그에서 함께 찾기", "⇧⌘F"),
            ("로그 오류·경고 찾기와 전환", "⇧⌘E"),
            ("다음·이전 검색 결과", "Enter  /  ⇧Enter"),
            ("검색 닫기 또는 확대 화면에서 복귀", "Esc"),
            ("로그 크게 보기·원래 배치로 복귀", "⌘Enter"),
            ("로그 한 줄씩 이동", "↑  /  ↓"),
            ("로그 한 화면씩 이동", "Page Up  /  Page Down"),
            ("보관한 로그 처음으로 이동", "⌘↑  /  Home"),
            ("최신 로그로 이동", "⌘↓  /  End"),
        ],
    ),
];

pub(super) struct Guide {
    input: Entity<Input>,
    section: Option<usize>,
    anchor: gpui::ScrollAnchor,
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .replace("command", "⌘")
        .replace("cmd", "⌘")
        .replace("option", "⌥")
        .replace("alt", "⌥")
        .replace("shift", "⇧")
        .replace("control", "⌃")
        .replace("ctrl", "⌃")
        .replace('-', "−")
}

fn matches(query: &str, group: &str, title: &str, key: &str) -> bool {
    let line = format!("{group} {title} {key}").to_lowercase();
    // 조합 사이의 +는 구분자이고 마지막 + 자체는 글자 확대 키다.
    if query.trim_end().ends_with('+') && !key.contains('+') {
        return false;
    }
    query
        .split(|c: char| c.is_whitespace() || c == '+')
        .filter(|s| !s.is_empty())
        .all(|s| {
            if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() {
                key.split(|c: char| !c.is_ascii_alphabetic())
                    .any(|part| part.eq_ignore_ascii_case(s))
            } else {
                line.contains(s)
            }
        })
}

impl Dashboard {
    fn toggle_shortcuts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.shortcuts.take().is_some() {
            w.focus(&self.focus, cx);
        } else {
            let input = Input::new(
                cx,
                "동작 또는 키 검색  ·  예) 줄 삭제, cmd + backspace",
                "",
                false,
            );
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            w.focus(&input.read(cx).focus.clone(), cx);
            let anchor = gpui::ScrollAnchor::for_handle(self.settings_scroll.clone());
            self.shortcuts = Some(Guide {
                anchor: anchor.clone(),
                input,
                section: None,
            });
            // 첫 배치가 끝나야 실제 제목 위치와 펼쳐진 영역의 높이를 알 수 있다.
            w.on_next_frame(move |w, cx| anchor.scroll_to(w, cx));
        }
        cx.notify();
    }

    fn clear_shortcuts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &mut self.shortcuts {
            view.section = None;
            view.input.update(cx, |f, cx| f.set(String::new(), cx));
            w.focus(&view.input.read(cx).focus.clone(), cx);
            cx.notify();
        }
    }

    fn guide_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = &self.shortcuts else {
            return;
        };
        let field = view.input.read(cx);
        if !field.focus.is_focused(w) {
            return;
        }
        match e.keystroke.key.as_str() {
            "tab" => w.focus(&self.focus, cx),
            "escape" => {
                if !field.composing() && !e.is_held {
                    if field.text.is_empty() && view.section.is_none() {
                        self.toggle_shortcuts(w, cx);
                    } else {
                        self.clear_shortcuts(w, cx);
                    }
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    pub(super) fn terminal_shortcuts(&self, cx: &Context<Self>) -> Div {
        let open = self.shortcuts.is_some();
        let title = row()
            .id("keys-header")
            .anchor_scroll(self.shortcuts.as_ref().map(|guide| guide.anchor.clone()))
            .gap(px(12.))
            .child(bold("SSH 단축키", 13.))
            .child(
                label("편집, 선택, 화면 분할과 로그 탐색", 12., MUTED)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                button(
                    "keys-toggle",
                    if open { "접기" } else { "단축키 보기" },
                    open,
                )
                .on_click(cx.listener(|this, _, w, cx| this.toggle_shortcuts(w, cx))),
            );
        let mut area = col()
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(10.))
            .child(title);
        let Some(view) = &self.shortcuts else {
            return area;
        };
        // 검색 결과가 줄어도 검색창과 분류 버튼이 포인터 아래에서 움직이지 않게 한다.
        area = area.min_h(self.settings_scroll.bounds().size.height);
        let query = normalize(&view.input.read(cx).text);
        let mut tabs = row().gap(px(3.)).flex_wrap();
        for (i, t) in std::iter::once("전체")
            .chain(HELP.iter().map(|s| s.0))
            .enumerate()
        {
            let next = i.checked_sub(1);
            tabs = tabs.child(
                button(("keys-section", i), t, view.section == next).on_click(cx.listener(
                    move |this, _, w, cx| {
                        if let Some(view) = &mut this.shortcuts {
                            view.section = next;
                            w.focus(&view.input.read(cx).focus.clone(), cx);
                            cx.notify();
                        }
                    },
                )),
            );
        }
        let mut results = col().gap(px(8.));
        let mut count = 0;
        for (i, (group, note, rows)) in HELP.iter().enumerate() {
            if view.section.is_some_and(|n| n != i) {
                continue;
            }
            let hits: Vec<_> = rows
                .iter()
                .filter(|(title, key)| matches(&query, group, title, key))
                .collect();
            if hits.is_empty() {
                continue;
            }
            count += hits.len();
            results = results
                .child(bold(*group, 13.).mt(px(4.)))
                .child(label(*note, 12., MUTED));
            for (title, key) in hits {
                results = results.child(
                    row()
                        .gap(px(15.))
                        .min_h(px(25.))
                        .child(label(*title, 13., INK).flex_1().min_w_0())
                        .child(
                            label(*key, 12., CPU)
                                .font_weight(FontWeight::SEMIBOLD)
                                .rounded(px(5.))
                                .px(px(8.))
                                .py(px(4.))
                                .bg(rgb(BLUE_BG)),
                        ),
                );
            }
        }
        area = area
            .child(
                row()
                    .gap(px(8.))
                    .h(px(34.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .on_key_down(cx.listener(Self::guide_key))
                            .child(view.input.clone()),
                    )
                    .child(label(format!("{count}개"), 12., MUTED))
                    .child(
                        button("keys-reset", "초기화", false)
                            .on_click(cx.listener(|this, _, w, cx| this.clear_shortcuts(w, cx))),
                    ),
            )
            .child(tabs);
        if count == 0 {
            area.child(label(
                "조건에 맞는 단축키가 없습니다. 검색어 또는 분류를 바꿔 보세요.",
                12.,
                MUTED,
            ))
        } else {
            area.child(results)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: &str) -> Vec<&'static str> {
        let query = normalize(query);
        HELP.iter()
            .flat_map(|(group, _, rows)| {
                rows.iter().map(move |(title, key)| (*group, *title, *key))
            })
            .filter(|(group, title, key)| matches(&query, group, title, key))
            .map(|(_, _, key)| key)
            .collect()
    }

    #[test]
    fn modifiers_work_with_symbols_words_and_korean_terms() {
        let expected = vec!["⌘Backspace"];
        for q in [
            "cmd + backspace",
            "Command+Backspace",
            "⌘backspace",
            "삭제 줄",
        ] {
            assert_eq!(found(q), expected);
        }
        assert_eq!(found("alt backspace"), vec!["⌥Backspace"]);
        assert_eq!(found("Shift + 방향키"), vec!["⇧방향키"]);
        assert_eq!(found("분할 상하"), vec!["⇧⌘D"]);
        assert_eq!(found("control tab"), vec!["⌃Tab  /  ⇧⌃Tab"]);
    }

    #[test]
    fn single_letter_is_a_key_and_plus_or_minus_can_be_literal() {
        assert_eq!(found("cmd + a"), vec!["⌘A  /  ⌘C"]);
        for q in ["+", "⌘+", "cmd + +", "cmd -", "⌘−"] {
            assert_eq!(found(q), vec!["⌘+  /  ⌘−"]);
        }
        assert!(found("단어 재부팅").is_empty());
        assert_eq!(
            found("  ").len(),
            HELP.iter().map(|s| s.2.len()).sum::<usize>()
        );
    }
}
