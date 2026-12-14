use crate::{
    Close, Command, Session,
    monitor::{Monitor, Sample, Status},
    run_command,
};
use gpui::{
    App, Bounds, DisplayId, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, PathBuilder,
    Pixels, Window, WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, canvas, div, point, prelude::*, px, relative, rgb, rgba, size,
};
use tray_icon::Rect;

const WIDTH: f32 = 328.;
const LABEL: f32 = 64.;
const GRAPH: f32 = 120.;
const SAMPLES: usize = 60;
const DIVIDER: u32 = 0x80808038;
const BLUE: u32 = 0x0a84ff;
const HEADER: f32 = 37.;
const ROW: f32 = 35.;
const STORAGE: f32 = 43.;
const ISSUE: f32 = 21.;
const ACTION: f32 = 26.;
const GREEN: u32 = 0x36d475;
const AMBER: u32 = 0xffb340;

struct TrayPanel {
    monitor: Entity<Monitor>,
    focus: FocusHandle,
}

// GPUI의 Mac 디스플레이 좌표는 각 화면의 왼쪽 위에서 시작한다.
// tray-icon이 전달한 전체 데스크톱 좌표를 옮길 때만 전역 원점이 필요하다.
#[repr(C)]
struct DisplayFrame {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDisplayBounds(display: u32) -> DisplayFrame;
}

fn panel_bounds(center: f32, bar: f32, visible: Bounds<Pixels>) -> Bounds<Pixels> {
    let docker = 37. + 2. * ISSUE;
    let height = HEADER + 4. * ROW + STORAGE + docker + 5. * ACTION + 21.;
    let x = (px(center - WIDTH * 0.5))
        .min(visible.right() - px(WIDTH + 6.))
        .max(visible.left() + px(6.));
    let y = (visible.top().max(px(bar)) + px(5.))
        .min(visible.bottom() - px(height + 5.))
        .max(visible.top());
    Bounds::new(point(x.round(), y.round()), size(px(WIDTH), px(height)))
}

impl DisplayFrame {
    fn panel_at(&self, rect: Rect, visible: Bounds<Pixels>) -> Option<Bounds<Pixels>> {
        // tray-icon은 물리 픽셀을 사용한다. 자동 숨김으로 메뉴 높이를
        // 알 수 없으면 표준 메뉴 높이를 기준으로 배율을 추정한다.
        let bar = visible.top().as_f32().max(24.);
        let scale = (rect.size.height as f32 / bar).round().clamp(1., 2.) as f64;
        let x = (rect.position.x + rect.size.width as f64 * 0.5) / scale - self.x;
        let y = rect.position.y / scale - self.y;
        if rect.size.width == 0 || !(0.0..self.width).contains(&x) || y.abs() >= 10. {
            return None;
        }
        let bottom = y + rect.size.height as f64 / scale;
        Some(panel_bounds(x as f32, bottom as f32, visible))
    }
}

fn placement(rect: Rect, cx: &App) -> Option<(DisplayId, Bounds<Pixels>)> {
    for display in cx.displays() {
        // SAFETY: macOS의 GPUI DisplayId는 CGDirectDisplayID이며 CGRect는 네 개의 CGFloat이다.
        let frame = unsafe { CGDisplayBounds(u64::from(display.id()) as u32) };
        if let Some(bounds) = frame.panel_at(rect, display.visible_bounds()) {
            return Some((display.id(), bounds));
        }
    }
    // 노치에 아이콘이 가려진 상태에서도 단축키로 패널을 열 수 있다.
    let primary = cx.primary_display()?;
    let visible = primary.visible_bounds();
    Some((
        primary.id(),
        panel_bounds(visible.right().as_f32(), 0., visible),
    ))
}

pub fn toggle(rect: Rect, cx: &mut App) {
    if let Some(handle) = cx
        .windows()
        .into_iter()
        .find_map(|w| w.downcast::<TrayPanel>())
    {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
        return;
    }
    let Some((display_id, bounds)) = placement(rect, cx) else {
        return;
    };
    let session = cx.global_mut::<Session>();
    if session.panel_opening {
        return;
    }
    session.panel_opening = true;
    let monitor = session.monitor.clone();
    let options = WindowOptions {
        kind: WindowKind::PopUp,
        window_background: WindowBackgroundAppearance::Blurred,
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        display_id: Some(display_id),
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            cx.observe(&monitor, |_, _, cx| cx.notify()).detach();
            cx.observe_window_appearance(window, |_, _, cx| cx.notify())
                .detach();
            cx.observe_window_activation(window, |_, window, _| {
                if !window.is_window_active() {
                    window.remove_window();
                }
            })
            .detach();
            TrayPanel { monitor, focus }
        })
    });
    cx.spawn(async move |cx| {
        let result = opening.await;
        cx.update(|cx| cx.global_mut::<Session>().panel_opening = false);
        if let Err(error) = result {
            eprintln!("메뉴 막대 패널을 열 수 없습니다. {error}");
        }
    })
    .detach();
}

