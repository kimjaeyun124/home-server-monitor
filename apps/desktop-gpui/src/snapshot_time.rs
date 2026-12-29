//! 현재 조회한 스냅샷의 절대 시각만 사용한다. 현재 기준이나 분기 위치는 생성 순서와 무관하다.
use super::Point;
use time::{Date, Month, OffsetDateTime, Time, UtcOffset};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Target {
    Day(Date),
    At(i64),
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

fn local(point: &Point) -> Option<OffsetDateTime> {
    OffsetDateTime::from_unix_timestamp(point.time.filter(|n| *n > 0)?)
        .ok()?
        .checked_to_offset(kst())
}

pub(super) fn recent<'a>(points: impl IntoIterator<Item = &'a Point>) -> Vec<Date> {
    // 현재 기준 경로는 생성일 순서가 아니므로 끝까지 확인하고 최근 세 날짜만 보관한다.
    let mut days = Vec::new();
    for point in points {
        let Some(date) = local(point).map(|t| t.date()) else {
            continue;
        };
        if let Err(index) = days.binary_search_by(|other| date.cmp(other))
            && index < 3
        {
            days.insert(index, date);
            days.truncate(3);
        }
    }
    days
}

impl Target {
    pub(super) fn parse(input: &str) -> Option<Self> {
        let mut fields = input.split_whitespace();
        let date = fields.next()?;
        let sep = date.as_bytes().get(4)?;
        if date.len() != 10 || !matches!(sep, b'.' | b'-') || date.as_bytes().get(7) != Some(sep) {
            return None;
        }
        let day = Date::from_calendar_date(
            date.get(..4)?.parse().ok()?,
            Month::try_from(date.get(5..7)?.parse::<u8>().ok()?).ok()?,
            date.get(8..)?.parse().ok()?,
        )
        .ok()?;
        if day.year() < 1970
            || !date
                .bytes()
                .enumerate()
                .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())
        {
            return None;
        }
        let Some(clock) = fields.next() else {
            return Some(Self::Day(day));
        };
        if !matches!(fields.next(), None | Some("KST")) || fields.next().is_some() {
            return None;
        }
        let mut parts = clock.split(':');
        let pair = |s: &str| {
            if s.len() == 2 && s.bytes().all(|c| c.is_ascii_digit()) {
                s.parse::<u8>().ok()
            } else {
                None
            }
        };
        let h = pair(parts.next()?)?;
        let m = pair(parts.next()?)?;
        let s = match parts.next() {
            Some(value) => pair(value)?,
            None => 0,
        };
        if parts.next().is_some() {
            return None;
        }
        let time = Time::from_hms(h, m, s).ok()?;
        Some(Self::At(
            day.with_time(time).assume_offset(kst()).unix_timestamp(),
        ))
    }

    pub(super) fn apply(self, rows: &mut Vec<&Point>) -> String {
        let note = self.apply_in_order(rows);
        if matches!(self, Self::At(_)) {
            rows.sort_by_key(|p| p.time);
        }
        note
    }

    pub(super) fn apply_in_order(self, rows: &mut Vec<&Point>) -> String {
        let original = rows.len();
        rows.retain(|p| local(p).is_some());
        let skipped = original - rows.len();
        let mut note = match self {
            Self::Day(day) => {
                rows.retain(|p| local(p).is_some_and(|t| t.date() == day));
                format!("{day}  ·  {}개", rows.len())
            }
            Self::At(target) => {
                // 같은 초에 여러 항목이 있으면 모두 보여 준다. 입력 시각과 일치하는 항목은 직전에서 제외한다.
                let before = rows
                    .iter()
                    .filter_map(|p| p.time)
                    .filter(|n| *n < target)
                    .max();
                let after = rows
                    .iter()
                    .filter_map(|p| p.time)
                    .filter(|n| *n >= target)
                    .min();
                rows.retain(|p| p.time == before || p.time == after);
                let earlier = rows.iter().filter(|p| p.time == before).count();
                let later = rows.len() - earlier;
                let title = if after == Some(target) {
                    "시각 일치"
                } else {
                    "직후"
                };
                format!("직전 {earlier}개  ·  {title} {later}개")
            }
        };
        if skipped > 0 {
            note.push_str(&format!("  ·  시각 미상 {skipped}개 제외"));
        }
        note
    }

    pub(super) fn caption(self, point: &Point) -> String {
        let Some(t) = local(point) else {
            return "시간 미상".into();
        };
        let mark = match self {
            Self::Day(_) => "",
            Self::At(at) if t.unix_timestamp() < at => "직전  ·  ",
            Self::At(at) if t.unix_timestamp() == at => "일치  ·  ",
            Self::At(_) => "직후  ·  ",
        };
        format!(
            "{mark}{}  {:02}:{:02}:{:02} KST",
            t.date(),
            t.hour(),
            t.minute(),
            t.second()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // 2026-12-27 15:00:00 UTC, 한국에서는 다음 날 자정이다.
    const MIDNIGHT: i64 = 1_798_383_600;
    fn point(time: Option<i64>) -> Point {
        Point {
            time,
            name: "before".into(),
            description: String::new(),
            parent: None,
            ram: false,
            state: None,
        }
    }

    #[test]
    fn accepts_only_valid_korean_dates_and_unambiguous_local_clock_times() {
        assert!(matches!(Target::parse("2024-02-29"), Some(Target::Day(_))));
        assert_eq!(
            Target::parse("2026.12.28   00:00 KST"),
            Some(Target::At(MIDNIGHT))
        );
        assert_eq!(
            Target::parse("2026-12-28 00:10:20"),
            Some(Target::At(MIDNIGHT + 620))
        );
        for invalid in [
            "",
            "2030-02-29",
            "2026.12-28",
            "2026-12-00",
            "2026-01-01 24:00",
            "2026-12-28 10:60:00",
            "2026-12-28 11:00:60",
            "2026-12-28 15:30 UTC",
            "2026-12-28 10:20 KST 09:00",
            "2026-12-28 1:9",
            "2026-12-28 10:20:",
            "2026-12-28 +1:00",
            "한한국어",
        ] {
            assert_eq!(Target::parse(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn a_day_includes_midnight_but_not_either_adjacent_day_or_unknown_times() {
        let data = [
            point(Some(MIDNIGHT + 86400)),
            point(Some(MIDNIGHT + 86399)),
            point(Some(MIDNIGHT)),
            point(Some(MIDNIGHT - 1)),
            point(None),
            point(Some(i64::MAX)),
        ];
        let mut rows = data.iter().collect();
        let note = Target::parse("2026-12-28").unwrap().apply(&mut rows);
        assert_eq!(note, "2026-12-28  ·  2개  ·  시각 미상 2개 제외");
        assert_eq!(
            rows.iter().filter_map(|p| p.time).collect::<Vec<_>>(),
            [MIDNIGHT + 86399, MIDNIGHT]
        );
        assert_eq!(
            recent(&data)
                .iter()
                .map(Date::to_string)
                .collect::<Vec<_>>(),
            ["2026-12-29", "2026-12-28", "2026-12-27"]
        );
    }

    #[test]
    fn keeps_every_same_second_candidate_and_shows_only_existing_sides() {
        let data = [7, 3, 3, 1, 1, -8].map(|s| point(Some(MIDNIGHT + s)));
        let mut rows = data.iter().collect();
        let at = Target::At(MIDNIGHT + 3);
        assert_eq!(at.apply(&mut rows), "직전 2개  ·  시각 일치 2개");
        assert_eq!(
            rows.iter()
                .map(|p| p.time.unwrap() - MIDNIGHT)
                .collect::<Vec<_>>(),
            [1, 1, 3, 3]
        );
        assert_eq!(at.caption(rows[2]), "일치  ·  2026-12-28  00:00:03 KST");
        let mut rows = data.iter().collect();
        assert_eq!(
            Target::At(MIDNIGHT + 2).apply(&mut rows),
            "직전 2개  ·  직후 2개"
        );
        assert_eq!(
            Target::At(MIDNIGHT + 10).apply(&mut rows),
            "직전 2개  ·  직후 0개"
        );
        assert_eq!(
            Target::At(MIDNIGHT).apply(&mut rows),
            "직전 0개  ·  직후 2개"
        );
    }

    #[test]
    fn recent_keeps_the_three_latest_distinct_days_from_unordered_ancestors() {
        let points =
            [0_i64, 2, -1, 2, 1, 3, -2, 1].map(|days| point(Some(MIDNIGHT + days * 86_400)));
        assert_eq!(
            recent(&points)
                .iter()
                .map(Date::to_string)
                .collect::<Vec<_>>(),
            ["2026-12-31", "2026-12-30", "2026-12-29"]
        );
    }
}
