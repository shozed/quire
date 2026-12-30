//! Days, with or without a time, as people write them down: always local, never a time zone.

use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use chrono::{
    Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike,
};

/// How a day is written where people read or type it. Files always have it the one way that `Display` gives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DateFormat {
    #[default]
    Short,
    Long,
    MonthFirst,
    Slashes,
    MonthSlashes,
    Dots,
    Iso,
}

/// The one that was chosen, by its place in `ALL`.
static CHOSEN: AtomicUsize = AtomicUsize::new(0);

impl DateFormat {
    pub const ALL: [Self; 7] = [
        Self::Short,
        Self::Long,
        Self::MonthFirst,
        Self::Slashes,
        Self::MonthSlashes,
        Self::Dots,
        Self::Iso,
    ];

    pub fn chosen() -> Self {
        Self::ALL[CHOSEN.load(Relaxed)]
    }

    /// Has all days be written like this from now on.
    pub fn choose(self) {
        CHOSEN.store(self as usize, Relaxed);
    }

    /// What it is called in files.
    pub fn name(self) -> &'static str {
        match self {
            Self::Short => "D MMM YYYY",
            Self::Long => "D MMMM YYYY",
            Self::MonthFirst => "MMM D, YYYY",
            Self::Slashes => "DD/MM/YYYY",
            Self::MonthSlashes => "MM/DD/YYYY",
            Self::Dots => "DD.MM.YYYY",
            Self::Iso => "YYYY-MM-DD",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|format| format.name() == name)
    }

    /// What it looks like, with a day that cannot be taken for a month.
    pub fn sample(self) -> String {
        let year = Local::now().year();
        let day = NaiveDate::from_ymd_opt(year, 12, 31).unwrap_or_default();
        self.write(day)
    }

    pub fn write(self, day: NaiveDate) -> String {
        let format = match self {
            Self::Short => "%-d %b %Y",
            Self::Long => "%-d %B %Y",
            Self::MonthFirst => "%b %-d, %Y",
            _ => self.digits(),
        };
        day.format(format).to_string()
    }

    /// Without the year, for the first of two days that share theirs.
    pub fn write_short(self, day: NaiveDate) -> String {
        let format = match self {
            Self::Short => "%-d %b",
            Self::Long => "%-d %B",
            Self::MonthFirst => "%b %-d",
            Self::Slashes => "%d/%m",
            Self::MonthSlashes => "%m/%d",
            Self::Dots => "%d.%m.",
            // The year comes first, so without it this would be hard to read.
            Self::Iso => self.digits(),
        };
        day.format(format).to_string()
    }

    /// The way it is in a field, where it can be typed over.
    pub fn write_typed(self, day: NaiveDate) -> String {
        day.format(self.digits()).to_string()
    }

    fn digits(self) -> &'static str {
        match self {
            Self::Short | Self::Long | Self::Slashes => "%d/%m/%Y",
            Self::MonthFirst | Self::MonthSlashes => "%m/%d/%Y",
            Self::Dots => "%d.%m.%Y",
            Self::Iso => "%Y-%m-%d",
        }
    }

    fn has_month_first(self) -> bool {
        matches!(self, Self::MonthFirst | Self::MonthSlashes)
    }
}

/// How a day is written for people, without saying that it is today.
pub fn written(day: NaiveDate) -> String {
    DateFormat::chosen().write(day)
}

/// The first and the last of some days.
pub fn written_span(first: NaiveDate, last: NaiveDate) -> String {
    let format = DateFormat::chosen();
    format!("{} – {}", format.write_short(first), format.write(last))
}