fn row() -> Div {
    div().flex().items_center()
}

fn line(height: f32) -> Div {
    row()
        .h(px(height))
        .flex_shrink_0()
        .border_b_1()
        .border_color(rgba(DIVIDER))
}

fn marker(color: u32) -> Div {
    div().size(px(7.)).rounded_full().bg(rgb(color))
}

fn label(name: &'static str) -> Div {
    div().w(px(LABEL)).opacity(0.68).child(name)
}

fn metric(name: &'static str, value: String, monitor: &Monitor, get: fn(Sample) -> f32) -> Div {
    let start = monitor.samples.len().saturating_sub(SAMPLES);
    let values: Vec<_> = monitor.samples.range(start..).copied().map(get).collect();
    let plot = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(px(1.5));
            for (i, value) in values.iter().enumerate() {
                let x = bounds.left()
                    + bounds.size.width * (i as f32 / (values.len() - 1).max(1) as f32);
                let y = bounds.bottom() - bounds.size.height * (value / 100.).clamp(0., 1.);
                if i == 0 {
                    path.move_to(point(x, y));
                } else {
                    path.line_to(point(x, y));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgb(BLUE));
            }
        },
    );
    line(ROW)
        .child(label(name))
        .child(plot.w(px(GRAPH)).h(px(24.)))
        .child(div().ml_auto().child(value))
}

fn disks(model: &Monitor) -> Div {
    let usage = model.disks().map(|d| d.used as f32 / d.total as f32);
    let bars = div()
        .flex()
        .flex_col()
        .w(px(GRAPH))
        .gap(px(5.))
        .children(usage.map(|pct| {
            div().rounded_full().bg(rgba(DIVIDER)).h(px(4.)).child(
                div()
                    .rounded_full()
                    .bg(rgb(0x99999e))
                    .h_full()
                    .w(relative(pct)),
            )
        }));
    line(STORAGE)
        .child(label("디스크"))
        .child(bars)
        .child(
            div()
                .ml_auto()
                .child(format!("{:.0}% · {:.0}%", usage[0] * 100., usage[1] * 100.)),
        )
}

fn docker(model: &Monitor) -> Div {
    let host = model.lab.current();
    div()
        .flex()
        .flex_col()
        .h(px(37. + ISSUE * 2.))
        .flex_shrink_0()
        .py(px(7.))
        .border_b_1()
        .border_color(rgba(DIVIDER))
        .child(
            row()
                .h(px(22.))
                .child(label("Docker"))
                .child(if host.docker {
                    format!(
                        "{}개 중 {}개 실행 중",
                        host.containers.len(),
                        host.running_count()
                    )
                } else {
                    "미설치".into()
                }),
        )
        .when(
            !host.docker || host.running_count() == host.containers.len(),
            |d| {
                d.child(
                    row()
                        .h(px(ISSUE))
                        .ml(px(LABEL))
                        .opacity(0.72)
                        .text_size(px(12.))
                        .child(if !host.docker {
                            "Docker가 없는 대상입니다."
                        } else if host.containers.is_empty() {
                            "등록된 컨테이너가 없습니다."
                        } else {
                            "모든 컨테이너가 실행 중입니다."
                        }),
                )
            },
        )
        .children(
            host.containers
                .iter()
                .filter(|c| host.docker && c.status != Status::Running)
                .take(2)
                .map(|c| {
                    row()
                        .h(px(ISSUE))
                        .ml(px(LABEL))
                        .gap(px(7.))
                        .text_size(px(12.))
                        .child(marker(if c.status == Status::Restarting {
                            AMBER
                        } else {
                            0x99999e
                        }))
                        .child(div().opacity(0.72).child(c.name))
                        .child(div().ml_auto().opacity(0.72).child(c.status.label()))
                }),
        )
}

fn action(title: &'static str, shortcut: &'static str, command: Command) -> impl IntoElement {
    row()
        .id(title)
        .mx(px(-8.))
        .px(px(8.))
        .h(px(ACTION))
        .rounded(px(6.))
        .hover(|el| el.bg(rgb(0x1674df)).text_color(rgb(0xffffff)))
        .on_click(move |_, window, cx| {
            if matches!(command, Command::Pause) {
                run_command(command, cx);
            } else {
                window.remove_window();
                cx.defer(move |cx| run_command(command, cx));
            }
        })
        .child(title)
        .child(div().ml_auto().opacity(0.72).child(shortcut))
}

