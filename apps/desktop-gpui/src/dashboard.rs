use crate::chart::{CPU, Chart, MEMORY};
use crate::monitor::{CONTAINERS, DISKS, Monitor, Sample, Status, running_count};
use crate::{Command, run_command};
use gpui::{
    ClickEvent, Div, Entity, FocusHandle, FontWeight, Image, ImageFormat, KeyDownEvent,
    MouseMoveEvent, SharedString, Stateful, Svg, Window, WindowAppearance, div, img, prelude::*,
    px, relative, rgb, svg,
};
use std::sync::Arc;

const INK: u32 = 0x192338;
const MUTED: u32 = 0x66748b;
const LINE: u32 = 0xe2e7ef;
const GREEN: u32 = 0x10845c;
const ORANGE: u32 = 0xc16a14;
const BLUE_BG: u32 = 0xe9f0ff;

const PULSE: &str = "M2 12h5l3-9 4 18 3-9h5";
const BOX: &str = "m12 2 9 5v10l-9 5-9-5V7z M3 7l9 5 9-5 M12 12v10 M7.5 4.5l9 5";
const DRIVE: &str = "M2 14l3-10h14l3 10v6H2z M2 14h20 M6 17h1 M10 17h1";
const TIMER: &str = "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M12 7v5l3 2";
const CHIP: &str = "M5 5h14v14H5z M9 9h6v6H9z M9 2v3m6-3v3M9 19v3m6-3v3M2 9h3m-3 6h3M19 9h3m-3 6h3";
const TEMP: &str = "M9 14V5a3 3 0 0 1 6 0v9a5 5 0 1 1-6 0 M12 8v10 M18 5h3 M18 9h2";
const MEMORY_ICON: &str = "M2 5h20v12H2z M6 9v4m4-4v4m4-4v4m4-4v4 M5 17v3m5-3v3m5-3v3m4-3v3";
const TRAFFIC: &str = "M7 3v18m-5-5 5 5 5-5M17 21V3m-5 5 5-5 5 5";

fn icon(path: &str, color: u32, width: f32) -> Svg {
    let data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="{path}"/></svg>"#
    );
    svg()
        .data(data.as_bytes())
        .size(px(width))
        .text_color(rgb(color))
}

