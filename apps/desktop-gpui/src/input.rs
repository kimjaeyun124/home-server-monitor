//! 한 줄 입력. GPUI와 AppKit 사이의 선택 범위는 UTF-16 단위다.
use gpui::{
    App, Bounds, ClipboardItem, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, ShapedLine,
    TextAlign, TextRun, UTF16Selection, Window, canvas, div, fill, point, prelude::*, px, rgb,
    size,
};
use std::{cell::RefCell, ops::Range};

pub struct Input {
    pub focus: FocusHandle,
    pub text: String,
    hint: &'static str,
    terminal: bool,
    secret: bool,
    strict_ascii: bool,
    rejection: Option<&'static str>,
    selection: Range<usize>,
    reversed: bool,
    dragging: bool,
    marked: Option<Range<usize>>,
    layout: RefCell<Option<(Pixels, ShapedLine)>>,
}

const MAX_INPUT_BYTES: usize = 768;

fn strict_input_issue(kept: usize, text: &str) -> Option<&'static str> {
    if !text.is_ascii() {
        Some("입력하지 않았습니다. 영문·숫자·공백·ASCII 기호만 사용할 수 있습니다.")
    } else if kept.saturating_add(text.len()) > MAX_INPUT_BYTES {
        Some("입력하지 않았습니다. 값은 최대 768자입니다.")
    } else if text.bytes().any(|b| b.is_ascii_control()) {
        Some("입력하지 않았습니다. 탭·줄바꿈·제어 문자를 제거하세요.")
    } else {
        None
    }
}

