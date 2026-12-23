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

    /// Reads `2026-12-22`, `2026-12-22T20:07` and `2026-12-22T20:07:30`.
    pub fn parse(text: &str) -> Option<Self> {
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
        let date = NaiveDate::parse_from_str(date, "%Y-%m-%d").ok()?;
        Some(Self { date, time })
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

    /// How a date reads on a page: relative when near, without the year when it is this one.
    pub fn label(self, today: NaiveDate) -> String {
        let day = match (self.date - today).num_days() {
            0 => "Today".to_owned(),
            1 => "Tomorrow".to_owned(),
            -1 => "Yesterday".to_owned(),
            _ if self.date.year() == today.year() => self.date.format("%-d %b").to_string(),
            _ => self.date.format("%-d %b %Y").to_string(),
        };
        match self.time {
            Some(time) => format!("{day} {}", time.format("%H:%M")),
            None => day,
        }
    }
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

    pub fn label(self, today: NaiveDate) -> String {
        match self.end {
            Some(end) => format!("{} → {}", self.start.label(today), end.label(today)),
            None => self.start.label(today),
        }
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
    fn labels_are_relative_only_nearby() {
        let today = date("2026-12-22");
        let label = |text: &str| Stamp::parse(text).unwrap().label(today);
        assert_eq!(label("2026-12-22"), "Today");
        assert_eq!(label("2026-12-23T09:30"), "Tomorrow 09:30");
        assert_eq!(label("2026-12-02"), "2 Dec");
        assert_eq!(label("2027-01-02"), "2 Jan 2027");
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
