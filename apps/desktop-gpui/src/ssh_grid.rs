//! Kerminal의 셀 좌표를 기준으로 그려서 리사이즈와 복사 위치를 PTY에 맞춘다.
use super::*;
use gpui::{CursorStyle, DispatchPhase, Hitbox, MouseUpEvent, TextAlign, TextRun, fill};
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

const SELECTED_MARKER_HEIGHT: f32 = 3.;
const MARKER_HEIGHT: f32 = 2.;

fn marker_track(height: f32, rows: u16, history: usize) -> (f32, f32, usize) {
    // 선택 여부가 바뀌어도 같은 줄의 표시 중심과 ⌥ 클릭 위치가 일치해야 한다.
    let inset = SELECTED_MARKER_HEIGHT.min(height.max(0.)) * 0.5;
    let travel = (height - SELECTED_MARKER_HEIGHT).max(0.);
    let extent = history + usize::from(rows.saturating_sub(1));
    (inset, travel, extent)
}

fn log_marker(height: f32, rows: u16, history: usize, line: i64, active: bool) -> (f32, f32) {
    let (inset, travel, extent) = marker_track(height, rows, history);
    let fraction = ((line + history as i64) as f32 / extent.max(1) as f32).clamp(0., 1.);
    let size = if active {
        SELECTED_MARKER_HEIGHT
    } else {
        MARKER_HEIGHT
    }
    .min(height.max(0.));
    (inset - size * 0.5 + fraction * travel, size)
}

// 본문 오른쪽의 기존 여백 안에서만 손잡이를 잡을 수 있다.
pub(super) fn rail_area(bounds: Bounds<Pixels>, w: &mut Window) -> Hitbox {
    w.insert_hitbox(
        Bounds::new(
            point(bounds.right(), bounds.top()),
            size(px(8.), bounds.size.height),
        ),
        gpui::HitboxBehavior::Normal,
    )
}

#[derive(Clone, Copy)]
struct Rail {
    start: f32,
    height: f32,
    top: f32,
    thumb: f32,
    history: usize,
}

impl Rail {
    fn line(self, pointer: f32, rows: u16) -> i64 {
        let (inset, travel, extent) = marker_track(self.height, rows, self.history);
        if travel == 0. {
            return -(self.history as i64);
        }
        let fraction = ((pointer - self.start - inset) / travel).clamp(0., 1.);
        (fraction * extent as f32).round() as i64 - self.history as i64
    }

    fn grip(self, pointer: f32) -> f32 {
        let fraction = (pointer - self.start - self.top) / self.thumb;
        if (0.0..=1.0).contains(&fraction) {
            fraction
        } else {
            0.5
        }
    }

    fn offset(self, pointer: f32, grip: f32) -> usize {
        let travel = self.height - self.thumb;
        if travel <= 0. {
            return 0;
        }
        let fraction = ((pointer - self.start - grip * self.thumb) / travel).clamp(0., 1.);
        ((1. - fraction) * self.history as f32).round() as usize
    }
}

impl Pane {
    fn seek_log(&mut self, rail: Rail, position: Pixels, grip: f32, cx: &mut Context<Self>) {
        self.wheel = 0.;
        self.engine
            .get_mut()
            .scroll_to_offset(rail.offset(position.into(), grip));
        cx.notify();
    }