impl Input {
    pub fn new(cx: &mut App, hint: &'static str, text: &str, terminal: bool) -> Entity<Self> {
        let end = text.len();
        cx.new(|cx| Self {
            focus: cx.focus_handle(),
            text: text.into(),
            hint,
            terminal,
            secret: false,
            strict_ascii: false,
            rejection: None,
            selection: end..end,
            reversed: false,
            dragging: false,
            marked: None,
            layout: RefCell::new(None),
        })
    }
    pub fn secret(cx: &mut App, hint: &'static str) -> Entity<Self> {
        let field = Self::new(cx, hint, "", false);
        field.update(cx, |f, _| f.secret = true);
        field
    }
    pub fn strict_secret(cx: &mut App, hint: &'static str) -> Entity<Self> {
        let field = Self::secret(cx, hint);
        field.update(cx, |f, _| f.strict_ascii = true);
        field
    }
    pub fn rejection(&self) -> Option<&'static str> {
        self.rejection
    }
    pub fn keep_text(&mut self, cx: &mut Context<Self>) {
        self.rejection = None;
        cx.notify();
    }
    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
        self.rejection = None;
        self.dragging = false;
        self.selection = text.len()..text.len();
        self.reversed = false;
        self.marked = None;
        self.text = text;
        cx.notify();
    }
    pub fn composing(&self) -> bool {
        self.marked.is_some()
    }
    fn byte(&self, index: usize) -> usize {
        let mut n = 0;
        for (i, ch) in self.text.char_indices() {
            n += ch.len_utf16();
            if n > index {
                return i;
            }
        }
        self.text.len()
    }
    fn bytes(&self, r: Range<usize>) -> Range<usize> {
        self.byte(r.start)..self.byte(r.end.max(r.start))
    }
    fn utf(&self, r: &Range<usize>) -> Range<usize> {
        self.text[..r.start].encode_utf16().count()..self.text[..r.end].encode_utf16().count()
    }
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        mark: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let r = range
            .map(|r| self.bytes(r))
            .or_else(|| self.marked.clone())
            .unwrap_or(self.selection.clone());
        // 가려진 값은 일부 문자만 빠져도 사용자가 변경을 알아차리기 어렵다.
        if self.strict_ascii {
            if let Some(issue) = strict_input_issue(self.text.len() - r.len(), text) {
                self.rejection = Some(issue);
                cx.notify();
                w.refresh();
                return;
            }
            if (!r.is_empty() || !text.is_empty()) && self.rejection.take().is_some() {
                w.refresh();
            }
        }
        if self.secret && !text.is_ascii() {
            return;
        }
        let clean: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_INPUT_BYTES + 1)
            .collect();
        if self.text.len() - r.len() + clean.len() > MAX_INPUT_BYTES {
            return;
        }
        let end = r.start + clean.len();
        self.marked = (mark && !clean.is_empty()).then_some(r.start..end);
        self.text.replace_range(r, &clean);
        self.selection = end..end;
        self.reversed = false;
        self.dragging = false;
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn delete_selection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // 검색어 경계에서 지울 문자가 없으면 목록에 변경을 알리지 않는다.
        if self.secret || self.terminal || !self.selection.is_empty() {
            self.replace(None, "", false, w, cx);
        }
    }
    fn selection_changed(&self, w: &mut Window, cx: &mut Context<Self>) {
        w.notify_text_selection_changed(&self.focus);
        if self.secret || self.terminal {
            cx.notify();
        } else {
            // 검색어를 관찰하는 목록은 텍스트가 바뀌면 첫 페이지로 돌아간다.
            // 커서와 선택만 바뀐 경우에는 목록을 유지하고 표시만 갱신한다.
            w.refresh();
        }
    }

    fn edit_line(&mut self, k: &gpui::Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = k.modifiers;
        let key = k.key.as_str();
        if m.control
            || !(matches!(
                key,
                "left" | "right" | "home" | "end" | "backspace" | "delete"
            ) || (m.shift && matches!(key, "up" | "down")))
        {
            return false;
        }
        let s = self.selection.clone();
        let head = if self.reversed { s.start } else { s.end };
        let left = matches!(key, "left" | "home" | "up" | "backspace");
        let dest = if m.platform || matches!(key, "up" | "down" | "home" | "end") {
            if left { 0 } else { self.text.len() }
        } else if m.alt {
            if left {
                self.text[..head]
                    .trim_end()
                    .trim_end_matches(|c: char| !c.is_whitespace())
                    .len()
            } else {
                self.text.len()
                    - self.text[head..]
                        .trim_start()
                        .trim_start_matches(|c: char| !c.is_whitespace())
                        .len()
            }
        } else if left {
            self.text[..head]
                .char_indices()
                .next_back()
                .map_or(0, |(i, _)| i)
        } else {
            head + self.text[head..].chars().next().map_or(0, char::len_utf8)
        };
        if matches!(key, "backspace" | "delete") {
            if s.is_empty() {
                self.selection = dest.min(head)..dest.max(head);
            }
            self.delete_selection(w, cx);
        } else if m.shift {
            (self.selection, self.reversed) = extend_selection(&s, self.reversed, dest);
        } else {
            let pos = if !s.is_empty() && !m.alt && !m.platform && matches!(key, "left" | "right") {
                if left { s.start } else { s.end }
            } else {
                dest
            };
            self.selection = pos..pos;
            self.reversed = false;
        }
        true
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.marked.is_some() {
            return;
        }
        // 가려진 환경 변수는 공백 위치를 드러내는 단어 이동을 사용하지 않는다.
        let variable_navigation = self.strict_ascii
            && !e.keystroke.modifiers.alt
            && matches!(
                e.keystroke.key.as_str(),
                "left" | "right" | "up" | "down" | "home" | "end"
            );
        if (!self.secret || variable_navigation) && self.edit_line(&e.keystroke, w, cx) {
            self.selection_changed(w, cx);
            cx.stop_propagation();
            return;
        }
        let key = e.keystroke.key.as_str();
        let s = self.selection.clone();
        let prev = self.text[..s.start]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let next = s.end + self.text[s.end..].chars().next().map_or(0, char::len_utf8);
        match (e.keystroke.modifiers.platform, key) {
            (true, "a") => {
                self.reversed = false;
                self.selection = 0..self.text.len();
            }
            (true, "v") => {
                if let Some(item) = cx.read_from_clipboard() {
                    self.paste(item, w, cx);
                }
            }
            (true, "c" | "x") if !self.secret && !s.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(self.text[s].into()));
                if key == "x" {
                    self.replace(None, "", false, w, cx);
                }
            }
            (_, "backspace" | "delete") => {
                if s.is_empty() {
                    self.selection = if key == "backspace" {
                        prev..s.end
                    } else {
                        s.start..next
                    };
                }
                self.delete_selection(w, cx);
            }
            (_, "left" | "right" | "home" | "end") => {
                let i = match key {
                    "home" => 0,
                    "end" => self.text.len(),
                    "left" if e.keystroke.modifiers.platform => 0,
                    "right" if e.keystroke.modifiers.platform => self.text.len(),
                    "left" => {
                        if s.is_empty() {
                            prev
                        } else {
                            s.start
                        }
                    }
                    _ => {
                        if s.is_empty() {
                            next
                        } else {
                            s.end
                        }
                    }
                };
                self.selection = i..i;
            }
            _ => return,
        }
        self.selection_changed(w, cx);
        cx.stop_propagation();
    }
}

// Option+방향키처럼 공백으로 단어를 나누고, 공백을 누르면 연속된 공백만 선택한다.
fn word_range_at(text: &str, index: usize) -> Range<usize> {
    let index = text.floor_char_boundary(index);
    let Some(ch) = text[index..].chars().next() else {
        return index..index;
    };
    let same_group = |c: char| c.is_whitespace() == ch.is_whitespace();
    let start = text[..index].trim_end_matches(same_group).len();
    let end = text.len() - text[index..].trim_start_matches(same_group).len();
    start..end
}

