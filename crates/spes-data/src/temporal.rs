use std::cmp::Ordering;
use time::{Date, Month, Time, UtcOffset, Weekday};
use toml::value::Datetime as TomlDatetime;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DateTime {
    Local {
        date: Date,
        time: Time,
    },
    Offset {
        date: Date,
        time: Time,
        offset: UtcOffset,
    },
}

impl DateTime {
    pub fn new(date: Date, time: Time) -> Self {
        Self::Local { date, time }
    }

    pub fn with_offset(date: Date, time: Time, offset: UtcOffset) -> Self {
        Self::Offset { date, time, offset }
    }

    pub fn date(self) -> Date {
        match self {
            Self::Local { date, .. } | Self::Offset { date, .. } => date,
        }
    }

    pub fn time(self) -> Time {
        match self {
            Self::Local { time, .. } | Self::Offset { time, .. } => time,
        }
    }

    pub fn offset(self) -> Option<UtcOffset> {
        match self {
            Self::Local { .. } => None,
            Self::Offset { offset, .. } => Some(offset),
        }
    }

    pub fn with_date(self, date: Date) -> Self {
        match self {
            Self::Local { time, .. } => Self::Local { date, time },
            Self::Offset { time, offset, .. } => Self::Offset { date, time, offset },
        }
    }

    pub fn with_time(self, time: Time) -> Self {
        match self {
            Self::Local { date, .. } => Self::Local { date, time },
            Self::Offset { date, offset, .. } => Self::Offset { date, time, offset },
        }
    }
}

impl Ord for DateTime {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.date(), self.time())
            .cmp(&(other.date(), other.time()))
            .then_with(|| match (self.offset(), other.offset()) {
                (Some(left), Some(right)) => left.whole_seconds().cmp(&right.whole_seconds()),
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
            })
    }
}

