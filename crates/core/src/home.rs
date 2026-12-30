//! What the Home page says: how it greets, when a page was last visited, and when what comes up is.

use chrono::{NaiveDate, TimeDelta};

use crate::date::{DateFormat, DateRange, Stamp, written};

/// By the hour of the day, from 0 to 23.
pub fn greeting(hour: u32) -> &'static str {
    match hour {
        5..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    }
}

/// How long ago something was. Both are in seconds since 1970.
pub fn ago(then: i64, now: i64) -> String {
    // A clock that was set back has been in the future.
    let minutes = (now - then).max(0) / 60;
    match minutes {
        0 => "Just now".to_owned(),
        1..60 => format!("{minutes}m ago"),
        60..1440 => format!("{}h ago", minutes / 60),
        1440..10080 => format!("{}d ago", minutes / 1440),
        10080..525_600 => format!("{}w ago", minutes / 10080),
        _ => format!("{}y ago", minutes / 525_600),
    }
}

/// Whether nothing of it is left. Without an end it is over an hour after its start, and without a time
/// at the end of the day.
pub fn is_over(range: DateRange, now: Stamp) -> bool {
    let last = range.end.unwrap_or(range.start);
    let (Some(until), Some(time)) = (last.time, now.time) else {
        return range.last_day() < now.date;
    };
    let until = last.date.and_time(until);
    let until = match range.end {
        Some(_) => until,
        None => until + TimeDelta::hours(1),
    };
    until <= now.date.and_time(time)
}

/// The day that something which is not over is listed under: its first, or today if it has begun.
pub fn day_of(range: DateRange, today: NaiveDate) -> NaiveDate {
    range.start.date.max(today)
}

/// When something that is not over is, in as few words as there are: “Today, 14:00”.
pub fn when(range: DateRange, now: Stamp) -> String {
    let start = range.start;
    let time = start.time.filter(|_| start.date >= now.date);
    if time.is_some_and(|time| start.date == now.date && now.time.is_some_and(|now| time <= now)) {
        return "Now".to_owned();
    }
    let day = day_of(range, now.date);
    let name = match (day - now.date).num_days() {
        ..7 => day_label(day, now.date).0,
        // The same day of the next year is not to be taken for this one.
        7..300 => DateFormat::chosen().write_short(day),
        _ => written(day),
    };
    match time {
        Some(time) => format!("{name}, {}", time.format("%H:%M")),
        None => name,
    }
}

/// What a day is called, and its date.
pub fn day_label(day: NaiveDate, today: NaiveDate) -> (String, String) {
    let name = match (day - today).num_days() {
        0 => "Today".to_owned(),
        1 => "Tomorrow".to_owned(),
        _ => day.format("%A").to_string(),
    };
    (name, written(day))
}

