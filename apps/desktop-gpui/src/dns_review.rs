//! 편집 확인에는 입력창의 원문 대신 검사를 마친 변경 요청의 값을 표시한다.
use super::*;
use gpui::{HighlightStyle, StyledText};
use std::ops::Range;

impl Dialog {
    pub(super) fn dns_comparison(&self) -> Option<(&cf::Fields, &cf::Fields)> {
        let Action::CloudConfirm(change) = &self.action else {
            return None;
        };
        Some((&change.before.as_ref()?.fields, change.after.as_ref()?))
    }
}

struct FieldRow {
    title: &'static str,
    before: String,
    after: String,
}

fn rows(before: &cf::Fields, after: &cf::Fields) -> Vec<FieldRow> {
    let mut fields = Vec::with_capacity(6);
    let mut add = |title, value: fn(&cf::Fields) -> String| {
        fields.push(FieldRow {
            title,
            before: value(before),
            after: value(after),
        });
    };
    add("이름", |f| f.name.clone());
    add("유형", |f| f.kind.clone());
    add("값", |f| f.content.clone());
    if before.priority.is_some() || after.priority.is_some() {
        add("우선순위", |f| {
            f.priority
                .map_or_else(|| "해당 없음".into(), |n| n.to_string())
        });
    }
    add("라우팅", |f| {
        match f.proxied {
            Some(true) => "프록시",
            _ => "DNS 전용",
        }
        .into()
    });
    add("TTL", |f| {
        if f.ttl == 1 {
            "자동".into()
        } else {
            format!("{}초", f.ttl)
        }
    });
    fields
}

// 긴 TXT 값도 첫 차이부터 마지막 차이까지만 강조한다. 공통 부분이 양쪽에서 겹치지 않게 잘라낸다.
fn changed_span(text: &str, other: &str) -> Range<usize> {
    let start: usize = text
        .chars()
        .zip(other.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let tail: usize = text[start..]
        .chars()
        .rev()
        .zip(other[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    start..text.len() - tail
}

fn value_cell(text: &str, other: &str, proposed: bool) -> Div {
    let span = changed_span(text, other);
    let emphasis = HighlightStyle {
        color: Some(rgb(if proposed { 0x1d51bd } else { 0x904514 }).into()),
        background_color: Some(rgb(if proposed { 0xd9e8ff } else { 0xffedd8 }).into()),
        font_weight: Some(FontWeight::BOLD),
        ..Default::default()
    };
    div()
        .flex_1()
        .min_w_0()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(rgb(INK))
        .child(
            StyledText::new(text.to_owned())
                .with_highlights((!span.is_empty()).then_some((span, emphasis))),
        )
}

pub(super) fn comparison(before: &cf::Fields, after: &cf::Fields) -> Div {
    let fields = rows(before, after);
    let count = fields.iter().filter(|r| r.before != r.after).count();
    let heading = if count == 0 {
        "표시값 동일".into()
    } else {
        format!("{count}개 변경")
    };
    col()
        .flex_shrink_0()
        .border_1()
        .border_color(rgb(LINE))
        .rounded(px(9.))
        .overflow_hidden()
        .child(
            row()
                .px(px(11.))
                .py(px(8.))
                .gap(px(9.))
                .bg(rgb(0xf5f7fb))
                .child(bold(heading, 12.).w(px(66.)))
                .child(label("현재", 12., MUTED).flex_1())
                .child(div().w(px(16.)))
                .child(bold("적용할 값", 12.).text_color(rgb(CPU)).flex_1()),
        )
        .children(fields.into_iter().map(|field| {
            let changed = field.before != field.after;
            row()
                .items_start()
                .px(px(11.))
                .py(px(8.))
                .gap(px(9.))
                .border_t_1()
                .border_color(rgb(LINE))
                .flex_shrink_0()
                .when(changed, |r| r.bg(rgb(0xf6f9ff)))
                .child(
                    label(field.title, 12., if changed { CPU } else { MUTED })
                        .line_height(px(19.))
                        .w(px(66.))
                        .flex_shrink_0()
                        .when(changed, |r| r.font_weight(FontWeight::SEMIBOLD)),
                )
                .child(value_cell(&field.before, &field.after, false))
                .child(div().w(px(16.)).flex_shrink_0().when(changed, |r| {
                    r.child(icon("M4 12h16m-6-6 6 6-6 6", CPU, 16.).mt(px(2.)))
                }))
                .child(value_cell(&field.after, &field.before, true))
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_utf8_boundaries_and_never_overlaps_equal_ends() {
        for (before, after, left, right) in [
            ("192.0.2.5", "192.0.2.41", "5", "41"),
            ("자료-전-끝", "자료-후-끝", "전", "후"),
            ("a🦊b", "a🦊집b", "", "집"),
            ("aaaa", "aa", "aa", ""),
            ("같은 값", "같은 값", "", ""),
            ("test", "test ", "", " "),
        ] {
            assert_eq!(&before[changed_span(before, after)], left);
            assert_eq!(&after[changed_span(after, before)], right);
        }
    }

    fn address() -> cf::Fields {
        cf::Fields {
            kind: "A".into(),
            name: "web.example.com".into(),
            content: "192.0.2.5".into(),
            ttl: 300,
            proxied: Some(false),
            priority: None,
        }
    }

    #[test]
    fn proxy_review_includes_normalized_ttl() {
        let before = address();
        let after = cf::Fields {
            proxied: Some(true),
            ttl: 1,
            ..before.clone()
        };
        let changed: Vec<_> = rows(&before, &after)
            .into_iter()
            .filter(|row| row.before != row.after)
            .map(|row| (row.title, row.before, row.after))
            .collect();
        assert_eq!(
            changed,
            vec![
                ("라우팅", "DNS 전용".to_owned(), "프록시".to_owned()),
                ("TTL", "300초".to_owned(), "자동".to_owned())
            ]
        );
    }

    #[test]
    fn shows_priority_added_and_removed_even_when_zero() {
        let a = address();
        let mx = cf::Fields {
            kind: "MX".into(),
            content: "mail.example.com".into(),
            proxied: None,
            priority: Some(0),
            ..a.clone()
        };
        for (old, new, expected) in [(&a, &mx, ("해당 없음", "0")), (&mx, &a, ("0", "해당 없음"))]
        {
            let row = rows(old, new)
                .into_iter()
                .find(|r| r.title == "우선순위")
                .unwrap();
            assert_eq!((row.before.as_str(), row.after.as_str()), expected);
        }
        assert!(rows(&a, &a).iter().all(|r| r.title != "우선순위"));
    }
}