impl PartialOrd for DateTime {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub fn format_date(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

pub fn format_time(time: Time) -> String {
    let nanosecond = time.nanosecond();
    if nanosecond == 0 {
        format!(
            "{:02}:{:02}:{:02}",
            time.hour(),
            time.minute(),
            time.second()
        )
    } else {
        let fraction = format!("{nanosecond:09}");
        format!(
            "{:02}:{:02}:{:02}.{}",
            time.hour(),
            time.minute(),
            time.second(),
            fraction.trim_end_matches('0')
        )
    }
}

pub fn format_offset(offset: UtcOffset) -> String {
    if offset.is_utc() {
        return "Z".to_string();
    }
    let total = offset.whole_seconds();
    if total == 0 {
        return "Z".to_string();
    }
    let sign = if total < 0 { '-' } else { '+' };
    let total = total.unsigned_abs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if seconds == 0 {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{seconds:02}")
    }
}

pub fn format_datetime(datetime: DateTime) -> String {
    match datetime {
        DateTime::Local { date, time } => {
            format!("{}T{}", format_date(date), format_time(time))
        }
        DateTime::Offset { date, time, offset } => {
            format!(
                "{}T{}{}",
                format_date(date),
                format_time(time),
                format_offset(offset)
            )
        }
    }
}

pub fn parse_date(text: &str) -> Option<Date> {
    let mut parts = text.split('-');
    let year = parse_fixed_digits(parts.next()?, 4)?;
    let month = parse_digits(parts.next()?, 1, 2)?;
    let day = parse_digits(parts.next()?, 1, 2)?;
    if parts.next().is_some() {
        return None;
    }
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    Date::from_calendar_date(year as i32, month, u8::try_from(day).ok()?).ok()
}

pub fn parse_time(text: &str) -> Option<Time> {
    let mut parts = text.split(':');
    let hour = parse_digits(parts.next()?, 1, 2)?;
    let minute = parse_digits(parts.next()?, 1, 2)?;
    let (second, nanosecond) = match parts.next() {
        None => (0, 0),
        Some(component) => {
            let mut sub = component.split('.');
            let second = parse_digits(sub.next()?, 1, 2)?;
            let nanosecond = match sub.next() {
                None => 0,
                Some(fraction) => {
                    if fraction.is_empty() || fraction.len() > 9 || sub.next().is_some() {
                        return None;
                    }
                    if !fraction.bytes().all(|b| b.is_ascii_digit()) {
                        return None;
                    }
                    let value: u32 = fraction.parse().ok()?;
                    value * 10u32.pow(9 - fraction.len() as u32)
                }
            };
            (second, nanosecond)
        }
    };
    if parts.next().is_some() {
        return None;
    }
    Time::from_hms_nano(
        u8::try_from(hour).ok()?,
        u8::try_from(minute).ok()?,
        u8::try_from(second).ok()?,
        nanosecond,
    )
    .ok()
}

pub fn parse_datetime(text: &str) -> Option<DateTime> {
    let separator = text.find(['T', 't', ' '])?;
    let date = parse_date(&text[..separator])?;
    let rest = &text[separator + 1..];
    if let Some(time) = rest.strip_suffix(['Z', 'z']) {
        let time = parse_time(time)?;
        return Some(DateTime::with_offset(date, time, UtcOffset::UTC));
    }
    let offset_start = rest.rfind(['+', '-']);
    if let Some(start) = offset_start {
        let offset = parse_offset(&rest[start..])?;
        let time = parse_time(&rest[..start])?;
        return Some(DateTime::with_offset(date, time, offset));
    }
    let time = parse_time(rest)?;
    Some(DateTime::new(date, time))
}

pub fn parse_offset(text: &str) -> Option<UtcOffset> {
    let mut chars = text.chars();
    let sign: i32 = match chars.next()? {
        '+' => 1,
        '-' => -1,
        _ => return None,
    };
    let rest = chars.as_str();
    let (hours, minutes) = match rest.len() {
        5 => {
            if rest.as_bytes()[2] != b':' {
                return None;
            }
            (&rest[..2], &rest[3..])
        }
        _ => return None,
    };
    let hours = parse_digits(hours, 1, 2)?;
    let minutes = parse_digits(minutes, 1, 2)?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    let seconds = sign * (hours as i32 * 3600 + minutes as i32 * 60);
    UtcOffset::from_whole_seconds(seconds).ok()
}

pub fn parse_weekday(name: &str) -> Option<Weekday> {
    match name.trim().to_ascii_lowercase().as_str() {
        "monday" | "mon" => Some(Weekday::Monday),
        "tuesday" | "tue" => Some(Weekday::Tuesday),
        "wednesday" | "wed" => Some(Weekday::Wednesday),
        "thursday" | "thu" => Some(Weekday::Thursday),
        "friday" | "fri" => Some(Weekday::Friday),
        "saturday" | "sat" => Some(Weekday::Saturday),
        "sunday" | "sun" => Some(Weekday::Sunday),
        _ => None,
    }
}

pub fn shift_month(year: i32, month: Month, delta: i32) -> (i32, Month) {
    let total = year * 12 + i32::from(u8::from(month)) - 1 + delta;
    let next_year = total.div_euclid(12);
    let next_month = total.rem_euclid(12) as u8 + 1;
    (
        next_year,
        Month::try_from(next_month).expect("a shifted month lies between one and twelve"),
    )
}

pub fn add_days(date: Date, days: i32) -> Option<Date> {
    let julian = date.to_julian_day().checked_add(days)?;
    Date::from_julian_day(julian).ok()
}

pub fn today() -> Date {
    time::OffsetDateTime::now_utc().date()
}

pub fn add_months(date: Date, months: i32) -> Option<Date> {
    let (year, month) = shift_month(date.year(), date.month(), months);
    let day = date.day().min(days_in_month(year, month));
    Date::from_calendar_date(year, month, day).ok()
}

pub fn days_in_month(year: i32, month: Month) -> u8 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        Month::January
        | Month::March
        | Month::May
        | Month::July
        | Month::August
        | Month::October
        | Month::December => 31,
        Month::April | Month::June | Month::September | Month::November => 30,
        Month::February if leap => 29,
        Month::February => 28,
    }
}

