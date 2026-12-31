//! Dates, times, durations, intervals and eras (Core I, *Dates, times and
//! intervals*; Extension 6, *Dates, intervals and eras*).
//!
//! A date, time, datetime, duration and interval is an ISO 8601 value. A date
//! preserves the precision at which it was written: a year (`2016`), a month
//! (`2016-05`) or a day (`2016-05-01`), and does not gain another. An interval
//! is two temporal values separated by a slash, where the end may be written
//! as a duration (`2016-01-01/P1Y`). An era is a named period of a calendar
//! with a start and an end; an era date resolves through the era model.

use std::cmp::Ordering;

/// The number of days in `month` of `year` (Gregorian calendar).
fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

/// Days since 1970-01-01 (the civil calendar algorithm of Hinnant).
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = year as i64 - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date `days` after 1970-01-01.
fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u8, d as u8)
}

/// A date at a declared precision: a year, a month or a day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Date {
    /// The year of the date.
    pub year: i32,
    /// The month, where the date has month precision or finer.
    pub month: Option<u8>,
    /// The day, where the date has day precision.
    pub day: Option<u8>,
}

impl Date {
    /// A date of `year`, `month` and `day`, each finer part optional.
    pub fn new(year: i32, month: Option<u8>, day: Option<u8>) -> Option<Self> {
        if let Some(month) = month {
            if !(1..=12).contains(&month) {
                return None;
            }
            if let Some(day) = day {
                if day == 0 || day > days_in_month(year, month) {
                    return None;
                }
            }
        } else if day.is_some() {
            return None;
        }
        Some(Date { year, month, day })
    }

    /// The date as written: `2016`, `2016-05` or `2016-05-01`.
    pub fn render(&self) -> String {
        let mut text = if self.year < 0 {
            format!("-{:04}", -self.year)
        } else {
            format!("{:04}", self.year)
        };
        if let Some(month) = self.month {
            text.push_str(&format!("-{month:02}"));
        }
        if let Some(day) = self.day {
            text.push_str(&format!("-{day:02}"));
        }
        text
    }

    /// The month of the date, defaulting to January for a year-only date.
    fn month_value(&self) -> u8 {
        self.month.unwrap_or(1)
    }

    /// The day of the date, defaulting to the first for a coarser date.
    fn day_value(&self) -> u8 {
        self.day.unwrap_or(1)
    }

    /// The key the date compares and orders by: the first day of the period
    /// it names, then its precision.
    fn key(&self) -> (i32, u8, u8, bool, bool) {
        (
            self.year,
            self.month_value(),
            self.day_value(),
            self.month.is_some(),
            self.day.is_some(),
        )
    }

    /// The date `days` days later (or earlier, where negative).
    pub fn add_days(&self, days: i64) -> Option<Date> {
        let total = days_from_civil(self.year, self.month_value(), self.day_value()) + days;
        let (year, month, day) = civil_from_days(total);
        match (self.month, self.day) {
            (None, _) if days == 0 => Date::new(year, None, None),
            (Some(_), None) if days == 0 => Date::new(year, Some(month), None),
            (Some(_), Some(_)) => Date::new(year, Some(month), Some(day)),
            _ => None,
        }
    }

    /// The date with `months` calendar months added (negative subtracts).
    pub fn add_months(&self, months: i64) -> Option<Date> {
        let total = i64::from(self.year) * 12 + i64::from(self.month_value()) - 1 + months;
        let year = total.div_euclid(12) as i32;
        let month = (total.rem_euclid(12) + 1) as u8;
        let day = self.day.map(|day| day.min(days_in_month(year, month)));
        let precision_month = if self.month.is_none() {
            if months % 12 == 0 {
                None
            } else {
                Some(month)
            }
        } else {
            Some(month)
        };
        Date::new(year, precision_month, day)
    }

    /// The date `duration` later: its years, months, weeks and days added.
    /// Returns `None` where the duration carries a time component or the
    /// date's precision cannot express the result.
    pub fn add_duration(&self, duration: &Duration) -> Option<Date> {
        if duration.hours != 0
            || duration.minutes != 0
            || duration.seconds != 0.0
            || duration.has_time_component
        {
            return None;
        }
        let months = i64::from(duration.years) * 12 + i64::from(duration.months);
        let mut date = self.add_months(months)?;
        let days = i64::from(duration.weeks) * 7 + i64::from(duration.days);
        if days != 0 {
            date = date.add_days(days)?;
        }
        Some(date)
    }

