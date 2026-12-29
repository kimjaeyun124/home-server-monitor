//! 로그 분할선은 드래그가 끝날 때만 실제 패널을 바꿔 원격 셸 크기 변경을 한 번만 보낸다.
use super::*;
use gpui::{CursorStyle, MouseButton, Pixels, Point};
use std::{cell::Cell, rc::Rc};

const GRIP: f32 = 8.;
// 긴 컨테이너 이름과 분석·셸·재시도 버튼을 한 줄에 표시할 공간을 남긴다.
const LOG_COLUMN_MIN: f32 = 420.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Divider {
    Side,
    Stack,
    Columns,
}

impl Divider {
    fn coordinate(self, point: Point<Pixels>) -> f32 {
        match self {
            Self::Side | Self::Columns => point.x.into(),
            Self::Stack => point.y.into(),
        }
    }

    fn cursor(self) -> CursorStyle {
        match self {
            Self::Side | Self::Columns => CursorStyle::ResizeLeftRight,
            Self::Stack => CursorStyle::ResizeUpDown,
        }
    }

    fn minimums(self) -> (f32, f32) {
        match self {
            Self::Side => (344., 300.),
            Self::Stack => (138., 138.),
            Self::Columns => (LOG_COLUMN_MIN, LOG_COLUMN_MIN),
        }
    }

