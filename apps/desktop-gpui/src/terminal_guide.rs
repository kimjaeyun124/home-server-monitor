//! 설정의 화면별 단축키 안내. 검색어는 셸로 전송하거나 설정에 저장하지 않는다.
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
            ("Ubuntu 셸에서 Codex 명령어 제안 열기", "⌘I"),
            ("Ubuntu 셸에서 Codex 오류 설명 열기", "⇧⌘I"),
        ],
    ),
    (
        "검색·로그",
        "Aa는 대소문자 구분, .*는 정규식입니다. 로그 검색 중 ↻는 새 출력을 뜻합니다. 본문 이동은 검색을 닫은 뒤 사용하세요.",
        &[
            ("셸·로그 또는 터미널의 Docker 목록 검색", "⌘F"),
            ("로그 목록에서 선택 후 열기", "↑  /  ↓  /  Enter"),
            ("두 로그에서 함께 찾기", "⇧⌘F"),
            ("로그 오류·경고 찾기와 전환", "⇧⌘E"),
            ("다음·이전 검색 결과", "Enter  /  ⇧Enter"),
            ("다음·이전 결과로 반복 이동", "⌘G  /  ⇧⌘G"),
            ("로그 검색 중 최신 일치 항목 찾기", "⌥Enter"),
            ("검색 닫기 또는 확대 화면에서 복귀", "Esc"),
            ("로그 크게 보기·원래 배치로 복귀", "⌘Enter"),
            ("로그 한 줄씩 이동", "↑  /  ↓"),
            ("로그 한 화면씩 이동", "Page Up  /  Page Down"),
            ("보관한 로그 처음으로 이동", "⌘↑  /  Home"),
            ("최신 로그로 이동", "⌘↓  /  End"),
        ],
    ),
];

const DASHBOARD_HELP: &[Section] = &[
    (
        "대시보드",
        "SSH 작업 영역에서는 ⌘1과 ⌘2가 셸 탭을 선택합니다.",
        &[
            ("설정 열기", "⌘,"),
            ("대시보드 열기", "⌘1"),
            ("메뉴 막대 패널 열기·닫기", "⌘2"),
        ],
    ),
    (
        "Proxmox",
        "개요, 서버, 저장 공간, Docker, 직접 배포에서 찾습니다. 서버 연결을 확인하고 편집이나 작업 확인을 먼저 마치세요.",
        &[
            ("VM·LXC 게스트 빠른 찾기 열기·닫기", "⌘J"),
            (
                "빠른 찾기에서 게스트 선택 후 개요 열기",
                "↑  /  ↓  /  Enter",
            ),
            ("빠른 찾기를 닫고 원래 화면으로 복귀", "Esc"),
            ("서버 목록에서 게스트 검색", "⌘F"),
        ],
    ),
    (
        "Docker",
        "게스트 Docker 검색창에서 사용합니다. Enter는 그룹과 상세만 엽니다.",
        &[
            ("게스트 Docker 컨테이너·프로젝트 검색", "⌘F"),
            ("그룹이나 컨테이너를 고르고 상세 보기", "↑  /  ↓  /  Enter"),
        ],
    ),
    (
        "파일",
        "저장 공간에서 연 폴더 안의 이름을 검색합니다.",
        &[
            ("저장 공간에서 파일·폴더 이름 검색", "⌘F"),
            ("파일 검색어 지우기, 다시 눌러 정렬·필터 초기화", "Esc"),
        ],
    ),
    (
        "직접 배포",
        "검색창에서 항목을 선택하세요. 양식의 변수 찾기는 환경 변수 행이 있을 때 열립니다.",
        &[
            ("프로젝트 목록·배포 이력 검색", "⌘F"),
            (
                "목록이나 이력에서 프로젝트 선택 후 열기",
                "↑  /  ↓  /  Enter",
            ),
            ("이력에서 선택한 실행의 로그 열기", "⌘Enter"),
            ("양식의 다음·이전 입력 칸 이동", "Tab  /  ⇧Tab"),
            ("양식의 다음·이전 입력 오류 이동", "⌘G  /  ⇧⌘G"),
            ("환경 변수 찾기 또는 조회한 브랜치 검색", "⌘F"),
            ("변수 칸으로 이동 또는 브랜치 선택", "↑  /  ↓  /  Enter"),
        ],
    ),
    (
        "배포 로그",
        "직접 배포의 실행 기록에 적용됩니다. 반복 진단에서는 선택한 문구의 발생 위치만 순환합니다.",
        &[
            ("빌드 로그 검색", "⌘F"),
            ("반복 진단 문구 선택", "↑  /  ↓"),
            ("반복 진단에서 처음·마지막 위치 열기", "Enter  /  ⇧Enter"),
            ("원문에서 다음·이전 결과 이동", "Enter  /  ⇧Enter"),
            ("원문에서 결과 목록으로 복귀", "Esc"),
        ],
    ),
    (
        "Cloudflare",
        "DNS 검색은 현재 받은 페이지에서 동작합니다. 레코드 값과 Access 정책의 이메일은 검색에서 제외됩니다.",
        &[
            ("DNS 도메인·레코드 검색", "⌘F"),
            ("DNS 도메인이나 레코드를 고르고 열기", "↑  /  ↓  /  Enter"),
            ("터널·서비스 또는 Access 앱 검색", "⌘F"),
            ("검색 조건 지우기, 다시 눌러 검색 닫기", "Esc"),
        ],
    ),
];

