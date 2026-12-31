//! Proxmox가 집계한 사용량과 구분할 수 있도록 Linux 내부의 가용량과 조회 시각을 함께 표시한다.
use super::*;
use crate::dashboard::guest_tools::Memory;
use crate::ssh::ops::memory::Reading;

fn swap_text(swap: Option<(u64, u64)>) -> String {
    match swap {
        None => "미확인".into(),
        Some((0, 0)) => "미설정".into(),
        Some((used, total)) => format!("{} / {}", quantity(used), quantity(total)),
    }
}

fn metrics(reading: Reading, narrow: bool) -> Div {
    let ratio = reading.available as f64 / reading.total as f64;
    let field = |title, value: String| {
        col()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .child(label(title, 12., MUTED))
            .child(bold(value, 14.))
    };
    let available = field(
        "게스트 가용 / 전체",
        format!(
            "{} / {}",
            quantity(reading.available),
            quantity(reading.total)
        ),
    );
    let rate = col()
        .gap(px(4.))
        .child(label(percentage(ratio), 16., CPU).font_weight(FontWeight::SEMIBOLD))
        .child(
            div()
                .min_w(px(72.))
                .h(px(4.))
                .rounded_full()
                .bg(rgb(LINE))
                .child(
                    div()
                        .w(relative(ratio as f32))
                        .h_full()
                        .rounded_full()
                        .bg(rgb(CPU)),
                ),
        );
    let left = row().gap(px(10.)).child(available).child(rate);
    let right = row()
        .gap(px(12.))
        .child(field("캐시", amount(reading.cached)))
        .child(
            field("스왑 사용 / 전체", swap_text(reading.swap))
                .flex_grow_0()
                .min_w(px(164.)),
        );
    if narrow {
        col().gap(px(10.)).child(left).child(right)
    } else {
        row()
            .gap(px(28.))
            .child(left.flex_1())
            .child(right.flex_1())
    }
}

impl Dashboard {
    pub(super) fn guest_memory_card(&self, m: &Monitor, narrow: bool, cx: &Context<Self>) -> Div {
        let panel = card().p(px(16.)).gap(px(10.));
        let heading = row()
            .gap(px(8.))
            .min_h(px(30.))
            .child(icon(MEMORY_ICON, CPU, 17.))
            .child(bold("Linux 내부 메모리", 15.));
        let Some(route) = self.pve.route(m) else {
            return panel.child(heading).child(label(
                "아래 게스트 연결에서 SSH 주소를 지정하세요.",
                12.,
                MUTED,
            ));
        };
        let state = self.guest_tools.memory;
        if matches!(state, Memory::Loading) {
            return panel.child(heading.child(label("SSH 조회 중…", 12., MUTED).ml_auto()));
        }
        let title = if matches!(state, Memory::Idle) {
            "내부 메모리 조회"
        } else {
            "다시 조회"
        };
        let action = self.guest_tool_button(
            button("guest-memory-read", title, true)
                .flex_shrink_0()
                .ml_auto(),
            format!("{} 내부 메모리 조회", route.guest.label()),
            None,
            &route,
            cx,
            |this, _, cx| this.read_guest_memory(cx),
        );
        let panel = panel.child(heading.child(action));
        match state {
            Memory::Ready(value, at) => {
                let day = at
                    .to_offset(time::UtcOffset::from_hms(9, 0, 0).unwrap())
                    .date();
                panel
                    .child(metrics(value, narrow))
                    .child(label(
                        format!("직접 조회  {day} {} KST  ·  가용량에는 회수 가능한 캐시 일부가 포함됩니다.", crate::ubuntu::clock(at)),
                        12., MUTED,
                    ))
            }
            Memory::Failed(message) => panel.child(label(message, 13., ORANGE)),
            _ => panel.child(label(
                "SSH로 게스트의 가용 메모리와 캐시, 스왑을 한 번 읽습니다.",
                12.,
                MUTED,
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_unknown_disabled_and_unused_swap() {
        assert_eq!(swap_text(None), "미확인");
        assert_eq!(swap_text(Some((0, 0))), "미설정");
        assert_eq!(swap_text(Some((0, 1 << 30))), "0 B / 1 GiB");
        assert_eq!(swap_text(Some((1 << 20, 1 << 30))), "1 MiB / 1 GiB");
    }
}