    fn handle_rail(&self, rail: Rail, hit: Hitbox, w: &mut Window, cx: &mut Context<Self>) {
        w.set_cursor_style(
            if self.log_grip.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            },
            &hit,
        );
        let pane = cx.entity();
        w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
            // 끄는 도중 가려졌다가 다시 열린 패널에는 이전 놓기 이벤트가 도착하지 않을 수 있다.
            if phase == DispatchPhase::Capture
                && e.button == MouseButton::Left
                && pane.read(cx).log_grip.is_some()
            {
                pane.update(cx, |p, cx| {
                    p.log_grip = None;
                    cx.notify();
                });
            }
            if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hit.is_hovered(w)
            {
                pane.update(cx, |p, cx| {
                    let rows = p.engine.get_mut().size().rows();
                    if e.modifiers.alt
                        && p.locate_log_match(rail.line(e.position.y.into(), rows), cx)
                    {
                        w.focus(&p.input_focus(cx), cx);
                        cx.stop_propagation();
                        return;
                    }
                    let grip = rail.grip(e.position.y.into());
                    p.log_grip = Some(grip);
                    w.focus(&p.input_focus(cx), cx);
                    p.seek_log(rail, e.position.y, grip, cx);
                    cx.stop_propagation();
                });
            }
        });
        // 포인터가 셸이나 다른 패널 위로 넘어가도 처음 잡은 로그만 움직인다.
        let pane = cx.entity();
        w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture
                && let Some(grip) = pane.read(cx).log_grip
            {
                pane.update(cx, |p, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        p.seek_log(rail, e.position.y, grip, cx);
                        cx.stop_propagation();
                    } else {
                        p.log_grip = None;
                        cx.notify();
                    }
                });
            }
        });
        let pane = cx.entity();
        w.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture
                && e.button == MouseButton::Left
                && pane.read(cx).log_grip.is_some()
            {
                pane.update(cx, |p, cx| {
                    if let Some(grip) = p.log_grip.take() {
                        p.seek_log(rail, e.position.y, grip, cx);
                        cx.stop_propagation();
                    }
                });
            }
        });
    }

    pub(super) fn paint(
        &mut self,
        b: Bounds<Pixels>,
        rail: Option<Hitbox>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        if let Some(area) = rail
            && let Some((y, h)) = log_position(
                f32::from(b.size.height),
                rows,
                frame.history_size,
                frame.scrollback_offset,
            )
        {
            let width = if area.is_hovered(w) || self.log_grip.is_some() {
                6.
            } else {
                3.
            };
            let x = b.right() + px((8. - width) * 0.5);
            let rail = Bounds::new(point(x, b.origin.y), size(px(width), b.size.height));
            let thumb = Bounds::new(point(x, b.origin.y + px(y)), size(px(width), px(h)));
            w.paint_quad(fill(rail, rgb(colors.rule).alpha(0.65)));
            let tint = if frame.scrollback_offset == 0 {
                colors.muted
            } else {
                colors.accent
            };
            w.paint_quad(fill(thumb, rgb(tint).alpha(0.8)));
            if h < f32::from(b.size.height) {
                self.handle_rail(
                    Rail {
                        start: b.origin.y.into(),
                        height: b.size.height.into(),
                        top: y,
                        thumb: h,
                        history: frame.history_size,
                    },
                    area,
                    w,
                    cx,
                );
            } else {
                self.log_grip = None;
            }
        } else {
            self.log_grip = None;
        }
        if log && let Some(find) = &self.find {
            let height: f32 = b.size.height.into();
            let mut last = -MARKER_HEIGHT;
            let mut selected = None;
            let notch = |y: f32, width: f32, height: f32| {
                Bounds::new(
                    point(b.right(), b.top() + px(y)),
                    size(px(width), px(height)),
                )
            };
            let top = -(frame.scrollback_offset as i64);
            let bottom = top + i64::from(rows) - 1;
            for (active, range) in find.log_positions(&frame) {
                let (y, h) = log_marker(height, rows, frame.history_size, range.start.line, active);
                if active {
                    selected = Some((y, h));
                } else {
                    // 겹치는 표시를 줄이고 스크롤 손잡이 옆에 여백을 둔다.
                    if frame.history_size > 0 && y >= last + MARKER_HEIGHT {
                        w.paint_quad(fill(notch(y, 3.5, h), rgb(colors.warning).alpha(0.90)));
                        last = y;
                    }
                    for line in range.start.line.max(top)..=range.end.line.min(bottom) {
                        let start = if line == range.start.line {
                            range.start.column
                        } else {
                            0
                        };
                        let end = if line == range.end.line {
                            range.end.column.min(cols)
                        } else {
                            cols
                        };
                        if end > start {
                            w.paint_quad(fill(
                                rect(start, (line - top) as u16, end - start),
                                rgb(colors.warning).alpha(if colors.dark { 0.23 } else { 0.17 }),
                            ));
                        }
                    }
                }
            }
            if frame.history_size > 0
                && let Some((y, h)) = selected
            {
                w.paint_quad(fill(notch(y, 8., h), rgb(colors.accent)));
            }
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
    use super::{Rail, log_position};

    #[test]
    fn option_click_picks_the_visible_match_at_either_end_of_a_small_log() {
        let rail = Rail {
            start: 42.,
            height: 114.,
            top: 96.,
            thumb: 18.,
            history: 600,
        };
        // 검색 표시는 양 끝에서 안쪽으로 그려진다. 표시의 중심을 클릭해도
        // 보관 행이 많으면 전체 높이로 환산한 위치는 이웃한 결과에 더 가깝다.
        for (center, matches, expected) in [
            (112.5, [-6_i64, 5], 5),
            (112., [-9, 5], 5),
            (1.5, [-600, -589], -600),
        ] {
            let line = rail.line(rail.start + center, 6);
            let nearest = matches.into_iter().min_by_key(|m| m.abs_diff(line));
            assert_eq!(nearest, Some(expected), "{center} -> {line}");
        }
    }

    #[test]
    fn both_search_markers_share_the_clickable_center_across_the_full_log() {
        for (height, rows, history) in [(114., 6, 600), (237.5, 11, 55), (40., 2, 7)] {
            let rail = Rail {
                start: 74.5,
                height,
                top: 0.,
                thumb: 18.,
                history,
            };
            for line in -(history as i64)..i64::from(rows) {
                for active in [false, true] {
                    let (y, h) = super::log_marker(height, rows, history, line, active);
                    assert!(y >= 0. && y + h <= height);
                    assert_eq!(rail.line(rail.start + y + h / 2., rows), line);
                }
            }
        }
    }

    #[test]
    fn search_markers_stay_within_a_collapsed_or_single_row_log() {
        for height in [0., 1., 2.5, 3., 90.] {
            for active in [false, true] {
                let (y, h) = super::log_marker(height, 1, 0, 0, active);
                assert!(y >= 0. && y + h <= height);
                let rail = Rail {
                    start: 31.,
                    height,
                    top: 0.,
                    thumb: 0.,
                    history: 0,
                };
                assert_eq!(rail.line(31. + y + h / 2., 1), 0);
            }
        }
    }

    #[test]
    fn track_includes_history_at_the_top_and_visible_rows_at_the_bottom() {
        let rail = Rail {
            start: 30.,
            height: 200.,
            top: 20.,
            thumb: 30.,
            history: 90,
        };
        assert_eq!(rail.line(15., 11), -90);
        assert_eq!(rail.line(130., 11), -40);
        assert_eq!(rail.line(230., 11), 10);
        assert_eq!(rail.line(300., 11), 10);
    }

    #[test]
    fn clicking_the_track_centers_the_grip_and_clamps_both_ends() {
        let rail = Rail {
            start: 55.,
            height: 100.,
            top: 75.,
            thumb: 25.,
            history: 30,
        };
        let grip = rail.grip(105.);
        assert_eq!(grip, 0.5);
        assert_eq!(rail.offset(105., grip), 15);
        assert_eq!(rail.offset(-1., grip), 30);
        assert_eq!(rail.offset(301., grip), 0);
    }

    #[test]
    fn grabbing_the_thumb_preserves_every_reachable_starting_line() {
        for (height, rows, history) in [(170., 6, 7), (53., 2, 600), (341., 20, 82)] {
            for offset in 0..=history {
                let (top, thumb) = log_position(height, rows, history, offset).unwrap();
                let rail = Rail {
                    start: 182.,
                    height,
                    top,
                    thumb,
                    history,
                };
                for grab in [0.05, 0.36, 0.95] {
                    let pointer = rail.start + rail.top + rail.thumb * grab;
                    assert_eq!(rail.offset(pointer, rail.grip(pointer)), offset);
                }
            }
        }
    }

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
