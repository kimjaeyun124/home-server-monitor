//! 같은 물리 장치의 저장소와 파일시스템이 함께 보일 수 있다. 한 번에 한 곳에 쓸 때의 차이만 계산한다.
use super::*;
use std::cmp::Ordering;

const GIB: u64 = 1 << 30;

fn requested(text: &str) -> Result<Option<u64>, &'static str> {
    const FORMAT: &str = "0보다 큰 GiB 단위 숫자를 소수 셋째 자리까지 입력하세요.";
    const LIMIT: &str = "계산할 수 있는 용량을 초과했습니다.";
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    if part.len() > 3
        || !whole
            .bytes()
            .chain(part.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(FORMAT);
    }
    let units = if whole.is_empty() {
        0
    } else {
        whole.parse::<u64>().map_err(|_| LIMIT)?
    };
    // 0.1 GiB 같은 소수는 바이트 단위로 올림해 여유 공간을 과장하지 않는다.
    let fraction = part.parse::<u64>().unwrap_or(0);
    let bytes = (fraction * GIB).div_ceil(10u64.pow(part.len() as u32));
    let total = units
        .checked_mul(GIB)
        .and_then(|n| n.checked_add(bytes))
        .ok_or(LIMIT)?;
    if total == 0 {
        return Err(FORMAT);
    }
    Ok(Some(total))
}

fn size_text(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1 << 20 {
        format!("{:.1} KiB", n as f64 / 1024.)
    } else if n < 1 << 40 {
        memory(n)
    } else {
        format!("{:.2} TiB", n as f64 / (1u64 << 40) as f64)
    }
}

fn percent(used: u64, total: u64) -> String {
    let ratio = used as f64 / total as f64;
    if used < total && ratio >= 0.9995 {
        ">99.9%".into()
    } else if ratio >= 0.8495 && (used as u128) * 100 < total as u128 * 85 {
        "<85.0%".into()
    } else if used > 0 && ratio < 0.0005 {
        "<0.1%".into()
    } else {
        format!("{:.1}%", ratio * 100.)
    }
}

fn estimate(space: &Space, extra: u64) -> (String, String, u32) {
    let free = space.total - space.used;
    match free.cmp(&extra) {
        Ordering::Less => (
            "100% 초과".into(),
            format!("{} 부족", size_text(extra - free)),
            ORANGE,
        ),
        Ordering::Equal => ("100%".into(), "여유 없음".into(), ORANGE),
        Ordering::Greater => {
            let used = space.used + extra;
            let warning = used as u128 * 100 >= space.total as u128 * 85;
            (
                percent(used, space.total),
                format!("{} 남음", size_text(free - extra)),
                if warning { ORANGE } else { GREEN },
            )
        }
    }
}

impl Dashboard {
    pub(super) fn toggle_capacity(
        &mut self,
        anchor: &gpui::ScrollAnchor,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.node_capacity.take().is_some() {
            w.focus(&self.focus, cx);
        } else {
            let input = Input::new(cx, "예) 10.5", "", false);
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            w.focus(&input.read(cx).focus.clone(), cx);
            self.node_capacity = Some(input);
            anchor.scroll_to(w, cx);
        }
        cx.notify();
    }

    fn capacity_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = &self.node_capacity else {
            return;
        };
        if !input.read(cx).focus.is_focused(w) || input.read(cx).composing() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" => {
                self.node_capacity = None;
                w.focus(&self.focus, cx);
                cx.notify();
            }
            "tab" | "enter" => w.focus(&self.focus, cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

pub(super) fn controls(input: &Entity<Input>, cx: &Context<Dashboard>) -> (Div, Option<u64>) {
    let result = requested(&input.read(cx).text);
    let mut choices = row()
        .gap(px(6.))
        .flex_wrap()
        .child(bold("추가 용량", 13.))
        .child(
            div()
                .w(px(130.))
                .on_key_down(cx.listener(Dashboard::capacity_key))
                .child(input.clone()),
        )
        .child(label("GiB", 13., MUTED).mr(px(6.)));
    for (n, caption) in [
        (1u64, "1 GiB"),
        (10, "10 GiB"),
        (32, "32 GiB"),
        (100, "100 GiB"),
    ] {
        choices = choices.child(
            button(("size-choice", n), caption, result == Ok(Some(n * GIB)))
                .border_1()
                .border_color(rgb(LINE))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(field) = &this.node_capacity {
                        field.update(cx, |i, cx| i.set(n.to_string(), cx));
                        w.focus(&field.read(cx).focus.clone(), cx);
                    }
                })),
        );
    }
    let details = match result {
        Err(e) => label(e, 12., ORANGE),
        Ok(None) => label(
            "예상 크기를 입력하면 현재 사용량에 더해 각 항목의 여유 공간을 계산합니다.",
            12.,
            MUTED,
        ),
        Ok(Some(_)) => row()
            .gap(px(7.))
            .child(dot(CPU))
            .child(label("현재 사용량", 12., MUTED))
            .child(dot(MEMORY).ml(px(8.)))
            .child(label("추가 예상량", 12., MUTED))
            .child(label("예상 사용률 85% 이상은 주황색으로 표시합니다.", 12., MUTED).ml_auto()),
    };
    let form = col().gap(px(8.)).child(choices).child(details)
        .child(label("항목별로 따로 계산합니다. 예약 공간이나 할당 한도에 따라 실제로 쓸 수 있는 양은 다를 수 있습니다.", 12., MUTED));
    (form, result.ok().flatten())
}

