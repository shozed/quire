//! What the popover for a date is and does in the same way on Windows and on Linux.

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

/// The way people write a day here, and not the way files have it.
pub fn stamp_as_typed(stamp: Stamp) -> String {
    let day = stamp.date.format("%d/%m/%Y");
    match stamp.time {
        Some(time) => format!("{day} {}", time.format("%H:%M")),
        None => day.to_string(),
    }
}

pub fn as_typed(range: DateRange) -> String {
    match range.end {
        Some(end) => format!("{} → {}", stamp_as_typed(range.start), stamp_as_typed(end)),
        None => stamp_as_typed(range.start),
    }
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

/// Reads a time as people type it: `18:00`, `18.00`, `1800`, `18` or `6 pm`.
pub(super) fn read_time(text: &str) -> Option<NaiveTime> {
    let text = text.trim().to_lowercase();
    let (text, half) = match (text.strip_suffix("am"), text.strip_suffix("pm")) {
        (Some(text), _) => (text.trim(), Some(0)),
        (_, Some(text)) => (text.trim(), Some(12)),
        _ => (text.as_str(), None),
    };
    let (hour, minute) = match text.split_once([':', '.']) {
        Some((hour, minute)) if minute.len() == 2 => (hour, minute),
        Some(_) => return None,
        None if (3..=4).contains(&text.len()) && text.is_ascii() => text.split_at(text.len() - 2),
        None => (text, "0"),
    };
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    let hour = match half {
        None => hour,
        Some(half) if (1..=12).contains(&hour) => hour % 12 + half,
        Some(_) => return None,
    };
    NaiveTime::from_hms_opt(hour, minute, 0)
}

/// Opens it beside `anchor`. Whoever asked keeps it for as long as it is to be there.
pub fn open(
    anchor: &SurfaceAnchor,
    range: Option<DateRange>,
    due: Option<Due>,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(DateEvent, &mut Window, &mut App) + 'static,
) -> Option<DatePicker> {
    Some(present(
        anchor,
        Side::Below,
        range,
        due,
        true,
        window,
        cx,
        Rc::new(tell),
    ))
}

/// `whole` is one that can have an end, or no time. The day of a reminder cannot.
#[allow(clippy::too_many_arguments)]
pub(super) fn present(
    anchor: &SurfaceAnchor,
    side: Side,
    range: Option<DateRange>,
    due: Option<Due>,
    whole: bool,
    window: &mut Window,
    cx: &mut App,
    tell: Tell,
) -> DatePicker {
    let view = cx.new(|cx| Picker::new(range, due, whole, tell.clone(), window, cx));
    let left = move |window: &mut Window, cx: &mut App| tell(DateEvent::Left, window, cx);
    let floating = float::open(anchor, side, view.clone(), window, cx, left);
    let field = view.read(cx).field.focus_handle(cx);
    window.focus(&field, cx);
    DatePicker {
        _floating: floating,
        view,
    }
}

impl DatePicker {
    pub fn typed(&self, cx: &App) -> String {
        self.view.read(cx).typed(cx)
    }

    /// What goes with it, which may not have been told of yet.
    pub fn due(&self, cx: &App) -> Option<Due> {
        self.view.read(cx).due_with_custom(cx)
    }

    /// What goes with the date has changed.
    pub fn show_due(&self, due: Option<Due>, cx: &mut App) {
        self.view.update(cx, |picker, cx| {
            if picker.due != due {
                picker.due = due;
                cx.notify();
            }
        });
    }
}

impl Picker {
    pub(super) fn typed(&self, cx: &App) -> String {
        self.field.read(cx).text().trim().to_owned()
    }

    pub(super) fn is_readable(&self, cx: &App) -> bool {
        let typed = self.typed(cx);
        typed.is_empty() || read(&typed).is_some()
    }

    /// The date there is to change. Without one, it is today.
    pub(super) fn range(&self) -> DateRange {
        self.range.unwrap_or(DateRange::on(Stamp::today()))
    }

    /// Takes a date that was not typed.
    pub(super) fn pick(
        &mut self,
        range: Option<DateRange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = range.map(as_typed).unwrap_or_default();
        self.field.update(cx, |field, cx| field.set_text(&text, cx));
        self.show(range, cx);
        self.tell(DateEvent::Picked, window, cx);
    }

    /// Has all but the field show a date.
    pub(super) fn show(&mut self, range: Option<DateRange>, cx: &mut Context<Self>) {
        // The day of a reminder keeps its time if it is typed without one.
        self.range = match range {
            Some(range) if !self.whole => {
                let time = range.start.time.or(self.range().start.time);
                Some(DateRange::on(Stamp {
                    time,
                    ..range.start
                }))
            }
            None if !self.whole => self.range,
            range => range,
        };
        self.show_times(cx);
        cx.notify();
    }

    pub(super) fn show_times(&mut self, cx: &mut Context<Self>) {
        let range = self.range();
        for (field, stamp) in [(&self.from, Some(range.start)), (&self.until, range.end)] {
            let Some(time) = stamp.and_then(|stamp| stamp.time) else {
                continue;
            };
            // What is being typed into it stays as it is.
            if read_time(field.read(cx).text()) != Some(time) {
                field.update(cx, |field, cx| {
                    field.set_text(&time.format("%H:%M").to_string(), cx)
                });
            }
        }
    }

    pub(super) fn time_event(
        &mut self,
        at_end: bool,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = if at_end { &self.until } else { &self.from };
        let typed = read_time(field.read(cx).text());
        let range = self.range();
        let now = if at_end {
            range.end.and_then(|end| end.time)
        } else {
            range.start.time
        };
        let set = |picker: &mut Self,
                   time: Option<NaiveTime>,
                   window: &mut Window,
                   cx: &mut Context<Self>| {
            if let Some(time) = time.filter(|time| now != Some(*time)) {
                picker.pick(Some(timed(range, time, at_end)), window, cx);
            }
        };
        match event {
            FieldEvent::Changed => {}
            // What cannot be read goes back to what it was.
            FieldEvent::Blurred => {
                set(self, typed, window, cx);
                let shown = if at_end {
                    self.range().end
                } else {
                    Some(self.range().start)
                };
                if let Some(time) = shown.and_then(|stamp| stamp.time) {
                    let field = if at_end { &self.until } else { &self.from };
                    let text = time.format("%H:%M").to_string();
                    field.update(cx, |field, cx| field.set_text(&text, cx));
                }
            }
            FieldEvent::Left(down) => set(
                self,
                typed.or(now).map(|time| quarter(time, !down)),
                window,
                cx,
            ),
            FieldEvent::Submitted if typed.is_none() => window.play_system_bell(),
            FieldEvent::Submitted => {
                set(self, typed, window, cx);
                self.leave(DateEvent::Entered, window, cx);
            }
            FieldEvent::Tabbed(forward) => {
                set(self, typed, window, cx);
                let has_end = self.range().end.is_some();
                let to = match (at_end, forward) {
                    (false, true) if has_end => &self.until,
                    (true, false) => &self.from,
                    _ => &self.field,
                };
                window.focus(&to.focus_handle(cx), cx);
                to.clone().update(cx, |field, cx| field.select_all(cx));
            }
            FieldEvent::Cancelled => self.tell(DateEvent::Cancelled, window, cx),
        }
    }

    /// What cannot be read stays there to be put right, as it would be lost otherwise.
    pub(super) fn leave(&self, event: DateEvent, window: &mut Window, cx: &mut App) {
        if self.is_readable(cx) {
            self.tell(event, window, cx);
        } else {
            window.play_system_bell();
        }
    }

    /// Whoever hears of it may well ask this for more, and so only once this is done.
    pub(super) fn tell(&self, event: DateEvent, window: &mut Window, cx: &mut App) {
        let tell = self.tell.clone();
        window.defer(cx, move |window, cx| tell(event, window, cx));
    }

    pub(super) fn time(&mut self, timing: Timing, window: &mut Window, cx: &mut Context<Self>) {
        self.due = self.due.map(|due| match timing {
            Timing::Remind(remind) => Due { remind, ..due },
            Timing::Repeat(repeat) => Due { repeat, ..due },
        });
        self.tell(DateEvent::Timing(timing), window, cx);
        cx.notify();
    }

    /// The day to be reminded on, if it has one of its own.
    pub(super) fn own_day(&self) -> Option<NaiveDateTime> {
        match self.due?.remind? {
            Remind::At(then) => Some(then),
            Remind::Before(_) => None,
        }
    }

    pub(super) fn due_with_custom(&self, cx: &App) -> Option<Due> {
        let custom = self
            .custom
            .as_ref()
            .and_then(|custom| custom.view.read(cx).moment(cx));
        self.due.map(|due| Due {
            remind: custom.map(Remind::At).or(due.remind),
            ..due
        })
    }

    /// What is typed, as a day with a time.
    pub(super) fn moment(&self, cx: &App) -> Option<NaiveDateTime> {
        let Stamp { date, time } = read(&self.typed(cx))?.start;
        Some(date.and_time(time.or(self.range().start.time).unwrap_or_default()))
    }

    /// Opens another beside this, for the day to be reminded on.
    pub(super) fn open_custom(
        &mut self,
        then: NaiveDateTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.weak_entity();
        let tell = move |event, window: &mut Window, cx: &mut App| {
            owner
                .update(cx, |picker: &mut Self, cx| {
                    picker.custom_event(event, window, cx)
                })
                .ok();
        };
        let range = Some(DateRange::on(Stamp {
            date: then.date(),
            time: Some(then.time()),
        }));
        let place = self.remind_place.clone();
        self.custom = Some(present(
            &place,
            Side::Beside,
            range,
            None,
            false,
            window,
            cx,
            Rc::new(tell),
        ));
    }

    pub(super) fn custom_event(
        &mut self,
        event: DateEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let then = self
            .custom
            .as_ref()
            .and_then(|custom| custom.view.read(cx).moment(cx));
        // Only what was typed since is given up.
        let then = then.filter(|_| !matches!(event, DateEvent::Cancelled));
        if let Some(then) = then.filter(|then| self.own_day().is_some_and(|now| now != *then)) {
            self.time(Timing::Remind(Some(Remind::At(then))), window, cx);
        }
        if !matches!(event, DateEvent::Picked) {
            self.custom = None;
            window.focus(&self.field.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// The menus of what goes with the day.
    pub(super) fn menus(due: Due, start: Stamp) -> [Menu<Timing>; 2] {
        // One of its own begins as when the reminder would have come anyway.
        let custom = due
            .remind
            .unwrap_or(Remind::Before(0))
            .when(start)
            .map(Remind::At);
        let remind = timing::remind_menu(due.remind, start.time.is_some(), custom, |timing| timing);
        [remind, timing::repeat_menu(due.repeat, |timing| timing)]
    }

    /// A name, and at the other end the one control that goes with it.
    pub(super) fn line(name: &'static str, control: impl IntoElement) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(40.))
            .child(name)
            .child(control)
            .into_any_element()
    }

    pub(super) fn draw_menu(&self, repeat: bool, due: Due, cx: &mut Context<Self>) -> AnyElement {
        let start = self.range().start;
        let [remind_menu, repeat_menu] = Self::menus(due, start);
        let (id, name, menu, place) = match repeat {
            true => ("date-repeat", "Repeat", repeat_menu, &self.repeat_place),
            false => ("date-remind", "Remind Me", remind_menu, &self.remind_place),
        };
        let title = menu.entries.iter().find_map(|entry| entry.checked_title());
        let title: SharedString = title.unwrap_or("Never").to_owned().into();
        let picker = cx.entity();
        let (entries, picks) = (menu.entries, Rc::new(menu.picks));
        let control = drop_down(
            id,
            title,
            // Without a day, there is nothing for either to go by.
            self.range.is_some(),
            place,
            move |_| entries.clone(),
            move |index, window, cx| {
                let Some(Some(timing)) = picks.get(index).copied() else {
                    return;
                };
                picker.update(cx, |picker, cx| {
                    picker.time(timing, window, cx);
                    // The day is only a first guess, or it was picked again to change it.
                    if let Some(then) = picker
                        .own_day()
                        .filter(|_| matches!(timing, Timing::Remind(_)))
                    {
                        picker.open_custom(then, window, cx);
                    }
                });
            },
        );
        Self::line(name, div().w(px(172.)).child(control))
    }
}
