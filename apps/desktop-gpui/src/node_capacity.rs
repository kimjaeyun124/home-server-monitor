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

pub(super) fn size_text(n: u64) -> String {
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

pub(super) fn percent(used: u64, total: u64) -> String {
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

// 목표까지 남은 양은 내리고 줄여야 할 양은 올려 표시한다. 실제 공간을 예약하지 않는다.
fn target_amount(bytes: u64, round_up: bool) -> String {
    let Some((unit, name)) = [
        (1u64 << 40, "TiB"),
        (GIB, "GiB"),
        (1 << 20, "MiB"),
        (1024, "KiB"),
    ]
    .into_iter()
    .find(|(n, _)| bytes >= *n) else {
        return format!("{bytes} B");
    };
    let scaled = u128::from(bytes) * 100;
    let value = if round_up {
        scaled.div_ceil(u128::from(unit))
    } else {
        scaled / u128::from(unit)
    };
    format!("{}.{:02} {name}", value / 100, value % 100)
}

fn target_bytes(total: u64, goal: u8) -> u64 {
    (u128::from(total) * u128::from(goal) / 100) as u64
}

fn within_goal(space: &Space, extra: u64, goal: u8) -> bool {
    space
        .used
        .checked_add(extra)
        .is_some_and(|used| used <= target_bytes(space.total, goal))
}

fn target_balance(space: &Space, extra: u64, goal: u8) -> (String, u32) {
    let allowed = target_bytes(space.total, goal);
    // 추가할 용량만으로 목표를 넘으면 기존 데이터를 전부 비워도 맞출 수 없다.
    if extra > allowed {
        return (
            format!(
                "추가량만으로 목표보다 {} 초과",
                target_amount(extra - allowed, true)
            ),
            ORANGE,
        );
    }
    let limit = allowed - extra;
    match space.used.cmp(&limit) {
        Ordering::Less => (
            format!("목표까지 {} 여유", target_amount(limit - space.used, false)),
            GREEN,
        ),
        Ordering::Equal => ("목표선 도달".into(), CPU),
        Ordering::Greater => (
            format!(
                "목표까지 {} 감축 필요",
                target_amount(space.used - limit, true)
            ),
            ORANGE,
        ),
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
            self.node_usage_goal = 85;
            self.node_goal_only = false;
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

pub(super) fn controls(
    input: &Entity<Input>,
    goal: u8,
    cx: &Context<Dashboard>,
) -> (Div, Option<u64>) {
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
    let mut targets = row()
        .gap(px(6.))
        .flex_wrap()
        .child(bold("목표 사용률", 13.));
    for (n, caption) in [
        (70u8, "70%"),
        (75, "75%"),
        (80, "80%"),
        (85, "85%"),
        (90, "90%"),
    ] {
        targets = targets.child(
            button(("storage-goal", usize::from(n)), caption, n == goal)
                .role(gpui::Role::Button)
                .aria_label(format!("목표 사용률 {caption}"))
                .aria_toggled((n == goal).into())
                .h(px(27.))
                .border_1()
                .border_color(rgb(if goal == n { CPU } else { LINE }))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(field) = &this.node_capacity {
                        this.node_usage_goal = n;
                        w.focus(&field.read(cx).focus.clone(), cx);
                        cx.notify();
                    }
                })),
        );
    }
    let targets = targets.child(label("막대의 세로선", 11., MUTED));
    let details = match result {
        Err(e) => label(e, 12., ORANGE),
        Ok(None) => label(
            "현재 사용량을 기준으로 계산합니다. 추가 용량을 입력하면 예상 사용량과 비교합니다.",
            12.,
            MUTED,
        ),
        Ok(Some(_)) => row()
            .gap(px(7.))
            .flex_wrap()
            .child(dot(CPU))
            .child(label("현재 사용량", 12., MUTED))
            .child(dot(MEMORY).ml(px(8.)))
            .child(label("추가 예상량", 12., MUTED))
            .child(label("예상 사용률 85% 이상은 주황색으로 표시합니다.", 12., MUTED).ml_auto()),
    };
    let form = col().gap(px(8.)).child(choices).child(targets).child(details)
        .child(label("항목별로 따로 계산합니다. 예약 공간이나 할당 한도에 따라 실제로 쓸 수 있는 양은 다를 수 있습니다.", 12., MUTED));
    (form, result.ok().map(|extra| extra.unwrap_or(0)))
}

pub(super) fn result_filter(goal_only: bool, cx: &Context<Dashboard>) -> Div {
    let mut options = row().gap(px(6.)).flex_wrap().child(bold("계산 결과", 13.));
    for (id, caption, only) in [
        ("capacity-all", "전체 보기", false),
        ("capacity-goal-only", "목표 이내만 보기", true),
    ] {
        let selected = only == goal_only;
        options = options.child(
            button(id, caption, selected)
                .role(gpui::Role::Button)
                .aria_label(format!("계산 결과 {caption}"))
                .aria_toggled(selected.into())
                .border_1()
                .border_color(rgb(if selected { CPU } else { LINE }))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Some(field) = &this.node_capacity {
                        this.node_goal_only = only;
                        w.focus(&field.read(cx).focus.clone(), cx);
                        cx.notify();
                    }
                })),
        );
    }
    options
}

