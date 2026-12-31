use crate::{
    Close, Command, DashboardTarget, Session, dashboard_window,
    monitor::{Monitor, Sample, Status},
    proxmox_targets::{
        Guest,
        management::{Client, Item},
    },
    run_command, show_dashboard,
    ssh::node::Space,
    ubuntu::{Failure, INTERVAL, Live, clock, value},
};
use gpui::{
    App, Bounds, DisplayId, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, PathBuilder,
    Pixels, Window, WindowAppearance, WindowBackgroundAppearance, WindowBounds, WindowKind,
    WindowOptions, canvas, div, linear_color_stop, linear_gradient, point, prelude::*, px,
    relative, rgb, rgba, size, svg,
};
use std::sync::{Arc, Weak};
use tray_icon::Rect;

const WIDTH: f32 = 344.;
const SAMPLES: usize = 60;
const HEADER: f32 = 42.;
const CONNECTION_ROW: f32 = 76.;
const METRICS: f32 = 86.;
const GUEST_SUMMARY: f32 = 34.;
const LABEL: f32 = 90.;
const VALUE: f32 = 48.;
const DISK_ROW: f32 = 24.;
const NETWORK: f32 = 30.;
const RESOURCE_PAD: f32 = 6.;
const NODE_RESOURCES: f32 = 2. * RESOURCE_PAD + DISK_ROW + NETWORK;
const RANK_ROW: f32 = 24.;
const DOCKER: f32 = 33.;
const DOCKER_PAD: f32 = 8.;
const ISSUE: f32 = 22.;
const MAX_ISSUES: usize = 2;
const MENU_ROW: f32 = 28.;
const FOOTER: f32 = 2. * MENU_ROW + 11.;
const DIVIDER: u32 = 0x80808836;

struct TrayPanel {
    monitor: Entity<Monitor>,
    focus: FocusHandle,
    dashboard_open: bool,
    find_error: Option<&'static str>,
}

#[derive(Clone)]
pub(crate) struct GuestTarget {
    client: Weak<Client>,
    guest: Guest,
}

impl GuestTarget {
    pub(crate) fn validate(&self, m: &Monitor) -> Result<&Guest, &'static str> {
        let p = &m.pve;
        if !p.active
            || !p
                .client
                .as_ref()
                .is_some_and(|c| self.client.ptr_eq(&Arc::downgrade(c)))
        {
            return Err("Proxmox 연결이 바뀌었습니다.");
        }
        if m.paused {
            return Err("갱신을 재개해 주세요.");
        }
        if !p.current_inventory(m.paused) {
            return Err("서버 목록을 확인할 수 없습니다.");
        }
        if p.node.error.is_some()
            || p.node.expired()
            || p.node
                .latest
                .as_ref()
                .is_none_or(|s| s.node != self.guest.node)
        {
            return Err("본체 측정을 다시 확인해 주세요.");
        }
        if p.snapshot_job.is_some() || p.busy.is_some_and(|job| job != "목록 갱신 중") {
            return Err("서버 작업이 끝나면 다시 시도하세요.");
        }
        // 순위는 갱신마다 바뀐다. 행에 표시했던 게스트가 그대로인지 확인한다.
        if !p.items.iter().any(|item| item.guest == self.guest) {
            return Err("게스트가 사라졌거나 바뀌었습니다.");
        }
        Ok(&self.guest)
    }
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

fn metrics_height(disks: usize, issues: usize) -> f32 {
    HEADER
        + METRICS
        + 2. * RESOURCE_PAD
        + disks as f32 * DISK_ROW
        + NETWORK
        + DOCKER
        + ISSUE * issues as f32
        + if issues > 0 { DOCKER_PAD } else { 0. }
        + FOOTER
}

fn panel_height(m: &Monitor) -> Pixels {
    if m.pve.active {
        let content = if let Some(sample) = m.pve.node.latest.as_deref() {
            METRICS + NODE_RESOURCES + GUEST_SUMMARY + leaders(&m.pve.items, &sample.node).height()
        } else {
            CONNECTION_ROW
        };
        return px(HEADER + content + FOOTER);
    }
    if let Some(live) = &m.live {
        let Some(snapshot) = &live.latest else {
            return px(HEADER + CONNECTION_ROW + FOOTER);
        };
        let issues = snapshot
            .containers()
            .iter()
            .filter(|c| c.state != "running")
            .take(MAX_ISSUES)
            .count();
        return px(metrics_height(snapshot.disks().len().min(2), issues));
    }
    let host = m.lab.current();
    let issues = if host.docker {
        (host.containers.len() - host.running_count()).min(MAX_ISSUES)
    } else {
        0
    };
    px(metrics_height(m.disks().len(), issues))
}

