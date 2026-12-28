//! 클립보드의 값은 검토 화면에 렌더링하지 않고 확인된 신규 행의 마스킹 입력칸으로만 옮긴다.
use super::*;
use std::collections::BTreeSet;

// 한 번에 생성하는 입력칸 수와 길이를 제한한다. 기존 양식의 행 수와 무관하다.
const MAX_ROWS: usize = 100;
const MAX_BYTES: usize = 128 * 1024;

struct Row {
    number: usize,
    name: String,
    // 이미 작성한 이름은 복사한 값을 보관할 필요가 없다. 새 변수의 빈 값은 Some("")이다.
    value: Option<String>,
}

impl Row {
    fn caption(&self) -> (&'static str, u32) {
        match self.value.as_deref() {
            None => ("기존 유지", MUTED),
            Some("") => ("빈 값 추가", ORANGE),
            Some(v) if v.trim() != v => ("공백 포함", ORANGE),
            Some(v) if v.starts_with(['"', '\'']) => ("따옴표 포함", ORANGE),
            Some(_) => ("추가", CPU),
        }
    }
}

fn parse(raw: &str, existing: &BTreeSet<&str>) -> Result<Vec<Row>, String> {
    if raw.len() > MAX_BYTES {
        return Err("한 번에 128 KiB까지 붙여넣을 수 있습니다.".into());
    }
    let mut rows = Vec::new();
    let mut seen = BTreeSet::new();
    for (index, line) in raw.trim_start_matches('\u{feff}').lines().enumerate() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if rows.len() >= MAX_ROWS {
            return Err(format!("변수를 {MAX_ROWS}개 이하로 나눠 붙여넣으세요."));
        }
        let number = index + 1;
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!("{number}행에 = 기호가 없습니다."));
        };
        let key = key.trim();
        if let Some(issue) = validation::variable(key, &mut seen) {
            return Err(format!("{number}행  ·  {issue}"));
        }
        // Input::set은 직접 키보드로 입력할 때의 비밀값 길이와 문자 검사를 거치지 않는다.
        if !value.is_ascii() || value.len() > 768 {
            return Err(format!(
                "{number}행의 값은 비밀값 입력칸과 같이 ASCII 문자로 768자까지 입력하세요."
            ));
        }
        if value.chars().any(char::is_control) {
            return Err(format!(
                "{number}행의 값에서 탭이나 제어 문자를 지워 주세요."
            ));
        }
        rows.push(Row {
            number,
            name: key.into(),
            value: (!existing.contains(key)).then(|| value.to_owned()),
        });
    }
    if rows.is_empty() {
        return Err("복사한 텍스트에서 환경 변수를 찾지 못했습니다.".into());
    }
    Ok(rows)
}

pub(super) struct Preview {
    rows: Result<Vec<Row>, String>,
    previous: gpui::Point<gpui::Pixels>,
    focus: Option<FocusHandle>,
}

impl Editor {
    pub(in crate::dashboard::live_projects) fn previewing_variables(&self) -> bool {
        self.paste.is_some()
    }
}

