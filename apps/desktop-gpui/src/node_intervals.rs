//! 추이에서 선택한 지표의 기준을 같은 회차에만 적용한다. 알림 기준과 독립적인 화면 상태다.
use super::*;

const HIGHLIGHT: u32 = 0xffb340;

impl Signal {
    fn levels(self) -> [(u8, &'static str); 4] {
        match self {
            Self::Cpu => [(25, "25%"), (50, "50%"), (70, "70%"), (90, "90%")],
            Self::Temperature => [(70, "70°C"), (80, "80°C"), (90, "90°C"), (95, "95°C")],
            Self::Memory => [(60, "60%"), (70, "70%"), (80, "80%"), (90, "90%")],
        }
    }
}

pub(super) struct Analysis {
    open: bool,
    levels: [u8; 3],
}

impl Default for Analysis {
    fn default() -> Self {
        Self {
            open: false,
            levels: [70, 80, 80],
        }
    }
}

#[derive(Clone)]
pub(super) struct Bands {
    hits: Vec<bool>,
    total: usize,
    longest: usize,
    current: usize,
}

impl Bands {
    fn new(values: &[f32], limit: u8) -> Self {
        let mut total = 0;
        let mut current = 0;
        let mut longest = 0;
        let mut hits = Vec::with_capacity(values.len());
        for &value in values {
            // 한 자리로 표시된 수치와 경계 판정이 서로 달라지지 않게 한다.
            let hit = (f64::from(value) * 10.).round_ties_even() >= f64::from(limit) * 10.;
            hits.push(hit);
            if hit {
                total += 1;
                current += 1;
                longest = longest.max(current);
            } else {
                current = 0;
            }
        }
        Self {
            hits,
            total,
            longest,
            current,
        }
    }

    // 두 지표가 모두 측정된 회차에서만 평균을 낸다. 기준 지표의 빈 앞부분은 '미만'에 포함하지 않는다.
    fn averages(&self, other: Option<&Data>) -> [(Option<f32>, usize); 2] {
        let mut sums = [(0f64, 0usize); 2];
        if let Some(data) = other {
            for (&hit, &number) in self.hits.iter().rev().zip(data.values.iter().rev()) {
                let (sum, n) = &mut sums[usize::from(!hit)];
                *sum += f64::from(number);
                *n += 1;
            }
        }
        sums.map(|(sum, n)| ((n > 0).then(|| (sum / n as f64) as f32), n))
    }

    fn ranges(&self, count: usize) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        if count < 2 || self.hits.len() > count {
            return out;
        }
        let last = (count - 1) as f32;
        let mut start = None;
        for (i, hit) in self.hits.iter().copied().chain([false]).enumerate() {
            let at = i + (count - self.hits.len());
            let edge = ((at as f32 - 0.5) / last).clamp(0., 1.);
            if hit {
                start.get_or_insert(edge);
            } else if let Some(left) = start.take() {
                out.push((left, edge));
            }
        }
        out
    }

    pub(super) fn paint(&self, b: Bounds<Pixels>, count: usize, w: &mut Window) {
        for (left, right) in self.ranges(count) {
            w.paint_quad(fill(
                Bounds::new(
                    point(b.left() + b.size.width * left, b.top()),
                    size(b.size.width * (right - left), b.size.height),
                ),
                rgb(HIGHLIGHT).alpha(0.19),
            ));
        }
    }
}

impl Analysis {
    pub(super) fn bands(&self, signal: Signal, data: Option<&Data>) -> Option<Bands> {
        if !self.open {
            return None;
        }
        Some(Bands::new(&data?.values, self.levels[signal as usize]))
    }

    pub(super) fn toggle(&self, cx: &Context<Dashboard>) -> impl IntoElement {
        let title = if self.open {
            "분석 닫기"
        } else {
            "구간 분석"
        };
        button("node-intervals", title, self.open)
            .h(px(25.))
            .px(px(8.))
            .role(gpui::Role::Button)
            .aria_label(title)
            .on_click(cx.listener(|this, _, _, cx| {
                let a = &mut this.node_trend.analysis;
                a.open = !a.open;
                cx.notify();
            }))
    }

