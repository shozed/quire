//! Days, with or without a time, as people write them down: always local, never a time zone.

use std::fmt;

use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveTime, Timelike};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Stamp {
    pub date: NaiveDate,
    pub time: Option<NaiveTime>,
}

impl Stamp {
    pub fn day(date: NaiveDate) -> Self {
        Self { date, time: None }
    }

    pub fn now() -> Self {
        let now = Local::now().naive_local();
        Self {
            date: now.date(),
            time: NaiveTime::from_hms_opt(now.hour(), now.minute(), now.second()),
        }
    }

    pub fn of(time: std::time::SystemTime) -> Self {
        let time = chrono::DateTime::<Local>::from(time).naive_local();
        Self {
            date: time.date(),
            time: NaiveTime::from_hms_opt(time.hour(), time.minute(), time.second()),
        }
    }

    pub fn today() -> Self {
        Self::day(Self::now().date)
    }

    /// Reads `2026-12-22`, `2026-12-22T20:07` and `2026-12-22T20:07:30`, as files have them.
    pub fn parse(text: &str) -> Option<Self> {
        Self::read(text, |day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
    }

    /// Reads what `parse` does and the other ways people type a day: `20261222`, `22122026` and
    /// `22/12/2026`. Files are not read this way, where eight digits may well be something else.
    pub fn parse_typed(text: &str) -> Option<Self> {
        Self::parse(text).or_else(|| Self::read(text, typed_day))
    }

    fn read(text: &str, day: impl Fn(&str) -> Option<NaiveDate>) -> Option<Self> {
        let text = text.trim();
        let (date, time) = match text.split_once(['T', ' ']) {
            Some((date, time)) => {
                let time = NaiveTime::parse_from_str(time, "%H:%M")
                    .or_else(|_| NaiveTime::parse_from_str(time, "%H:%M:%S"))
                    .ok()?;
                (date, Some(time))
            }
            None => (text, None),
        };
        Some(Self { date: day(date)?, time })
    }

    /// A date to filter by: one that `parse` reads, or one relative to `today`.
    pub fn parse_relative(text: &str, today: NaiveDate) -> Option<Self> {
        let date = match text.trim() {
            "today" => Some(today),
            "tomorrow" => today.checked_add_days(Days::new(1)),
            "yesterday" => today.checked_sub_days(Days::new(1)),
            "one week ago" => today.checked_sub_days(Days::new(7)),
            "one week from now" => today.checked_add_days(Days::new(7)),
            "one month ago" => today.checked_sub_months(Months::new(1)),
            "one month from now" => today.checked_add_months(Months::new(1)),
            other => return Self::parse(other),
        };
        date.map(Self::day)
    }

    /// How a date reads on a page: relative when near, and with its year otherwise.
    pub fn label(self, today: NaiveDate) -> String {
        self.written(today, "%-d %b %Y")
    }

    fn is_near(self, today: NaiveDate) -> bool {
        (self.date - today).num_days().abs() <= 1
    }

    /// Relative when near, and in the given format otherwise.
    fn written(self, today: NaiveDate, format: &str) -> String {
        let day = match (self.date - today).num_days() {
            0 => "Today".to_owned(),
            1 => "Tomorrow".to_owned(),
            -1 => "Yesterday".to_owned(),
            _ => self.date.format(format).to_string(),
        };
        match self.time {
            Some(time) => format!("{day} {}", time.format("%H:%M")),
            None => day,
        }
    }
}

/// A day typed as eight digits or with slashes, the day before the month.
fn typed_day(text: &str) -> Option<NaiveDate> {
    let number = |digits: &str| {
        let plain = digits.bytes().all(|byte| byte.is_ascii_digit());
        plain.then(|| digits.parse::<u32>().ok()).flatten()
    };
    let day = |year: &str, month: &str, day: &str| {
        NaiveDate::from_ymd_opt(number(year)? as i32, number(month)?, number(day)?)
    };
    if let [first, month, year] = text.split('/').collect::<Vec<_>>()[..] {
        return (year.len() == 4).then(|| day(year, month, first)).flatten();
    }
    if text.len() != 8 || number(text).is_none() {
        return None;
    }
    // Read with the year first, a day of any year since 1300 that ends with it has no such month.
    day(&text[..4], &text[4..6], &text[6..]).or_else(|| day(&text[4..], &text[2..4], &text[..2]))
}

impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.date.format("%Y-%m-%d"))?;
        match self.time {
            Some(time) if time.second() != 0 => write!(f, "T{}", time.format("%H:%M:%S")),
            Some(time) => write!(f, "T{}", time.format("%H:%M")),
            None => Ok(()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DateRange {
    pub start: Stamp,
    pub end: Option<Stamp>,
}

impl DateRange {
    pub fn on(start: Stamp) -> Self {
        Self { start, end: None }
    }

    pub fn last_day(self) -> NaiveDate {
        self.end.map_or(self.start.date, |end| end.date.max(self.start.date))
    }

    pub fn covers(self, date: NaiveDate) -> bool {
        (self.start.date..=self.last_day()).contains(&date)
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.split_once('/') {
            Some((start, end)) => Some(Self {
                start: Stamp::parse(start)?,
                end: Some(Stamp::parse(end)?),
            }),
            None => Stamp::parse(text).map(Self::on),
        }
    }

    /// How a range reads on a page. A year that both ends share is only said at the end.
    pub fn label(self, today: NaiveDate) -> String {
        let Some(end) = self.end else {
            return self.start.label(today);
        };
        // Within one day, only the time differs.
        if let (Some(_), Some(until)) = (self.start.time, end.time)
            && self.start.date == end.date
        {
            return format!("{} → {}", self.start.label(today), until.format("%H:%M"));
        }
        let shared = self.start.date.year() == end.date.year() && !end.is_near(today);
        let start = self.start.written(today, if shared { "%-d %b" } else { "%-d %b %Y" });
        format!("{start} → {}", end.label(today))
    }
}

impl fmt::Display for DateRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.start)?;
        match self.end {
            Some(end) => write!(f, "/{end}"),
            None => Ok(()),
        }
    }
}

