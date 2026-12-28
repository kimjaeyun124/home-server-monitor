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

pub(super) fn recent(points: &[Point]) -> Vec<Date> {
    // API 응답에서 먼저 정렬한 최신순 목록을 사용한다.
    let mut days = Vec::new();
    for point in points {
        if let Some(t) = local(point)
            && days.last() != Some(&t.date())
        {
            days.push(t.date());
            if days.len() == 3 {
                break;
            }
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
                rows.sort_by_key(|p| p.time);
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
