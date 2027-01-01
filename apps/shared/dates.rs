//! What picking a date does in the same way in all three apps.

use super::*;

/// Reads a day or a range as people type them.
pub fn read(text: &str) -> Option<DateRange> {
    let today = Stamp::today().date;
    let relative = |text: &str| {
        let text = text.trim().to_lowercase();
        // “Tomorrow 18:00” has a time as other days may.
        let with_time = || {
            let (day, time) = text.rsplit_once(' ')?;
            let time = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
            Some(Stamp {
                time: Some(time),
                ..Stamp::parse_relative(day, today)?
            })
        };
        Stamp::parse_relative(&text, today).or_else(with_time)
    };
    let stamp = |text: &str| relative(text).or_else(|| Stamp::parse_typed(text));
    if let Some(day) = stamp(text) {
        return Some(DateRange::on(day));
    }
    // A slash may also be within a day, so each is tried as what is between two.
    let (start, end) = ["→", " to ", "/"].into_iter().find_map(|between| {
        text.match_indices(between)
            .find_map(|(at, _)| Some((stamp(&text[..at])?, stamp(&text[at + between.len()..])?)))
    })?;
    (end >= start).then_some(DateRange {
        start,
        end: Some(end),
    })
}

/// Gives both ends of a range a time, or takes it away from them if the first has one.
pub(super) fn time_toggled(range: DateRange) -> DateRange {
    let time = match range.start.time {
        Some(_) => None,
        None => NaiveTime::from_hms_opt(9, 0, 0),
    };
    DateRange {
        start: Stamp {
            time,
            ..range.start
        },
        end: range.end.map(|end| Stamp { time, ..end }),
    }
}

/// Gives it an end on the day after, or takes that away.
pub(super) fn end_toggled(range: DateRange) -> DateRange {
    let end = match range.end {
        Some(_) => None,
        None => Some(Stamp {
            date: range.start.date + Days::new(1),
            ..range.start
        }),
    };
    DateRange { end, ..range }
}

/// What a click on a day makes of a range. If it has an end, a click no earlier than its start
/// moves that.
pub(super) fn day_picked(range: Option<DateRange>, date: NaiveDate) -> DateRange {
    match range {
        Some(DateRange {
            start,
            end: Some(end),
        }) if date >= start.date => DateRange {
            start,
            end: Some(Stamp { date, ..end }.max(start)),
        },
        Some(DateRange { start, end }) => DateRange {
            start: Stamp { date, ..start },
            end,
        },
        None => DateRange::on(Stamp::day(date)),
    }
}

/// With another time at its start or its end. Within one day, neither may pass the other.
pub(super) fn timed(range: DateRange, time: NaiveTime, at_end: bool) -> DateRange {
    let set = |stamp: Stamp| Stamp {
        time: Some(time),
        ..stamp
    };
    let mut range = range;
    if at_end {
        range.end = range.end.map(set);
        range.start = range.end.map_or(range.start, |end| range.start.min(end));
    } else {
        range.start = set(range.start);
        range.end = range.end.map(|end| end.max(range.start));
    }
    range
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_ranges_are_read_as_people_type_them() {
        let range = read("2026-03-01 → 2026-03-04").unwrap();
        assert_eq!(DateRange::as_typed(range), "01/03/2026 → 04/03/2026");
        assert!(read("2026-03-04 → 2026-03-01").is_none());
        for text in [
            "2026-03-01/2026-03-04",
            "20260301/20260304",
            "01/03/2026/04/03/2026",
            "1/3/2026 to 4/3/2026",
            "01032026 → 2026-03-04",
        ] {
            assert_eq!(read(text), Some(range), "{text}");
        }
        assert_eq!(DateRange::as_typed(read("01/03/2026").unwrap()), "01/03/2026");
    }

    #[test]
    fn near_days_have_names_and_may_have_a_time() {
        let today = Stamp::today().date;
        let tomorrow = Stamp::day(today + Days::new(1));
        assert_eq!(read(" Tomorrow "), Some(DateRange::on(tomorrow)));
        let evening = Stamp {
            time: NaiveTime::from_hms_opt(18, 0, 0),
            ..tomorrow
        };
        assert_eq!(read("tomorrow 18:00"), Some(DateRange::on(evening)));
        let range = DateRange {
            start: Stamp::day(today),
            end: Some(evening),
        };
        assert_eq!(read("today to tomorrow 18:00"), Some(range));
        assert_eq!(read("tomorrow evening"), None);
    }

    #[test]
    fn a_time_is_added_to_both_ends_and_taken_from_both() {
        for (plain, timed) in [
            ("01/03/2026", "01/03/2026 09:00"),
            (
                "01/03/2026 → 04/03/2026",
                "01/03/2026 09:00 → 04/03/2026 09:00",
            ),
        ] {
            let with = time_toggled(read(plain).unwrap());
            assert_eq!(DateRange::as_typed(with), timed);
            // What the field shows is read back as the same.
            assert_eq!(read(timed), Some(with));
            assert_eq!(DateRange::as_typed(time_toggled(with)), plain);
        }
    }

    #[test]
    fn within_a_day_no_end_comes_before_its_start() {
        let range = read("01/03/2026 09:00 → 01/03/2026 10:00").unwrap();
        let at = |hour| NaiveTime::from_hms_opt(hour, 0, 0).unwrap();
        assert_eq!(
            DateRange::as_typed(timed(range, at(12), false)),
            "01/03/2026 12:00 → 01/03/2026 12:00"
        );
        assert_eq!(
            DateRange::as_typed(timed(range, at(8), true)),
            "01/03/2026 08:00 → 01/03/2026 08:00"
        );
        assert_eq!(
            DateRange::as_typed(timed(range, at(11), true)),
            "01/03/2026 09:00 → 01/03/2026 11:00"
        );
    }

    #[test]
    fn an_end_comes_a_day_later_and_goes_again() {
        let with = end_toggled(read("31/03/2026 18:00").unwrap());
        assert_eq!(DateRange::as_typed(with), "31/03/2026 18:00 → 01/04/2026 18:00");
        assert_eq!(DateRange::as_typed(end_toggled(with)), "31/03/2026 18:00");
    }
}
