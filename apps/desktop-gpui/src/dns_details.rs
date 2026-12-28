//! 열어 둔 레코드의 원문만 사용한다. 조회가 갱신되어도 다른 행의 값을 복사하지 않는다.
use super::*;
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

#[derive(Clone, Copy)]
enum Part {
    Name,
    Content,
}

impl Part {
    fn text(self, f: &cf::Fields) -> &str {
        match self {
            Self::Name => &f.name,
            Self::Content => &f.content,
        }
    }
}

fn modified(raw: Option<&str>) -> Option<String> {
    let t = OffsetDateTime::parse(raw?, &Rfc3339)
        .ok()?
        .checked_to_offset(UtcOffset::from_hms(9, 0, 0).ok()?)?;
    Some(format!(
        "{:04}.{:02}.{:02}  {:02}:{:02}:{:02} KST",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    ))
}

fn field(record: &Arc<cf::Record>, part: Part, cx: &Context<Dashboard>) -> Div {
    let (id, title, copy, message) = match part {
        Part::Name => ("dns-copy-name", "이름", "이름 복사", "이름을 복사했습니다."),
        Part::Content => ("dns-copy-value", "값", "값 복사", "값을 복사했습니다."),
    };
    let text = part.text(&record.fields);
    let source = record.clone();
    col()
        .gap(px(5.))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .child(
            row()
                .gap(px(9.))
                .child(bold(title, 13.))
                .when(matches!(part, Part::Content) && !text.is_empty(), |v| {
                    v.child(label(format!("{}바이트", text.len()), 12., MUTED))
                })
                .when(!text.is_empty(), |r| {
                    r.child(
                        button(id, copy, false)
                            .ml_auto()
                            .border_1()
                            .border_color(rgb(LINE))
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                if e.click_count() != 1 {
                                    return;
                                }
                                let Some(d) = &mut this.form else { return };
                                let Action::CloudDetails(current) = &d.action else {
                                    return;
                                };
                                if Arc::ptr_eq(current, &source) {
                                    let raw = part.text(&source.fields);
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        raw.to_string(),
                                    ));
                                    d.note = message.into();
                                    cx.notify();
                                }
                            })),
                    )
                }),
        )
        .child(
            label(
                if text.is_empty() {
                    "표시할 값이 없습니다.".to_string()
                } else {
                    text.to_string()
                },
                13.,
                if text.is_empty() { MUTED } else { INK },
            )
            .w_full()
            .line_height(px(20.))
            .p(px(10.))
            .bg(rgb(0xf5f7fb))
            .rounded(px(8.)),
        )
}

pub(super) fn view(record: &Arc<cf::Record>, cx: &Context<Dashboard>) -> Div {
    let f = &record.fields;
    let meta = |title: &'static str, value: String| {
        row()
            .gap(px(10.))
            .child(label(title, 12., MUTED).w(px(85.)).flex_shrink_0())
            .child(label(value, 13., INK).flex_1().min_w_0())
    };
    col()
        .gap(px(13.))
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .child(field(record, Part::Name, cx))
        .child(field(record, Part::Content, cx))
        .child(
            col()
                .border_t_1()
                .border_color(rgb(LINE))
                .pt(px(12.))
                .gap(px(8.))
                .child(meta(
                    "라우팅",
                    if f.proxied == Some(true) {
                        "프록시"
                    } else {
                        "DNS 전용"
                    }
                    .into(),
                ))
                .child(meta(
                    "TTL",
                    if f.ttl == 1 || f.proxied == Some(true) {
                        "자동".into()
                    } else {
                        format!("{}초", f.ttl)
                    },
                ))
                .when_some(f.priority, |v, n| v.child(meta("우선순위", n.to_string())))
                .when_some(modified(record.modified_on.as_deref()), |v, t| {
                    v.child(meta("마지막 수정", t))
                }),
        )
        .when(!record.editable(), |v| {
            v.child(label(
                "이 레코드는 Cloudflare 관리 콘솔에서 편집하세요.",
                12.,
                MUTED,
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_and_content_retain_quotes_spaces_and_unicode_independently() {
        let payload = format!("  \"{}\" \"{}\"  ", "한글".repeat(150), "check ".repeat(35));
        let mut fields = cf::Fields {
            kind: "TXT".into(),
            name: "_verify.example.com.".into(),
            content: payload.clone(),
            ttl: 1,
            proxied: None,
            priority: None,
        };
        assert_eq!(Part::Name.text(&fields), "_verify.example.com.");
        assert_eq!(Part::Content.text(&fields), payload);
        fields.content.clear();
        assert!(Part::Content.text(&fields).is_empty());
    }

    #[test]
    fn last_change_crosses_the_korean_year_boundary_and_skips_unknown_times() {
        for input in ["2026-12-31T15:01:02.120Z", "2027-01-01T00:01:02+09:00"] {
            assert_eq!(
                modified(Some(input)).as_deref(),
                Some("2027.01.01  00:01:02 KST")
            );
        }
        assert_eq!(modified(None), None);
        assert_eq!(modified(Some("not a timestamp")), None);
    }
}