impl Dashboard {
    pub(super) fn preview_variables(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.projects;
        let Some(edit) = &mut state.edit else { return };
        if edit.paste.is_some()
            || edit.discard.is_some()
            || edit.finder.is_some()
            || edit.branch_picker(cx).is_some()
        {
            return;
        }
        let raw = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        let existing = edit
            .variables
            .iter()
            .map(|v| v.key.read(cx).text.trim())
            .collect();
        edit.paste = Some(Preview {
            rows: parse(&raw, &existing),
            previous: state.scroll.offset(),
            focus: w.focused(cx),
        });
        state.scroll.set_offset(Default::default());
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(in crate::dashboard::live_projects) fn finish_paste(
        &mut self,
        apply: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.projects;
        let Some(edit) = &mut state.edit else { return };
        let Some(preview) = edit.paste.take() else {
            return;
        };
        let first = edit.variables.len();
        if apply && let Ok(rows) = preview.rows {
            for row in rows {
                let Some(value) = row.value else { continue };
                let v = Variable::new("", cx);
                v.key.update(cx, |i, c| i.set(row.name, c));
                v.value.update(cx, |i, c| i.set(value, c));
                edit.variables.push(v);
            }
        }
        if let Some(row) = edit.variables.get(first) {
            edit.reveal_focus.set(true);
            w.focus(&row.key.read(cx).focus.clone(), cx);
        } else {
            state.scroll.set_offset(preview.previous);
            if let Some(focus) = preview.focus {
                w.focus(&focus, cx);
            }
        }
        cx.notify();
    }
}

impl Preview {
    pub(super) fn view(&self, cx: &Context<Dashboard>) -> Div {
        let count = self
            .rows
            .as_ref()
            .map_or(0, |rows| rows.iter().filter(|r| r.value.is_some()).count());
        let cancel = control("paste-cancel", "취소  Esc", false)
            .ml_auto()
            .on_click(cx.listener(|this, e: &ClickEvent, w, cx| {
                if e.click_count() == 1 {
                    this.finish_paste(false, w, cx);
                }
            }));
        let header = row()
            .gap(px(6.))
            .flex_wrap()
            .child(bold("환경 변수 붙여넣기", 16.))
            .child(cancel)
            .when(count > 0, |r| {
                r.child(
                    control("paste-confirm", "양식에 추가", true).on_click(cx.listener(
                        |this, e: &ClickEvent, w, cx| {
                            if e.click_count() == 1 {
                                this.finish_paste(true, w, cx);
                            }
                        },
                    )),
                )
            });
        let mut view = card().p(px(18.)).gap(px(10.)).child(header)
            .child(label(
                "한 줄에 NAME=value 하나씩 입력합니다. 빈 줄과 #으로 시작하는 주석은 건너뜁니다.",
                12., MUTED,
            ))
            .child(label(
                "첫 = 뒤의 공백, 따옴표, #, $는 그대로 들어갑니다. 양식에 추가해도 바로 배포되지는 않습니다.",
                12., MUTED,
            ));
        let rows = match &self.rows {
            Ok(rows) => rows,
            Err(error) => {
                return view.child(label(error.clone(), 13., ORANGE)).child(label(
                    "추가된 변수가 없습니다. 취소한 뒤 내용을 수정해 다시 붙여넣으세요.",
                    13.,
                    INK,
                ));
            }
        };
        let kept = rows.len() - count;
        view = view.child(
            row()
                .gap(px(12.))
                .child(bold(format!("새 변수 {count}개"), 14.))
                .child(label(format!("기존 입력 유지 {kept}개"), 13., MUTED)),
        );
        if count == 0 {
            view = view.child(label("모두 양식에 있는 이름입니다. 값을 변경하려면 취소한 뒤 기존 행에서 직접 입력하세요.",13.,INK));
        }
        let entries = col()
            .gap(px(10.))
            .flex_shrink_0()
            .children(rows.iter().map(Row::view));
        view.child(
            div()
                .id("paste-variable-preview")
                .max_h(px(300.))
                .overflow_y_scroll()
                .child(entries),
        )
    }
}

impl Row {
    fn view(&self) -> Div {
        let (caption, color) = self.caption();
        row()
            .gap(px(9.))
            .pt(px(7.))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                label(format!("{}행", self.number), 12., MUTED)
                    .w(px(49.))
                    .flex_shrink_0(),
            )
            .child(label(self.name.clone(), 13., INK).flex_1().min_w_0())
            .child(label(caption, 12., color).flex_shrink_0())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_bom_crlf_comments_and_keeps_everything_after_the_first_equals_sign() {
        let raw = "\u{feff} # 예시\r\n\r\n APP = one = $T#ok  \r\nQ='a\"b'\r\nX=\r\n";
        let rows = parse(raw, &BTreeSet::new()).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].number, rows[0].name.as_str()), (3, "APP"));
        assert_eq!(rows[0].value.as_deref(), Some(" one = $T#ok  "));
        assert_eq!(rows[1].value.as_deref(), Some("'a\"b'"));
        assert_eq!(rows[2].value.as_deref(), Some(""));
    }

    #[test]
    fn never_keeps_values_for_existing_keys_or_merges_different_case() {
        let rows = parse(
            "TOKEN=unused\nToken=added\nKEY=\nNEW=",
            &BTreeSet::from(["TOKEN", "KEY"]),
        )
        .unwrap();
        assert!(rows[0].value.is_none());
        assert_eq!(rows[1].value.as_deref(), Some("added"));
        assert!(rows[2].value.is_none());
        assert_eq!(rows[3].value.as_deref(), Some(""));
    }

    #[test]
    fn one_bad_row_rejects_the_whole_batch_and_errors_never_echo_input() {
        for line in [
            "A=hidden",
            "1TEST=hidden",
            "hidden",
            "DOCKER_HOST=hidden",
            "COMPOSE_FILE=hidden",
            "BUILDKIT_HOST=hidden",
            "KEY=hidden\t",
            "KEY=hidden\0",
            "KEY=hidden\rvalue",
            "KEY=hidden가",
        ] {
            let error = parse(&format!("# comment\nA=valid\n{line}"), &BTreeSet::new())
                .err()
                .unwrap();
            assert!(error.starts_with("3행"));
            assert!(!error.contains("hidden") && !error.contains("valid"));
        }
        assert!(parse(" # 주석\n\n", &BTreeSet::new()).is_err());
    }

    #[test]
    fn paste_bounds_are_inclusive_and_do_not_truncate() {
        let check = |s: &str| parse(s, &BTreeSet::new()).is_ok();
        let rows = (0..MAX_ROWS)
            .map(|n| format!("K{n}=x\n"))
            .collect::<String>();
        assert!(check(&rows));
        assert!(!check(&format!("{rows}ONE_MORE=y")));
        assert!(check(&format!("X={}", "A".repeat(768))));
        assert!(!check(&format!("X={}", "A".repeat(769))));
        let full = format!("X=y\n#{}", "a".repeat(MAX_BYTES - 5));
        assert!(check(&full));
        assert!(!check(&format!("{full}x")));
    }
}