    fn initial(self) -> f32 {
        match self {
            Self::Side => 0.58,
            Self::Stack | Self::Columns => 0.5,
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    divider: Divider,
    start: f32,
    length: f32,
    offset: f32,
    pressed: f32,
    position: f32,
}

impl Drag {
    fn line(self, pointer: f32) -> f32 {
        let (min, other) = self.divider.minimums();
        (pointer - self.start - self.offset).clamp(min, (self.length - other).max(min))
    }

    fn ratio(self, pointer: f32) -> Option<f32> {
        let (min, other) = self.divider.minimums();
        (self.length > min + other).then(|| self.line(pointer) / self.length)
    }
}

pub(super) struct LogLayout {
    side: f32,
    stack: f32,
    columns: f32,
    prefer_columns: bool,
    columns_fit: bool,
    drag: Option<Drag>,
}

impl Default for LogLayout {
    fn default() -> Self {
        Self {
            side: Divider::Side.initial(),
            stack: Divider::Stack.initial(),
            columns: Divider::Columns.initial(),
            prefer_columns: false,
            columns_fit: false,
            drag: None,
        }
    }
}

impl LogLayout {
    fn set(&mut self, divider: Divider, ratio: f32) {
        match divider {
            Divider::Side => self.side = ratio,
            Divider::Stack => self.stack = ratio,
            Divider::Columns => self.columns = ratio,
        }
    }

    pub(super) fn log_divider(&self, tree_open: bool) -> Divider {
        if tree_open && self.prefer_columns && self.columns_fit {
            Divider::Columns
        } else {
            Divider::Stack
        }
    }

    pub(super) fn measure_width(&mut self, width: Pixels) -> bool {
        let before = self.log_divider(true);
        self.columns_fit = width >= px(LOG_COLUMN_MIN * 2. + GRIP);
        if self.log_divider(true) == before {
            return false;
        }
        // 배치가 달라지면 이전 손잡이가 사라져 마우스를 놓아도 드래그가 끝나지 않는다.
        self.cancel();
        true
    }

    pub(super) fn comparison_controls(
        &self,
        colors: &'static Palette,
        cx: &Context<Workspace>,
    ) -> Div {
        let choice = |id: &'static str, title: &'static str, columns: bool| {
            let selected = self.prefer_columns == columns;
            action(colors, id, title, selected)
                .aria_toggled(selected.into())
                .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.log_layout.cancel();
                    this.log_layout.prefer_columns = columns;
                    cx.notify();
                }))
        };
        col()
            .flex_shrink_0()
            .px(px(10.))
            .pb(px(9.))
            .gap(px(5.))
            .child(
                row()
                    .gap(px(6.))
                    .child(choice("logs-stack", "상하 분할", false))
                    .child(choice("logs-columns", "좌우 분할", true))
                    .child(
                        action(colors, "logs-swap", "순서 변경", false)
                            .ml_auto()
                            .aria_label("두 로그 순서 변경")
                            .on_mouse_down(MouseButton::Left, |_, w, _| w.prevent_default())
                            .on_click(cx.listener(|this, _, _, cx| this.swap_logs(cx))),
                    ),
            )
            .when(self.prefer_columns && !self.columns_fit, |r| {
                r.child(label("현재 상하 · 넓히면 좌우로 전환", 12., colors.muted))
            })
    }

    fn finish(&mut self, divider: Divider, point: Point<Pixels>) -> bool {
        let Some(drag) = self.drag.filter(|d| d.divider == divider) else {
            return false;
        };
        self.drag = None;
        let pointer = divider.coordinate(point);
        if (pointer - drag.pressed).abs() >= 2.
            && let Some(ratio) = drag.ratio(pointer)
        {
            self.set(divider, ratio);
        }
        true
    }

    pub(super) fn cancel(&mut self) -> bool {
        self.drag.take().is_some()
    }

    // 포인터가 로그를 벗어나도 직전 셸 클릭 위치에서 글자가 선택되지 않아야 한다.
    pub(super) fn drag_layer(&self, cx: &Context<Workspace>) -> Option<Div> {
        let drag = self.drag?;
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .cursor(drag.divider.cursor())
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                    let layout = &mut this.log_layout;
                    if event.pressed_button != Some(MouseButton::Left) {
                        layout.cancel();
                    } else if let Some(drag) = &mut layout.drag {
                        drag.position = drag.divider.coordinate(event.position);
                    }
                    cx.stop_propagation();
                    cx.notify();
                })),
        )
    }

    pub(super) fn pair(
        &self,
        divider: Divider,
        first: Div,
        second: Div,
        colors: &'static Palette,
        cx: &Context<Workspace>,
    ) -> Div {
        let side = divider != Divider::Stack;
        let (id, hint, ratio) = match divider {
            Divider::Side => (
                "log-width",
                "로그 너비 조절 · 두 번 클릭하면 기본 너비",
                self.side,
            ),
            Divider::Stack => (
                "log-height",
                "로그 높이 조절 · 두 번 클릭하면 같은 높이",
                self.stack,
            ),
            Divider::Columns => (
                "log-column-width",
                "두 로그 너비 조절 · 두 번 클릭하면 같은 너비",
                self.columns,
            ),
        };
        let geometry = Rc::new(Cell::new(None));
        let measured = geometry.clone();
        let (min_first, min_second) = divider.minimums();
        let pane = |view: Div, share: f32, min: f32| {
            view.flex_basis(relative(share))
                .flex_shrink_1()
                .when(side, |r| r.min_w(px(min)))
                .when(!side, |r| r.min_h(px(min)))
        };
        let grip = row()
            .id(id)
            .role(gpui::Role::Splitter)
            .aria_label(hint)
            .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.into())).into())
            .flex_shrink_0()
            .justify_center()
            .cursor(divider.cursor())
            .bg(rgb(colors.bar))
            .hover(move |r| r.bg(rgb(colors.tint)))
            .when(side, |r| r.w(px(GRIP)).h_full())
            .when(!side, |r| r.h(px(GRIP)).w_full())
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(colors.muted))
                    .w(px(if side { 2. } else { 28. }))
                    .h(px(if side { 28. } else { 2. })),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, w, cx| {
                    w.prevent_default();
                    cx.stop_propagation();
                    let layout = &mut this.log_layout;
                    if event.click_count == 2 {
                        layout.drag = None;
                        layout.set(divider, divider.initial());
                    } else if let Some((start, bar, length)) = geometry.get() {
                        let position = divider.coordinate(event.position);
                        layout.drag = Some(Drag {
                            divider,
                            start,
                            length,
                            offset: position - bar,
                            pressed: position,
                            position,
                        });
                    }
                    cx.notify();
                }),
            );
        let mut pair = div()
            .flex()
            .relative()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .when(side, |r| r.h_full())
            .when(!side, |r| r.flex_col().w_full())
            .child(pane(first, ratio, min_first))
            .child(grip)
            .child(pane(second, 1. - ratio, min_second))
            .on_children_prepainted(move |children, _, _| {
                if let [first, bar, second, ..] = children.as_slice() {
                    let start = divider.coordinate(first.origin);
                    let end = divider.coordinate(second.bottom_right());
                    measured.set(Some((
                        start,
                        divider.coordinate(bar.origin),
                        end - start - GRIP,
                    )));
                }
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                    if this.log_layout.finish(divider, e.position) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseUpEvent, _, cx| {
                    if this.log_layout.finish(divider, e.position) {
                        cx.notify();
                    }
                }),
            );
        if let Some(drag) = self.drag.filter(|d| d.divider == divider) {
            let line = px(drag.line(drag.position) + GRIP / 2. - 1.);
            pair = pair.child(
                div()
                    .absolute()
                    .bg(rgb(colors.accent))
                    .when(side, |r| r.left(line).top_0().w(px(2.)).h_full())
                    .when(!side, |r| r.top(line).left_0().h(px(2.)).w_full()),
            );
        }
        pair
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::point;

    fn side_drag() -> Drag {
        // 사이드바가 있는 창에서 분할선의 오른쪽 끝을 잡은 경우
        Drag {
            divider: Divider::Side,
            start: 196.,
            length: 1000.,
            offset: 7.,
            pressed: 783.,
            position: 703.,
        }
    }

    #[test]
    fn only_the_log_view_restores_columns_when_both_panes_fit() {
        let mut layout = LogLayout::default();
        assert!(!layout.measure_width(px(1008.)));
        assert_eq!(layout.log_divider(true), Divider::Stack);
        layout.prefer_columns = true;
        assert_eq!(layout.log_divider(true), Divider::Columns);
        assert_eq!(layout.log_divider(false), Divider::Stack);

        layout.set(Divider::Columns, 0.55);
        layout.drag = Some(Drag {
            divider: Divider::Columns,
            ..side_drag()
        });
        assert!(!layout.measure_width(px(848.)));
        assert!(layout.drag.is_some());
        assert!(layout.measure_width(px(847.)));
        assert_eq!(layout.log_divider(true), Divider::Stack);
        assert!(!layout.finish(Divider::Columns, point(px(653.), px(300.))));
        assert!(layout.measure_width(px(848.)));
        assert_eq!(layout.log_divider(true), Divider::Columns);
        assert_eq!(layout.columns, 0.55);
    }

    #[test]
    fn resizing_or_resetting_log_columns_keeps_the_shell_and_stack_ratios() {
        let drag = Drag {
            divider: Divider::Columns,
            ..side_drag()
        };
        assert_eq!(drag.line(0.), 420.);
        assert_eq!(drag.line(1500.), 580.);
        let mut layout = LogLayout {
            side: 0.7,
            stack: 0.6,
            drag: Some(drag),
            ..Default::default()
        };
        let release = point(px(653.), px(300.));
        assert!(!layout.finish(Divider::Side, release));
        assert!(layout.finish(Divider::Columns, release));
        assert_eq!(
            (layout.columns, layout.side, layout.stack),
            (0.45, 0.7, 0.6)
        );
        layout.set(Divider::Columns, Divider::Columns.initial());
        assert_eq!((layout.columns, layout.side, layout.stack), (0.5, 0.7, 0.6));
    }

    #[test]
    fn pointer_is_relative_to_the_panes_and_preserves_the_grab_offset() {
        let drag = side_drag();
        assert_eq!(drag.line(703.), 500.);
        assert_eq!(drag.ratio(703.), Some(0.5));
        assert_eq!(drag.line(-10.), 344.);
        assert_eq!(drag.line(1500.), 700.);
        let stack = Drag {
            divider: Divider::Stack,
            length: 540.,
            ..drag
        };
        assert_eq!(stack.line(0.), 138.);
        assert_eq!(stack.line(1200.), 402.);
        assert_eq!(
            Drag {
                length: 260.,
                ..stack
            }
            .ratio(290.),
            None
        );
    }

    #[test]
    fn releasing_over_the_other_divider_commits_only_the_grabbed_axis() {
        let mut layout = LogLayout {
            drag: Some(side_drag()),
            stack: 0.65,
            ..Default::default()
        };
        let release = point(px(653.), px(300.));
        assert!(!layout.finish(Divider::Stack, release));
        assert!(layout.finish(Divider::Side, release));
        assert_eq!((layout.side, layout.stack), (0.45, 0.65));
        assert!(!layout.finish(Divider::Side, point(px(800.), px(300.))));
        assert_eq!(layout.side, 0.45);
    }

    #[test]
    fn cancelled_drag_or_plain_click_keeps_previous_ratio_in_a_constrained_window() {
        let mut layout = LogLayout {
            side: 0.7,
            drag: Some(side_drag()),
            ..Default::default()
        };
        assert!(layout.cancel());
        assert!(!layout.finish(Divider::Side, point(px(500.), px(300.))));
        layout.drag = Some(side_drag());
        assert!(layout.finish(Divider::Side, point(px(784.), px(300.))));
        assert_eq!(layout.side, 0.7);
    }
}