fn panel_bounds(center: f32, bar: f32, visible: Bounds<Pixels>) -> Bounds<Pixels> {
    // 연결이 복구되어 패널이 커져도 같은 위치에서 아래로 펼칠 공간을 확보한다.
    let height = metrics_height(2, MAX_ISSUES);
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
    bounds.size.height = panel_height(monitor.read(cx));
    let dashboard_open = dashboard_window(cx).is_some();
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
            cx.observe_in(&monitor, window, |_, monitor, window, cx| {
                let height = panel_height(monitor.read(cx));
                if window.viewport_size().height != height {
                    window.resize(size(px(WIDTH), height));
                }
                window.refresh();
                cx.notify();
            })
            .detach();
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
                dashboard_open,
                find_error: None,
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
            background: color(0xfcfcfe, 0x25262a),
            text: color(0x1d1d1f, 0xf5f5f7),
            muted: color(0x62636b, 0xb9bac1),
            blue: color(0x0877eb, 0x53acff),
            orange: color(0xa95208, 0xffb45e),
            green: color(0x178345, 0x36c970),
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

pub(crate) fn sparkline(values: Vec<f32>, min_span: f32, color: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            if values.len() < 2 {
                return;
            }
            let first = values[0];
            // 최근 구간의 추이를 확대하되 작은 변동이 그래프 전체를 채우지 않도록 한다.
            let (low, high) = values
                .iter()
                .fold((first, first), |(lo, hi), &v| (lo.min(v), hi.max(v)));
            let span = (high - low).max(min_span);
            let floor = ((high + low - span) * 0.5).max(0.);
            let mut line = PathBuilder::stroke(px(1.35));
            let mut fill = PathBuilder::fill();
            fill.move_to(b.bottom_left());
            for (i, v) in values.iter().enumerate() {
                let x = b.left() + b.size.width * (i as f32 / (values.len() - 1).max(1) as f32);
                let y = b.bottom() - px(3.) - (b.size.height - px(6.)) * ((v - floor) / span);
                let end = point(x, y);
                fill.line_to(end);
                if i == 0 {
                    line.move_to(end);
                } else {
                    line.line_to(end);
                }
            }
            fill.line_to(b.bottom_right());
            fill.close();
            if let Ok(path) = fill.build() {
                window.paint_path(
                    path,
                    linear_gradient(
                        180.,
                        linear_color_stop(rgb(color).alpha(0.19), 0.),
                        linear_color_stop(rgb(color).alpha(0.), 1.),
                    ),
                );
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .w_full()
    .h(px(22.))
}

fn metric_label(name: impl Into<gpui::SharedString>, colors: Palette) -> Div {
    div()
        .w(px(LABEL))
        .text_color(rgb(colors.muted))
        .child(name.into())
}

fn reading(value: String, high: bool, colors: Palette) -> Div {
    div()
        .w(px(VALUE))
        .text_right()
        .when(high, |v| v.text_color(rgb(colors.orange)))
        .child(value)
}

fn metrics(model: &Monitor, colors: Palette) -> Div {
    let sample = model.current();
    let [temperature, cpu, memory, ..] = model.readings();
    let ram = model.lab.current().ram;
    let start = model.samples.len().saturating_sub(SAMPLES);
    let metric = |name: &'static str,
                  value: String,
                  unit: String,
                  high: bool,
                  get: fn(Sample) -> f32,
                  span| {
        let values = model.samples.range(start..).copied().map(get).collect();
        let ink = if high { colors.orange } else { colors.text };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .child(caption(name, colors.muted))
            .child(
                row()
                    .h(px(27.))
                    .gap(px(3.))
                    .whitespace_nowrap()
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(ink))
                            .child(value),
                    )
                    .child(caption(unit, if high { ink } else { colors.muted }).mt(px(4.))),
            )
            .child(sparkline(values, span, colors.blue))
    };
    row()
        .flex_shrink_0()
        .h(px(METRICS))
        .gap(px(20.))
        .border_b_1()
        .border_color(rgba(DIVIDER))
        .child(metric(
            "CPU",
            format!("{:.0}", sample.cpu),
            "%".into(),
            cpu.high(),
            |s| s.cpu,
            45.,
        ))
        .child(metric(
            "온도",
            format!("{:.0}", sample.temperature),
            "°C".into(),
            temperature.high(),
            |s| s.temperature,
            22.,
        ))
        .child(
            metric(
                "메모리",
                format!("{:.1}", sample.ram_percent() * ram as f32 / 100.),
                format!("/ {ram} GiB"),
                memory.high(),
                Sample::ram_percent,
                20.,
            )
            .min_w(px(104.)),
        )
}

fn resources(model: &Monitor, colors: Palette) -> Div {
    let sample = model.current();
    let disks = model.disks().into_iter().map(|disk| {
        let ratio = disk.used as f32 / disk.total as f32;
        let warning = ratio >= model.disk_alert as f32 / 100.;
        let bar = div()
            .flex_1()
            .h(px(4.))
            .rounded_full()
            .bg(rgba(0x88888e35))
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .bg(rgb(if warning { colors.orange } else { colors.muted }))
                    .w(relative(ratio)),
            );
        row()
            .id(disk.mount)
            .h(px(DISK_ROW))
            .child(metric_label(format!("{} 디스크", disk.name), colors))
            .child(bar)
            .child(reading(format!("{:.0}%", ratio * 100.), warning, colors))
            .tooltip(move |_, cx| {
                let usage = format!("{} / {} GB", disk.used, disk.total);
                let detail = format!("{} 디스크 · {} · {usage}", disk.name, disk.mount);
                cx.new(|_| Hint(detail.into())).into()
            })
    });
    let speed = |arrow, value| {
        row()
            .gap(px(4.))
            .child(icon(arrow, colors.muted).size(px(14.)))
            .child(div().w(px(28.)).text_right().child(format!("{value:.1}")))
            .child(caption("MB/s", colors.muted))
    };
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .py(px(RESOURCE_PAD))
        .children(disks)
        .child(
            row()
                .h(px(NETWORK))
                .justify_between()
                .child(metric_label("네트워크", colors))
                .child(speed("M12 3v18m-7-7 7 7 7-7", sample.rx))
                .child(speed("M12 21V3m-7 7 7-7 7 7", sample.tx)),
        )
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
        .when(host.docker && running < total, |v| v.pb(px(DOCKER_PAD)))
        .flex_shrink_0()
        .child(div().h(px(1.)).bg(rgba(DIVIDER)))
        .child(
            row()
                .h(px(DOCKER - 1.))
                .child(div().font_weight(FontWeight::MEDIUM).child("Docker"))
                .child(caption(summary, colors.muted).ml_auto()),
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
                    row()
                        .h(px(ISSUE))
                        .gap(px(7.))
                        .child(
                            div()
                                .size(px(5.))
                                .rounded_full()
                                .bg(rgb(accent))
                                .flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .child(c.name.to_string()),
                        )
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
            if matches!(command, Command::PauseFromMenu) {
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
            .bg(rgb(0x363638))
            .px(px(9.))
            .py(px(5.))
            .rounded(px(6.))
            .shadow_sm()
    }
}

