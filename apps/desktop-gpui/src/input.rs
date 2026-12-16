//! 한 줄 입력. GPUI와 AppKit 사이의 선택 범위는 UTF-16 단위다.
use gpui::{
    App, Bounds, ClipboardItem, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, ShapedLine, TextAlign, TextRun,
    UTF16Selection, Window, canvas, div, fill, point, prelude::*, px, rgb, size,
};
use std::{cell::RefCell, ops::Range};

pub struct Input {
    pub focus: FocusHandle,
    pub text: String,
    hint: &'static str,
    terminal: bool,
    secret: bool,
    selection: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    layout: RefCell<Option<(Pixels, ShapedLine)>>,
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
            selection: end..end,
            reversed: false,
            marked: None,
            layout: RefCell::new(None),
        })
    }
    pub fn secret(cx: &mut App, hint: &'static str) -> Entity<Self> {
        let field = Self::new(cx, hint, "", false);
        field.update(cx, |f, _| f.secret = true);
        field
    }
    pub fn set(&mut self, text: String, cx: &mut Context<Self>) {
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
        if self.secret && !text.is_ascii() {
            return;
        }
        let clean: String = text.chars().filter(|c| !c.is_control()).take(769).collect();
        if self.text.len() - r.len() + clean.len() > 768 {
            return;
        }
        let end = r.start + clean.len();
        self.marked = (mark && !clean.is_empty()).then_some(r.start..end);
        self.text.replace_range(r, &clean);
        self.selection = end..end;
        self.reversed = false;
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }
    // 데모 명령줄과 터미널 검색창에서는 실제 입력 문자열 안에서만 선택 범위를 이동한다.
    fn terminal_edit(
        &mut self,
        k: &gpui::Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
        let (anchor, head) = if self.reversed {
            (s.end, s.start)
        } else {
            (s.start, s.end)
        };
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
            self.replace(None, "", false, w, cx);
        } else if m.shift {
            self.selection = anchor.min(dest)..anchor.max(dest);
            self.reversed = dest < anchor;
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
        if self.terminal && self.terminal_edit(&e.keystroke, w, cx) {
            w.notify_text_selection_changed(&self.focus);
            cx.stop_propagation();
            cx.notify();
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
                self.replace(None, "", false, w, cx);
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
        w.notify_text_selection_changed(&self.focus);
        cx.stop_propagation();
        cx.notify();
    }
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
                    this.reversed = false;
                    if e.click_count > 1 {
                        this.selection = 0..this.text.len();
                    } else if let Some(i) = this.character_index_for_point(e.position, w, cx) {
                        let b = this.byte(i);
                        this.selection = b..b;
                    }
                    cx.notify();
                }),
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
                        let head = if field.reversed { start } else { cursor };
                        let x = bounds.left() - (head - bounds.size.width + px(4.)).max(px(0.));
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