pub(super) fn estimates(
    caption: &'static str,
    list: &[Space],
    extra: u64,
    goal: u8,
    goal_only: bool,
) -> Div {
    let matches = list.iter().filter(|s| within_goal(s, extra, goal)).count();
    let mut rows = col()
        .gap(px(11.))
        .border_t_1()
        .border_color(rgb(LINE))
        .pt(px(11.))
        .child(
            row()
                .flex_wrap()
                .gap(px(8.))
                .child(bold(caption, 13.))
                .child(label(
                    format!("목표 이내 {matches} / {}개", list.len()),
                    12.,
                    MUTED,
                )),
        );
    if list.is_empty() {
        return rows.child(label("최근 사용량을 확인할 수 없습니다.", 13., MUTED));
    }
    if goal_only && matches == 0 {
        return rows.child(label(
            "목표 이내인 항목이 없습니다. ‘전체 보기’에서 초과량을 확인하세요.",
            13.,
            MUTED,
        ));
    }
    for (index, space) in list.iter().enumerate() {
        if goal_only && !within_goal(space, extra, goal) {
            continue;
        }
        let free = space.total - space.used;
        let (usage, balance, color) = estimate(space, extra);
        let full = space.name.clone();
        let (target, target_color) = target_balance(space, extra, goal);
        let bar = row()
            .relative()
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
            )
            .child(
                div()
                    .absolute()
                    .left(relative(f32::from(goal) / 100.))
                    .w(px(2.))
                    .h_full()
                    .bg(rgb(INK)),
            );
        rows = rows.child(
            col()
                .gap(px(5.))
                .child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(
                            bold(space.name.clone(), 13.)
                                .min_w_0()
                                .max_w_full()
                                .truncate()
                                .id((caption, index))
                                .tooltip(move |_, cx| {
                                    cx.new(|_| console::ToolLabel(full.clone().into())).into()
                                }),
                        )
                        .child(
                            label(
                                if extra == 0 {
                                    usage
                                } else {
                                    format!("{} → {usage}", percent(space.used, space.total))
                                },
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
                .child(
                    row()
                        .gap(px(5.))
                        .flex_wrap()
                        .child(label(
                            format!(
                                "현재 {} / {}",
                                size_text(space.used),
                                size_text(space.total)
                            ),
                            12.,
                            MUTED,
                        ))
                        .child(
                            label(target, 12., target_color)
                                .ml_auto()
                                .font_weight(FontWeight::MEDIUM),
                        ),
                ),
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

    #[test]
    fn target_filter_respects_whole_bytes_at_the_limit() {
        let current = volume(101, 80);
        assert!(within_goal(&current, 5, 85));
        assert!(!within_goal(&current, 6, 85));
        assert!(within_goal(&current, 6, 90));
        assert!(!within_goal(&current, 0, 75));
        assert!(within_goal(&volume(100 * GIB, 75 * GIB), 10 * GIB, 85));
        assert!(!within_goal(&volume(100 * GIB, 75 * GIB + 1), 10 * GIB, 85));
    }

    #[test]
    fn target_filter_cannot_wrap_or_combine_matching_names() {
        let mut spaces = [
            volume(100, 79),
            volume(120, 80),
            volume(u64::MAX, u64::MAX - 1),
        ];
        assert_eq!(spaces.iter().filter(|s| within_goal(s, 10, 85)).count(), 1);
        assert!(!within_goal(&spaces[2], 2, 90));
        spaces[2].used = u64::MAX / 2;
        assert!(within_goal(&spaces[2], 1, 85));
        assert!(!within_goal(&spaces[2], u64::MAX, 85));
    }

    #[test]
    fn target_reserves_whole_bytes_and_cannot_borrow_a_byte_from_another_store() {
        let current = volume(101, 80);
        assert_eq!(
            target_balance(&current, 4, 85),
            ("목표까지 1 B 여유".into(), GREEN)
        );
        assert_eq!(target_balance(&current, 5, 85), ("목표선 도달".into(), CPU));
        assert_eq!(
            target_balance(&current, 6, 85),
            ("목표까지 1 B 감축 필요".into(), ORANGE)
        );
        assert_eq!(
            target_balance(&volume(1, 0), 1, 90),
            ("추가량만으로 목표보다 1 B 초과".into(), ORANGE)
        );
        assert_eq!(target_balance(&volume(101, 81), 5, 85).1, ORANGE);
    }

    #[test]
    fn margin_and_excess_round_in_opposite_directions() {
        assert_eq!(target_amount(GIB + 1, false), "1.00 GiB");
        assert_eq!(target_amount(GIB + 1, true), "1.01 GiB");
        let space = volume(110 * GIB, 95 * GIB);
        assert_eq!(
            target_balance(&space, 0, 85).0,
            "목표까지 1.50 GiB 감축 필요"
        );
        assert_eq!(
            target_balance(&space, 10 * GIB, 80).0,
            "목표까지 17.00 GiB 감축 필요"
        );
        assert_eq!(target_balance(&space, 0, 90).0, "목표까지 4.00 GiB 여유");
    }

    #[test]
    fn both_overflowing_sums_and_nearly_full_stores_have_meaningful_estimates() {
        let full = volume(u64::MAX, u64::MAX);
        let allowed = (u128::from(full.total) * 90 / 100) as u64;
        assert_eq!(
            target_balance(&full, allowed, 90).0,
            "목표까지 16777216.00 TiB 감축 필요"
        );
        assert_eq!(
            target_balance(&full, allowed + 1, 90).0,
            "추가량만으로 목표보다 1 B 초과"
        );
        assert_eq!(
            target_balance(&volume(u64::MAX, allowed - 1), 0, 90).0,
            "목표까지 1 B 여유"
        );
    }
}
