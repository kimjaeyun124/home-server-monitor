use crate::{
    Close, Command, Session,
    monitor::{Monitor, Sample, Status},
    run_command,
};
use gpui::{
    App, Bounds, DisplayId, Div, Entity, FocusHandle, FontWeight, Image, ImageFormat, KeyDownEvent,
    PathBuilder, Pixels, Window, WindowAppearance, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, canvas, div, fill, img, point, prelude::*, px, relative, rgb, rgba,
    size, svg,
};
use std::sync::Arc;
use tray_icon::Rect;

const WIDTH: f32 = 352.;
const SAMPLES: usize = 60;
const HEADER: f32 = 60.;
const METRIC_ROW: f32 = 32.;
const METRIC_PAD: f32 = 5.;
const LABEL: f32 = 78.;
const DISKS: f32 = 50.;
const NETWORK: f32 = 36.;
const DOCKER: f32 = 36.;
const DOCKER_PAD: f32 = 8.;
const ISSUE: f32 = 24.;
const MAX_ISSUES: usize = 2;
const FOOTER: f32 = 106.;
const DIVIDER: u32 = 0x8293ad35;

struct TrayPanel {
    monitor: Entity<Monitor>,
    focus: FocusHandle,
    icon: Arc<Image>,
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
    let height = HEADER
        + 3. * METRIC_ROW
        + 2. * METRIC_PAD
        + DISKS
        + NETWORK
        + DOCKER
        + ISSUE * MAX_ISSUES as f32
        + DOCKER_PAD
        + FOOTER;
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
    let Some((display_id, mut bounds)) = placement(rect, cx) else {
        return;
    };
    let session = cx.global_mut::<Session>();
    if session.panel_opening {
        return;
    }
    session.panel_opening = true;
    let monitor = session.monitor.clone();
    let host = monitor.read(cx).lab.current();
    let issues = if host.docker {
        (host.containers.len() - host.running_count()).min(MAX_ISSUES)
    } else {
        0
    };
    bounds.size.height -= px(ISSUE * (MAX_ISSUES - issues) as f32);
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
            TrayPanel {
                monitor,
                focus,
                icon: Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../icons/sidebar.png").to_vec(),
                )),
            }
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

#[derive(Clone, Copy)]
struct Palette {
    background: u32,
    surface: u32,
    text: u32,
    muted: u32,
    blue: u32,
    orange: u32,
    green: u32,
}

impl Palette {
    fn new(dark: bool) -> Self {
        let color = |day, night| if dark { night } else { day };
        Self {
            background: color(0xeff4fa, 0x171f2e),
            surface: color(0xffffff, 0x243146),
            text: color(0x17243b, 0xf1f5ff),
            muted: color(0x51617a, 0xaebfd7),
            blue: color(0x2262d2, 0x72c5ff),
            orange: color(0xaa4b09, 0xffb665),
            green: color(0x087655, 0x54daaa),
        }
    }
}

fn icon(path: &str, color: u32) -> gpui::Svg {
    let svg_data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#
    );
    svg()
        .data(svg_data.as_bytes())
        .size(px(16.))
        .flex_shrink_0()
        .text_color(rgb(color))
}

fn caption(text: impl Into<gpui::SharedString>, color: u32) -> Div {
    div()
        .text_color(rgb(color))
        .text_size(px(12.))
        .child(text.into())
}

fn sparkline(values: Vec<f32>, min_span: f32, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let Some(&first) = values.first() else { return };
            // 최근 구간의 추이를 확대하되 작은 변동이 그래프 전체를 채우지 않도록 한다.
            let (low, high) = values
                .iter()
                .fold((first, first), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            let span = (high - low).max(min_span);
            let floor = ((high + low - span) * 0.5).max(0.);
            let mut line = PathBuilder::stroke(px(1.4));
            let mut end = b.center();
            for (i, v) in values.iter().enumerate() {
                let x = b.left()
                    + (b.size.width - px(3.)) * (i as f32 / (values.len() - 1).max(1) as f32);
                let y = b.bottom() - px(3.) - (b.size.height - px(6.)) * ((v - floor) / span);
                end = point(x, y);
                if i == 0 {
                    line.move_to(end);
                } else {
                    line.line_to(end);
                }
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, rgb(color));
            }
            let dot = Bounds::centered_at(end, size(px(4.5), px(4.5)));
            window.paint_quad(fill(dot, rgb(color)).corner_radii(px(2.25)));
        },
    )
    .w_full()
    .h(px(24.))
}