fn footer(colors: Palette, dashboard_open: bool, find_error: Option<&'static str>) -> Div {
    let open = if dashboard_open {
        "대시보드 보기"
    } else {
        "대시보드 열기"
    };
    let item = |title, command| {
        action(title, command)
            .h(px(MENU_ROW))
            .rounded(px(6.))
            .px(px(10.))
            .hover(|s| s.bg(rgba(0x88888e2b)))
    };
    div()
        .flex()
        .flex_col()
        .mx(px(-10.))
        .pb(px(5.))
        .flex_shrink_0()
        .child(div().mx(px(10.)).h(px(1.)).bg(rgba(DIVIDER)).mb(px(5.)))
        .child(
            item(open, Command::Open).child(open).child(
                caption(
                    find_error.unwrap_or("⌘1"),
                    if find_error.is_some() {
                        colors.orange
                    } else {
                        colors.muted
                    },
                )
                .ml_auto(),
            ),
        )
        .child(
            item("Home Server 미리보기 종료", Command::Quit)
                .child("Home Server 미리보기 종료")
                .child(caption("⌘Q", colors.muted).ml_auto()),
        )
}

fn connection_row(error: Option<Failure>, paused: bool, colors: Palette) -> Div {
    const RETRY: &str = "M3 11a9 9 0 0 1 15-6l3 3m0-6v6h-6 M21 13a9 9 0 0 1-15 6l-3-3m0 6v-6h6";
    const LOCK: &str = "M5 10h14v11H5z M8 10V7a4 4 0 0 1 8 0v3 M12 14v3";
    const CLOCK: &str = "M3 12a9 9 0 1 0 18 0 9 9 0 1 0-18 0 M12 7v5l3 2";
    let (path, title, hint): (&str, gpui::SharedString, &str) = match error {
        _ if paused => (
            "M8 5v14M16 5v14",
            "갱신을 멈췄습니다".into(),
            "상단의 재생 버튼으로 다시 시작하세요.",
        ),
        None => (
            CLOCK,
            "첫 측정값을 기다리고 있습니다".into(),
            "응답이 도착하면 사용량이 표시됩니다.",
        ),
        Some(Failure::Offline) => (
            RETRY,
            format!("{INTERVAL}초마다 다시 연결을 시도합니다").into(),
            "Tailscale과 G10 상태를 확인하세요.",
        ),
        Some(Failure::Interrupted) => (
            RETRY,
            "측정값 수신이 중단됐습니다".into(),
            "다음 갱신 때 자동으로 다시 시도합니다.",
        ),
        Some(Failure::NotReady) => (
            CLOCK,
            "서버 정보가 아직 없습니다".into(),
            "수집이 끝나면 자동으로 표시됩니다.",
        ),
        Some(Failure::UnexpectedStatus(code)) => (
            RETRY,
            format!("측정 API 응답 오류 · HTTP {code}").into(),
            "G10 에이전트의 API 주소를 확인하세요.",
        ),
        Some(Failure::Oversize) => (
            RETRY,
            "측정값이 수신 한도를 넘었습니다".into(),
            "G10 응답 크기가 2 MiB를 초과했습니다.",
        ),
        Some(Failure::Stale) => (
            CLOCK,
            "측정 시각이 맞지 않습니다".into(),
            "G10의 시계와 수집 상태를 확인하세요.",
        ),
        Some(Failure::Profile) => (
            LOCK,
            "G10 등록 정보가 변경됐습니다".into(),
            "기존 앱에서 활성 서버를 확인하세요.",
        ),
        Some(Failure::Keychain) => (
            LOCK,
            "키체인을 열 수 없습니다".into(),
            "G10 토큰과 키체인 접근 권한을 확인하세요.",
        ),
        Some(Failure::Auth) => (
            LOCK,
            "인증이 거부됐습니다".into(),
            "기존 앱에서 G10 토큰을 확인하세요.",
        ),
        Some(Failure::Invalid) => (
            RETRY,
            "측정값 형식이 맞지 않습니다".into(),
            "G10의 Ubuntu 에이전트를 확인하세요.",
        ),
    };
    let accent = if paused || error.is_some() {
        colors.orange
    } else {
        colors.blue
    };
    row()
        .h(px(CONNECTION_ROW))
        .gap(px(11.))
        .child(
            row()
                .size(px(34.))
                .flex_shrink_0()
                .justify_center()
                .rounded(px(10.))
                .bg(rgb(accent).alpha(0.12))
                .child(icon(path, accent).size(px(18.))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(caption(hint, colors.muted)),
        )
}

fn resource_graphs(
    m: &Monitor,
    colors: Palette,
    metrics: [Option<f32>; 3],
    series: impl Fn(usize) -> Vec<f32>,
) -> Div {
    let tiles = [
        ("CPU", "%", 45., m.cpu_alert),
        ("온도", "°C", 22., m.temperature_alert),
        ("메모리", "%", 20., m.memory_alert),
    ];
    row()
        .h(px(METRICS))
        .gap(px(15.))
        .border_b_1()
        .border_color(rgba(DIVIDER))
        .children(
            tiles
                .into_iter()
                .enumerate()
                .map(|(i, (name, unit, span, limit))| {
                    let high = metrics[i].is_some_and(|v| v >= limit as f32);
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(3.))
                        .child(caption(name, colors.muted))
                        .child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(if high { colors.orange } else { colors.text }))
                                .child(value(metrics[i], unit)),
                        )
                        .child(sparkline(series(i), span, colors.blue))
                }),
        )
}