impl Render for TrayPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let monitor = self.monitor.read(cx);
        let s = monitor.current();
        let paused = monitor.paused;
        let host = monitor.lab.current();
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let header = line(HEADER)
            .gap(px(7.))
            .child(marker(if paused { AMBER } else { GREEN }))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .max_w(px(145.))
                    .truncate()
                    .child(host.name.clone()),
            )
            .child(div().opacity(0.7).child("데모"))
            .child(
                div()
                    .ml_auto()
                    .opacity(0.68)
                    .text_size(px(12.))
                    .child(if paused {
                        "일시 정지됨"
                    } else {
                        "최근 1분"
                    }),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .px(px(15.))
            .bg(rgba(if dark { 0x242426db } else { 0xf8f8fada }))
            .text_size(px(13.))
            .text_color(rgb(if dark { 0xececee } else { 0x202024 }))
            .track_focus(&self.focus)
            .on_key_down(|e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" {
                    window.remove_window();
                }
            })
            .on_action(|_: &Close, window, _| window.remove_window())
            .child(header)
            .child(metric("CPU", format!("{:.0}%", s.cpu), monitor, |s| s.cpu))
            .child(metric(
                "온도",
                format!("{:.0}°C", s.temperature),
                monitor,
                |s| s.temperature,
            ))
            .child(metric(
                "메모리",
                format!(
                    "{:.1} / {} GiB",
                    s.ram_percent() * host.ram as f32 / 100.,
                    host.ram
                ),
                monitor,
                Sample::ram_percent,
            ))
            .child(disks(monitor))
            .child(
                line(ROW)
                    .child(label("네트워크"))
                    .child(format!("↓ {:.1} MB/s", s.rx))
                    .child(div().ml_auto().child(format!("↑ {:.1} MB/s", s.tx))),
            )
            .child(docker(monitor))
            .child(div().h(px(5.)))
            .child(action("대시보드 열기", "⌘1", Command::Open))
            .child(action("설정…", "⌘,", Command::Settings))
            .child(action("대시보드 닫기", "", Command::Close))
            .child(action(
                if paused {
                    "갱신 재개"
                } else {
                    "갱신 일시 정지"
                },
                "",
                Command::Pause,
            ))
            .child(div().my(px(5.)).h(px(1.)).bg(rgba(DIVIDER)))
            .child(action("Home Server 미리보기 종료", "⌘Q", Command::Quit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tray_rect(x: f64, y: f64, width: u32, height: u32) -> Rect {
        let mut rect = Rect::default();
        rect.position.x = x;
        rect.position.y = y;
        rect.size.width = width;
        rect.size.height = height;
        rect
    }

    #[test]
    fn retina_tray_pixels_are_centered_in_screen_points() {
        let screen = DisplayFrame {
            x: 0.,
            y: 0.,
            width: 1800.,
            height: 1169.,
        };
        let visible = Bounds::new(point(px(0.), px(39.)), size(px(1800.), px(1100.)));
        let panel = screen
            .panel_at(tray_rect(2528., 0., 328, 78), visible)
            .unwrap();
        assert_eq!(panel.center().x, px(1346.));
        assert_eq!(panel.top(), px(44.));
        // macOS가 가려진 메뉴 막대 항목을 화면 아래로 옮길 수 있다.
        assert!(
            screen
                .panel_at(tray_rect(0., 2338., 328, 78), visible)
                .is_none()
        );
        assert!(screen.panel_at(Rect::default(), visible).is_none());
    }

    #[test]
    fn external_display_uses_its_own_origin_and_respects_dock_edges() {
        let screen = DisplayFrame {
            x: -1440.,
            y: 120.,
            width: 1440.,
            height: 900.,
        };
        let visible = Bounds::new(point(px(64.), px(24.)), size(px(1376.), px(876.)));
        let left = screen
            .panel_at(tray_rect(-1440., 120., 140, 24), visible)
            .unwrap();
        let right = screen
            .panel_at(tray_rect(-140., 120., 140, 24), visible)
            .unwrap();
        assert_eq!(left.left(), visible.left() + px(6.));
        assert_eq!(right.right(), visible.right() - px(6.));
        assert_eq!(right.top(), px(29.));
        assert!(
            screen
                .panel_at(tray_rect(20., 120., 140, 24), visible)
                .is_none()
        );
    }

    #[test]
    fn auto_hidden_menu_still_leaves_room_for_the_clicked_item() {
        let screen = DisplayFrame {
            x: 0.,
            y: 0.,
            width: 1440.,
            height: 900.,
        };
        let visible = Bounds::new(point(px(0.), px(0.)), size(px(1440.), px(900.)));
        let panel = screen
            .panel_at(tray_rect(1620., 0., 240, 48), visible)
            .unwrap();
        assert_eq!(panel.center().x, px(870.));
        assert_eq!(panel.top(), px(29.));
    }
}