    pub(super) fn panel(
        &self,
        focus: Signal,
        bands: Option<&Bands>,
        lines: Option<&[Option<Data>; 3]>,
        cx: &Context<Dashboard>,
    ) -> Option<Div> {
        if !self.open {
            return None;
        }
        let Some(bands) = bands else {
            return Some(label(
                format!("{} 측정값이 없어 구간을 나눌 수 없습니다.", focus.name()),
                12.,
                MUTED,
            ));
        };
        let selected = self.levels[focus as usize];
        let mut options = row()
            .flex_wrap()
            .gap(px(4.))
            .child(bold(format!("{} 기준", focus.name()), 13.).mr(px(5.)));
        for (i, (level, title)) in focus.levels().into_iter().enumerate() {
            options = options.child(
                button(("node-interval-limit", i), title, level == selected)
                    .h(px(25.))
                    .px(px(8.))
                    .role(gpui::Role::Button)
                    .aria_label(format!(
                        "{} 기준 {title}{}",
                        focus.name(),
                        selection_suffix(level == selected)
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.node_trend.analysis.levels[focus as usize] = level;
                        cx.notify();
                    })),
            );
        }
        options = options.child(
            row()
                .ml_auto()
                .gap(px(5.))
                .child(dot(HIGHLIGHT))
                .child(label(
                    format!("{}{} 이상", selected, focus.unit()),
                    12.,
                    MUTED,
                )),
        );
        let stats = row().flex_wrap().gap(px(15.)).children(
            [
                (
                    "기준 이상",
                    format!("{} / {}회", bands.total, bands.hits.len()),
                ),
                ("최장 연속", format!("{}회", bands.longest)),
                ("마지막까지 연속", format!("{}회", bands.current)),
            ]
            .map(|(key, reading)| {
                row()
                    .gap(px(5.))
                    .child(label(key, 12., MUTED))
                    .child(bold(reading, 13.))
            }),
        );
        let mut panel = col()
            .border_t_1()
            .border_color(rgb(LINE))
            .pt(px(8.))
            .gap(px(8.))
            .child(options)
            .child(stats);
        if let Some(lines) = lines {
            let mut table = col()
                .gap(px(5.))
                .rounded(px(8.))
                .p(px(9.))
                .bg(rgb(0xf6f8fc));
            for signal in [Signal::Cpu, Signal::Temperature, Signal::Memory] {
                if signal == focus {
                    continue;
                }
                let avgs = bands.averages(lines[signal as usize].as_ref());
                let mut line = row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(label(format!("{} 평균", signal.name()), 12., INK).w(px(88.)));
                for ((avg, n), key) in avgs.into_iter().zip(["기준 이상", "미만"]) {
                    line = line.child(
                        row()
                            .flex_1()
                            .min_w(px(140.))
                            .gap(px(5.))
                            .child(label(key, 12., MUTED))
                            .child(bold(value(avg, signal.unit()), 12.))
                            .child(label(format!("({n}회)"), 11., MUTED)),
                    );
                }
                table = table.child(line);
            }
            panel = panel.child(table);
        }
        Some(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_use_display_precision_and_distinguish_last_streak_from_the_longest() {
        let raw = [79.96, 80., 86., 79.91, 80., 79.94, 90., 95.];
        let bands = Bands::new(&raw, 80);
        assert_eq!((bands.total, bands.longest, bands.current), (6, 3, 2));
        assert_eq!(bands.ranges(8).len(), 3);
        for (&v, &hit) in raw.iter().zip(&bands.hits) {
            assert_eq!(hit, format!("{v:.1}").parse::<f32>().unwrap() >= 80.);
        }
        let stopped = Bands::new(&raw[..6], 80);
        assert_eq!((stopped.longest, stopped.current), (3, 0));
    }

    #[test]
    fn ranges_use_full_half_cells_at_edges_and_align_recently_recovered_sensor() {
        let isolated = Bands::new(&[95., 5., 100.], 90);
        assert_eq!(isolated.ranges(3), [(0., 0.25), (0.75, 1.)]);
        assert_eq!(isolated.ranges(5), [(0.375, 0.625), (0.875, 1.)]);
        let active = Bands::new(&[80., 90., 100.], 80);
        assert_eq!(active.ranges(3), [(0., 1.)]);
        assert_eq!(active.ranges(5), [(0.375, 1.)]);
        assert!(active.ranges(1).is_empty());
        let low = Bands::new(&[0., 0., 0.], 80);
        assert_eq!((low.total, low.current, low.longest), (0, 0, 0));
        assert!(low.ranges(3).is_empty());
    }

    #[test]
    fn averages_ignore_leading_gaps_for_either_sensor_and_keep_measured_zero() {
        let focus = Bands::new(&[80., 50., 83.], 80);
        let earlier = Data::recent(&VecDeque::from([99., 98., 6., 0., 10.]), 60);
        let later = Data::recent(&VecDeque::from([0., 12.]), 60);
        assert_eq!(
            focus.averages(earlier.as_ref()),
            [(Some(8.), 2), (Some(0.), 1)]
        );
        assert_eq!(
            focus.averages(later.as_ref()),
            [(Some(12.), 1), (Some(0.), 1)]
        );
        assert_eq!(focus.averages(None), [(None, 0), (None, 0)]);
        let low = Bands::new(&[40., 50.], 80);
        assert_eq!(low.averages(later.as_ref()), [(None, 0), (Some(6.), 2)]);
    }

    #[test]
    fn analysis_uses_only_the_active_window_and_offers_no_result_without_a_sensor() {
        let all = VecDeque::from([100., 95., 80., 10.]);
        let last = Data::recent(&all, 2);
        let mut analysis = Analysis::default();
        assert!(analysis.bands(Signal::Temperature, last.as_ref()).is_none());
        analysis.open = true;
        assert!(analysis.bands(Signal::Temperature, None).is_none());
        let band = analysis.bands(Signal::Temperature, last.as_ref()).unwrap();
        assert_eq!((band.total, band.longest, band.current), (1, 1, 0));
        analysis.levels[Signal::Temperature as usize] = 95;
        assert_eq!(
            analysis
                .bands(Signal::Temperature, last.as_ref())
                .unwrap()
                .total,
            0
        );
        assert_eq!(analysis.bands(Signal::Cpu, last.as_ref()).unwrap().total, 1);
    }
}