fn root_disk(filesystems: &[Space]) -> Option<&Space> {
    filesystems
        .iter()
        .find(|s| s.name == "/" && s.total > 0 && s.used <= s.total)
}

fn node_resources(m: &Monitor, disks: &[Space], colors: Palette) -> Div {
    let root = root_disk(disks);
    let percent = root.map(|s| (s.used as f64 * 100. / s.total as f64) as f32);
    let high = percent.is_some_and(|p| p >= m.disk_alert as f32);
    let traffic = m.pve.node.traffic();
    let receive = crate::tray::transfer(traffic.map(|r| r[0]), "↓ ");
    let transmit = crate::tray::transfer(traffic.map(|r| r[1]), "↑ ");
    div()
        .flex()
        .flex_col()
        .h(px(NODE_RESOURCES))
        .py(px(RESOURCE_PAD))
        .child(
            row()
                .id("node-root")
                .h(px(DISK_ROW))
                .gap(px(8.))
                .child(metric_label("시스템  /", colors))
                .child(
                    div()
                        .flex_1()
                        .h(px(4.))
                        .rounded_full()
                        .bg(rgba(0x88888e35))
                        .when_some(percent, |r, p| {
                            r.child(
                                div()
                                    .h_full()
                                    .w(relative(p / 100.))
                                    .rounded_full()
                                    .bg(rgb(if high { colors.orange } else { colors.blue })),
                            )
                        }),
                )
                .child(reading(value(percent, "%"), high, colors))
                .when_some(root, |r, disk| {
                    let hint = format!(
                        "시스템 /   {:.1} / {:.1} GiB",
                        disk.used as f64 / 1073741824.,
                        disk.total as f64 / 1073741824.
                    );
                    r.tooltip(move |_, cx| cx.new(|_| Hint(hint.clone().into())).into())
                }),
        )
        .child(
            row()
                .h(px(NETWORK))
                .justify_between()
                .child(caption("네트워크", colors.muted))
                .child(receive)
                .child(transmit),
        )
}

struct Leaders<'a> {
    cpu: Option<(&'a Guest, f64)>,
    memory: Option<(&'a Guest, u64)>,
    running: usize,
    vm: usize,
    lxc: usize,
}

impl Leaders<'_> {
    fn height(&self) -> f32 {
        let rows = if self.cpu.is_none() && self.memory.is_none() {
            1.
        } else {
            2.
        };
        rows * RANK_ROW + RESOURCE_PAD
    }

    fn summary(&self) -> String {
        format!(
            "이 노드   VM {}  ·  LXC {}  ·  실행 {}",
            self.vm, self.lxc, self.running
        )
    }
}

fn leaders<'a>(items: &'a [Item], node: &str) -> Leaders<'a> {
    let on_node = items.iter().filter(|item| item.guest.node == node);
    let vm = on_node.clone().filter(|i| i.guest.kind == "qemu").count();
    let lxc = on_node.clone().count() - vm;
    let local = on_node.filter(|item| item.guest.status == "running");
    // CPU는 게스트 사용률, 메모리는 실제 사용량으로 비교하고 동률은 전체 개요와 같은 번호순이다.
    let cpu = local
        .clone()
        .filter_map(|i| Some((&i.guest, i.cpu.filter(|c| c.is_finite() && *c >= 0.)?)))
        .max_by(|(a, x), (b, y)| x.total_cmp(y).then_with(|| b.vmid.cmp(&a.vmid)));
    let memory = local
        .clone()
        .filter_map(|i| Some((&i.guest, i.mem?)))
        .max_by_key(|(guest, n)| (*n, std::cmp::Reverse(guest.vmid)));
    Leaders {
        cpu,
        memory,
        running: local.count(),
        vm,
        lxc,
    }
}

// 개요와 메뉴 막대 순위 모두 게스트 목록의 소수 첫째 자리 반올림을 따른다.
pub(crate) fn guest_usage_percent(ratio: f64) -> String {
    if !ratio.is_finite() || ratio < 0. {
        return "—".into();
    }
    if ratio >= 1e6 {
        return format!("{ratio:.2e}배");
    }
    let shown = (ratio.abs() * 1000.).round_ties_even() / 10.;
    if ratio > 0. && shown == 0. {
        "<0.1%".into()
    } else {
        format!("{shown:.1}%")
    }
}