pub(super) fn estimates(caption: &'static str, list: &[Space], extra: u64) -> Div {
    let mut rows = col()
        .gap(px(11.))
        .border_t_1()
        .border_color(rgb(LINE))
        .pt(px(11.))
        .child(bold(caption, 13.));
    if list.is_empty() {
        return rows.child(label("최근 사용량을 확인할 수 없습니다.", 13., MUTED));
    }
    for (index, space) in list.iter().enumerate() {
        let free = space.total - space.used;
        let (usage, balance, color) = estimate(space, extra);
        let full = space.name.clone();
        let bar = row()
            .rounded_full()
            .overflow_hidden()
            .bg(rgb(LINE))
            .h(px(6.))
            .child(
                div()
                    .h_full()
                    .w(relative(space.used as f32 / space.total as f32))
                    .bg(rgb(CPU)),
            )
            .child(
                div()
                    .h_full()
                    .w(relative(extra.min(free) as f32 / space.total as f32))
                    .bg(rgb(MEMORY)),
            );
        rows = rows.child(
            col()
                .gap(px(5.))
                .child(
                    row()
                        .gap(px(8.))
                        .child(
                            bold(space.name.clone(), 13.)
                                .min_w_0()
                                .truncate()
                                .id((caption, index))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| console::ToolLabel(full.clone().into())).into()
                                }),
                        )
                        .child(
                            label(
                                format!("{} → {usage}", percent(space.used, space.total)),
                                12.,
                                MUTED,
                            )
                            .ml_auto()
                            .flex_shrink_0(),
                        )
                        .child(
                            label(balance, 13., color)
                                .font_weight(FontWeight::SEMIBOLD)
                                .w(px(160.))
                                .flex_shrink_0()
                                .text_right(),
                        ),
                )
                .child(bar)
                .child(label(
                    format!(
                        "현재 {} / {} 사용   ·   남은 공간 {}",
                        size_text(space.used),
                        size_text(space.total),
                        size_text(free)
                    ),
                    12.,
                    MUTED,
                )),
        );
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(total: u64, used: u64) -> Space {
        Space {
            name: "shared".into(),
            total,
            used,
        }
    }

    #[test]
    fn gib_input_rounds_up_to_bytes_without_overflow() {
        assert_eq!(requested("  "), Ok(None));
        assert_eq!(requested(".5"), Ok(Some(GIB / 2)));
        assert_eq!(requested(" 10.125 "), Ok(Some(10 * GIB + GIB / 8)));
        assert_eq!(requested("0.001"), Ok(Some(1_073_742)));
        assert!(requested("17179869183.999").is_ok());
        for v in [
            "17179869184",
            "99999999999999999999999",
            "0",
            "0.000",
            ".",
            "0.1001",
            "2.1.1",
            "-1",
            "+2",
            "1e6",
            "３",
            "NaN",
            "5G",
            "10,0",
        ] {
            assert!(requested(v).is_err(), "{v}");
        }
    }

    #[test]
    fn same_name_does_not_pool_free_space_and_one_byte_is_visible() {
        let first = volume(20 * GIB, 10 * GIB);
        let second = volume(40 * GIB, 38 * GIB);
        assert_eq!(estimate(&first, 10 * GIB).1, "여유 없음");
        assert_eq!(estimate(&second, 10 * GIB).1, "8.0 GiB 부족");
        assert_eq!(
            estimate(&first, 10 * GIB - 1),
            (">99.9%".into(), "1 B 남음".into(), ORANGE)
        );
        assert_eq!(estimate(&first, 10 * GIB + 1).1, "1 B 부족");
        assert_eq!(estimate(&volume(u64::MAX, 1), u64::MAX).1, "1 B 부족");
    }

    #[test]
    fn warning_uses_exact_usage_before_display_rounding() {
        let v = volume(100_000, 84_900);
        assert_eq!(
            estimate(&v, 99),
            ("<85.0%".into(), "14.6 KiB 남음".into(), GREEN)
        );
        assert_eq!(estimate(&v, 100).2, ORANGE);
        assert_eq!(percent(1, u64::MAX), "<0.1%");
        assert_eq!(percent(0, u64::MAX), "0.0%");
    }
}