fn row() -> Div {
    div().flex().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn label(text: impl Into<SharedString>, size: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .text_color(rgb(color))
        .child(text.into())
}
fn bold(text: impl Into<SharedString>, size: f32) -> Div {
    label(text, size, INK).font_weight(FontWeight::SEMIBOLD)
}
fn dot(color: u32) -> Div {
    div().size(px(7.)).rounded_full().bg(rgb(color))
}
fn card() -> Div {
    col()
        .bg(rgb(0xffffff))
        .border_1()
        .border_color(rgb(LINE))
        .rounded(px(13.))
        .flex_shrink_0()
}
fn button(id: &'static str, text: &'static str, active: bool) -> Stateful<Div> {
    let base = if active { BLUE_BG } else { 0xffffff };
    row()
        .id(id)
        .h(px(30.))
        .px(px(11.))
        .rounded(px(7.))
        .gap(px(5.))
        .cursor_pointer()
        .bg(rgb(base))
        .hover(|s| s.bg(rgb(0xe2ebff)))
        .child(label(text, 12., if active { CPU } else { MUTED }).font_weight(FontWeight::MEDIUM))
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Overview,
    Docker,
    Storage,
}

pub struct Dashboard {
    monitor: Entity<Monitor>,
    app_icon: Arc<Image>,
    focus: FocusHandle,
    page: Page,
    range: usize,
    chart: Chart,
    selected: Option<usize>,
    only_issues: bool,
}

impl Dashboard {
    pub fn new(monitor: Entity<Monitor>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&monitor, |this, model, cx| {
            if this
                .chart
                .pinned
                .is_some_and(|t| model.read(cx).current().second - t >= this.range as u64)
            {
                this.chart.reset();
            }
            cx.notify();
        })
        .detach();
        Self {
            monitor,
            app_icon: Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("../icons/sidebar.png").to_vec(),
            )),
            focus,
            page: Page::Overview,
            range: 60,
            chart: Chart::default(),
            selected: None,
            only_issues: false,
        }
    }

    fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.selected = None;
        self.only_issues = false;
        self.chart.reset();
        cx.notify();
    }

    fn navigation(&self, narrow: bool, cx: &Context<Self>) -> Div {
        let links = [
            (Page::Overview, "개요", PULSE),
            (Page::Docker, "Docker", BOX),
            (Page::Storage, "저장 공간", DRIVE),
        ];
        let group = if narrow { row() } else { col() };
        group
            .gap(px(4.))
            .children(links.into_iter().map(|(page, title, path)| {
                let active = self.page == page;
                let color = if active { CPU } else { 0x4b586c };
                row()
                    .id(title)
                    .gap(px(10.))
                    .px(px(12.))
                    .h(px(37.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .when(active, |el| el.bg(rgb(0xe2ebff)))
                    .when(!active, |el| el.hover(|s| s.bg(rgb(0xeceff4))))
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)))
                    .child(icon(path, color, 17.))
                    .child(label(title, 13., color).font_weight(FontWeight::SEMIBOLD))
                    .when(!narrow && page == Page::Docker, |el| {
                        el.child(label(format!("{}", CONTAINERS.len()), 12., MUTED).ml_auto())
                    })
            }))
    }

    fn sidebar(&self, appearance: WindowAppearance, cx: &Context<Self>) -> Div {
        let icon_bg = match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => 0x000000,
            WindowAppearance::Light | WindowAppearance::VibrantLight => 0xffffff,
        };
        col()
            .w(px(197.))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(0xf4f6fa))
            .border_r_1()
            .border_color(rgb(LINE))
            .p(px(15.))
            .gap(px(22.))
            .child(
                row()
                    .gap(px(9.))
                    .mt(px(6.))
                    .ml(px(4.))
                    .child(
                        row()
                            .size(px(28.))
                            .flex_shrink_0()
                            .justify_center()
                            .rounded(px(7.))
                            .bg(rgb(icon_bg))
                            .shadow_sm()
                            .child(img(self.app_icon.clone()).size(px(34.)).flex_shrink_0()),
                    )
                    .child(bold("Home Server", 17.)),
            )
            .child(
                col()
                    .gap(px(8.))
                    .child(label("서버", 11., MUTED).ml(px(9.)))
                    .child(
                        card()
                            .p(px(12.))
                            .gap(px(4.))
                            .child(
                                row()
                                    .gap(px(7.))
                                    .child(dot(GREEN))
                                    .child(bold("G10", 15.))
                                    .child(
                                        label("데모", 11., CPU)
                                            .ml_auto()
                                            .px(px(6.))
                                            .py(px(2.))
                                            .bg(rgb(BLUE_BG))
                                            .rounded(px(4.)),
                                    ),
                            )
                            .child(label("Ubuntu 24.04 LTS", 12., MUTED)),
                    ),
            )
            .child(self.navigation(false, cx))
            .child(
                col()
                    .mt_auto()
                    .p(px(7.))
                    .gap(px(5.))
                    .child(bold("로컬 미리보기", 12.))
                    .child(label("모의 데이터 사용 중", 12., MUTED)),
            )
    }

    fn metrics(&self, s: Sample) -> Div {
        let cards = [
            ("CPU", CHIP, CPU, format!("{:.1}%", s.cpu), "8코어".into()),
            (
                "CPU 온도",
                TEMP,
                ORANGE,
                format!("{:.0}°C", s.temperature),
                "패키지 센서".into(),
            ),
            (
                "메모리",
                MEMORY_ICON,
                MEMORY,
                format!("{:.0}%", s.ram_percent()),
                format!("{:.1} / 16 GB", s.ram),
            ),
            (
                "네트워크",
                TRAFFIC,
                GREEN,
                format!("↓ {:.1}", s.rx),
                format!("↑ {:.1}   MB/s", s.tx),
            ),
        ];
        row().gap(px(12.)).w_full().children(cards.into_iter().map(
            |(name, path, color, value, caption)| {
                card()
                    .flex_1()
                    .px(px(16.))
                    .py(px(13.))
                    .gap(px(4.))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(icon(path, color, 16.))
                            .child(label(name, 13., MUTED)),
                    )
                    .child(bold(value, 25.))
                    .child(label(caption, 12., MUTED))
            },
        ))
    }

    fn graph(&self, model: &Monitor, cx: &Context<Self>) -> Div {
        let ranges = [(60, "1분"), (300, "5분")];
        let now = model.current().second;
        let pinned = self.chart.pinned.is_some();
        card()
            .p(px(17.))
            .gap(px(12.))
            .child(
                row()
                    .gap(px(14.))
                    .child(bold("리소스 사용 추이", 15.))
                    .child(
                        row()
                            .gap(px(6.))
                            .child(dot(CPU))
                            .child(label("CPU", 12., MUTED)),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .child(dot(MEMORY))
                            .child(label("메모리", 12., MUTED)),
                    )
                    .child(
                        row()
                            .ml_auto()
                            .gap(px(3.))
                            .when(pinned, |el| {
                                el.child(button("unpin", "고정 해제", false).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.chart.reset();
                                        cx.notify();
                                    },
                                )))
                            })
                            .children(ranges.into_iter().map(|(len, text)| {
                                button(text, text, self.range == len).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.range = len;
                                        this.chart.reset();
                                        cx.notify();
                                    },
                                ))
                            })),
                    ),
            )
            .child(
                row()
                    .gap(px(10.))
                    .h(px(128.))
                    .child(
                        col()
                            .h_full()
                            .justify_between()
                            .w(px(36.))
                            .text_right()
                            .children(
                                ["100%", "75%", "50%", "25%", "0%"].map(|v| label(v, 11., MUTED)),
                            ),
                    )
                    .child(
                        div()
                            .id("plot")
                            .flex_1()
                            .h_full()
                            .cursor(gpui::CursorStyle::Crosshair)
                            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                                if this.chart.move_to(e.position.x, this.range) {
                                    cx.notify();
                                }
                            }))
                            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                                if !over {
                                    this.chart.leave();
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                this.chart.toggle_pin(e.position().x, this.range, now);
                                cx.notify();
                            }))
                            .child(self.chart.draw(model, self.range)),
                    ),
            )
            .child(
                row()
                    .ml(px(46.))
                    .justify_between()
                    .child(label(format!("{}분 전", self.range / 60), 11., MUTED))
                    .child(label(
                        if pinned {
                            "클릭하여 고정 해제"
                        } else {
                            "그래프를 클릭해 시점 고정"
                        },
                        11.,
                        MUTED,
                    ))
                    .child(label("현재", 11., MUTED)),
            )
    }

    fn storage(&self) -> Div {
        card()
            .p(px(17.))
            .gap(px(13.))
            .child(bold("저장 공간", 15.))
            .child(row().gap(px(28.)).children(DISKS.iter().map(|disk| {
                let percent = disk.used as f32 / disk.total as f32;
                let color = if percent >= 0.85 { ORANGE } else { CPU };
                col()
                    .flex_1()
                    .gap(px(7.))
                    .child(
                        row()
                            .gap(px(7.))
                            .child(bold(disk.name, 13.))
                            .child(label(disk.mount, 12., MUTED))
                            .child(label(format!("{:.0}%", percent * 100.), 13., color).ml_auto()),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(6.))
                            .rounded_full()
                            .bg(rgb(0xedf0f5))
                            .child(
                                div()
                                    .rounded_full()
                                    .h_full()
                                    .w(relative(percent))
                                    .bg(rgb(color)),
                            ),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(label(
                                format!("{} / {} GB", disk.used, disk.total),
                                12.,
                                MUTED,
                            ))
                            .child(label(
                                format!("{} GB 남음", disk.total - disk.used),
                                12.,
                                MUTED,
                            )),
                    )
            })))
    }

    fn docker(&self, sample: Sample, cx: &Context<Self>) -> Div {
        let overview = self.page == Page::Overview;
        let count = CONTAINERS.len();
        let filter = if self.only_issues {
            "전체 표시"
        } else {
            "실행 중 제외"
        };
        let rows = CONTAINERS
            .iter()
            .enumerate()
            .filter(|(_, c)| !self.only_issues || c.status != Status::Running)
            .take(if overview { 3 } else { count });
        card()
            .px(px(17.))
            .pt(px(11.))
            .pb(px(7.))
            .child(
                row()
                    .gap(px(10.))
                    .mb(px(10.))
                    .child(bold("Docker 컨테이너", 15.))
                    .child(label(
                        format!("{}개 중 {}개 실행 중", count, running_count()),
                        12.,
                        MUTED,
                    ))
                    .child(
                        button(
                            "docker-filter",
                            if overview { "전체 보기" } else { filter },
                            self.only_issues,
                        )
                        .ml_auto()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if overview {
                                this.navigate(Page::Docker, cx);
                            } else {
                                this.only_issues = !this.only_issues;
                                cx.notify();
                            }
                        })),
                    ),
            )
            .child(
                row()
                    .h(px(30.))
                    .px(px(10.))
                    .bg(rgb(0xf6f8fb))
                    .rounded(px(5.))
                    .child(label("이름", 12., MUTED).flex_1())
                    .child(label("상태", 12., MUTED).w(px(114.)))
                    .child(label("포트", 12., MUTED).w(px(85.)))
                    .child(label("CPU", 12., MUTED).text_right().w(px(80.)))
                    .child(
                        label("메모리", 12., MUTED)
                            .text_right()
                            .w(px(110.))
                            .mr(px(26.)),
                    ),
            )
            .children(rows.map(|(i, c)| {
                let color = match c.status {
                    Status::Restarting => ORANGE,
                    Status::Running => GREEN,
                    Status::Stopped => MUTED,
                };
                let (cpu, ram) = usage(c, sample);
                row()
                    .id(("container", i))
                    .h(px(46.))
                    .gap(px(0.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0xf4f7fd)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(i);
                        cx.notify();
                    }))
                    .child(
                        row()
                            .flex_1()
                            .gap(px(9.))
                            .child(icon(BOX, MUTED, 16.))
                            .child(bold(c.name, 13.)),
                    )
                    .child(row().w(px(114.)).gap(px(6.)).child(dot(color)).child(label(
                        c.status.label(),
                        12.,
                        color,
                    )))
                    .child(label(c.port, 12., MUTED).w(px(85.)))
                    .child(label(cpu, 13., INK).text_right().w(px(80.)))
                    .child(label(ram, 13., INK).text_right().w(px(110.)))
                    .child(icon("m9 5 7 7-7 7", MUTED, 14.).ml(px(12.)))
            }))
    }

    fn drawer(&self, index: usize, sample: Sample, cx: &Context<Self>) -> Div {
        let c = &CONTAINERS[index];
        let (cpu, ram) = usage(c, sample);
        let fields = [
            ("상태", c.status.label().to_string()),
            ("이미지", c.image.to_string()),
            ("게시 포트", c.port.to_string()),
            ("CPU", cpu),
            ("메모리", ram),
        ];
        row()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(0x182642).alpha(0.30))
            .child(div().id("backdrop").h_full().flex_1().on_click(cx.listener(
                |this, _, _, cx| {
                    this.selected = None;
                    cx.notify();
                },
            )))
            .child(
                col()
                    .w(px(390.))
                    .h_full()
                    .bg(rgb(0xffffff))
                    .p(px(22.))
                    .gap(px(14.))
                    .child(
                        row().child(bold("Docker 컨테이너", 15.)).child(
                            row()
                                .id("close")
                                .ml_auto()
                                .size(px(30.))
                                .justify_center()
                                .rounded(px(7.))
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(0xecf0f6)))
                                .child(icon("M5 5l14 14M5 19 19 5", MUTED, 18.))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected = None;
                                    cx.notify();
                                })),
                        ),
                    )
                    .child(
                        row()
                            .gap(px(10.))
                            .mt(px(15.))
                            .child(icon(BOX, CPU, 22.))
                            .child(bold(c.name, 21.)),
                    )
                    .children(fields.into_iter().map(|(name, value)| {
                        row()
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .h(px(39.))
                            .justify_between()
                            .child(label(name, 13., MUTED))
                            .child(label(value, 13., INK))
                    })),
            )
    }
}