/// What there is in the field for a date before anything is typed.
pub fn typing_hint() -> String {
    let day = NaiveDate::from_ymd_opt(2027, 1, 31).unwrap_or_default();
    let day = DateFormat::chosen().write_typed(day);
    format!("{day}, or “tomorrow”")
}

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

    /// Reads what `parse` does and the other ways people type a day: `20261222`, `22122026`,
    /// `22/12/2026` and `22.12.2026`, or with the month first if days are written like that. Files are not read this way, where eight digits may well be something else.
    pub fn parse_typed(text: &str) -> Option<Self> {
        Self::parse(text).or_else(|| Self::read(text, |day| typed_day(day, DateFormat::chosen())))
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
        Some(Self {
            date: day(date)?,
            time,
        })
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
        self.written(today, written)
    }

    fn is_near(self, today: NaiveDate) -> bool {
        (self.date - today).num_days().abs() <= 1
    }

    /// The way it is in a field, where it can be typed over.
    pub fn as_typed(self) -> String {
        let day = DateFormat::chosen().write_typed(self.date);
        match self.time {
            Some(time) => format!("{day} {}", time.format("%H:%M")),
            None => day,
        }
    }

    /// Relative when near, and as `write` has it otherwise.
    fn written(self, today: NaiveDate, write: impl Fn(NaiveDate) -> String) -> String {
        let day = match (self.date - today).num_days() {
            0 => "Today".to_owned(),
            1 => "Tomorrow".to_owned(),
            -1 => "Yesterday".to_owned(),
            _ => write(self.date),
        };
        match self.time {
            Some(time) => format!("{day} {}", time.format("%H:%M")),
            None => day,
        }
    }
}

/// A day typed as eight digits, or with slashes or dots. The day is before the month unless `format` has
/// it after that. With dots it always is.
fn typed_day(text: &str, format: DateFormat) -> Option<NaiveDate> {
    let number = |digits: &str| {
        let plain = digits.bytes().all(|byte| byte.is_ascii_digit());
        plain.then(|| digits.parse::<u32>().ok()).flatten()
    };
    let day = |year: &str, month: &str, day: &str| {
        NaiveDate::from_ymd_opt(number(year)? as i32, number(month)?, number(day)?)
    };
    for between in ['/', '.'] {
        if let [first, second, year] = text.split(between).collect::<Vec<_>>()[..] {
            let turned = between == '/' && format.has_month_first();
            let (own, month) = if turned { (second, first) } else { (first, second) };
            return (year.len() == 4).then(|| day(year, month, own)).flatten();
        }
    }
    if text.len() != 8 || number(text).is_none() {
        return None;
    }
    // Read with the year first, a day of any year since 1300 that ends with it has no such month.
    day(&text[..4], &text[4..6], &text[6..]).or_else(|| {
        let (first, second) = (&text[..2], &text[2..4]);
        if format.has_month_first() {
            day(&text[4..], first, second)
        } else {
            day(&text[4..], second, first)
        }
    })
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
        self.end
            .map_or(self.start.date, |end| end.date.max(self.start.date))
    }

    /// The same time for as long, but starting on `day`.
    pub fn moved_to(self, day: NaiveDate) -> Self {
        let by = day - self.start.date;
        let shift = |stamp: Stamp| Stamp {
            date: stamp.date.checked_add_signed(by).unwrap_or(stamp.date),
            time: stamp.time,
        };
        Self {
            start: shift(self.start),
            end: self.end.map(shift),
        }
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
        let start = self.start.written(today, |day| match shared {
            true => DateFormat::chosen().write_short(day),
            false => written(day),
        });
        format!("{start} → {}", end.label(today))
    }
}