/// When it is on one of its days, which is said beside this.
pub fn hours(range: DateRange, day: NaiveDate) -> String {
    let start = range.start.time.filter(|_| range.start.date == day);
    let start = start.map(|time| time.format("%H:%M").to_string());
    let end = range.end.filter(|end| end.date >= range.start.date);
    let until = end.and_then(|end| {
        if end.date > day {
            return Some(written(end.date));
        }
        end.time.map(|time| time.format("%H:%M").to_string())
    });
    match (start, until) {
        (Some(start), Some(until)) if range.last_day() == day => format!("{start} – {until}"),
        (Some(start), Some(until)) => format!("From {start} until {until}"),
        (Some(start), None) => start,
        (None, Some(until)) => format!("Until {until}"),
        (None, None) => "All day".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(text: &str) -> DateRange {
        DateRange::parse(text).unwrap()
    }

    #[test]
    fn it_greets_by_the_time_of_day() {
        let said = [0, 4, 5, 11, 12, 17, 18, 23].map(|hour| &greeting(hour)[5..]);
        let (night, morning, noon) = ("evening", "morning", "afternoon");
        assert_eq!(said, [night, night, morning, morning, noon, noon, night, night]);
    }

    #[test]
    fn visits_grow_old() {
        let minutes = |minutes: i64| ago(1_000_000_000, 1_000_000_000 + minutes * 60);
        assert_eq!(ago(100, 50), "Just now");
        assert_eq!(minutes(0), "Just now");
        assert_eq!(minutes(59), "59m ago");
        assert_eq!(minutes(60), "1h ago");
        assert_eq!(minutes(24 * 60), "1d ago");
        assert_eq!(minutes(7 * 24 * 60), "1w ago");
        assert_eq!(minutes(800 * 24 * 60), "2y ago");
    }

    #[test]
    fn when_the_next_event_is_takes_few_words() {
        let now = Stamp::parse("2026-12-29T17:30").unwrap();
        let when = |text| when(range(text), now);
        assert_eq!(when("2026-12-29"), "Today");
        assert_eq!(when("2026-12-29T18:00"), "Today, 18:00");
        assert_eq!(when("2026-12-29T17:00/2026-12-29T18:00"), "Now");
        assert_eq!(when("2026-12-30T09:00"), "Tomorrow, 09:00");
        assert_eq!(when("2027-01-04"), "Monday");
        assert_eq!(when("2027-01-05"), "5 Jan");
        assert_eq!(when("2027-12-29"), "29 Dec 2027");
        // It has begun on another day.
        assert_eq!(when("2026-12-27/2026-12-31"), "Today");
        assert_eq!(when("2026-12-28T09:00/2026-12-30T10:00"), "Today");
    }

    #[test]
    fn what_is_over_does_not_come_up() {
        let now = Stamp::parse("2026-12-29T17:30").unwrap();
        let over = |text| is_over(range(text), now);
        assert!(over("2026-12-28") && !over("2026-12-29") && !over("2026-12-30"));
        assert!(over("2026-12-29T16:30") && !over("2026-12-29T16:31"));
        assert!(over("2026-12-29T09:00/2026-12-29T17:30"));
        assert!(!over("2026-12-29T09:00/2026-12-29T17:31"));
        assert!(!over("2026-12-20/2026-12-29") && over("2026-12-20/2026-12-28"));
        // Late in the evening, an hour later is another day.
        let late = Stamp::parse("2026-12-30T00:15").unwrap();
        assert!(!is_over(range("2026-12-29T23:30"), late));
    }

    #[test]
    fn hours_are_those_of_the_day() {
        let day = |text: &str| range(text).start.date;
        let said = |text, on| hours(range(text), day(on));
        assert_eq!(said("2026-12-29", "2026-12-29"), "All day");
        assert_eq!(said("2026-12-29T10:30", "2026-12-29"), "10:30");
        let meeting = "2026-12-29T10:30/2026-12-29T11:30";
        assert_eq!(said(meeting, "2026-12-29"), "10:30 – 11:30");
        let trip = "2026-12-29T10:30/2026-12-31T18:00";
        assert_eq!(said(trip, "2026-12-29"), "From 10:30 until 31 Dec 2026");
        assert_eq!(said(trip, "2026-12-30"), "Until 31 Dec 2026");
        assert_eq!(said(trip, "2026-12-31"), "Until 18:00");
        assert_eq!(said("2026-12-29/2026-12-31", "2026-12-31"), "All day");
        let label = |text| day_label(day(text), day("2026-12-29"));
        assert_eq!(label("2026-12-29"), ("Today".into(), "29 Dec 2026".into()));
        assert_eq!(label("2026-12-30").0, "Tomorrow");
        assert_eq!(label("2027-01-01"), ("Friday".into(), "1 Jan 2027".into()));
        // It has begun, and goes on.
        assert_eq!(day_of(range(trip), day("2026-12-30")), day("2026-12-30"));
        assert_eq!(day_of(range(trip), day("2026-12-01")), day("2026-12-29"));
    }
}