pub fn month_name(month: Month) -> &'static str {
    match month {
        Month::January => "January",
        Month::February => "February",
        Month::March => "March",
        Month::April => "April",
        Month::May => "May",
        Month::June => "June",
        Month::July => "July",
        Month::August => "August",
        Month::September => "September",
        Month::October => "October",
        Month::November => "November",
        Month::December => "December",
    }
}

pub fn weekday_short(weekday: Weekday) -> &'static str {
    match weekday {
        Weekday::Monday => "Mo",
        Weekday::Tuesday => "Tu",
        Weekday::Wednesday => "We",
        Weekday::Thursday => "Th",
        Weekday::Friday => "Fr",
        Weekday::Saturday => "Sa",
        Weekday::Sunday => "Su",
    }
}

pub fn weekday_offset(weekday: Weekday, week_start: Weekday) -> i32 {
    (weekday.number_days_from_monday() as i32 - week_start.number_days_from_monday() as i32)
        .rem_euclid(7)
}

pub fn from_toml_datetime(value: TomlDatetime) -> crate::Value {
    match (value.date, value.time, value.offset) {
        (Some(date), None, None) => crate::Value::Date(date_from_toml(date)),
        (None, Some(time), None) => crate::Value::Time(time_from_toml(time)),
        (Some(date), Some(time), offset) => {
            let date = date_from_toml(date);
            let time = time_from_toml(time);
            match offset {
                None => crate::Value::DateTime(DateTime::new(date, time)),
                Some(toml::value::Offset::Z) => {
                    crate::Value::DateTime(DateTime::with_offset(date, time, UtcOffset::UTC))
                }
                Some(toml::value::Offset::Custom { minutes }) => {
                    let offset = UtcOffset::from_whole_seconds(i32::from(minutes) * 60).expect(
                        "a TOML datetime offset lies within the supported UTC offset range",
                    );
                    crate::Value::DateTime(DateTime::with_offset(date, time, offset))
                }
            }
        }
        _ => panic!("a TOML datetime carries a date, a time or both"),
    }
}

fn date_from_toml(date: toml::value::Date) -> Date {
    let month = Month::try_from(date.month).expect("a TOML date month lies between one and twelve");
    Date::from_calendar_date(i32::from(date.year), month, date.day)
        .expect("a TOML date names a valid calendar day")
}

fn time_from_toml(time: toml::value::Time) -> Time {
    Time::from_hms_nano(
        time.hour,
        time.minute,
        time.second.unwrap_or(0),
        time.nanosecond.unwrap_or(0),
    )
    .expect("a TOML time lies within the supported clock range")
}

fn parse_fixed_digits(text: &str, width: usize) -> Option<u32> {
    if text.len() != width || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_digits(text: &str, min: usize, max: usize) -> Option<u32> {
    if text.len() < min || text.len() > max || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use crate::Value;

    #[test]
    fn parses_formats_and_preserves_toml_temporals() {
        let value = Value::parse_toml(
            r#"
            date = 2026-12-19
            time = 07:32:00.5
            local = 2026-12-19T07:32:00
            offset = 2026-12-19T07:32:00+08:00
            zulu = 2026-12-19T07:32:00Z
            "#,
        );
        let table = value.as_table();
        assert_eq!(table["date"].display_text(), "2026-12-19");
        assert_eq!(table["time"].display_text(), "07:32:00.5");
        assert_eq!(table["local"].display_text(), "2026-12-19T07:32:00");
        assert_eq!(table["offset"].display_text(), "2026-12-19T07:32:00+08:00");
        assert_eq!(table["zulu"].display_text(), "2026-12-19T07:32:00Z");
        assert_eq!(
            super::parse_date(&table["date"].display_text()),
            Some(table["date"].as_date())
        );
        assert_eq!(
            super::parse_time(&table["time"].display_text()),
            Some(table["time"].as_time())
        );
        assert_eq!(
            super::parse_datetime(&table["offset"].display_text()),
            Some(table["offset"].as_date_time())
        );
        assert_eq!(super::parse_time("24:00:00"), None);
        assert_eq!(super::parse_date("2026-02-30"), None);
        assert_eq!(
            super::parse_offset("+08:00").map(super::format_offset),
            Some("+08:00".to_string())
        );
    }
}