impl DateRange {
    /// The way it is in a field, where it can be typed over.
    pub fn as_typed(self) -> String {
        match self.end {
            Some(end) => format!("{} → {}", self.start.as_typed(), end.as_typed()),
            None => self.start.as_typed(),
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

/// How often something comes round again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Repeat {
    pub every: u32,
    pub unit: Span,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    Day,
    /// Monday to Friday.
    Weekday,
    Week,
    Month,
    Year,
}

impl Span {
    const ALL: [Self; 5] = [
        Self::Day,
        Self::Weekday,
        Self::Week,
        Self::Month,
        Self::Year,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Weekday => "weekday",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }
}

impl Repeat {
    /// Those to choose from. Files may have any other.
    pub const USUAL: [Self; 7] = [
        Self::new(1, Span::Day),
        Self::new(1, Span::Weekday),
        Self::new(1, Span::Week),
        Self::new(2, Span::Week),
        Self::new(1, Span::Month),
        Self::new(3, Span::Month),
        Self::new(1, Span::Year),
    ];

    pub const fn new(every: u32, unit: Span) -> Self {
        Self { every, unit }
    }

    /// Reads `week` and `2 weeks`, as files have them.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_lowercase();
        let (every, unit) = match text.split_once(' ') {
            Some((every, unit)) => (every.parse().ok()?, unit.trim()),
            None => (1, text.as_str()),
        };
        let unit = unit.strip_suffix('s').unwrap_or(unit);
        let unit = Span::ALL.into_iter().find(|span| span.name() == unit)?;
        (1..=1000).contains(&every).then_some(Self { every, unit })
    }

    pub fn label(self) -> String {
        let name = self.unit.name();
        let name = name[..1].to_uppercase() + &name[1..];
        match self.every {
            1 => format!("Every {name}"),
            every => format!("Every {every} {name}s"),
        }
    }

    /// The day this falls on after `times` rounds from `day`.
    fn after(self, day: NaiveDate, times: u32) -> Option<NaiveDate> {
        let count = self.every.checked_mul(times)?;
        match self.unit {
            Span::Day => day.checked_add_days(Days::new(count.into())),
            Span::Week => day.checked_add_days(Days::new(u64::from(count) * 7)),
            Span::Month => day.checked_add_months(Months::new(count)),
            Span::Year => day.checked_add_months(Months::new(count.checked_mul(12)?)),
            Span::Weekday => {
                let mut day = day;
                for _ in 0..count {
                    day = day.succ_opt()?;
                    while day.weekday().number_from_monday() > 5 {
                        day = day.succ_opt()?;
                    }
                }
                Some(day)
            }
        }
    }

    /// When it comes round after `range`. Rounds that were missed by `today` are left out.
    pub fn next(self, range: DateRange, today: NaiveDate) -> Option<DateRange> {
        // Counted from the start each time, so that the 31st is not lost to a month without one.
        let start = (1..20_000).map_while(|times| self.after(range.start.date, times));
        let day = start.into_iter().find(|day| *day >= today)?;
        Some(range.moved_to(day))
    }
}

impl fmt::Display for Repeat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.every {
            1 => write!(f, "{}", self.unit.name()),
            every => write!(f, "{every} {}s", self.unit.name()),
        }
    }
}

/// When to be told of something that is due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remind {
    /// So many minutes before.
    Before(u32),
    /// Then, whenever it is due.
    At(NaiveDateTime),
}

const HOUR: u32 = 60;
const DAY: u32 = 24 * HOUR;
const WEEK: u32 = 7 * DAY;
/// When a day without a time is taken to begin.
const MORNING: u32 = 9;

fn morning() -> NaiveTime {
    NaiveTime::from_hms_opt(MORNING, 0, 0).unwrap_or_default()
}

