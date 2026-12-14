use crate::monitor::{Monitor, Sample, Timeline};
use gpui::{Bounds, Div, PathBuilder, Pixels, Window, canvas, div, point, prelude::*, px, rgb};
use std::{cell::Cell, rc::Rc};

pub const CPU: u32 = 0x3267e5;
pub const MEMORY: u32 = 0x8760d9;

#[derive(Default)]
pub struct Chart {
    bounds: Rc<Cell<Bounds<Pixels>>>,
    hover: Option<usize>,
    pub pinned: Option<u64>,
}

impl Chart {
    pub fn move_to(&mut self, x: Pixels, range: usize) -> bool {
        let bounds = self.bounds.get();
        if self.pinned.is_some() || bounds.size.width <= px(0.) {
            return false;
        }
        let fraction = (x - bounds.left()) / bounds.size.width;
        let index = (fraction.clamp(0., 1.) * (range - 1) as f32).round() as usize;
        self.hover.replace(index) != Some(index)
    }

    pub fn leave(&mut self) {
        self.hover = None;
    }

    pub fn toggle_pin(&mut self, x: Pixels, range: usize, now: u64) {
        if self.pinned.take().is_some() {
            self.hover = None;
        } else {
            self.move_to(x, range);
            self.pinned = self.hover.map(|i| now - (range - 1 - i) as u64);
        }
    }

    pub fn reset(&mut self) {
        self.pinned = None;
        self.hover = None;
    }

    // 표본의 절대 순번으로 고정해야 새 값이 들어와도 다른 시점으로 바뀌지 않는다.
    fn selection(&self, first: u64, count: usize) -> Option<usize> {
        let i = match self.pinned {
            Some(t) => t.checked_sub(first)? as usize,
            None => self.hover?,
        };
        (i < count).then_some(i)
    }

    pub fn draw(&self, model: &Monitor, timeline: Timeline) -> Div {
        let range = timeline.count;
        let points = timeline.points(model);
        let selected = self.selection(timeline.last + 1 - range as u64, range);
        let measured = self.bounds.clone();
        let mut graph = div().relative().size_full();
        if let Some(i) = selected {
            let s = points[i];
            let x = self.bounds.get().size.width * (i as f32 / (range - 1) as f32);
            let left = (x - px(123.))
                .max(px(0.))
                .min((self.bounds.get().size.width - px(246.)).max(px(0.)));
            let seconds =
                (range - i - 1) as u64 * timeline.step + model.current().second % timeline.step;
            let age = if seconds >= 3600 {
                format!("{}시간 {}분", seconds / 3600, seconds % 3600 / 60)
            } else if seconds >= 60 {
                format!("{}분 {}초", seconds / 60, seconds % 60)
            } else {
                format!("{seconds}초")
            };
            let prefix = if self.pinned.is_some() {
                "고정  "
            } else {
                ""
            };
            graph = graph.child(
                div()
                    .absolute()
                    .top(px(0.))
                    .left(left)
                    .w(px(246.))
                    .h(px(26.))
                    .bg(rgb(0x26324a))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(0xffffff))
                    .text_size(px(11.))
                    .child(format!(
                        "{prefix}{age} 전    CPU {:.0}%    RAM {:.0}%",
                        s.cpu,
                        s.ram_percent()
                    )),
            );
        }
        let plot = canvas(
            move |bounds, _, _| measured.set(bounds),
            move |bounds, _, window, _| paint(bounds, &points, selected, window),
        );
        div()
            .relative()
            .size_full()
            .child(plot.size_full())
            .child(graph.absolute().inset_0())
    }
}

fn paint(b: Bounds<Pixels>, samples: &[Sample], selected: Option<usize>, window: &mut Window) {
    let x = |i: usize| b.left() + b.size.width * (i as f32 / (samples.len() - 1) as f32);
    let y = |value: f32| b.bottom() - b.size.height * (value / 100.).clamp(0., 1.);
    let mut grid = PathBuilder::stroke(px(1.));
    for tick in [0., 25., 50., 75., 100.] {
        grid.move_to(point(b.left(), y(tick)));
        grid.line_to(point(b.right(), y(tick)));
    }
    if let Ok(path) = grid.build() {
        window.paint_path(path, rgb(0xe9edf3));
    }
    let mut cpu = PathBuilder::stroke(px(2.));
    let mut ram = PathBuilder::stroke(px(1.8));
    let mut fill = PathBuilder::fill();
    fill.move_to(b.bottom_left());
    for (i, sample) in samples.iter().enumerate() {
        let a = point(x(i), y(sample.cpu));
        let m = point(x(i), y(sample.ram_percent()));
        if i == 0 {
            cpu.move_to(a);
            ram.move_to(m);
        } else {
            cpu.line_to(a);
            ram.line_to(m);
        }
        fill.line_to(a);
    }
    fill.line_to(b.bottom_right());
    fill.close();
    for (builder, color) in [
        (fill, rgb(CPU).alpha(0.09)),
        (cpu, rgb(CPU)),
        (ram, rgb(MEMORY)),
    ] {
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }
    if let Some(i) = selected {
        let mut guide = PathBuilder::stroke(px(1.));
        guide.move_to(point(x(i), b.top()));
        guide.line_to(point(x(i), b.bottom()));
        if let Ok(path) = guide.build() {
            window.paint_path(path, rgb(0x77869f));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn pin_tracks_the_same_sample_until_it_leaves_the_visible_history() {
        let mut chart = Chart::default();
        chart.bounds.set(Bounds::new(
            point(px(10.), px(10.)),
            size(px(590.), px(200.)),
        ));
        chart.toggle_pin(px(210.), 60, 299);
        assert_eq!(chart.selection(240, 60), Some(20));
        chart.leave();
        assert!(!chart.move_to(px(600.), 60));
        assert_eq!(chart.selection(241, 60), Some(19));
        assert_eq!(chart.selection(260, 60), Some(0));
        assert_eq!(chart.selection(261, 60), None);
        chart.toggle_pin(px(250.), 60, 320);
        assert_eq!(chart.pinned, None);
    }

    #[test]
    fn pointer_stays_in_bounds_and_reset_clears_selection() {
        let mut chart = Chart::default();
        assert!(!chart.move_to(px(15.), 300));
        chart.bounds.set(Bounds::new(
            point(px(10.), px(5.)),
            size(px(200.), px(100.)),
        ));
        chart.move_to(px(-50.), 300);
        assert_eq!(chart.selection(0, 300), Some(0));
        chart.move_to(px(210.), 300);
        assert_eq!(chart.selection(0, 300), Some(299));
        chart.toggle_pin(px(410.), 300, 299);
        assert_eq!(chart.pinned, Some(299));
        chart.reset();
        assert_eq!(chart.selection(240, 60), None);
    }
}