fn usage(c: &crate::monitor::Container, sample: Sample) -> (String, String) {
    if c.status == Status::Running {
        (
            format!("{:.1}%", c.cpu(sample)),
            format!("{} MiB", c.memory_mib),
        )
    } else {
        ("—".into(), "—".into())
    }
}

impl Render for Dashboard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.monitor.read(cx);
        let s = model.current();
        let paused = model.paused;
        let narrow = window.viewport_size().width < px(970.);
        let title = match self.page {
            Page::Overview => "개요",
            Page::Docker => "Docker",
            Page::Storage => "저장 공간",
        };
        let header = row()
            .gap(px(11.))
            .h(px(44.))
            .flex_shrink_0()
            .child(bold(title, 21.))
            .when(narrow, |el| el.child(label("G10 · 데모", 12., MUTED)))
            .child(
                row()
                    .ml_auto()
                    .gap(px(6.))
                    .child(icon(TIMER, MUTED, 15.))
                    .child(label(
                        if paused {
                            "갱신 정지됨"
                        } else {
                            "1초마다 갱신"
                        },
                        12.,
                        MUTED,
                    )),
            )
            .child(
                button(
                    "toggle-pause",
                    if paused {
                        "갱신 재개"
                    } else {
                        "일시 정지"
                    },
                    paused,
                )
                .border_1()
                .border_color(rgb(LINE))
                .on_click(|_, _, cx| run_command(Command::Pause, cx)),
            );

        let mut body = col()
            .id(("body", self.page as usize))
            .size_full()
            .overflow_y_scroll()
            .p(px(20.))
            .pt(px(10.))
            .gap(px(14.))
            .when(narrow, |el| el.child(self.navigation(true, cx)))
            .child(header);
        body = match self.page {
            Page::Overview => body
                .child(self.metrics(s))
                .child(self.graph(model, cx))
                .child(self.storage())
                .child(self.docker(s, cx)),
            Page::Docker => body.child(self.docker(s, cx)),
            Page::Storage => body.child(self.storage()),
        };
        row()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .bg(rgb(0xfafbfd))
            .text_size(px(13.))
            .text_color(rgb(INK))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    this.selected = None;
                    this.chart.reset();
                    cx.notify();
                }
            }))
            .when(!narrow, |el| {
                el.child(self.sidebar(window.appearance(), cx))
            })
            .child(div().flex_1().min_w_0().h_full().child(body))
            .when_some(self.selected, |el, i| el.child(self.drawer(i, s, cx)))
    }
}