impl Remind {
    /// Those to choose from. Files may have any other.
    pub fn usual(timed: bool) -> &'static [Self] {
        const ALL: [Remind; 5] = [
            Remind::Before(0),
            Remind::Before(10),
            Remind::Before(HOUR),
            Remind::Before(DAY),
            Remind::Before(WEEK),
        ];
        const WHOLE_DAY: [Remind; 3] =
            [Remind::Before(0), Remind::Before(DAY), Remind::Before(WEEK)];
        if timed { &ALL } else { &WHOLE_DAY }
    }

    /// Reads `0 minutes`, `1 hour` and `2 days`, or a day as in `2026-12-22T20:07`, as files have them.
    pub fn parse(text: &str) -> Option<Self> {
        if let Some(Stamp { date, time }) = Stamp::parse(text) {
            return Some(Self::At(date.and_time(time.unwrap_or_else(morning))));
        }
        let text = text.trim().to_lowercase();
        let (count, unit) = text.split_once(' ')?;
        let unit = match unit.trim().trim_end_matches('s') {
            "minute" => 1,
            "hour" => HOUR,
            "day" => DAY,
            "week" => WEEK,
            _ => return None,
        };
        count
            .parse::<u32>()
            .ok()?
            .checked_mul(unit)
            .map(Self::Before)
    }

    pub fn label(self, timed: bool) -> String {
        match self {
            Self::At(then) => format!("{} {}", written(then.date()), then.format("%H:%M")),
            Self::Before(0) if timed => "At the Time".into(),
            Self::Before(0) => format!("On the Day at {MORNING:02}:00"),
            Self::Before(minutes) => {
                let (count, unit) = units(minutes);
                let unit = unit[..1].to_uppercase() + &unit[1..];
                let many = if count == 1 { "" } else { "s" };
                format!("{count} {unit}{many} Before")
            }
        }
    }

    /// When to tell of something that starts then.
    pub fn when(self, start: Stamp) -> Option<NaiveDateTime> {
        match self {
            Self::At(then) => Some(then),
            Self::Before(minutes) => {
                let start = start.date.and_time(start.time.unwrap_or_else(morning));
                start.checked_sub_signed(TimeDelta::minutes(minutes.into()))
            }
        }
    }

    /// The same for something that is due `by` later.
    pub fn moved(self, by: TimeDelta) -> Self {
        match self {
            Self::At(then) => Self::At(then.checked_add_signed(by).unwrap_or(then)),
            before => before,
        }
    }
}

/// So many minutes in the largest unit that fits.
fn units(minutes: u32) -> (u32, &'static str) {
    let units = [(WEEK, "week"), (DAY, "day"), (HOUR, "hour")];
    let fits = units
        .into_iter()
        .find(|(unit, _)| minutes > 0 && minutes % unit == 0);
    fits.map_or((minutes, "minute"), |(unit, name)| (minutes / unit, name))
}