fn sections() -> impl Iterator<Item = &'static Section> {
    HELP.iter().chain(DASHBOARD_HELP)
}

pub(super) struct Guide {
    input: Entity<Input>,
    section: Option<usize>,
    anchor: gpui::ScrollAnchor,
}

fn normalize(text: &str) -> String {
    let text = text
        .trim()
        .to_lowercase()
        .replace("도커", "docker")
        .replace("프록스목스", "proxmox")
        .replace("클라우드플레어", "cloudflare")
        .replace("커맨드", "⌘")
        .replace("옵션", "⌥")
        .replace("시프트", "⇧")
        .replace("컨트롤", "⌃")
        .replace("백스페이스", "backspace")
        .replace("엔터", "enter")
        .replace("리턴", "enter")
        .replace("return", "enter")
        .replace("command", "⌘")
        .replace("cmd", "⌘")
        .replace("option", "⌥")
        .replace("alt", "⌥")
        .replace("shift", "⇧")
        .replace("control", "⌃")
        .replace("ctrl", "⌃");
    // cmd-shift-d의 구분자와 cmd -의 축소 키를 구별한다.
    if let Some(base) = text.strip_suffix('-') {
        format!("{} −", base.replace('-', " "))
    } else {
        text.replace('-', " ")
    }
}

fn matches(query: &str, group: &str, title: &str, key: &str) -> bool {
    let scope = if HELP.iter().any(|s| s.0 == group) {
        "ssh 터미널"
    } else {
        ""
    };
    let line = format!("{scope} {group} {title}").to_lowercase();
    let modifiers = ['⌘', '⌥', '⇧', '⌃'];
    let words: Vec<_> = query
        .split(|c: char| c.is_whitespace() || c == '+' || modifiers.contains(&c))
        .filter(|s| !s.is_empty())
        .collect();
    // 보조 키만 찾을 때는 모든 조합을 보여 준다. 키까지 지정하면 ⌘D와 ⇧⌘D를 구분한다.
    let plus = query.trim_end().ends_with('+');
    let exact = query.contains(modifiers)
        && (plus
            || words
                .iter()
                .any(|w| w.is_ascii() || matches!(*w, "−" | "←" | "→" | "↑" | "↓" | "방향키")));
    // ⌘↑ / Home처럼 한 줄에 나란히 적은 조합에서 서로 다른 키를 섞지 않는다.
    key.split('/').map(str::trim).any(|chord| {
        if (plus && !chord.contains('+'))
            || modifiers.iter().any(|&m| {
                if query.contains(m) {
                    !chord.contains(m)
                } else {
                    exact && chord.contains(m)
                }
            })
        {
            return false;
        }
        let chord = chord.to_lowercase();
        words.iter().all(|&s| {
            if matches!(s.as_bytes(), [b'1'..=b'8']) && chord == "⌘1~8" {
                true
            } else if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() {
                chord
                    .split(|c: char| !c.is_ascii_alphabetic())
                    .any(|part| part == s)
            } else {
                line.contains(s) || chord.contains(s)
            }
        })
    })
}