fn node_leaders(
    best: &Leaders<'_>,
    colors: Palette,
    client: Option<&Arc<Client>>,
    cx: &Context<TrayPanel>,
) -> Div {
    let rows = div()
        .flex()
        .flex_col()
        .h(px(best.height()))
        .pb(px(RESOURCE_PAD));
    if best.cpu.is_none() && best.memory.is_none() {
        let text = if best.running == 0 {
            "이 노드에서 실행 중인 게스트가 없습니다."
        } else {
            "실행 게스트의 CPU·메모리 측정값이 없습니다."
        };
        return rows.justify_center().child(caption(text, colors.muted));
    }
    let metric = |id: &'static str, title: &'static str, reading: Option<(&Guest, String)>| {
        let line = row()
            .h(px(RANK_ROW))
            .gap(px(7.))
            .child(caption(title, colors.muted).w(px(65.)).flex_shrink_0());
        let Some((guest, amount)) = reading else {
            return line
                .child(caption("측정값 없음", colors.muted))
                .child(caption("—", colors.muted).ml_auto())
                .into_any_element();
        };
        let kind = if guest.kind == "qemu" { "VM" } else { "LXC" };
        let line = line
            .child(caption(format!("{kind} {}", guest.vmid), colors.blue).flex_shrink_0())
            .child(
                caption(guest.name.clone(), colors.text)
                    .min_w_0()
                    .truncate()
                    .flex_1(),
            )
            .child(
                caption(amount.clone(), colors.text)
                    .font_weight(FontWeight::MEDIUM)
                    .flex_shrink_0(),
            );
        let Some(client) = client else {
            return line.into_any_element();
        };
        let target = GuestTarget {
            client: Arc::downgrade(client),
            guest: guest.clone(),
        };
        let hint = format!("{}\n서버 목록에서 #{} 찾기", guest.label(), guest.vmid);
        line.id((gpui::ElementId::from(id), guest.label()))
            .role(gpui::Role::Button)
            .aria_label(format!("{title} · {amount} · {hint}"))
            .rounded(px(5.))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0x88888e2b)))
            .tooltip(move |_, cx| cx.new(|_| Hint(hint.clone().into())).into())
            .child(icon("M9 6l6 6-6 6", colors.blue).size(px(12.)))
            .on_click(cx.listener(move |this, _, window, cx| {
                match show_dashboard(DashboardTarget::FindGuest(target.clone()), cx) {
                    Ok(()) => window.remove_window(),
                    Err(reason) => {
                        this.find_error = Some(reason);
                        cx.notify();
                    }
                }
            }))
            .into_any_element()
    };
    let cpu = best.cpu.map(|(g, c)| (g, guest_usage_percent(c)));
    let memory = best.memory.map(|(g, n)| {
        let mib = n as f64 / 1048576.;
        (
            g,
            if mib >= 1024. {
                format!("{:.1} GiB", mib / 1024.)
            } else {
                format!("{mib:.0} MiB")
            },
        )
    });
    rows.child(metric("node-top-cpu", "CPU 1위", cpu))
        .child(metric("node-top-memory", "메모리 1위", memory))
}

fn node_panel(m: &Monitor, colors: Palette, cx: &Context<TrayPanel>) -> Div {
    let p = &m.pve;
    let (Some(metrics), Some(sample)) = (p.node.metrics(), p.node.latest.as_deref()) else {
        let (title, hint) = if let Some(message) = p.inventory_notice(m.paused) {
            message
        } else if p.client.is_none() {
            (
                "Proxmox 연결 설정",
                "설정에서 기본 서버 연결을 확인하세요.".into(),
            )
        } else if p.node.error.is_some() && p.updated.is_some() {
            (
                "본체 SSH 조회 실패",
                format!("게스트 목록 정상  ·  {}", p.summary()),
            )
        } else if p.updated.is_none() {
            (
                "서버 목록 확인 중",
                "목록을 받으면 본체를 측정합니다.".into(),
            )
        } else {
            ("본체 사용량 확인 중", p.summary())
        };
        let accent = if m.paused || p.error.is_some() || p.node.error.is_some() {
            colors.orange
        } else {
            colors.blue
        };
        return row()
            .h(px(CONNECTION_ROW))
            .gap(px(9.))
            .child(
                row()
                    .size(px(30.))
                    .rounded(px(9.))
                    .justify_center()
                    .flex_shrink_0()
                    .bg(rgb(accent).alpha(0.12))
                    .child(icon("M4 3h16v7H4z M4 14h16v7H4z M8 6v1 M8 17v1", accent)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        caption(title, colors.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.)),
                    )
                    .child(caption(hint, colors.muted)),
            );
    };
    let best = leaders(&p.items, &sample.node);
    let all = format!("전체 노드   ·   {}", p.summary());
    div()
        .flex()
        .flex_col()
        .w_full()
        .child(resource_graphs(m, colors, metrics, |i| {
            p.node.series[i].iter().copied().collect()
        }))
        .child(node_resources(m, &sample.filesystems, colors))
        .child(
            row()
                .h(px(GUEST_SUMMARY))
                .border_t_1()
                .border_color(rgba(DIVIDER))
                .justify_between()
                .child(
                    caption(best.summary(), colors.text)
                        .min_w_0()
                        .truncate()
                        .id("node-guests")
                        .tooltip(move |_, cx| cx.new(|_| Hint(all.clone().into())).into()),
                )
                .when_some(p.node.updated.clone(), |r, time| {
                    r.child(caption(format!("{time} 측정"), colors.muted).flex_shrink_0())
                }),
        )
        .child(node_leaders(&best, colors, p.client.as_ref(), cx))
}