fn metric_label(path: &str, name: &'static str, colors: Palette) -> Div {
    row()
        .w(px(LABEL))
        .gap(px(8.))
        .child(icon(path, colors.muted).size(px(15.)))
        .child(div().font_weight(FontWeight::MEDIUM).child(name))
}

fn metrics(model: &Monitor, colors: Palette) -> Div {
    let sample = model.current();
    let [temperature, cpu, memory, ..] = model.readings();
    let ram = model.lab.current().ram;
    let start = model.samples.len().saturating_sub(SAMPLES);
    let metric = |name, path: &str, value: String, high, get: fn(Sample) -> f32, span| {
        let values = model.samples.range(start..).copied().map(get).collect();
        row()
            .h(px(METRIC_ROW))
            .child(metric_label(path, name, colors))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(sparkline(values, span, colors.blue)),
            )
            .child(
                div()
                    .w(px(106.))
                    .text_right()
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(high, |v| v.text_color(rgb(colors.orange)))
                    .child(value),
            )
    };
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .px(px(10.))
        .py(px(METRIC_PAD))
        .rounded(px(12.))
        .bg(rgb(colors.surface))
        .child(metric(
            "CPU",
            "M5 5h14v14H5z M9 9h6v6H9z M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3",
            format!("{:.0}%", sample.cpu),
            cpu.high(),
            |s| s.cpu,
            45.,
        ))
        .child(metric(
            "온도",
            "M9 14V5a3 3 0 0 1 6 0v9a5 5 0 1 1-6 0 M12 8v10 M18 5h3 M18 9h2",
            format!("{:.0}°C", sample.temperature),
            temperature.high(),
            |s| s.temperature,
            22.,
        ))
        .child(metric(
            "메모리",
            "M2 5h20v12H2z M6 9v4m4-4v4m4-4v4m4-4v4 M5 17v3m5-3v3m5-3v3m4-3v3",
            format!(
                "{:.1} / {ram} GiB",
                sample.ram_percent() * ram as f32 / 100.
            ),
            memory.high(),
            Sample::ram_percent,
            20.,
        ))
}

fn resources(model: &Monitor, colors: Palette) -> Div {
    let sample = model.current();
    let disks = row()
        .h(px(DISKS))
        .gap(px(20.))
        .pt(px(6.))
        .children(model.disks().into_iter().map(|disk| {
            let ratio = disk.used as f32 / disk.total as f32;
            let warning = ratio >= model.disk_alert as f32 / 100.;
            let accent = if warning { colors.orange } else { colors.blue };
            let glyph = if disk.mount == "/" {
                "M2 14l3-10h14l3 10v6H2z M2 14h20 M6 17h1 M10 17h1"
            } else {
                concat!(
                    "M4 6a8 3.5 0 1 0 16 0a8 3.5 0 1 0-16 0v12a8 3.5 0 0 0 16 0V6",
                    " M4 12a8 3.5 0 0 0 16 0"
                )
            };
            let heading = row()
                .gap(px(6.))
                .child(icon(glyph, colors.muted).size(px(15.)))
                .child(caption(disk.name, colors.muted))
                .child(
                    div()
                        .ml_auto()
                        .font_weight(FontWeight::MEDIUM)
                        .when(warning, |v| v.text_color(rgb(accent)))
                        .child(format!("{:.0}%", ratio * 100.)),
                );
            let track = div().h(px(4.)).rounded_full().bg(rgba(0x8a9eb735)).child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(rgb(accent))
                    .w(relative(ratio)),
            );
            div()
                .id(disk.mount)
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(heading)
                .child(track)
                .tooltip(move |_, cx| {
                    let usage = format!("{} / {} GB", disk.used, disk.total);
                    let detail = format!("{} 디스크 · {} · {usage}", disk.name, disk.mount);
                    cx.new(|_| Hint(detail.into())).into()
                })
        }));
    let speed = |arrow, value| {
        row()
            .gap(px(4.))
            .child(icon(arrow, colors.blue).size(px(14.)))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{value:.1}")),
            )
            .child(caption("MB/s", colors.muted).text_size(px(11.)))
    };
    let network = row()
        .h(px(NETWORK))
        .justify_between()
        .child(metric_label(
            "M5 4h14v7H5z M12 11v5 M3 16h18 M5 16v4 M19 16v4 M12 16v4",
            "네트워크",
            colors,
        ))
        .child(speed("M12 3v18m-7-7 7 7 7-7", sample.rx))
        .child(speed("M12 21V3m-7 7 7-7 7 7", sample.tx));
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .px(px(9.))
        .child(disks)
        .child(network)
}

