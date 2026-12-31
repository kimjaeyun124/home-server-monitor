//! 노드가 이미 모은 측정 순서로 그린다. 개별 시각이 없는 값에 일정한 시간 간격을 가정하지 않는다.
use super::*;
use crate::ssh::node::Transfer;
use gpui::{
    Bounds, PathBuilder, Pixels, canvas, fill, linear_color_stop, linear_gradient, point, size,
};
use std::{cell::Cell, collections::VecDeque, rc::Rc};

#[path = "node_intervals.rs"]
mod node_intervals;
use node_intervals::{Analysis, Bands};

// macOS 일반 버튼에는 선택 여부가 별도로 전달되지 않는다.
fn selection_suffix(selected: bool) -> &'static str {
    if selected { " · 선택됨" } else { "" }
}

fn traffic_means(total: Option<Transfer>) -> [String; 2] {
    // 첫 표본과 갱신 주기가 달라 표본별 속도를 그대로 평균하면 짧은 구간이 과대 반영된다.
    total
        .filter(|t| t.elapsed.is_finite() && t.elapsed > 0.)
        .map(|t| t.speed().map(guest_speed))
        .unwrap_or_else(|| ["—".into(), "—".into()])
}

fn traffic_peaks(history: &VecDeque<Transfer>, count: usize) -> [f64; 2] {
    // 그래프 좌표가 f32에서 같아져도 단위 경계 양쪽의 속도는 구별해야 한다.
    history
        .iter()
        .rev()
        .take(count)
        .fold([0_f64; 2], |[rx, tx], sample| {
            let [received, sent] = sample.speed();
            [rx.max(received), tx.max(sent)]
        })
}