fn live_panel(live: &Live, m: &Monitor, colors: Palette) -> Div {
    let Some(s) = &live.latest else {
        return connection_row(live.error, m.paused, colors);
    };
    let graphs = resource_graphs(m, colors, s.metrics(), |i| live.series(i));
    let [rx, tx] = s.traffic();
    div()
        .flex()
        .flex_col()
        .w_full()
        .child(graphs)
        .child(div().h(px(RESOURCE_PAD)))
        .children(s.disks().iter().take(2).map(|d| {
            let pct = d.usage.usage_percent;
            let warn = pct.is_some_and(|p| p >= m.disk_alert as f32);
            row()
                .h(px(DISK_ROW))
                .gap(px(8.))
                .child(
                    metric_label(
                        if d.mountpoint == "/" {
                            "시스템  /"
                        } else {
                            &d.mountpoint
                        }
                        .to_owned(),
                        colors,
                    )
                    .truncate(),
                )
                .child(
                    div()
                        .flex_1()
                        .h(px(4.))
                        .rounded_full()
                        .bg(rgba(0x88888e35))
                        .when_some(pct, |r, p| {
                            r.child(
                                div()
                                    .h_full()
                                    .w(relative(p.clamp(0., 100.) / 100.))
                                    .rounded_full()
                                    .bg(rgb(if warn { colors.orange } else { colors.blue })),
                            )
                        }),
                )
                .child(reading(value(pct, "%"), warn, colors))
        }))
        .child(
            row()
                .h(px(NETWORK))
                .justify_between()
                .child(caption("네트워크", colors.muted))
                .child(format!("↓ {rx}"))
                .child(format!("↑ {tx}")),
        )
        .child(div().h(px(RESOURCE_PAD)))
        .child(
            row()
                .h(px(DOCKER))
                .border_t_1()
                .border_color(rgba(DIVIDER))
                .child("Docker")
                .child(caption(s.docker_label(), colors.muted).ml_auto()),
        )
        .when(s.containers().iter().any(|c| c.state != "running"), |r| {
            r.pb(px(DOCKER_PAD))
        })
        .children(
            s.containers()
                .iter()
                .filter(|c| c.state != "running")
                .take(MAX_ISSUES)
                .map(|c| {
                    row()
                        .gap(px(8.))
                        .h(px(ISSUE))
                        .child(caption(c.name.clone(), colors.muted).truncate().flex_1())
                        .child(caption(
                            c.state_label().to_owned(),
                            if c.state == "restarting" {
                                colors.orange
                            } else {
                                colors.muted
                            },
                        ))
                }),
        )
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
        let tool = |title, command, path, active: bool| {
            action(title, command)
                .size(px(28.))
                .justify_center()
                .rounded(px(6.))
                .hover(|r| r.bg(rgba(0x8a92a03d)))
                .tooltip(move |_, cx| cx.new(|_| Hint(title.into())).into())
                .child(icon(
                    path,
                    if active { colors.orange } else { colors.muted },
                ))
        };
        let pve = monitor.pve.active.then_some(&monitor.pve);
        let live = monitor.live.as_ref().filter(|_| pve.is_none());
        let name = if let Some(p) = pve {
            p.name().to_string()
        } else if live.is_some() {
            "G10".to_string()
        } else {
            host.name.clone()
        };
        let detail = if pve.is_some() {
            "Proxmox VE".to_owned()
        } else if live.is_some() {
            "Ubuntu Server".to_owned()
        } else {
            format!("{name} · {}", host.kind)
        };
        let title = row()
            .flex_1()
            .min_w_0()
            .gap(px(8.))
            .id("host-name")
            .tooltip(move |_, cx| cx.new(|_| Hint(detail.clone().into())).into())
            .child(div().flex_shrink_0().size(px(7.)).rounded_full().bg(rgb(
                if paused
                    || pve.is_some_and(|p| p.error.is_some() || p.node.error.is_some())
                    || live.is_some_and(|l| l.error.is_some())
                {
                    colors.orange
                } else if pve.is_some_and(|p| p.node.latest.is_none())
                    || live.is_some_and(|l| l.latest.is_none())
                {
                    colors.blue
                } else {
                    colors.green
                },
            )))
            .child(
                div()
                    .truncate()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .when(pve.is_none_or(|p| p.client.is_some()), |v| {
                v.child(
                    caption(
                        if pve.is_some() {
                            "Proxmox"
                        } else if live.is_some() {
                            "Ubuntu"
                        } else {
                            "데모"
                        },
                        colors.muted,
                    )
                    .flex_shrink_0(),
                )
            });
        let refresh = if paused {
            tool("갱신 재개", Command::PauseFromMenu, "M7 4v16l13-8z", true)
        } else if live.is_some_and(Live::can_reconnect) && cx.global::<Session>().ubuntu.is_some() {
            row()
                .id("g10-retry")
                .role(gpui::Role::Button)
                .aria_label("G10 다시 연결")
                .cursor_pointer()
                .h(px(26.))
                .px(px(7.))
                .rounded(px(6.))
                .bg(rgb(colors.blue).alpha(0.12))
                .hover(move |s| s.bg(rgb(colors.blue).alpha(0.2)))
                .child(caption("다시 연결", colors.blue))
                .on_click(|_, _, cx| {
                    let m = cx.global::<Session>().monitor.read(cx);
                    if !m.paused && m.live.as_ref().is_some_and(Live::can_reconnect) {
                        crate::connect_ubuntu(cx);
                    }
                })
        } else {
            tool(
                "갱신 일시 정지",
                Command::PauseFromMenu,
                "M8 5v14M16 5v14",
                false,
            )
        };
        let gear = concat!(
            "M9 4l1-2h4l1 2 2 1 2-.3 2 3.5-1.5 1.7v4.2l1.5 1.7-2 3.5-2-.3-2 1-1 2h-4l-1-2-2-1-2 .3",
            "-2-3.5 1.5-1.7V9.9L3 8.2l2-3.5L7 5z M15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0"
        );
        let measurement = live.filter(|_| !paused).and_then(|l| l.latest.as_ref());
        let header = row()
            .h(px(HEADER))
            .gap(px(4.))
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgba(DIVIDER))
            .child(title.mr(px(8.)))
            .child(
                caption(
                    if let Some(p) = pve {
                        p.node_status(paused)
                    } else if let Some(live) = live {
                        live.status(paused)
                    } else if paused {
                        "일시 정지됨"
                    } else {
                        "최근 1분"
                    },
                    if paused
                        || pve.is_some_and(|p| p.error.is_some() || p.node.error.is_some())
                        || live.is_some_and(|l| l.error.is_some())
                    {
                        colors.orange
                    } else {
                        colors.muted
                    },
                )
                .mr(px(4.))
                .flex_shrink_0(),
            )
            .when_some(measurement, |row, s| {
                row.child(
                    caption(clock(s.collected_at), colors.muted)
                        .font_features(gpui::FontFeatures(vec![("tnum".into(), 1)].into()))
                        .flex_shrink_0()
                        .mr(px(4.))
                        .id("last-measurement")
                        .tooltip(|_, cx| cx.new(|_| Hint("마지막 측정 시각 (KST)".into())).into()),
                )
            })
            .child(refresh)
            .child(tool("설정 열기  ⌘,", Command::Settings, gear, false).mr(px(-6.)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .px(px(16.))
            .bg(rgb(colors.background).alpha(if dark { 0.88 } else { 0.94 }))
            .text_size(px(12.5))
            .text_color(rgb(colors.text))
            .track_focus(&self.focus)
            .on_key_down(|e: &KeyDownEvent, window, _| {
                if e.keystroke.key == "escape" {
                    window.remove_window();
                }
            })
            .on_action(|_: &Close, window, _| window.remove_window())
            .child(header)
            .child(
                div()
                    .flex_shrink_0()
                    .font_features(gpui::FontFeatures(vec![("tnum".into(), 1)].into()))
                    .map(|v| {
                        if pve.is_some() {
                            v.child(node_panel(monitor, colors, cx))
                        } else if let Some(live) = live {
                            v.child(live_panel(live, monitor, colors))
                        } else {
                            v.child(metrics(monitor, colors))
                                .child(resources(monitor, colors))
                                .child(docker(monitor, colors))
                        }
                    }),
            )
            .child(footer(colors, self.dashboard_open, self.find_error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest(id: u32) -> Item {
        serde_json::from_value(serde_json::json!({
            "type":"qemu","node":"lab","vmid":id,"status":"running"
        }))
        .unwrap()
    }

    mod guest_target {
        use super::*;
        use crate::proxmox_keychain::Profile;

        fn client() -> Arc<Client> {
            let profile = Profile::new(
                "https://lab.invalid:8006",
                "viewer@pve!sample",
                "00000000-0000-0000-0000-000000000000",
            );
            Arc::new(Client::new(&profile).unwrap())
        }

        fn fixture() -> (Monitor, GuestTarget) {
            let mut m = Monitor::demo();
            let p = &mut m.pve;
            p.active = true;
            p.set_test_inventory_time("12:00:00");
            p.client = Some(client());
            p.node.accept(
                serde_json::from_value(serde_json::json!({
                    "node":"lab","uptime":60,"cores":4,"load":[0.1,0.2,0.3],
                    "ram":8192,"available":4096,"swap":0,"swap_free":0,
                    "disks":[],"stores":[],"filesystems":[],
                    "counters":{"at":1.0,"ticks":1200,"idle":700,"network":{}}
                }))
                .unwrap(),
            );
            p.items = vec![guest(101), guest(1010)];
            p.items[0].cpu = Some(0.5);
            p.items[1].cpu = Some(0.25);
            let target = GuestTarget {
                client: Arc::downgrade(p.client.as_ref().unwrap()),
                guest: leaders(&p.items, "lab").cpu.unwrap().0.clone(),
            };
            (m, target)
        }

        #[test]
        fn tray_target_keeps_the_displayed_guest_after_a_rank_change() {
            let (mut m, target) = fixture();
            m.pve.items[1].cpu = Some(0.9);
            m.pve.busy = Some("목록 갱신 중");
            assert_eq!(leaders(&m.pve.items, "lab").cpu.unwrap().0.vmid, 1010);
            assert_eq!(target.validate(&m).unwrap().vmid, 101);
            m.pve.items.remove(0);
            assert!(target.validate(&m).is_err());
        }

        #[test]
        fn tray_target_rejects_reused_ids_and_replaced_connections() {
            let (mut m, target) = fixture();
            let original = target.guest.clone();
            let changes: [fn(&mut Guest); 4] = [
                |g: &mut Guest| g.node = "other".into(),
                |g: &mut Guest| g.name = "replacement".into(),
                |g: &mut Guest| g.kind = "lxc".into(),
                |g: &mut Guest| g.status = "stopped".into(),
            ];
            for change in changes {
                let guest = &mut m.pve.items[0].guest;
                guest.clone_from(&original);
                change(guest);
                assert!(target.validate(&m).is_err());
            }
            m.pve.items[0].guest = original;
            assert!(target.validate(&m).is_ok());
            m.pve.client = Some(client());
            assert!(target.validate(&m).is_err());
        }

        #[test]
        fn tray_target_distinguishes_stale_readings_and_blocks_server_jobs() {
            let (mut m, target) = fixture();
            m.paused = true;
            let paused = target.validate(&m).err().unwrap();
            m.paused = false;
            m.pve.error = Some("조회 실패");
            let failed = target.validate(&m).err().unwrap();
            assert_ne!(paused, failed);
            m.pve.error = None;
            m.pve.node.error = Some("본체 측정 실패");
            assert!(target.validate(&m).is_err());
            m.pve.node.error = None;
            m.pve.busy = Some("전원 작업 확인 중");
            assert!(target.validate(&m).is_err());
            m.pve.busy = None;
            m.pve.snapshot_job = Some(target.guest.clone());
            assert!(target.validate(&m).is_err());
            m.pve.snapshot_job = None;
            assert!(target.validate(&m).is_ok());
            m.pve.stop_node();
            assert!(target.validate(&m).is_err());
        }
    }

    #[test]
    fn small_guest_readings_stay_visible_without_changing_ranking() {
        for (ratio, expected) in [
            (-0., "0.0%"),
            (0., "0.0%"),
            (0.0003, "<0.1%"),
            (0.0005, "<0.1%"),
            (0.00051, "0.1%"),
            (0.001, "0.1%"),
            (0.8125, "81.2%"),
            (1.219, "121.9%"),
            (f64::NAN, "—"),
            (f64::INFINITY, "—"),
            (-0.01, "—"),
        ] {
            assert_eq!(guest_usage_percent(ratio), expected, "{ratio}");
        }
        let mut items = [guest(1), guest(2), guest(3)];
        assert!(leaders(&items, "lab").cpu.is_none());
        items[0].cpu = Some(0.0002);
        items[1].cpu = Some(0.0003);
        let (winner, ratio) = leaders(&items, "lab").cpu.unwrap();
        assert_eq!(winner.vmid, 2);
        assert_eq!(guest_usage_percent(ratio), "<0.1%");
    }

    #[test]
    fn menu_leaders_separate_cpu_and_memory_and_exclude_other_nodes_or_stopped_items() {
        let mut a = guest(210);
        a.cpu = Some(0.4);
        a.mem = Some(900);
        a.maxmem = Some(1000);
        let mut b = guest(100);
        b.guest.kind = "lxc".into();
        b.cpu = Some(0.3);
        b.mem = Some(1600);
        b.maxmem = Some(10000);
        let mut c = guest(301);
        c.guest.node = "remote".into();
        c.cpu = Some(1.);
        c.mem = Some(4000);
        let mut d = guest(205);
        d.guest.status = "stopped".into();
        d.cpu = Some(0.95);
        d.mem = Some(3000);
        let items = [a, b, c, d];
        let best = leaders(&items, "lab");
        assert_eq!((best.vm, best.lxc, best.running), (2, 1, 2));
        assert_eq!(best.cpu.unwrap().0.vmid, 210);
        assert_eq!(best.memory.unwrap().0.vmid, 100);
    }

    #[test]
    fn menu_uses_lower_id_on_ties_and_shrinks_only_when_both_readings_are_missing() {
        let mut items = [guest(280), guest(102)];
        items[0].cpu = Some(f64::NAN);
        items[1].cpu = Some(-1.);
        let empty = leaders(&items, "lab");
        assert!(empty.cpu.is_none() && empty.memory.is_none());
        let short = empty.height();
        items[0].mem = Some(0);
        let normal = leaders(&items, "lab").height();
        assert_eq!(normal - short, RANK_ROW);
        items[1].mem = Some(0);
        for item in &mut items {
            item.cpu = Some(0.);
        }
        let tied = leaders(&items, "lab");
        assert_eq!(tied.height(), normal);
        assert_eq!(tied.memory.unwrap().0.vmid, 102);
        assert_eq!(tied.cpu.unwrap().0.vmid, 102);
    }

    #[test]
    fn system_disk_never_substitutes_another_mount_or_an_impossible_size() {
        let space = |name: &str, used: u64, total: u64| Space {
            name: name.into(),
            used,
            total,
        };
        assert!(root_disk(&[space("/boot", 1, 2)]).is_none());
        assert!(root_disk(&[space("/", 0, 0)]).is_none());
        assert!(root_disk(&[space("/", 2, 1)]).is_none());
        let mounts = [space("/data", 1, 1), space("/", 0, 15)];
        assert_eq!(root_disk(&mounts).unwrap().used, 0);
    }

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