fn docker(model: &Monitor, colors: Palette) -> Div {
    let host = model.lab.current();
    let total = host.containers.len();
    let running = host.running_count();
    let summary = if !host.docker {
        "미설치".into()
    } else if total == 0 {
        "컨테이너 없음".into()
    } else {
        format!("{total}개 중 {running}개 실행 중")
    };
    div()
        .flex()
        .flex_col()
        .pb(px(DOCKER_PAD))
        .px(px(9.))
        .flex_shrink_0()
        .child(div().h(px(1.)).bg(rgba(DIVIDER)))
        .child(
            row()
                .h(px(DOCKER - 1.))
                .gap(px(8.))
                .child(icon(
                    "m12 2 9 5v10l-9 5-9-5V7z M3 7l9 5 9-5 M12 12v10 M7.5 4.5l9 5",
                    colors.muted,
                ))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Docker"))
                .child(
                    caption(
                        summary,
                        if host.docker && total > 0 && running == total {
                            colors.green
                        } else {
                            colors.muted
                        },
                    )
                    .ml_auto(),
                ),
        )
        .children(
            host.containers
                .iter()
                .filter(|c| host.docker && c.status != Status::Running)
                .take(MAX_ISSUES)
                .map(|c| {
                    let restarting = c.status == Status::Restarting;
                    let accent = if restarting {
                        colors.orange
                    } else {
                        colors.muted
                    };
                    let glyph = if restarting {
                        "M3 11a9 9 0 1 1 2 7M3 5v6h6"
                    } else {
                        "M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0 M10 10h4v4h-4z"
                    };
                    row()
                        .h(px(ISSUE))
                        .pl(px(24.))
                        .gap(px(6.))
                        .child(div().flex_1().truncate().text_size(px(12.)).child(c.name))
                        .child(icon(glyph, accent).size(px(13.)))
                        .child(caption(c.status.label(), accent))
                }),
        )
}

fn action(title: &'static str, command: Command) -> gpui::Stateful<Div> {
    row()
        .id(title)
        .role(gpui::Role::Button)
        .aria_label(title)
        .cursor_pointer()
        .on_click(move |_, window, cx| {
            if matches!(command, Command::Pause) {
                run_command(command, cx);
            } else {
                window.remove_window();
                cx.defer(move |cx| run_command(command, cx));
            }
        })
}

struct Hint(gpui::SharedString);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        caption(self.0.clone(), 0xffffff)
            .bg(rgb(0x353943))
            .px(px(9.))
            .py(px(5.))
            .rounded(px(6.))
            .shadow_sm()
    }
}

fn footer(colors: Palette) -> Div {
    let item = |title, shortcut, command| {
        action(title, command)
            .h(px(29.))
            .rounded(px(6.))
            .px(px(10.))
            .hover(|s| s.bg(rgb(colors.blue).alpha(0.14)))
            .child(title)
            .child(caption(shortcut, colors.muted).ml_auto())
    };
    let rule = || div().mx(px(10.)).h(px(1.)).bg(rgba(DIVIDER));
    div()
        .flex()
        .flex_col()
        .mx(px(-1.))
        .h(px(FOOTER))
        .flex_shrink_0()
        .child(rule().mb(px(4.)))
        .child(item("대시보드 열기", "⌘1", Command::Open))
        .child(item("대시보드 닫기", "", Command::Close))
        .child(rule().my(px(4.)))
        .child(item("Home Server 미리보기 종료", "⌘Q", Command::Quit))
}

