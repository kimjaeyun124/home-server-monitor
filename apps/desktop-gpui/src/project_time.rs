//! SSH 배포 기록은 서버 원문으로 보존하고, 화면과 검색에만 같은 시간대를 적용한다.
use super::*;
use crate::dashboard::console::ToolLabel;
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Zone {
    #[default]
    Utc,
    Kst,
}

impl Zone {
    pub(super) fn display(self, raw: &str) -> String {
        if self == Self::Kst
            && let Some(kst) = self.minute(raw)
        {
            return format!(
                "{:04}-{:02}-{:02} {:02}:{:02} KST",
                kst.year(),
                u8::from(kst.month()),
                kst.day(),
                kst.hour(),
                kst.minute()
            );
        }
        raw.to_owned()
    }

    pub(super) fn minute(self, raw: &str) -> Option<OffsetDateTime> {
        let (date, minute) = raw.strip_suffix(" UTC")?.split_once(' ')?;
        if date.len() != 10 || minute.len() != 5 {
            return None;
        }
        let utc = OffsetDateTime::parse(&format!("{date}T{minute}:00Z"), &Rfc3339).ok()?;
        match self {
            Self::Utc => Some(utc),
            Self::Kst => utc.checked_to_offset(UtcOffset::from_hms(9, 0, 0).ok()?),
        }
    }
}

impl Dashboard {
    pub(super) fn project_time_controls(&self, cx: &Context<Self>) -> Div {
        row()
            .gap(px(2.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(LINE))
            .p(px(2.))
            .flex_shrink_0()
            .children(
                [
                    (Zone::Utc, "UTC", "서버 시간으로 보기"),
                    (Zone::Kst, "KST", "한국 시간으로 보기"),
                ]
                .map(|(zone, title, hint)| {
                    button(title, title, self.projects.zone == zone)
                        .h(px(24.))
                        .px(px(7.))
                        .role(gpui::Role::Button)
                        .aria_label(hint)
                        .tooltip(move |_, cx| cx.new(|_| ToolLabel(hint.into())).into())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let p = &mut this.projects;
                            if p.zone == zone {
                                return;
                            }
                            p.zone = zone;
                            if let Some(timeline) = &mut p.timeline
                                && timeline.update_time_search(
                                    zone,
                                    p.list.as_deref().unwrap_or_default(),
                                    cx,
                                )
                            {
                                p.scroll.set_offset(Default::default());
                            }
                            cx.notify();
                        }))
                }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Zone;
    #[test]
    fn shifts_leap_days_months_and_years() {
        for (raw, local) in [
            ("2024-02-28 15:00 UTC", "2024-02-29 00:00 KST"),
            ("2024-02-29 23:59 UTC", "2024-03-01 08:59 KST"),
            ("2026-12-31 14:59 UTC", "2026-12-31 23:59 KST"),
            ("2026-12-31 15:00 UTC", "2027-01-01 00:00 KST"),
        ] {
            assert_eq!(Zone::default().display(raw), raw);
            assert_eq!(Zone::Kst.display(raw), local);
        }
    }

    #[test]
    fn leaves_unrecognized_or_out_of_range_minutes_unchanged() {
        for raw in [
            "",
            "01:00 UTC",
            "2026-02-29 00:00 UTC",
            "2026-01-01 25:00 UTC",
            "2026-12-30 11:12 KST",
            "2026-12-30 11:12 UTC+1",
            "9999-12-31 23:59 UTC",
        ] {
            assert_eq!(Zone::Kst.display(raw), raw);
        }
    }
}