fn traffic_sample(when: &str, sample: &Transfer) -> Stateful<Div> {
    let [rx, tx] = sample.bytes.map(node_capacity::size_text);
    let interval = format!("간격 {:.2}초", sample.elapsed);
    row()
        .id("node-transfer-sample")
        .role(gpui::Role::Group)
        .aria_label(format!("{when}, {interval}, 수신량 {rx}, 송신량 {tx}"))
        .flex_wrap()
        .gap(px(16.))
        .pt(px(8.))
        .border_t_1()
        .border_color(rgb(LINE))
        .child(label(interval, 12., MUTED))
        .child(bold(format!("수신량 {rx}"), 12.).text_color(rgb(CPU)))
        .child(bold(format!("송신량 {tx}"), 12.).text_color(rgb(MEMORY)))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Signal {
    Cpu,
    Temperature,
    Memory,
}

impl Signal {
    pub fn name(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Temperature => "CPU 온도",
            Self::Memory => "메모리",
        }
    }
    pub fn unit(self) -> &'static str {
        if self == Self::Temperature {
            "°C"
        } else {
            "%"
        }
    }
    fn color(self) -> u32 {
        match self {
            Self::Cpu => CPU,
            Self::Temperature => ORANGE,
            Self::Memory => MEMORY,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Chart {
    Metric(Signal),
    Traffic,
}

pub(in crate::dashboard) struct Trend {
    pub(super) chart: Option<Chart>,
    limit: usize,
    hover: Option<f32>,
    together: bool,
    analysis: Analysis,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl Default for Trend {
    fn default() -> Self {
        Self {
            chart: None,
            limit: 60,
            hover: None,
            together: false,
            analysis: Analysis::default(),
            bounds: Default::default(),
        }
    }
}

struct Data {
    values: Vec<f32>,
    peak: usize,
    min: f32,
    mean: f32,
    floor: f32,
    ceiling: f32,
}

impl Data {
    fn recent(series: &VecDeque<f32>, limit: usize) -> Option<Self> {
        let values = series
            .iter()
            .skip(series.len().saturating_sub(limit))
            .copied()
            .collect::<Vec<_>>();
        Self::from_values(values)
    }

    fn traffic(series: &VecDeque<Transfer>, limit: usize) -> Option<[Self; 2]> {
        let start = series.len().saturating_sub(limit);
        let line = |i: usize| {
            Self::from_values(
                series
                    .iter()
                    .skip(start)
                    .map(|sample| sample.speed()[i] as f32)
                    .collect(),
            )
        };
        let mut lines = [line(0)?, line(1)?];
        // 한 방향의 작은 변동을 다른 방향의 최고 속도처럼 보이지 않게 한다.
        let ceiling = lines.iter().map(|d| d.values[d.peak]).fold(1., f32::max);
        for d in &mut lines {
            d.floor = 0.;
            d.ceiling = ceiling;
        }
        Some(lines)
    }

    fn from_values(values: Vec<f32>) -> Option<Self> {
        let mut min = *values.first()?;
        let mut peak = 0;
        let mut sum = 0.0f64;
        for (i, v) in values.iter().copied().enumerate() {
            if !v.is_finite() {
                return None;
            }
            min = min.min(v);
            // 같은 최고값이 여러 개면 마지막으로 관측한 지점을 표시한다.
            if v >= values[peak] {
                peak = i;
            }
            sum += v as f64;
        }
        let mean = (sum / values.len() as f64) as f32;
        let high = values[peak];
        let mut floor = (min / 10.).floor() * 10.;
        let mut ceiling = (high / 10.).ceil() * 10.;
        if ceiling - floor < 20. {
            floor = (((min + high) * 0.5 - 10.) / 5.).round() * 5.;
            if min >= 0. {
                floor = floor.max(0.);
            }
            if high <= 100. {
                floor = floor.min(80.);
            }
            ceiling = floor + 20.;
        }
        Some(Self {
            values,
            peak,
            min,
            mean,
            floor,
            ceiling,
        })
    }

    fn index(x: f32, count: usize) -> usize {
        (x.clamp(0., 1.) * count.saturating_sub(1) as f32).round() as usize
    }

    fn cursor(&self, hover: Option<f32>) -> usize {
        hover.map_or(self.peak, |x| Self::index(x, self.values.len()))
    }

    // 개별 센서의 기록은 누락 때 비워지므로 끝에서 맞춰야 같은 회차가 된다.
    fn aligned(&self, count: usize, index: usize) -> Option<f32> {
        let start = count.checked_sub(self.values.len())?;
        self.values.get(index.checked_sub(start)?).copied()
    }

    fn shared_cursor(main: Option<&Self>, count: usize, hover: Option<f32>) -> usize {
        match hover {
            Some(x) => Self::index(x, count),
            None => main.map_or(count.saturating_sub(1), |d| count - d.values.len() + d.peak),
        }
    }

    fn paint(
        &self,
        b: Bounds<Pixels>,
        count: usize,
        selected: usize,
        color: u32,
        bands: Option<&Bands>,
        w: &mut Window,
    ) {
        if let Some(regions) = bands {
            regions.paint(b, count, w);
        }
        let start = count - self.values.len();
        let x = |i| b.left() + b.size.width * (i as f32 / (count - 1).max(1) as f32);
        let y = |v| b.bottom() - b.size.height * ((v - self.floor) / (self.ceiling - self.floor));
        let mut grid = PathBuilder::stroke(px(1.));
        for level in [self.floor, (self.floor + self.ceiling) * 0.5, self.ceiling] {
            grid.move_to(point(b.left(), y(level)));
            grid.line_to(point(b.right(), y(level)));
        }
        if let Ok(path) = grid.build() {
            w.paint_path(path, rgb(LINE));
        }
        let mut line = PathBuilder::stroke(px(2.));
        let mut area = PathBuilder::fill();
        area.move_to(point(x(start), b.bottom()));
        for (i, &v) in self.values.iter().enumerate() {
            let p = point(x(i + start), y(v));
            area.line_to(p);
            if i == 0 {
                line.move_to(p)
            } else {
                line.line_to(p)
            }
        }
        area.line_to(b.bottom_right());
        area.close();
        if let Ok(path) = area.build() {
            w.paint_path(
                path,
                linear_gradient(
                    180.,
                    linear_color_stop(rgb(color).alpha(0.16), 0.),
                    linear_color_stop(rgb(color).alpha(0.01), 1.),
                ),
            );
        }
        if let Ok(path) = line.build() {
            w.paint_path(path, rgb(color));
        }
        w.paint_quad(fill(
            Bounds::new(point(x(selected), b.top()), size(px(1.), b.size.height)),
            rgb(color).alpha(0.48),
        ));
        let Some(reading) = self.aligned(count, selected) else {
            if self.values.len() == 1 {
                w.paint_quad(
                    fill(
                        Bounds::new(
                            point(b.right() - px(3.), y(self.values[0]) - px(3.)),
                            size(px(6.), px(6.)),
                        ),
                        rgb(color),
                    )
                    .corner_radii(px(3.)),
                );
            }
            return;
        };
        let marker = point(x(selected), y(reading));
        for (radius, ink) in [(5., 0xffffff), (3.5, color)] {
            w.paint_quad(
                fill(
                    Bounds::new(
                        marker - point(px(radius), px(radius)),
                        size(px(2. * radius), px(2. * radius)),
                    ),
                    rgb(ink),
                )
                .corner_radii(px(radius)),
            );
        }
    }
}

impl Trend {
    pub(super) fn choose(&mut self, chart: Chart) {
        self.chart = (self.chart != Some(chart)).then_some(chart);
        self.hover = None;
    }

    fn plot(&self, n: usize, cx: &Context<Dashboard>) -> Stateful<Div> {
        div()
            .id("node-trend-plot")
            .cursor(gpui::CursorStyle::Crosshair)
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                let t = &mut this.node_trend;
                let b = t.bounds.get();
                if b.size.width > px(0.) {
                    let x = (e.position.x - b.left()) / b.size.width;
                    if !(0.0..=1.0).contains(&x) {
                        if t.hover.take().is_some() {
                            cx.notify();
                        }
                        return;
                    }
                    if t.hover
                        .replace(x)
                        .is_none_or(|old| Data::index(old, n) != Data::index(x, n))
                    {
                        cx.notify();
                    }
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over && this.node_trend.hover.take().is_some() {
                    cx.notify();
                }
            }))
    }

    fn compare(
        &self,
        panel: Div,
        focus: Signal,
        summary: &Overview,
        cx: &Context<Dashboard>,
    ) -> Div {
        let lines = summary
            .series
            .each_ref()
            .map(|v| Data::recent(v, self.limit));
        let n = lines
            .iter()
            .flatten()
            .map(|line| line.values.len())
            .max()
            .unwrap_or_default();
        if n < 2 {
            return panel.child(label("두 번째 측정부터 추이가 표시됩니다.", 13., MUTED));
        }
        let main = lines[focus as usize].as_ref();
        let selected = Data::shared_cursor(main, n, self.hover);
        let ago = n - 1 - selected;
        let when = if ago == 0 {
            "마지막 측정".into()
        } else {
            format!("{ago}회 전")
        };
        let title = if self.hover.is_none() && main.is_some() {
            format!("{} 최고 지점  ·  {when}", focus.name())
        } else {
            format!("같은 회차  ·  {when}")
        };
        let gaps = lines
            .iter()
            .any(|d| d.as_ref().is_none_or(|v| v.values.len() < n));
        let bands = self.analysis.bands(focus, main);
        let analysis = self.analysis.panel(focus, bands.as_ref(), Some(&lines), cx);
        let mut plots = self.plot(n, cx).flex().flex_col().gap(px(12.));
        for (signal, series) in [Signal::Cpu, Signal::Temperature, Signal::Memory]
            .into_iter()
            .zip(lines)
        {
            let color = signal.color();
            let unit = signal.unit();
            let reading = series.as_ref().and_then(|d| d.aligned(n, selected));
            let mut strip = row().h(px(60.)).gap(px(10.)).child(
                col()
                    .w(px(80.))
                    .gap(px(2.))
                    .child(row().gap(px(5.)).child(dot(color)).child(label(
                        signal.name(),
                        12.,
                        MUTED,
                    )))
                    .child(
                        bold(value(reading, unit), 16.).text_color(rgb(if reading.is_some() {
                            color
                        } else {
                            MUTED
                        })),
                    ),
            );
            if let Some(data) = series {
                let bands = bands.clone();
                let bounds = self.bounds.clone();
                let scale = col()
                    .w(px(48.))
                    .h_full()
                    .justify_between()
                    .child(label(format!("{:.0}{unit}", data.ceiling), 11., MUTED).text_right())
                    .child(label(format!("{:.0}{unit}", data.floor), 11., MUTED).text_right());
                strip = strip
                    .child(
                        div().flex_1().min_w_0().h(px(50.)).child(
                            canvas(
                                move |b, _, _| bounds.set(b),
                                move |b, _, w, _| {
                                    data.paint(b, n, selected, color, bands.as_ref(), w)
                                },
                            )
                            .size_full(),
                        ),
                    )
                    .child(scale);
            } else {
                strip = strip.child(label("측정값 없음", 12., MUTED));
            }
            plots = plots.child(strip);
        }
        panel
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(bold(title, 13.))
                    .child(div().ml_auto())
                    .child(label(
                        if gaps {
                            "빈 구간은 측정값 없음"
                        } else {
                            "그래프 위에서 같은 회차의 측정값 확인"
                        },
                        11.,
                        MUTED,
                    )),
            )
            .child(plots)
            .child(
                row()
                    .pl(px(90.))
                    .pr(px(58.))
                    .justify_between()
                    .child(label(format!("{}회 전", n - 1), 11., MUTED))
                    .child(self.analysis.toggle(cx))
                    .child(label(
                        format!("마지막 측정  {}", summary.updated.as_deref().unwrap_or("—")),
                        11.,
                        MUTED,
                    )),
            )
            .children(analysis)
    }

    fn traffic(&self, panel: Div, summary: &Overview, cx: &Context<Dashboard>) -> Div {
        let Some(lines) = Data::traffic(&summary.traffic_history, self.limit) else {
            return panel.child(label(
                "물리 네트워크 속도를 계산할 수 없습니다. 다음 측정을 기다립니다.",
                13.,
                MUTED,
            ));
        };
        let n = lines[0].values.len();
        let total = summary.traffic_total(n);
        let panel = if let Some(total) = total {
            let [rx, tx] = total.bytes.map(node_capacity::size_text);
            let duration = format!("측정 {:.1}초", total.elapsed);
            panel.child(
                row()
                    .id("node-transfer-totals")
                    .role(gpui::Role::Group)
                    .aria_label(format!("{duration}, 총 수신 {rx}, 총 송신 {tx}"))
                    .flex_wrap()
                    .gap(px(16.))
                    .px(px(12.))
                    .py(px(8.))
                    .bg(rgb(0xf5f8ff))
                    .rounded(px(7.))
                    .child(label(duration, 12., MUTED))
                    .child(bold(format!("총 수신 {rx}"), 12.).text_color(rgb(CPU)))
                    .child(bold(format!("총 송신 {tx}"), 12.).text_color(rgb(MEMORY))),
            )
        } else {
            panel.child(label(
                "이 구간의 총 전송량이 표시 범위를 넘었습니다.",
                12.,
                MUTED,
            ))
        };
        if n == 1 {
            return panel.child(label("두 번째 측정부터 추이가 표시됩니다.", 13., MUTED));
        }
        let selected = Data::shared_cursor(None, n, self.hover);
        let when = match n - 1 - selected {
            0 => "마지막 측정".to_owned(),
            ago => format!("{ago}회 전"),
        };
        // 그래프는 이력의 마지막 n개만 사용하므로 같은 시작점을 적용한다.
        let sample = &summary.traffic_history[summary.traffic_history.len() - n + selected];
        let detail = traffic_sample(&when, sample);
        let [rx, tx] = sample.speed();
        let [rx_peak, tx_peak] = traffic_peaks(&summary.traffic_history, n);
        let scale = format!(
            "공통 눈금  0 B/s – {}",
            guest_speed(rx_peak.max(tx_peak).max(1.))
        );
        let mut plots = self.plot(n, cx).flex().flex_col().gap(px(14.));
        let [rx_mean, tx_mean] = traffic_means(total);
        for ((name, color, value, mean, peak), data) in [
            ("수신", CPU, rx, rx_mean, rx_peak),
            ("송신", MEMORY, tx, tx_mean, tx_peak),
        ]
        .into_iter()
        .zip(lines)
        {
            let bounds = self.bounds.clone();
            let stats = col()
                .w(px(120.))
                .flex_shrink_0()
                .gap(px(2.))
                .child(
                    row()
                        .gap(px(6.))
                        .child(dot(color))
                        .child(label(name, 12., MUTED)),
                )
                .child(bold(guest_speed(value), 16.).text_color(rgb(color)))
                .child(label(format!("평균 {mean}"), 11., MUTED))
                .child(label(format!("최고 {}", guest_speed(peak)), 11., MUTED));
            plots = plots.child(
                row().gap(px(12.)).child(stats).child(
                    div().flex_1().min_w_0().h(px(68.)).child(
                        canvas(
                            move |b, _, _| bounds.set(b),
                            move |b, _, w, _| data.paint(b, n, selected, color, None, w),
                        )
                        .size_full(),
                    ),
                ),
            );
        }
        panel
            .child(
                row()
                    .justify_between()
                    .flex_wrap()
                    .child(bold(when, 13.))
                    .child(label(scale, 12., MUTED)),
            )
            .child(plots)
            .child(
                row()
                    .pl(px(132.))
                    .justify_between()
                    .child(label(format!("{}회 전", n - 1), 11., MUTED))
                    .child(label(
                        format!("마지막 측정  {}", summary.updated.as_deref().unwrap_or("—")),
                        11.,
                        MUTED,
                    )),
            )
            .child(detail)
    }

    pub(super) fn view(&self, chart: Chart, summary: &Overview, cx: &Context<Dashboard>) -> Div {
        let (heading, color, count) = match chart {
            Chart::Traffic => (
                "본체 네트워크 추이".to_owned(),
                CPU,
                summary.traffic_history.len(),
            ),
            Chart::Metric(signal) if self.together => (
                "본체 지표 비교".to_owned(),
                signal.color(),
                summary
                    .series
                    .iter()
                    .map(VecDeque::len)
                    .max()
                    .unwrap_or_default(),
            ),
            Chart::Metric(signal) => (
                format!("{} 추이", signal.name()),
                signal.color(),
                summary.series[signal as usize].len(),
            ),
        };
        let count = count.min(self.limit);
        let bar = row()
            .gap(px(6.))
            .flex_wrap()
            .child(dot(color))
            .child(bold(heading, 15.))
            .child(label(format!("최근 {count}회"), 12., MUTED))
            .child(div().ml_auto())
            .when(chart != Chart::Traffic, |row| {
                row.child(
                    button("node-shared-trends", "함께 보기", self.together)
                        .role(gpui::Role::Button)
                        .aria_label(format!("함께 보기{}", selection_suffix(self.together)))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.node_trend.together = !this.node_trend.together;
                            this.node_trend.hover = None;
                            cx.notify();
                        })),
                )
            })
            .children([(12, "12회"), (30, "30회"), (60, "60회")].into_iter().map(
                |(limit, title)| {
                    let selected = self.limit == limit;
                    button(title, title, selected)
                        .role(gpui::Role::Button)
                        .aria_label(format!("최근 {title}{}", selection_suffix(selected)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.node_trend.limit = limit;
                            this.node_trend.hover = None;
                            cx.notify();
                        }))
                },
            ))
            .child(
                button("close-node-trend", "접기", false)
                    .role(gpui::Role::Button)
                    .aria_label("본체 추이 접기")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.node_trend.chart = None;
                        this.node_trend.hover = None;
                        cx.notify();
                    })),
            );
        let panel = card().p(px(16.)).gap(px(12.)).child(bar);
        let Chart::Metric(signal) = chart else {
            return self.traffic(panel, summary, cx);
        };
        if self.together {
            return self.compare(panel, signal, summary, cx);
        }
        let source = &summary.series[signal as usize];
        let Some(data) = Data::recent(source, self.limit) else {
            return panel.child(label(
                "이 항목은 측정값이 없어 추이를 표시할 수 없습니다.",
                13.,
                MUTED,
            ));
        };
        let n = data.values.len();
        if n == 1 {
            return panel.child(label("두 번째 측정부터 추이가 표시됩니다.", 13., MUTED));
        }
        let unit = signal.unit();
        let selected = data.cursor(self.hover);
        let ago = n - 1 - selected;
        let when = if ago == 0 {
            "마지막 측정".to_owned()
        } else {
            format!("{ago}회 전")
        };
        let color = signal.color();
        let display = |v| value(Some(v), unit);
        let stats = row()
            .gap(px(18.))
            .flex_wrap()
            .children(
                [
                    ("최저", data.min),
                    ("평균", data.mean),
                    ("최고", data.values[data.peak]),
                ]
                .map(|(k, v)| {
                    row()
                        .gap(px(6.))
                        .child(label(k, 12., MUTED))
                        .child(bold(display(v), 13.))
                }),
            )
            .child(
                row()
                    .ml_auto()
                    .gap(px(6.))
                    .child(label(
                        if self.hover.is_none() {
                            format!("최고 지점  ·  {when}")
                        } else {
                            when
                        },
                        12.,
                        MUTED,
                    ))
                    .child(bold(display(data.values[selected]), 14.).text_color(rgb(color))),
            );
        let bounds = self.bounds.clone();
        let axis = col().justify_between().w(px(56.)).h_full().children(
            [data.ceiling, (data.floor + data.ceiling) * 0.5, data.floor]
                .map(|v| label(format!("{v:.0}{unit}"), 11., MUTED).text_right()),
        );
        let bands = self.analysis.bands(signal, Some(&data));
        let analysis = self.analysis.panel(signal, bands.as_ref(), None, cx);
        let graph = self.plot(n, cx).h(px(110.)).flex_1().min_w_0().child(
            canvas(
                move |b, _, _| bounds.set(b),
                move |b, _, w, _| data.paint(b, n, selected, color, bands.as_ref(), w),
            )
            .size_full(),
        );
        let caption = summary.updated.as_ref().map_or_else(
            || "마지막 측정".to_string(),
            |v| format!("마지막 측정  {v}"),
        );
        panel
            .child(stats)
            .child(
                row()
                    .gap(px(12.))
                    .pr(px(6.))
                    .h(px(126.))
                    .child(axis)
                    .child(graph),
            )
            .child(
                row()
                    .pl(px(66.))
                    .justify_between()
                    .child(label(format!("{}회 전", n - 1), 11., MUTED))
                    .child(self.analysis.toggle(cx))
                    .child(label(caption, 11., MUTED)),
            )
            .children(analysis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_window_excludes_older_peak_and_prefers_the_latest_tie() {
        let mut samples = VecDeque::from([99., 72., 80., 60., 80.]);
        let data = Data::recent(&samples, 4).unwrap();
        assert_eq!(data.min, 60.);
        assert_eq!(data.mean, 73.);
        assert_eq!(data.cursor(None), 3);
        assert_eq!(data.cursor(Some(-0.2)), 0);
        assert_eq!(data.cursor(Some(0.6)), 2);
        assert_eq!(data.cursor(Some(1.2)), 3);
        samples.push_back(67.);
        assert_eq!(Data::recent(&samples, 4).unwrap().peak, 2);
        assert_eq!(Data::recent(&samples, 60).unwrap().peak, 0);
    }

    #[test]
    fn flat_lines_and_readings_over_one_hundred_fit_the_scale() {
        for (low, high) in [
            (0., 0.),
            (50., 50.),
            (99.1, 99.1),
            (99., 106.4),
            (12., 91.),
            (-2.3, 1.5),
        ] {
            let graph = Data::recent(&VecDeque::from([low, high]), 12).unwrap();
            assert!(graph.floor <= low && high <= graph.ceiling);
            assert!(graph.ceiling - graph.floor >= 20.);
            if low >= 0. {
                assert!(graph.floor >= 0.);
            }
            if high <= 100. {
                assert!(graph.ceiling <= 100.);
            }
        }
    }

    #[test]
    fn ignores_missing_intervals_and_distinguishes_a_real_zero() {
        assert!(Data::recent(&VecDeque::new(), 12).is_none());
        assert!(Data::recent(&VecDeque::from([f32::NAN, 1.]), 12).is_none());
        let data = Data::recent(&VecDeque::from([0.]), 60).unwrap();
        assert_eq!(data.cursor(Some(1.)), 0);
        assert_eq!(data.mean, 0.);
        assert_eq!(data.min, 0.);
    }

    #[test]
    fn traffic_peaks_keep_each_direction_on_its_actual_side_of_the_unit_boundary() {
        let exact = Transfer {
            elapsed: 10.,
            bytes: [10, 10_000],
        };
        let below = Transfer {
            elapsed: 10.0000002,
            ..exact
        };
        let history = VecDeque::from([exact, below]);
        assert_eq!(
            traffic_peaks(&history, 2).map(guest_speed),
            ["1 B/s", "1.0 KB/s"]
        );
        assert_eq!(
            traffic_peaks(&history, 1).map(guest_speed),
            ["1 B/s 미만", "1000 B/s"]
        );
    }

    #[test]
    fn traffic_peaks_compare_rates_inside_the_selected_window_only() {
        let mut history = VecDeque::from([Transfer {
            elapsed: 1.,
            bytes: [50, 90],
        }]);
        history.extend(
            [Transfer {
                elapsed: 4.,
                bytes: [96, 16],
            }; 11],
        );
        history.push_back(Transfer {
            elapsed: 0.25,
            bytes: [2, 10],
        });
        assert_eq!(traffic_peaks(&history, 12), [24., 40.]);
        assert_eq!(traffic_peaks(&history, 30), [50., 90.]);
        assert_eq!(traffic_peaks(&history, 60), [50., 90.]);
    }

    #[test]
    fn traffic_means_use_elapsed_seconds_and_exclude_older_samples() {
        let mut summary = Overview::default();
        summary.traffic_history.extend([
            Transfer {
                elapsed: 0.5,
                bytes: [9000, 0],
            },
            Transfer {
                elapsed: 4.5,
                bytes: [1000, 5000],
            },
        ]);
        assert_eq!(
            traffic_means(summary.traffic_total(2)),
            ["2.0 KB/s", "1.0 KB/s"]
        );
        assert_eq!(
            traffic_means(summary.traffic_total(1)),
            ["222 B/s", "1.1 KB/s"]
        );
    }

    #[test]
    fn traffic_means_distinguish_zero_fractional_and_unavailable_rates() {
        let sample = |elapsed| {
            Some(Transfer {
                elapsed,
                bytes: [0, 1],
            })
        };
        assert_eq!(traffic_means(sample(2.)), ["0 B/s", "1 B/s 미만"]);
        for total in [None, sample(0.), sample(f64::NAN), sample(f64::INFINITY)] {
            assert_eq!(traffic_means(total), ["—", "—"]);
        }
    }

    #[test]
    fn traffic_shares_scale_and_only_compares_the_visible_pairs() {
        let pairs = VecDeque::from(
            [[20_000, 140], [1, 60], [8, 0]].map(|bytes| Transfer { elapsed: 2., bytes }),
        );
        let [rx, tx] = Data::traffic(&pairs, 2).unwrap();
        assert_eq!((rx.floor, tx.floor), (0., 0.));
        assert_eq!((rx.ceiling, tx.ceiling), (30., 30.));
        assert_eq!((rx.mean, tx.mean), (2.25, 15.));
        assert_eq!((rx.peak, tx.peak), (1, 0));
        assert_eq!(Data::shared_cursor(None, 2, None), 1);
        assert_eq!(Data::shared_cursor(None, 2, Some(0.)), 0);
    }

    #[test]
    fn zero_traffic_has_a_visible_scale_and_missing_traffic_has_no_chart() {
        assert!(Data::traffic(&VecDeque::new(), 12).is_none());
        let idle = VecDeque::from(
            [Transfer {
                elapsed: 1.,
                bytes: [0, 0],
            }; 2],
        );
        for data in Data::traffic(&idle, 12).unwrap() {
            assert_eq!((data.floor, data.ceiling, data.mean), (0., 1., 0.));
        }
    }

    #[test]
    fn selecting_traffic_changes_the_active_panel_but_keeps_metric_preferences() {
        let mut trend = Trend {
            together: true,
            limit: 12,
            ..Default::default()
        };
        trend.choose(Chart::Metric(Signal::Cpu));
        trend.hover = Some(0.5);
        trend.choose(Chart::Traffic);
        assert!(trend.chart == Some(Chart::Traffic) && trend.hover.is_none());
        trend.choose(Chart::Traffic);
        assert!(trend.chart.is_none());
        trend.choose(Chart::Metric(Signal::Cpu));
        assert!(trend.together && trend.limit == 12);
    }

    #[test]
    fn top_cards_address_the_matching_series_and_clear_old_hover() {
        let mut trend = Trend::default();
        for (index, signal) in [Signal::Cpu, Signal::Temperature, Signal::Memory]
            .into_iter()
            .enumerate()
        {
            trend.hover = Some(0.8);
            trend.choose(Chart::Metric(signal));
            assert!(trend.chart == Some(Chart::Metric(signal)));
            assert_eq!(signal as usize, index);
            assert!(trend.hover.is_none());
        }
        trend.choose(Chart::Metric(Signal::Memory));
        assert!(trend.chart.is_none());
    }

    #[test]
    fn recovered_sensor_only_has_values_at_the_right_end() {
        let temp = Data::recent(&[65., 91.2, 70.].into(), 60).unwrap();
        let cpu = Data::recent(&[2., 5., 30., 28., 71., 33.].into(), 60).unwrap();
        let index = Data::shared_cursor(Some(&temp), 6, None);
        assert_eq!(index, 4);
        assert_eq!(cpu.aligned(6, index), Some(71.));
        assert_eq!(temp.aligned(6, index), Some(91.2));
        assert_eq!(temp.aligned(6, 2), None);
        assert_eq!(temp.aligned(6, 3), Some(65.));
        assert_eq!(temp.aligned(6, 6), None);
    }

    #[test]
    fn latest_remains_visible_when_focus_sensor_disappears() {
        let zero = Data::recent(&[0.].into(), 12).unwrap();
        assert_eq!(Data::shared_cursor(None, 12, None), 11);
        assert_eq!(zero.aligned(12, 11), Some(0.));
        assert_eq!(zero.aligned(12, 10), None);
        assert_eq!(Data::shared_cursor(None, 12, Some(0.)), 0);
        assert_eq!(Data::shared_cursor(Some(&zero), 12, None), 11);
    }

    #[test]
    fn shared_hover_follows_the_full_range_instead_of_stretching_recent_values() {
        let main = Data::recent(&[53., 58., 61.].into(), 12).unwrap();
        let readings: VecDeque<_> = (1..=60).map(|i| i as f32).collect();
        for n in [12, 30, 60] {
            let other = Data::recent(&readings, n).unwrap();
            for x in [0., 0.5, 1.] {
                let i = Data::shared_cursor(Some(&main), n, Some(x));
                assert_eq!(i, other.cursor(Some(x)));
                assert_eq!(main.aligned(n, i), if x == 1. { Some(61.) } else { None });
            }
            assert_eq!(other.aligned(n, n - 2), Some(59.));
            assert_eq!(main.aligned(n, n - 2), Some(58.));
        }
    }
}