impl Render for TrayPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let monitor = self.monitor.read(cx);
        let paused = monitor.paused;
        let host = monitor.lab.current();
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let colors = Palette::new(dark);
        let bg = colors.background;
        let tool = |title, command, path, active: bool| {
            action(title, command)
                .size(px(30.))
                .justify_center()
                .rounded_full()
                .bg(if active {
                    rgb(colors.orange).alpha(0.15)
                } else {
                    rgb(colors.surface)
                })
                .hover(|r| r.bg(rgba(0x8a92a03d)))
                .tooltip(move |_, cx| cx.new(|_| Hint(title.into())).into())
                .child(icon(
                    path,
                    if active { colors.orange } else { colors.muted },
                ))
        };
        let logo = row()
            .size(px(32.))
            .relative()
            .mr(px(3.))
            .rounded(px(10.))
            .bg(rgb(if dark { 0x000000 } else { 0xffffff }))
            .child(img(self.icon.clone()).size_full())
            .child(
                div()
                    .absolute()
                    .right(px(-2.))
                    .bottom(px(-2.))
                    .rounded_full()
                    .size(px(12.))
                    .border_2()
                    .border_color(rgb(bg))
                    .bg(rgb(if paused { colors.orange } else { colors.green })),
            );
        let name = host.name.clone();
        let title = row()
            .gap(px(7.))
            .child(
                div()
                    .truncate()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .id("host-name")
                    .child(name.clone())
                    .tooltip(move |_, cx| cx.new(|_| Hint(name.clone().into())).into()),
            )
            .child(
                caption("데모", colors.blue)
                    .text_size(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .rounded(px(5.))
                    .px(px(5.))
                    .py(px(1.))
                    .flex_shrink_0()
                    .bg(rgb(colors.blue).alpha(0.12)),
            );
        let subtitle = row()
            .gap(px(5.))
            .child(caption(host.kind, colors.muted).truncate())
            .child(caption("·", colors.muted))
            .child(
                caption(
                    if paused {
                        "일시 정지됨"
                    } else {
                        "최근 1분"
                    },
                    if paused { colors.orange } else { colors.muted },
                )
                .flex_shrink_0(),
            );
        let pause = if paused {
            tool("갱신 재개", Command::Pause, "M7 4v16l13-8z", true)
        } else {
            tool("갱신 일시 정지", Command::Pause, "M8 5v14M16 5v14", false)
        };
        let gear = concat!(
            "M9 4l1-2h4l1 2 2 1 2-.3 2 3.5-1.5 1.7v4.2l1.5 1.7-2 3.5-2-.3-2 1-1 2h-4l-1-2-2-1-2 .3",
            "-2-3.5 1.5-1.7V9.9L3 8.2l2-3.5L7 5z M15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0"
        );
        let header = row()
            .h(px(HEADER))
            .px(px(6.))
            .gap(px(8.))
            .flex_shrink_0()
            .child(logo)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(title)
                    .child(subtitle),
            )
            .child(pause)
            .child(tool("설정 열기  ⌘,", Command::Settings, gear, false));
        div()
            .size_full()
            .flex()
            .flex_col()
            .px(px(12.))
            .bg(rgb(bg).alpha(if dark { 0.91 } else { 0.975 }))
            .text_size(px(13.))
            .text_color(rgb(colors.text))
            .track_focus(&self.focus)
            .on_key_down(|e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" {
                    window.remove_window();
                }
            })
            .on_action(|_: &Close, window, _| window.remove_window())
            .child(header)
            .child(metrics(monitor, colors))
            .child(resources(monitor, colors))
            .child(docker(monitor, colors))
            .child(footer(colors))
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