/// The weeks a month's calendar shows, each from Monday, including days of its neighbours.
pub fn month_grid(year: i32, month: u32) -> Vec<[NaiveDate; 7]> {
    let Some(first) = NaiveDate::from_ymd_opt(year, month, 1) else {
        return Vec::new();
    };
    let lead = first.weekday().num_days_from_monday() as u64;
    let Some(mut day) = first.checked_sub_days(Days::new(lead)) else {
        return Vec::new();
    };
    let mut weeks = Vec::new();
    while weeks.is_empty() || day.month() == month {
        let week = std::array::from_fn(|offset| day + Days::new(offset as u64));
        weeks.push(week);
        day = day + Days::new(7);
    }
    weeks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(text: &str) -> NaiveDate {
        Stamp::parse(text).unwrap().date
    }

    #[test]
    fn stamps_and_ranges_read_back_as_written() {
        for text in [
            "2026-12-22",
            "2026-12-22T20:07",
            "2026-12-22T20:07:31",
            "2026-12-22/2027-01-03",
        ] {
            assert_eq!(DateRange::parse(text).unwrap().to_string(), text);
        }
        assert_eq!(DateRange::parse("2026-02-30"), None);
        assert_eq!(DateRange::parse("soon"), None);
    }

    #[test]
    fn typed_days_are_read_in_the_usual_ways() {
        let read = |text: &str| Stamp::parse_typed(text).map(|stamp| stamp.to_string());
        for text in ["2026-05-12", "20260512", "12052026", "12/05/2026", "12/5/2026", " 20260512 "] {
            assert_eq!(read(text).as_deref(), Some("2026-05-12"), "{text}");
        }
        assert_eq!(read("12/05/2026 09:30").as_deref(), Some("2026-05-12T09:30"));
        // 2011 has no twentieth month, so this is a day in November.
        assert_eq!(read("20112014").as_deref(), Some("2014-11-20"));
        assert_eq!(read("20101112").as_deref(), Some("2010-11-12"));
        assert_eq!(read("24111847").as_deref(), Some("1847-11-24"));
        for text in [
            "31022026",
            "20260230",
            "05/13/2026",
            "12/05/26",
            "2026051",
            "1/2",
            "+1/02/2026",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        assert_eq!(Stamp::parse("20260512"), None);
    }

    #[test]
    fn labels_are_relative_only_nearby() {
        let today = date("2026-12-22");
        let label = |text: &str| Stamp::parse(text).unwrap().label(today);
        assert_eq!(label("2026-12-22"), "Today");
        assert_eq!(label("2026-12-23T09:30"), "Tomorrow 09:30");
        assert_eq!(label("2026-12-02"), "2 Dec 2026");
        assert_eq!(label("2027-01-02"), "2 Jan 2027");
        let label = |text: &str| DateRange::parse(text).unwrap().label(today);
        assert_eq!(label("2026-08-01/2026-08-04"), "1 Aug → 4 Aug 2026");
        assert_eq!(label("2026-12-30/2027-01-02"), "30 Dec 2026 → 2 Jan 2027");
        assert_eq!(label("2026-12-01/2026-12-23"), "1 Dec 2026 → Tomorrow");
        assert_eq!(label("2026-12-22/2026-12-28"), "Today → 28 Dec 2026");
        assert_eq!(label("2026-08-01T14:00/2026-08-01T15:30"), "1 Aug 2026 14:00 → 15:30");
    }

    #[test]
    fn month_grids_are_whole_weeks_from_monday() {
        let grid = month_grid(2026, 12);
        assert_eq!(grid.len(), 5);
        assert_eq!(grid[0][0], date("2026-11-30"));
        assert_eq!(grid[4][6], date("2027-01-03"));
        // February 2027 starts on a Monday and is exactly four weeks.
        assert_eq!(month_grid(2027, 2).len(), 4);
        // March 2026 starts on a Sunday, so its first day is alone in its week.
        assert_eq!(month_grid(2026, 3).len(), 6);
    }
}