impl fmt::Display for Remind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::At(then) => write!(
                f,
                "{}",
                Stamp {
                    date: then.date(),
                    time: Some(then.time())
                }
            ),
            Self::Before(minutes) => {
                let (count, unit) = units(minutes);
                write!(f, "{count} {unit}{}", if count == 1 { "" } else { "s" })
            }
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
        for text in [
            "2026-05-12",
            "20260512",
            "12052026",
            "12/05/2026",
            "12/5/2026",
            " 20260512 ",
        ] {
            assert_eq!(read(text).as_deref(), Some("2026-05-12"), "{text}");
        }
        assert_eq!(
            read("12/05/2026 09:30").as_deref(),
            Some("2026-05-12T09:30")
        );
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
    fn days_are_written_and_typed_as_was_chosen() {
        let day = date("2026-12-02");
        let ways = DateFormat::ALL.map(|format| (format.write(day), format.write_short(day)));
        let ways = ways.each_ref().map(|(whole, short)| (&**whole, &**short));
        let expected = [
            ("2 Dec 2026", "2 Dec"),
            ("2 December 2026", "2 December"),
            ("Dec 2, 2026", "Dec 2"),
            ("02/12/2026", "02/12"),
            ("12/02/2026", "12/02"),
            ("02.12.2026", "02.12."),
            ("2026-12-02", "2026-12-02"),
        ];
        assert_eq!(ways, expected);
        for format in DateFormat::ALL {
            assert_eq!(DateFormat::parse(format.name()), Some(format));
            // What a field starts with has to be understood by it.
            let typed = format.write_typed(day);
            let read = Stamp::parse(&typed).map(|stamp| stamp.date);
            assert_eq!(read.or_else(|| typed_day(&typed, format)), Some(day), "{typed}");
        }
        let american = |text| typed_day(text, DateFormat::MonthSlashes);
        assert_eq!(american("12022026"), Some(day));
        assert_eq!(american("20261202"), Some(day));
        assert_eq!(american("2.12.2026"), Some(day));
        assert_eq!(american("13/01/2026"), None);
        assert_eq!(typed_day("2.12.2026", DateFormat::Short), Some(day));
        assert_eq!(DateFormat::parse("soon"), None);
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
        assert_eq!(
            label("2026-08-01T14:00/2026-08-01T15:30"),
            "1 Aug 2026 14:00 → 15:30"
        );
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

    #[test]
    fn what_repeats_comes_round() {
        let next = |rule: &str, from: &str, today: &str| {
            let range = DateRange::parse(from).unwrap();
            let today = Stamp::parse(today).unwrap().date;
            Repeat::parse(rule)
                .unwrap()
                .next(range, today)
                .unwrap()
                .to_string()
        };
        assert_eq!(next("day", "2026-12-22", "2026-12-22"), "2026-12-23");
        // Done early or late, it goes by the day it was due, but not to one that has been.
        assert_eq!(next("week", "2026-12-22", "2026-12-01"), "2026-12-29");
        assert_eq!(next("week", "2026-12-01", "2026-12-22"), "2026-12-22");
        assert_eq!(next("week", "2026-12-01", "2026-12-23"), "2026-12-29");
        assert_eq!(next("weekday", "2026-12-25", "2026-12-25"), "2026-12-28");
        assert_eq!(next("month", "2026-01-31", "2026-01-31"), "2026-02-28");
        assert_eq!(next("month", "2026-01-31", "2026-03-10"), "2026-03-31");
        assert_eq!(
            next("year", "2028-02-29T10:00", "2028-03-01"),
            "2029-02-28T10:00"
        );
        let days = next("2 weeks", "2026-12-22/2026-12-24", "2026-12-22");
        assert_eq!(days, "2027-01-05/2027-01-07");
    }

    #[test]
    fn rules_read_back_as_they_were_written() {
        for repeat in Repeat::USUAL {
            assert_eq!(Repeat::parse(&repeat.to_string()), Some(repeat));
        }
        for remind in Remind::usual(true) {
            assert_eq!(Remind::parse(&remind.to_string()), Some(*remind));
        }
        assert_eq!(Repeat::parse("10 days").unwrap().label(), "Every 10 Days");
        assert_eq!(Repeat::parse("0 days"), None);
        assert_eq!(Repeat::parse("now and then"), None);
        assert_eq!(
            Remind::parse("90 minutes").unwrap().label(true),
            "90 Minutes Before"
        );
        assert_eq!(Remind::Before(24 * 60).label(false), "1 Day Before");
        assert_eq!(Remind::parse("soon"), None);
        let when = |minutes, start| {
            Remind::Before(minutes)
                .when(Stamp::parse(start).unwrap())
                .unwrap()
                .to_string()
        };
        assert_eq!(when(10, "2026-12-22T00:05"), "2026-12-21 23:55:00");
        assert_eq!(when(24 * 60, "2026-12-22"), "2026-12-21 09:00:00");

        let then = Remind::parse("2026-12-20T18:30").unwrap();
        assert_eq!(
            (then.to_string(), then.label(false)),
            ("2026-12-20T18:30".into(), "20 Dec 2026 18:30".into())
        );
        let told = then.when(Stamp::parse("2026-12-22").unwrap()).unwrap();
        assert_eq!(told.to_string(), "2026-12-20 18:30:00");
        assert_eq!(
            then.moved(TimeDelta::days(7)).to_string(),
            "2026-12-27T18:30"
        );
        assert_eq!(
            Remind::parse("2026-12-20").unwrap().to_string(),
            "2026-12-20T09:00"
        );
    }
}