    /// The date `duration` earlier: the same components subtracted.
    pub fn subtract_duration(&self, duration: &Duration) -> Option<Date> {
        if duration.hours != 0
            || duration.minutes != 0
            || duration.seconds != 0.0
            || duration.has_time_component
        {
            return None;
        }
        let months = -(i64::from(duration.years) * 12 + i64::from(duration.months));
        let mut date = self.add_months(months)?;
        let days = -(i64::from(duration.weeks) * 7 + i64::from(duration.days));
        if days != 0 {
            date = date.add_days(days)?;
        }
        Some(date)
    }

    /// The date that follows this one in a range at the same precision: the
    /// next day, month or year.
    pub fn successor(&self) -> Option<Date> {
        match (self.month, self.day) {
            (Some(_), Some(_)) => self.add_days(1),
            (Some(_), None) => self.add_months(1),
            (None, _) => Date::new(self.year + 1, None, None),
        }
    }

    /// The first day of a day-precision date as a count of days.
    pub fn day_number(&self) -> i64 {
        days_from_civil(self.year, self.month_value(), self.day_value())
    }
}

impl Ord for Date {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

impl PartialOrd for Date {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A time of day with optional seconds, fraction and offset from UTC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Time {
    /// The hour, 0 to 23.
    pub hour: u8,
    /// The minute, where written.
    pub minute: Option<u8>,
    /// The second, where written.
    pub second: Option<u8>,
    /// The fractional part of the second, as the digits written.
    pub fraction: Option<String>,
    /// The offset from UTC as written: `Z` or `+09:00`.
    pub offset: Option<String>,
}

impl Time {
    /// A time of `hour`, `minute`, `second`, fraction and offset.
    pub fn new(
        hour: u8,
        minute: Option<u8>,
        second: Option<u8>,
        fraction: Option<String>,
        offset: Option<String>,
    ) -> Option<Self> {
        if hour > 23 {
            return None;
        }
        if let Some(minute) = minute {
            if minute > 59 {
                return None;
            }
        } else if second.is_some() || fraction.is_some() {
            return None;
        }
        if let Some(second) = second {
            if second > 60 {
                return None;
            }
        } else if fraction.is_some() {
            return None;
        }
        if let Some(offset) = &offset {
            if !valid_offset(offset) {
                return None;
            }
        }
        Some(Time {
            hour,
            minute,
            second,
            fraction,
            offset,
        })
    }

    /// The time as written: `09:00:00Z`.
    pub fn render(&self) -> String {
        let mut text = format!("{:02}", self.hour);
        if let Some(minute) = self.minute {
            text.push_str(&format!(":{minute:02}"));
        }
        if let Some(second) = self.second {
            text.push_str(&format!(":{second:02}"));
        }
        if let Some(fraction) = &self.fraction {
            text.push('.');
            text.push_str(fraction);
        }
        if let Some(offset) = &self.offset {
            text.push_str(offset);
        }
        text
    }

    /// The second of the day the time names.
    fn second_of_day(&self) -> f64 {
        let fraction = self
            .fraction
            .as_deref()
            .and_then(|digits| format!("0.{digits}").parse::<f64>().ok())
            .unwrap_or(0.0);
        f64::from(self.hour) * 3600.0
            + f64::from(self.minute.unwrap_or(0)) * 60.0
            + f64::from(self.second.unwrap_or(0))
            + fraction
    }

