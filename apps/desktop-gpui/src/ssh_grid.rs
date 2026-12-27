//! Kerminal의 셀 좌표를 기준으로 그려서 리사이즈와 복사 위치를 PTY에 맞춘다.
use super::*;
use gpui::{TextAlign, TextRun, fill};
use kerminal_terminal::{TerminalColor, snapshot::TerminalCursorShape};

pub(super) fn metrics(size: u8) -> (f32, f32, f32) {
    let font = f32::from(size);
    (font * 0.60205, font + 7., font)
}
fn color(c: TerminalRgb) -> u32 {
    u32::from_be_bytes([0, c.red, c.green, c.blue])
}

fn log_position(height: f32, rows: u16, history: usize, offset: usize) -> Option<(f32, f32)> {
    if history == 0 || height <= 0. {
        return None;
    }
    let thumb = (height * f32::from(rows) / (f32::from(rows) + history as f32))
        .clamp(18_f32.min(height), height);
    let top = (height - thumb) * (history.saturating_sub(offset) as f32 / history as f32);
    Some((top, thumb))
}

impl Pane {
    pub(super) fn paint(&self, b: Bounds<Pixels>, w: &mut Window, cx: &mut App) {
        let log = self.target.read_only();
        let colors = terminal_theme::colors(w, cx);
        let (cw, ch, font) = metrics(self.font_size);
        let cols = (f32::from(b.size.width) / cw).clamp(8., 500.) as u16;
        let rows = (f32::from(b.size.height) / ch).clamp(2., 200.) as u16;
        self.origin.set(b.origin);
        let mut engine = self.engine.borrow_mut();
        if (engine.size().columns(), engine.size().rows()) != (cols, rows) {
            let sz = TerminalSize::new(cols, rows, 0, 0).unwrap();
            if engine.resize(sz).is_ok()
                && let Some(pty) = &self.pty
            {
                pty.resize(PtySize {
                    cols,
                    rows,
                    ..Default::default()
                });
            }
        }
        let frame = engine.render_snapshot(RenderSnapshotRequest::default());
        drop(engine);
        self.offset.set(frame.scrollback_offset);
        let pos = |x: u16, y: u16| b.origin + point(px(cw * x as f32), px(ch * y as f32));
        let rect = |x: u16, y: u16, width: u16| {
            Bounds::new(pos(x, y), size(px(cw * width as f32), px(ch)))
        };
        let text = |s: &str, x: u16, y: u16, fg: u32, bold: bool, w: &mut Window, cx: &mut App| {
            let s = s.trim_end_matches(' ');
            if s.is_empty() {
                return;
            }
            let mut face = gpui::font("Menlo");
            if bold {
                face.weight = FontWeight::BOLD;
            }
            let run = TextRun {
                len: s.len(),
                font: face,
                color: rgb(fg).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = w.text_system().shape_line(s.into(), px(font), &[run], None);
            let _ = line.paint(pos(x, y), px(ch), TextAlign::Left, None, w, cx);
        };
        for row in frame.rows.iter() {
            let y = row.viewport_row;
            for run in row.runs.iter() {
                let style = run.style;
                let (mut fg, mut bg) = (style.foreground, style.background);
                if style.attributes.inverse {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if bg != TerminalColor::DefaultBackground {
                    w.paint_quad(fill(
                        rect(
                            run.start_column,
                            y,
                            run.end_column.saturating_sub(run.start_column),
                        ),
                        rgb(color(frame.palette.resolve(bg))),
                    ));
                }
                if !style.attributes.hidden {
                    let fg = color(frame.palette.resolve(fg));
                    // 한글과 결합 문자는 폴백 폰트의 실제 폭과 관계없이 엔진의 열을 유지한다.
                    if run.text.is_ascii() {
                        text(
                            &run.text,
                            run.start_column,
                            y,
                            fg,
                            style.attributes.bold,
                            w,
                            cx,
                        );
                    } else {
                        // 한글이 섞인 줄에서도 연속된 ASCII 영역은 한 번에 배치한다.
                        for cells in run.cell_spans.chunk_by(|a, b| {
                            a.byte_range.len() == 1
                                && b.byte_range.len() == 1
                                && a.column_range.end == b.column_range.start
                        }) {
                            let first = &cells[0];
                            let last = &cells[cells.len() - 1];
                            text(
                                &run.text[first.byte_range.start..last.byte_range.end],
                                first.column_range.start,
                                y,
                                fg,
                                style.attributes.bold,
                                w,
                                cx,
                            );
                        }
                    }
                }
            }
            if let Some(sel) = frame.selection {
                let (a, z) = if (sel.start.line, sel.start.column) <= (sel.end.line, sel.end.column)
                {
                    (sel.start, sel.end)
                } else {
                    (sel.end, sel.start)
                };
                if (a.line..=z.line).contains(&row.absolute_line) {
                    let l = if a.line == row.absolute_line {
                        a.column
                    } else {
                        0
                    };
                    let r = if z.line == row.absolute_line {
                        z.column.saturating_add(1)
                    } else {
                        cols
                    };
                    w.paint_quad(fill(
                        rect(l, y, r.saturating_sub(l)),
                        rgb(colors.selection).alpha(0.35),
                    ));
                }
            }
        }
        if log
            && let Some((y, h)) = log_position(
                f32::from(b.size.height),
                rows,
                frame.history_size,
                frame.scrollback_offset,
            )
        {
            let x = b.right() + px(3.);
            let rail = Bounds::new(point(x, b.origin.y), size(px(3.), b.size.height));
            let thumb = Bounds::new(point(x, b.origin.y + px(y)), size(px(3.), px(h)));
            w.paint_quad(fill(rail, rgb(colors.rule).alpha(0.65)));
            let tint = if frame.scrollback_offset == 0 {
                colors.muted
            } else {
                colors.accent
            };
            w.paint_quad(fill(thumb, rgb(tint).alpha(0.8)));
        }
        let cur = frame.cursor;
        if !log && self.ready && cur.visible && frame.scrollback_offset == 0 {
            // 기본 프롬프트는 가는 커서를 쓰고 편집기가 지정한 커서 모양은 유지한다.
            let shape = if cur.style_from_terminal || frame.modes.alternate_screen {
                cur.shape
            } else {
                TerminalCursorShape::Beam
            };
            let mut caret = rect(cur.column, cur.row, 1);
            let alpha = match shape {
                TerminalCursorShape::Beam => {
                    caret.size.width = px(1.5);
                    1.
                }
                TerminalCursorShape::Underline => {
                    caret.origin.y = caret.bottom() - px(2.);
                    caret.size.height = px(2.);
                    1.
                }
                TerminalCursorShape::Block => 0.65,
            };
            let alpha = if self.focus.is_focused(w) { alpha } else { 0.3 };
            w.paint_quad(fill(caret, rgb(colors.cursor).alpha(alpha)));
            text(&self.marked, cur.column, cur.row, colors.text, true, w, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::log_position;
    #[test]
    fn log_indicator_tracks_history_bounds_even_in_a_small_split() {
        assert_eq!(log_position(100., 10, 0, 0), None);
        assert_eq!(log_position(100., 10, 30, 30), Some((0., 25.)));
        assert_eq!(log_position(100., 10, 30, 15), Some((37.5, 25.)));
        assert_eq!(log_position(100., 10, 30, 0), Some((75., 25.)));
        assert_eq!(log_position(15., 2, 600, 600), Some((0., 15.)));
        assert_eq!(log_position(70., 3, 600, 999), Some((0., 18.)));
    }
}