// 선택 방향이 뒤집혀도 Shift 키와 마우스가 같은 시작점을 사용한다.
fn extend_selection(current: &Range<usize>, reversed: bool, head: usize) -> (Range<usize>, bool) {
    let anchor = if reversed { current.end } else { current.start };
    (anchor.min(head)..anchor.max(head), head < anchor)
}

// 역방향으로 선택할 때도 폭이 충분하면 선택한 끝 글자까지 함께 보여 준다.
fn selection_scroll(start: Pixels, end: Pixels, reversed: bool, width: Pixels) -> Pixels {
    let offset = (end - (width - px(4.)).max(px(0.))).max(px(0.));
    if reversed { offset.min(start) } else { offset }
}

impl EntityInputHandler for Input {
    fn text_for_range(
        &mut self,
        r: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.bytes(r);
        *actual = Some(self.utf(&range));
        if self.secret {
            Some("*".repeat(range.len()))
        } else {
            Some(self.text[range].into())
        }
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.utf(&self.selection),
            reversed: self.reversed,
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, _: &mut Window, cx: &mut Context<Self>) {
        self.selection = self.bytes(r);
        self.reversed = false;
        cx.notify();
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.utf(r))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(r, text, false, w, cx)
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace(r, text, true, w, cx)
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.borrow();
        let (x, line) = layout.as_ref()?;
        Some(Bounds::new(
            point(*x + line.x_for_index(self.byte(r.start)), bounds.top()),
            size(px(1.), bounds.size.height),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let layout = self.layout.borrow();
        let (x, line) = layout.as_ref()?;
        let i = line.closest_index_for_x(p.x - *x).min(self.text.len());
        self.text.get(..i).map(|s| s.encode_utf16().count())
    }
}

impl Render for Input {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let entity = cx.entity();
        let focused = self.focus.is_focused(w);
        div()
            .w_full()
            .h(px(if self.terminal { 24. } else { 32. }))
            .min_w_0()
            .flex_shrink_0()
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor_text()
            .when(!self.terminal, |d| {
                d.px(px(9.))
                    .bg(rgb(0xffffff))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(rgb(if focused { 0x3267e5 } else { 0xd9dfe9 }))
            })
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                    w.focus(&this.focus, cx);
                    this.dragging = false;
                    let editable = !this.secret && !this.terminal;
                    if editable && this.marked.is_some() {
                        return;
                    }
                    if editable && e.click_count == 2 {
                        let layout = this.layout.borrow();
                        let Some((origin, line)) = layout.as_ref() else {
                            return;
                        };
                        let x = e.position.x - *origin;
                        this.selection = if x < px(0.) {
                            0..0
                        } else {
                            // 글자 오른쪽을 눌러도 다음 글자로 넘어가지 않도록 한다.
                            let index = line.index_for_x(x).unwrap_or(this.text.len());
                            word_range_at(&this.text, index)
                        };
                        this.reversed = false;
                    } else if e.click_count > 1 {
                        this.selection = 0..this.text.len();
                        this.reversed = false;
                    } else if let Some(i) = this.character_index_for_point(e.position, w, cx) {
                        let b = this.byte(i);
                        this.dragging = editable || (this.strict_ascii && this.marked.is_none());
                        if this.dragging && e.modifiers.shift {
                            (this.selection, this.reversed) =
                                extend_selection(&this.selection, this.reversed, b);
                        } else {
                            this.selection = b..b;
                            this.reversed = false;
                        }
                    }
                    this.selection_changed(w, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if !this.dragging {
                    return;
                }
                if e.pressed_button != Some(MouseButton::Left)
                    || !this.focus.is_focused(w)
                    || this.marked.is_some()
                {
                    this.dragging = false;
                    return;
                }
                if let Some(i) = this.character_index_for_point(e.position, w, cx) {
                    let (selection, reversed) =
                        extend_selection(&this.selection, this.reversed, this.byte(i));
                    if this.selection != selection || this.reversed != reversed {
                        this.selection = selection;
                        this.reversed = reversed;
                        this.selection_changed(w, cx);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = false),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, cx| {
                        let field = entity.read(cx);
                        w.handle_input(
                            &field.focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        let field = entity.read(cx);
                        let empty = field.text.is_empty();
                        let masked;
                        let text = if empty {
                            field.hint
                        } else if field.secret {
                            masked = "*".repeat(field.text.len());
                            &masked
                        } else {
                            &field.text
                        };
                        let color = if empty {
                            0x8491a5
                        } else if field.terminal {
                            crate::terminal_theme::colors(w, cx).text
                        } else {
                            0x192338
                        };
                        let run = TextRun {
                            len: text.len(),
                            font: if field.terminal {
                                gpui::font("Menlo")
                            } else {
                                w.text_style().font()
                            },
                            color: rgb(color).into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let line = w.text_system().shape_line(
                            text.into(),
                            px(if field.terminal { 15. } else { 13. }),
                            &[run],
                            None,
                        );
                        let cursor = line.x_for_index(field.selection.end);
                        let start = line.x_for_index(field.selection.start);
                        let caret = px(1.5);
                        let offset = if field.terminal || (field.secret && !field.strict_ascii) {
                            let head = if field.reversed { start } else { cursor };
                            (head - bounds.size.width + px(4.)).max(px(0.))
                        } else {
                            selection_scroll(start, cursor, field.reversed, bounds.size.width)
                        };
                        let x = bounds.left() - offset;
                        if field.focus.is_focused(w) {
                            w.paint_quad(fill(
                                Bounds::new(
                                    point(x + start, bounds.center().y - px(9.)),
                                    size((cursor - start).max(caret), px(18.)),
                                ),
                                rgb(if field.terminal {
                                    crate::terminal_theme::colors(w, cx).cursor
                                } else {
                                    0x4786ec
                                })
                                .alpha(if start == cursor {
                                    1.
                                } else {
                                    0.3
                                }),
                            ));
                        }
                        let _ = line.paint(
                            point(x, bounds.top()),
                            bounds.size.height,
                            TextAlign::Left,
                            None,
                            w,
                            cx,
                        );
                        entity.read(cx).layout.replace(Some((x, line)));
                    },
                )
                .size_full(),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_click_selects_one_word_or_gap_without_splitting_utf8() {
        let mut line = String::new();
        let parts = [
            "  ",
            "서버",
            "\u{3000} ",
            "db.example:5432",
            " ",
            "검색-2",
            "  ",
            "👩‍💻",
            " ",
            "한",
        ];
        for part in parts {
            line.push_str(part);
        }
        let mut start = 0;
        for part in parts {
            let end = start + part.len();
            for index in start..end {
                assert_eq!(word_range_at(&line, index), start..end);
            }
            start = end;
        }
        for index in [line.len(), usize::MAX] {
            assert_eq!(word_range_at(&line, index), line.len()..line.len());
        }
        assert_eq!(word_range_at("", 1), 0..0);
    }

    #[test]
    fn keyboard_and_pointer_selection_share_the_anchor_across_direction_changes() {
        let text = "api 한글🚀";
        let anchor = "api 한글".len();
        let (range, reversed) = extend_selection(&(anchor..anchor), false, 4);
        assert!(reversed);
        assert_eq!(&text[range.clone()], "한글");
        let (range, reversed) = extend_selection(&range, reversed, text.len());
        assert!(!reversed);
        assert_eq!(&text[range.clone()], "🚀");
        assert_eq!(
            extend_selection(&range, reversed, anchor),
            (anchor..anchor, false)
        );
    }

    #[test]
    fn reverse_selection_shows_both_ends_or_follows_the_active_one() {
        let width = px(104.);
        let offset = |start, end, reversed| selection_scroll(px(start), px(end), reversed, width);
        assert_eq!(offset(14., 74., true), px(0.));
        assert_eq!(offset(215., 240., true), px(140.));
        assert_eq!(offset(140., 240., true), px(140.));
        assert_eq!(offset(63., 240., true), px(63.));
        assert_eq!(offset(63., 240., false), px(140.));
        assert_eq!(offset(240., 240., false), px(140.));
    }

    #[test]
    fn strict_input_rejects_whole_invalid_values_without_echoing_the_paste() {
        for invalid in ["\t", "\r\n", "\n", "\0", "\u{1b}", "\u{7f}", "가", "🍎"] {
            let input = format!("private-prefix{invalid}private-suffix");
            let error = strict_input_issue(0, &input).unwrap();
            assert!(!error.contains("private"));
        }
    }

    #[test]
    fn strict_input_counts_kept_bytes_and_accepts_printable_ascii_verbatim() {
        let printable = String::from_utf8((32u8..=126).collect()).unwrap();
        assert_eq!(strict_input_issue(768 - printable.len(), &printable), None);
        assert_eq!(strict_input_issue(0, &"x".repeat(768)), None);
        assert_eq!(strict_input_issue(768, ""), None);
        assert!(strict_input_issue(769 - printable.len(), &printable).is_some());
        assert!(strict_input_issue(0, &"x".repeat(769)).is_some());
    }
}