impl Dashboard {
    fn toggle_shortcuts(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.shortcuts.take().is_some() {
            w.focus(&self.focus, cx);
        } else {
            let input = Input::new(
                cx,
                "동작 또는 키 검색  ·  예) 배포 오류, cmd + j",
                "",
                false,
            );
            // 목록을 내려 본 뒤 검색 결과가 한 줄로 줄어도 검색창이 화면 밖에 남지 않게 한다.
            cx.observe_in(&input, w, |this, input, w, cx| {
                if let Some(view) = &this.shortcuts
                    && view.input == input
                    && input.read(cx).focus.is_focused(w)
                {
                    view.anchor.scroll_to(w, cx);
                }
                cx.notify();
            })
            .detach();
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
            .child(bold("단축키", 15.))
            .child(
                label("터미널, 서버, 배포와 DNS", 12., MUTED)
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
        let mut area = card().gap(px(8.)).p(px(16.)).child(title);
        let Some(view) = &self.shortcuts else {
            return area;
        };
        // 검색 결과가 줄어도 검색창과 분류 버튼이 포인터 아래에서 움직이지 않게 한다.
        area = area.min_h(self.settings_scroll.bounds().size.height);
        let query = normalize(&view.input.read(cx).text);
        let mut tabs = row().gap(px(3.)).flex_wrap();
        for (i, t) in std::iter::once("전체")
            .chain(sections().map(|s| s.0))
            .enumerate()
        {
            let next = i.checked_sub(1);
            tabs = tabs.child(
                button(("keys-section", i), t, view.section == next)
                    .px(px(8.))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        if let Some(view) = &mut this.shortcuts {
                            view.section = next;
                            w.focus(&view.input.read(cx).focus.clone(), cx);
                            cx.notify();
                        }
                    })),
            );
        }
        let mut results = col().gap(px(8.));
        let mut count = 0;
        for (i, (group, note, rows)) in sections().enumerate() {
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
            let heading = if i < HELP.len() {
                format!("SSH · {group}")
            } else {
                group.to_string()
            };
            results = results
                .child(bold(heading, 13.).mt(px(4.)))
                .child(label(*note, 12., MUTED));
            for (title, key) in hits {
                results = results.child(
                    row()
                        .gap(px(15.))
                        .min_h(px(25.))
                        .child(label(*title, 13., INK).flex_1().min_w_0())
                        .child(
                            label(*key, 12., CPU)
                                .flex_shrink_0()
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
    fn lookup_distinguishes_modifier_sets_and_alternatives_on_the_same_row() {
        assert_eq!(found("⌘D"), vec!["⌘D"]);
        assert_eq!(found("cmd f"), vec!["⌘F"]);
        for query in [
            "⌘⇧F",
            "cmd-shift-f",
            "Shift + Command + F",
            "커맨드 시프트 F",
        ] {
            assert_eq!(found(query), vec!["⇧⌘F"], "{query}");
        }
        assert!(found("cmd + home").is_empty());
        assert!(found("shift enter cmd").is_empty());
        assert!(found("cmd+c+a").is_empty());
        assert_eq!(found("ctrl+shift+tab"), vec!["⌃Tab  /  ⇧⌃Tab"]);
        assert!(found("분할 cmd").contains(&"⇧⌘D"));
    }

    #[test]
    fn korean_key_names_and_numbered_tabs_find_the_actual_action() {
        for q in [
            "옵션 엔터",
            "option+return",
            "alt-enter",
            "⌥Enter",
            "로그 최신 일치",
        ] {
            assert_eq!(found(q), vec!["⌥Enter"], "{q}");
        }
        assert_eq!(found("커맨드+백스페이스"), vec!["⌘Backspace"]);
        assert_eq!(found("컨트롤 tab"), vec!["⌃Tab  /  ⇧⌃Tab"]);
        assert_eq!(found("로그 목록 열기"), vec!["↑  /  ↓  /  Enter"]);
        for i in 1..=8 {
            assert_eq!(found(&format!("⌘{i}")), vec!["⌘1~8"]);
        }
        assert_eq!(found("cmd 0"), vec!["⌘0"]);
        assert!(found("cmd 9").is_empty());
        assert!(found("⌥3").is_empty());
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

    fn groups(query: &str) -> Vec<&'static str> {
        let query = normalize(query);
        sections()
            .filter(|(group, _, rows)| {
                rows.iter()
                    .any(|(title, key)| matches(&query, group, title, key))
            })
            .map(|s| s.0)
            .collect()
    }

    #[test]
    fn shared_keys_keep_their_screen_context_and_respect_modifiers() {
        assert_eq!(groups("cmd + enter"), ["검색·로그", "직접 배포"]);
        assert_eq!(groups("커맨드 2"), ["탭·분할", "대시보드"]);
        assert_eq!(groups("터미널 cmd 2"), ["탭·분할"]);
        assert_eq!(groups("cmd j"), ["Proxmox"]);
        assert!(groups("cmd shift j").is_empty());
        assert!(groups("cmd shift enter").is_empty());
        assert_eq!(groups("배포 cmd shift g"), ["직접 배포"]);
        assert_eq!(groups("반복 진단 시프트 엔터"), ["배포 로그"]);
    }

    #[test]
    fn search_finds_korean_and_english_action_names_in_the_correct_sections() {
        assert_eq!(groups("프록스목스 게스트 엔터"), ["Proxmox"]);
        assert_eq!(groups("도커 그룹"), ["Docker"]);
        assert_eq!(groups("파일 cmd f"), ["파일"]);
        assert_eq!(groups("배포 오류"), ["직접 배포"]);
        assert_eq!(groups("클라우드플레어 dns enter"), ["Cloudflare"]);
        assert_eq!(groups("SSH 도커"), ["검색·로그"]);
        assert_eq!(groups("ubuntu codex cmd i"), ["탭·분할"]);
        assert!(groups("파일 cmd j").is_empty());
    }
}