    /// The time `seconds` seconds later (or earlier), and the number of whole
    /// days the result carries.
    fn add_seconds(&self, seconds: f64) -> Option<(i64, Time)> {
        let total = self.second_of_day() + seconds;
        let days = (total / 86_400.0).floor();
        let mut rest = total - days * 86_400.0;
        if rest < 0.0 {
            rest += 86_400.0;
        }
        let hour = (rest / 3600.0).floor();
        rest -= hour * 3600.0;
        let minute = (rest / 60.0).floor();
        rest -= minute * 60.0;
        let second = rest.floor();
        let fraction = rest - second;
        let fraction = if fraction > 1e-9 {
            let digits = format!("{fraction:.9}");
            let digits = digits.trim_start_matches("0.").trim_end_matches('0');
            (!digits.is_empty()).then(|| digits.to_string())
        } else {
            None
        };
        let time = Time::new(
            hour as u8,
            Some(minute as u8),
            Some(second as u8),
            fraction,
            self.offset.clone(),
        )?;
        Some((days as i64, time))
    }
}

fn valid_offset(offset: &str) -> bool {
    if offset == "Z" || offset == "z" {
        return true;
    }
    let bytes = offset.as_bytes();
    if bytes.len() != 6 || !matches!(bytes[0], b'+' | b'-') || bytes[3] != b':' {
        return false;
    }
    let digits: String = offset[1..3].chars().chain(offset[4..6].chars()).collect();
    if !digits.chars().all(|character| character.is_ascii_digit()) {
        return false;
    }
    let hours: u8 = offset[1..3].parse().unwrap_or(99);
    let minutes: u8 = offset[4..6].parse().unwrap_or(99);
    hours <= 23 && minutes <= 59
}

impl Ord for Time {
    fn cmp(&self, other: &Self) -> Ordering {
        let self_fraction = self
            .fraction
            .as_deref()
            .and_then(|digits| format!("0.{digits}").parse::<f64>().ok())
            .unwrap_or(0.0);
        let other_fraction = other
            .fraction
            .as_deref()
            .and_then(|digits| format!("0.{digits}").parse::<f64>().ok())
            .unwrap_or(0.0);
        (
            self.hour,
            self.minute.unwrap_or(0),
            self.second.unwrap_or(0),
            self_fraction.to_bits(),
            self.offset.as_deref().unwrap_or(""),
        )
            .cmp(&(
                other.hour,
                other.minute.unwrap_or(0),
                other.second.unwrap_or(0),
                other_fraction.to_bits(),
                other.offset.as_deref().unwrap_or(""),
            ))
    }
}

impl PartialOrd for Time {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A date and a time: an instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateTime {
    /// The date part of the instant.
    pub date: Date,
    /// The time part of the instant.
    pub time: Time,
}

impl DateTime {
    /// The datetime as written: `2016-05-01T09:00:00Z`.
    pub fn render(&self) -> String {
        format!("{}T{}", self.date.render(), self.time.render())
    }

    /// The datetime `duration` later.
    pub fn add_duration(&self, duration: &Duration) -> Option<DateTime> {
        let date_part = Duration {
            years: duration.years,
            months: duration.months,
            weeks: duration.weeks,
            days: duration.days,
            hours: 0,
            minutes: 0,
            seconds: 0.0,
            has_time_component: false,
        };
        let mut date = self.date.add_duration(&date_part)?;
        let seconds = f64::from(duration.hours) * 3600.0
            + f64::from(duration.minutes) * 60.0
            + duration.seconds;
        let (days, time) = self.time.add_seconds(seconds)?;
        if days != 0 {
            date = date.add_days(days)?;
        }
        Some(DateTime { date, time })
    }

    /// The datetime `duration` earlier.
    pub fn subtract_duration(&self, duration: &Duration) -> Option<DateTime> {
        let date_part = Duration {
            years: duration.years,
            months: duration.months,
            weeks: duration.weeks,
            days: duration.days,
            hours: 0,
            minutes: 0,
            seconds: 0.0,
            has_time_component: false,
        };
        let mut date = self.date.subtract_duration(&date_part)?;
        let seconds = -(f64::from(duration.hours) * 3600.0
            + f64::from(duration.minutes) * 60.0
            + duration.seconds);
        let (days, time) = self.time.add_seconds(seconds)?;
        if days != 0 {
            date = date.add_days(days)?;
        }
        Some(DateTime { date, time })
    }

    /// The instant as the number of seconds since 1970-01-01T00:00:00.
    pub fn nominal_seconds(&self) -> f64 {
        self.date.day_number() as f64 * 86_400.0 + self.time.second_of_day()
    }
}

impl Ord for DateTime {
    fn cmp(&self, other: &Self) -> Ordering {
        self.date
            .cmp(&other.date)
            .then_with(|| self.time.cmp(&other.time))
    }
}

impl PartialOrd for DateTime {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A length of time in the ISO 8601 duration form (`P30D`, `PT2H30M`,
/// `P1Y`).
#[derive(Debug, Clone, PartialEq)]
pub struct Duration {
    /// The years component.
    pub years: u32,
    /// The months component.
    pub months: u32,
    /// The weeks component.
    pub weeks: u32,
    /// The days component.
    pub days: u32,
    /// The hours component.
    pub hours: u32,
    /// The minutes component.
    pub minutes: u32,
    /// The seconds component, including any fraction.
    pub seconds: f64,
    /// Whether a `T` time component was written (so `PT0S` renders as
    /// written).
    pub has_time_component: bool,
}

impl Duration {
    /// A duration with no components.
    pub fn zero() -> Self {
        Duration {
            years: 0,
            months: 0,
            weeks: 0,
            days: 0,
            hours: 0,
            minutes: 0,
            seconds: 0.0,
            has_time_component: false,
        }
    }

    /// The duration as written: `P30D`, `PT2H30M`, `P1Y`.
    pub fn render(&self) -> String {
        let mut text = String::from("P");
        if self.years != 0 {
            text.push_str(&format!("{}Y", self.years));
        }
        if self.months != 0 {
            text.push_str(&format!("{}M", self.months));
        }
        if self.weeks != 0 {
            text.push_str(&format!("{}W", self.weeks));
        }
        if self.days != 0 {
            text.push_str(&format!("{}D", self.days));
        }
        let has_time =
            self.has_time_component || self.hours != 0 || self.minutes != 0 || self.seconds != 0.0;
        if has_time {
            text.push('T');
            if self.hours != 0 {
                text.push_str(&format!("{}H", self.hours));
            }
            if self.minutes != 0 {
                text.push_str(&format!("{}M", self.minutes));
            }
            if self.seconds != 0.0 || (self.hours == 0 && self.minutes == 0) {
                text.push_str(&format_seconds(self.seconds));
                text.push('S');
            }
        }
        if text == "P" {
            text.push_str("0D");
        }
        text
    }

    /// The nominal length of the duration in seconds: a year is 365.2425
    /// days and a month 30.436875 days, the Gregorian mean lengths.
    pub fn nominal_seconds(&self) -> f64 {
        const DAY: f64 = 86_400.0;
        f64::from(self.years) * 365.2425 * DAY
            + f64::from(self.months) * 30.436_875 * DAY
            + f64::from(self.weeks) * 7.0 * DAY
            + f64::from(self.days) * DAY
            + f64::from(self.hours) * 3600.0
            + f64::from(self.minutes) * 60.0
            + self.seconds
    }
}

impl Eq for Duration {}

impl Ord for Duration {
    fn cmp(&self, other: &Self) -> Ordering {
        self.nominal_seconds()
            .partial_cmp(&other.nominal_seconds())
            .unwrap_or(Ordering::Equal)
    }
}

impl PartialOrd for Duration {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn format_seconds(seconds: f64) -> String {
    if seconds.fract() == 0.0 {
        format!("{}", seconds as i64)
    } else {
        let text = format!("{seconds}");
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

/// A temporal value: a date, a time, a datetime or a duration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Temporal {
    /// A date at a declared precision.
    Date(Date),
    /// A time of day.
    Time(Time),
    /// An instant: a date and a time.
    DateTime(DateTime),
    /// A length of time.
    Duration(Duration),
}

impl Temporal {
    /// The value as written.
    pub fn render(&self) -> String {
        match self {
            Temporal::Date(date) => date.render(),
            Temporal::Time(time) => time.render(),
            Temporal::DateTime(datetime) => datetime.render(),
            Temporal::Duration(duration) => duration.render(),
        }
    }

    /// The name of the value kind, for diagnostics: `date`, `time`,
    /// `datetime` or `duration`.
    pub fn kind(&self) -> &'static str {
        match self {
            Temporal::Date(_) => "date",
            Temporal::Time(_) => "time",
            Temporal::DateTime(_) => "datetime",
            Temporal::Duration(_) => "duration",
        }
    }

    /// Order two temporal values of the same kind. A date and a datetime do
    /// not order against each other.
    pub fn compare(&self, other: &Temporal) -> Option<Ordering> {
        match (self, other) {
            (Temporal::Date(left), Temporal::Date(right)) => Some(left.cmp(right)),
            (Temporal::Time(left), Temporal::Time(right)) => Some(left.cmp(right)),
            (Temporal::DateTime(left), Temporal::DateTime(right)) => Some(left.cmp(right)),
            (Temporal::Duration(left), Temporal::Duration(right)) => Some(left.cmp(right)),
            _ => None,
        }
    }

    /// The date `duration` later, where this is a date.
    pub fn add_duration(&self, duration: &Duration) -> Option<Temporal> {
        match self {
            Temporal::Date(date) => {
                if duration.hours != 0
                    || duration.minutes != 0
                    || duration.seconds != 0.0
                    || duration.has_time_component
                {
                    date.day?;
                    let start = DateTime {
                        date: date.clone(),
                        time: Time::new(0, Some(0), Some(0), None, Some("Z".to_string()))?,
                    };
                    start.add_duration(duration).map(Temporal::DateTime)
                } else {
                    date.add_duration(duration).map(Temporal::Date)
                }
            }
            Temporal::DateTime(datetime) => datetime.add_duration(duration).map(Temporal::DateTime),
            _ => None,
        }
    }

    /// The temporal value `duration` earlier, where this is a date or a
    /// datetime.
    pub fn subtract_duration(&self, duration: &Duration) -> Option<Temporal> {
        match self {
            Temporal::Date(date) => {
                if duration.hours != 0
                    || duration.minutes != 0
                    || duration.seconds != 0.0
                    || duration.has_time_component
                {
                    date.day?;
                    let start = DateTime {
                        date: date.clone(),
                        time: Time::new(0, Some(0), Some(0), None, Some("Z".to_string()))?,
                    };
                    start.subtract_duration(duration).map(Temporal::DateTime)
                } else {
                    date.subtract_duration(duration).map(Temporal::Date)
                }
            }
            Temporal::DateTime(datetime) => {
                datetime.subtract_duration(duration).map(Temporal::DateTime)
            }
            _ => None,
        }
    }
}

/// A span between two temporal values: `2016-01-01/2017-01-01` or
/// `2016-01-01/P1Y`.
#[derive(Debug, Clone)]
pub struct Interval {
    /// The start of the interval.
    pub start: Temporal,
    /// The end of the interval, resolved from the end written.
    pub end: Temporal,
    /// The end as a duration, where the interval wrote one.
    pub end_duration: Option<Duration>,
}

impl Interval {
    /// An interval from `start` to `end`, where `end` may be a duration.
    pub fn new(start: Temporal, end: Temporal) -> Option<Self> {
        match end {
            Temporal::Duration(duration) => {
                let end = start.add_duration(&duration)?;
                Some(Interval {
                    start,
                    end,
                    end_duration: Some(duration),
                })
            }
            end => Some(Interval {
                start,
                end,
                end_duration: None,
            }),
        }
    }

    /// The interval as written: `2016-01-01/2017-01-01` or
    /// `2016-01-01/P1Y`.
    pub fn render(&self) -> String {
        match &self.end_duration {
            Some(duration) => format!("{}/{}", self.start.render(), duration.render()),
            None => format!("{}/{}", self.start.render(), self.end.render()),
        }
    }

    /// Whether `value` lies within the interval, both ends inclusive. The
    /// value must be of the same temporal kind as the interval's ends.
    pub fn contains(&self, value: &Temporal) -> bool {
        let (Some(start), Some(end)) = (self.start.compare(value), self.end.compare(value)) else {
            return false;
        };
        start != Ordering::Greater && end != Ordering::Less
    }
}

/// Two intervals are equal when they span the same period: `2016-01-01/P1Y`
/// and `2016-01-01/2017-01-01` are the same interval.
impl PartialEq for Interval {
    fn eq(&self, other: &Self) -> bool {
        self.start == other.start && self.end == other.end
    }
}

impl Eq for Interval {}

/// A named period of a calendar, with a start and an end (Extension 6, *An
/// era*).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Era {
    /// The name of the era (`Heisei`).
    pub name: String,
    /// The first date of the era.
    pub start: Date,
    /// The last date of the era.
    pub end: Date,
}

impl Era {
    /// Resolve an era date (`year: 1, month: 1, day: 8`) to its ISO 8601
    /// date through the era's start and end. Year 1 is the start year of the
    /// era; the date must lie within the era.
    pub fn resolve(&self, year: u32, month: Option<u8>, day: Option<u8>) -> Option<Date> {
        if year == 0 {
            return None;
        }
        let calendar_year = self.start.year + (year as i32 - 1);
        let month = month.or(self.start.month)?;
        let day = day.or(self.start.day)?;
        let date = Date::new(calendar_year, Some(month), Some(day))?;
        let full_start = Date::new(
            self.start.year,
            Some(self.start.month_value()),
            Some(self.start.day_value()),
        )?;
        let full_end = Date::new(
            self.end.year,
            Some(self.end.month_value()),
            Some(self.end.day_value()),
        )?;
        (date >= full_start && date <= full_end).then_some(date)
    }
}

/// Parse an ISO 8601 date: `2016`, `2016-05` or `2016-05-01`.
pub fn parse_date(text: &str) -> Option<Date> {
    let bytes = text.as_bytes();
    if bytes.len() != 4 && bytes.len() != 7 && bytes.len() != 10 {
        return None;
    }
    if !bytes[..4].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let year: i32 = text[..4].parse().ok()?;
    let month = if bytes.len() >= 7 {
        if bytes[4] != b'-' || !bytes[5..7].iter().all(u8::is_ascii_digit) {
            return None;
        }
        Some(text[5..7].parse::<u8>().ok()?)
    } else {
        None
    };
    let day = if bytes.len() == 10 {
        if bytes[7] != b'-' || !bytes[8..10].iter().all(u8::is_ascii_digit) {
            return None;
        }
        Some(text[8..10].parse::<u8>().ok()?)
    } else {
        None
    };
    Date::new(year, month, day)
}

/// Parse an ISO 8601 time: `09:00`, `09:00:00`, with an optional fraction
/// and offset (`Z`, `+09:00`).
pub fn parse_time(text: &str) -> Option<Time> {
    let (body, offset) = split_offset(text)?;
    let (clock, fraction) = match body.split_once('.') {
        Some((clock, fraction)) => {
            if fraction.is_empty() || !fraction.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            (clock, Some(fraction.to_string()))
        }
        None => (body, None),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    for part in &parts {
        if part.len() != 2 || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    let hour: u8 = parts[0].parse().ok()?;
    let minute: u8 = parts[1].parse().ok()?;
    let second = if parts.len() == 3 {
        Some(parts[2].parse::<u8>().ok()?)
    } else {
        None
    };
    if fraction.is_some() && second.is_none() {
        return None;
    }
    Time::new(hour, Some(minute), second, fraction, offset)
}

fn split_offset(text: &str) -> Option<(&str, Option<String>)> {
    if let Some(body) = text.strip_suffix('Z').or_else(|| text.strip_suffix('z')) {
        return Some((body, Some("Z".to_string())));
    }
    // The time part carries no date, so the first `+` or `-` after its first
    // character begins the offset from UTC.
    if let Some(position) = text.find(['+', '-']) {
        if position > 0 {
            let offset = text[position..].to_string();
            if !valid_offset(&offset) {
                return None;
            }
            return Some((&text[..position], Some(offset)));
        }
    }
    Some((text, None))
}

/// Parse an ISO 8601 datetime: a date and a time separated by `T`.
pub fn parse_datetime(text: &str) -> Option<DateTime> {
    let (date_text, time_text) = text.split_once('T').or_else(|| text.split_once('t'))?;
    let date = parse_date(date_text)?;
    date.day?;
    let time = parse_time(time_text)?;
    Some(DateTime { date, time })
}

/// Parse an ISO 8601 duration: `P30D`, `PT2H30M`, `P1Y`, `P1Y2M3DT4H5M6.5S`.
pub fn parse_duration(text: &str) -> Option<Duration> {
    let mut chars = text.chars().peekable();
    if chars.next()? != 'P' {
        return None;
    }
    let mut duration = Duration::zero();
    let mut seen_component = false;
    let mut in_time = false;
    while let Some(&character) = chars.peek() {
        if character == 'T' {
            if in_time {
                return None;
            }
            in_time = true;
            duration.has_time_component = true;
            chars.next();
            chars.peek()?;
            continue;
        }
        let mut digits = String::new();
        while let Some(&next) = chars.peek() {
            if next.is_ascii_digit() {
                digits.push(next);
                chars.next();
            } else {
                break;
            }
        }
        if digits.is_empty() {
            return None;
        }
        let mut fraction = None;
        if chars.peek() == Some(&'.') || chars.peek() == Some(&',') {
            chars.next();
            let mut frac = String::new();
            while let Some(&next) = chars.peek() {
                if next.is_ascii_digit() {
                    frac.push(next);
                    chars.next();
                } else {
                    break;
                }
            }
            if frac.is_empty() {
                return None;
            }
            fraction = Some(frac);
        }
        let unit = chars.next()?;
        if in_time {
            match unit {
                'H' if fraction.is_none() => duration.hours = digits.parse().ok()?,
                'M' if fraction.is_none() => duration.minutes = digits.parse().ok()?,
                'S' => {
                    let seconds = match fraction {
                        Some(frac) => format!("{digits}.{frac}").parse::<f64>().ok()?,
                        None => digits.parse::<f64>().ok()?,
                    };
                    duration.seconds = seconds;
                }
                _ => return None,
            }
        } else {
            if fraction.is_some() {
                return None;
            }
            match unit {
                'Y' => duration.years = digits.parse().ok()?,
                'M' => duration.months = digits.parse().ok()?,
                'W' => duration.weeks = digits.parse().ok()?,
                'D' => duration.days = digits.parse().ok()?,
                _ => return None,
            }
        }
        seen_component = true;
    }
    if !seen_component {
        return None;
    }
    Some(duration)
}

/// Parse an ISO 8601 temporal value: a date, time, datetime or duration.
pub fn parse_temporal(text: &str) -> Option<Temporal> {
    if text.starts_with('P') {
        return parse_duration(text).map(Temporal::Duration);
    }
    if text.contains('T') || text.contains('t') {
        return parse_datetime(text).map(Temporal::DateTime);
    }
    if text.contains(':') {
        return parse_time(text).map(Temporal::Time);
    }
    parse_date(text).map(Temporal::Date)
}

/// Parse an ISO 8601 interval: two temporal values separated by `/`, where
/// the end may be a duration (`2016-01-01/P1Y`).
pub fn parse_interval(text: &str) -> Option<Interval> {
    let (start_text, end_text) = text.split_once('/')?;
    let start = parse_temporal(start_text)?;
    if matches!(start, Temporal::Duration(_)) {
        return None;
    }
    let end = parse_temporal(end_text)?;
    Interval::new(start, end)
}

/// The ISO 8601 values of a date range from `start` to `end`, step by step at
/// the precision of the start date, bounded by `limit` values. Returns `None`
/// when the range would hold more than `limit` values.
pub fn date_range(start: &Date, end: &Date, exclusive: bool, limit: usize) -> Option<Vec<Date>> {
    let mut values = Vec::new();
    let mut current = start.clone();
    loop {
        let ordering = current.cmp(end);
        if ordering == Ordering::Greater || (exclusive && ordering == Ordering::Equal) {
            return Some(values);
        }
        if values.len() >= limit {
            return None;
        }
        values.push(current.clone());
        if !exclusive && current == *end {
            return Some(values);
        }
        current = current.successor()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_keep_their_precision() {
        let year = parse_date("2016").unwrap();
        let month = parse_date("2016-05").unwrap();
        let day = parse_date("2016-05-01").unwrap();
        assert_eq!(year.render(), "2016");
        assert_eq!(month.render(), "2016-05");
        assert_eq!(day.render(), "2016-05-01");
        assert_ne!(year, day);
        assert!(year < day);
        assert_eq!(parse_date("2016-13-01"), None);
        assert_eq!(parse_date("2016-02-30"), None);
        assert!(parse_date("2016-02-29").is_some());
    }

    #[test]
    fn times_and_datetimes_parse_and_render() {
        let instant = parse_datetime("2016-05-01T09:00:00Z").unwrap();
        assert_eq!(instant.render(), "2016-05-01T09:00:00Z");
        assert_eq!(instant.time.hour, 9);
        assert_eq!(instant.time.offset.as_deref(), Some("Z"));
        let time = parse_time("09:30").unwrap();
        assert_eq!(time.render(), "09:30");
        let offset = parse_datetime("2016-05-01T09:00:00+09:00").unwrap();
        assert_eq!(offset.render(), "2016-05-01T09:00:00+09:00");
        assert_eq!(parse_time("25:00"), None);
    }

    #[test]
    fn a_date_and_a_datetime_are_not_equal() {
        let date = Temporal::Date(parse_date("2016-05-01").unwrap());
        let datetime = Temporal::DateTime(parse_datetime("2016-05-01T00:00:00Z").unwrap());
        assert_ne!(date, datetime);
        assert_eq!(date.compare(&datetime), None);
    }

    #[test]
    fn durations_parse_and_render() {
        assert_eq!(parse_duration("P30D").unwrap().render(), "P30D");
        assert_eq!(parse_duration("PT2H30M").unwrap().render(), "PT2H30M");
        assert_eq!(parse_duration("P1Y").unwrap().render(), "P1Y");
        assert_eq!(
            parse_duration("P1Y2M3DT4H5M6.5S").unwrap().render(),
            "P1Y2M3DT4H5M6.5S"
        );
        assert_eq!(parse_duration("P"), None);
        assert_eq!(parse_duration("PT"), None);
        assert_eq!(parse_duration("30D"), None);
    }

    #[test]
    fn intervals_with_a_duration_end_equal_the_resolved_interval() {
        let dates = parse_interval("2016-01-01/2017-01-01").unwrap();
        let duration = parse_interval("2016-01-01/P1Y").unwrap();
        assert_eq!(dates, duration);
        assert_eq!(duration.render(), "2016-01-01/P1Y");
        assert_eq!(duration.end.render(), "2017-01-01");
        assert!(duration.contains(&Temporal::Date(parse_date("2016-06-01").unwrap())));
        assert!(!duration.contains(&Temporal::Date(parse_date("2017-06-01").unwrap())));
    }

    #[test]
    fn a_date_range_steps_at_the_precision_of_its_start() {
        let start = parse_date("2016-01-01").unwrap();
        let end = parse_date("2016-01-03").unwrap();
        assert_eq!(date_range(&start, &end, false, 10).unwrap().len(), 3);
        assert_eq!(date_range(&start, &end, true, 10).unwrap().len(), 2);
        assert_eq!(date_range(&start, &end, false, 2), None);
        let years = parse_date("2016").unwrap();
        let next = parse_date("2018").unwrap();
        let values = date_range(&years, &next, false, 10).unwrap();
        assert_eq!(values.len(), 3);
        assert_eq!(values[2].render(), "2018");
    }

    #[test]
    fn dates_add_durations() {
        let date = parse_date("2016-01-01").unwrap();
        let duration = parse_duration("P1Y").unwrap();
        assert_eq!(date.add_duration(&duration).unwrap().render(), "2017-01-01");
        let month_end = parse_date("2016-01-31").unwrap();
        let month = parse_duration("P1M").unwrap();
        assert_eq!(
            month_end.add_duration(&month).unwrap().render(),
            "2016-02-29"
        );
        let instant = parse_datetime("2016-05-01T23:30:00Z").unwrap();
        let two_hours = parse_duration("PT2H").unwrap();
        assert_eq!(
            instant.add_duration(&two_hours).unwrap().render(),
            "2016-05-02T01:30:00Z"
        );
        let year = parse_date("2016").unwrap();
        assert_eq!(
            year.add_duration(&duration).unwrap().render(),
            "2017",
            "a date does not gain a precision it was not written with"
        );
        assert_eq!(
            date.subtract_duration(&duration).unwrap().render(),
            "2015-01-01"
        );
    }

    #[test]
    fn an_era_date_resolves_through_the_era() {
        let era = Era {
            name: "Heisei".to_string(),
            start: parse_date("1989-01-08").unwrap(),
            end: parse_date("2019-04-30").unwrap(),
        };
        assert_eq!(
            era.resolve(1, Some(1), Some(8)).unwrap().render(),
            "1989-01-08"
        );
        assert_eq!(
            era.resolve(31, Some(4), Some(30)).unwrap().render(),
            "2019-04-30"
        );
        assert_eq!(era.resolve(1, Some(1), Some(7)), None);
        assert_eq!(era.resolve(0, Some(1), Some(8)), None);
        assert_eq!(era.resolve(32, Some(1), Some(1)), None);
    }
}
