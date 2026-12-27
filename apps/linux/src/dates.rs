//! Picks a date: typed, or from a calendar, with an end and a time if it has them, and with what goes with
//! the day a row is due by.

use std::rc::Rc;

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use gpui::{
    AnyElement, App, Context, Entity, Focusable, Pixels, Render, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use native_theme_gpui::widgets::Switch;
use quire_core::date::{DateRange, Remind, Repeat, Stamp, month_grid};

use crate::controls::{text, button, drop_down, field_look, text_box, tool};
use crate::field::{Field, FieldEvent};
use crate::float::{self, Floating, Side, SurfaceAnchor};
use crate::menu::Menu;
use crate::month::{Step, first_of};
use crate::theme;
use crate::timing::{self, Timing};

// ---------------------------------------------------------------- typed dates

/// Reads a day or a range as people type them.
pub fn read(text: &str) -> Option<DateRange> {
    let today = Stamp::today().date;
    let relative = |text: &str| {
        let text = text.trim().to_lowercase();
        // “Tomorrow 18:00” has a time as other days may.
        let with_time = || {
            let (day, time) = text.rsplit_once(' ')?;
            let time = NaiveTime::parse_from_str(time, "%H:%M").ok()?;
            Some(Stamp { time: Some(time), ..Stamp::parse_relative(day, today)? })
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

// ---------------------------------------------------------------- changing them

/// Gives both ends of a range a time, or takes it away from them if the first has one.
fn time_toggled(range: DateRange) -> DateRange {
    let time = match range.start.time {
        Some(_) => None,
        None => NaiveTime::from_hms_opt(9, 0, 0),
    };
    DateRange {
        start: Stamp { time, ..range.start },
        end: range.end.map(|end| Stamp { time, ..end }),
    }
}

/// Gives it an end on the day after, or takes that away.
fn end_toggled(range: DateRange) -> DateRange {
    let end = match range.end {
        Some(_) => None,
        None => Some(Stamp { date: range.start.date + Days::new(1), ..range.start }),
    };
    DateRange { end, ..range }
}

/// What a click on a day makes of a range. If it has an end, a click no earlier than its start
/// moves that.
fn day_picked(range: Option<DateRange>, date: NaiveDate) -> DateRange {
    match range {
        Some(DateRange { start, end: Some(end) }) if date >= start.date => {
            DateRange { start, end: Some(Stamp { date, ..end }.max(start)) }
        }
        Some(DateRange { start, end }) => DateRange { start: Stamp { date, ..start }, end },
        None => DateRange::on(Stamp::day(date)),
    }
}

/// With another time at its start or its end. Within one day, neither may pass the other.
fn timed(range: DateRange, time: NaiveTime, at_end: bool) -> DateRange {
    let set = |stamp: Stamp| Stamp { time: Some(time), ..stamp };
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

// ---------------------------------------------------------------- the time

/// Reads a time as people type it: `18:00`, `18.00`, `1800`, `18` or `6 pm`.
fn read_time(text: &str) -> Option<NaiveTime> {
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

/// A quarter of an hour later or earlier, on the quarters, round at midnight.
fn quarter(time: NaiveTime, later: bool) -> NaiveTime {
    let minutes = time.hour() * 60 + time.minute();
    let to = if later { (minutes / 15 + 1) * 15 } else { minutes.div_ceil(15) * 15 + 24 * 60 - 15 };
    let to = to % (24 * 60);
    NaiveTime::from_hms_opt(to / 60, to % 60, 0).unwrap_or(time)
}

// ---------------------------------------------------------------- the popover

/// What else there is to say about the day a row is due by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Due {
    pub remind: Option<Remind>,
    pub repeat: Option<Repeat>,
    /// Whether the row can be done, and so come round again.
    pub doable: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum DateEvent {
    /// Another date was picked. One that is only typed is not told of before it is done.
    Picked,
    Timing(Timing),
    /// Return was pressed.
    Entered,
    Tabbed(bool),
    Cancelled,
    /// There was a click beside it, which has its own thing to do.
    Left,
}

const WIDTH: Pixels = px(324.);
const MARGIN: Pixels = px(12.);

type Tell = Rc<dyn Fn(DateEvent, &mut Window, &mut App)>;

/// Closes with it.
pub struct DatePicker {
    _floating: Floating,
    view: Entity<Picker>,
}

/// Opens it beside `anchor`. Whoever asked keeps it for as long as it is to be there.
pub fn open(
    anchor: &SurfaceAnchor,
    range: Option<DateRange>,
    due: Option<Due>,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(DateEvent, &mut Window, &mut App) + 'static,
) -> DatePicker {
    present(anchor, Side::Below, range, due, true, window, cx, Rc::new(tell))
}

/// `whole` is one that can have an end, or no time. The day of a reminder cannot.
#[allow(clippy::too_many_arguments)]
fn present(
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
    DatePicker { _floating: floating, view }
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

struct Picker {
    field: Entity<Field>,
    from: Entity<Field>,
    until: Entity<Field>,
    range: Option<DateRange>,
    due: Option<Due>,
    whole: bool,
    /// Picks the day of a reminder.
    custom: Option<DatePicker>,
    remind_place: SurfaceAnchor,
    repeat_place: SurfaceAnchor,
    /// The first day of the month that the calendar is at.
    month: NaiveDate,
    tell: Tell,
    _fields: [Subscription; 3],
}

impl Picker {
    fn new(
        range: Option<DateRange>,
        due: Option<Due>,
        whole: bool,
        tell: Tell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text = range.map(as_typed).unwrap_or_default();
        let mut field = |text: &str, hint: &'static str| {
            cx.new(|cx| Field::new(text, field_look(), window, cx).placeholder(hint).single())
        };
        let (field, from, until) =
            (field(&text, "31/01/2026, or “tomorrow”"), field("", "18:00"), field("", "18:00"));
        field.update(cx, |field, cx| field.caret_to_end(cx));
        let events = [
            cx.subscribe_in(&field, window, Self::field_event),
            cx.subscribe_in(&from, window, |picker, _, event, window, cx| {
                picker.time_event(false, event, window, cx);
            }),
            cx.subscribe_in(&until, window, |picker, _, event, window, cx| {
                picker.time_event(true, event, window, cx);
            }),
        ];
        let mut picker = Self {
            field,
            from,
            until,
            range,
            due,
            whole,
            custom: None,
            remind_place: SurfaceAnchor::new(),
            repeat_place: SurfaceAnchor::new(),
            month: first_of(range.map_or(Stamp::today(), |range| range.start).date),
            tell,
            _fields: events,
        };
        picker.show_times(cx);
        picker
    }

    fn typed(&self, cx: &App) -> String {
        self.field.read(cx).text().trim().to_owned()
    }

    fn is_readable(&self, cx: &App) -> bool {
        let typed = self.typed(cx);
        typed.is_empty() || read(&typed).is_some()
    }

    /// The date there is to change. Without one, it is today.
    fn range(&self) -> DateRange {
        self.range.unwrap_or(DateRange::on(Stamp::today()))
    }

    /// Takes a date that was not typed.
    fn pick(&mut self, range: Option<DateRange>, window: &mut Window, cx: &mut Context<Self>) {
        let text = range.map(as_typed).unwrap_or_default();
        self.field.update(cx, |field, cx| field.set_text(&text, cx));
        self.show(range, cx);
        self.tell(DateEvent::Picked, window, cx);
    }

    /// Has all but the field show a date.
    fn show(&mut self, range: Option<DateRange>, cx: &mut Context<Self>) {
        // The day of a reminder keeps its time if it is typed without one.
        self.range = match range {
            Some(range) if !self.whole => {
                let time = range.start.time.or(self.range().start.time);
                Some(DateRange::on(Stamp { time, ..range.start }))
            }
            None if !self.whole => self.range,
            range => range,
        };
        self.show_times(cx);
        cx.notify();
    }

    fn show_times(&mut self, cx: &mut Context<Self>) {
        let range = self.range();
        for (field, stamp) in [(&self.from, Some(range.start)), (&self.until, range.end)] {
            let Some(time) = stamp.and_then(|stamp| stamp.time) else {
                continue;
            };
            // What is being typed into it stays as it is.
            if read_time(field.read(cx).text()) != Some(time) {
                field.update(cx, |field, cx| field.set_text(&time.format("%H:%M").to_string(), cx));
            }
        }
    }

    fn field_event(
        &mut self,
        _: &Entity<Field>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => {
                let typed = self.typed(cx);
                let range = read(&typed);
                // Half a date leaves the calendar where it is.
                if range.is_some() || typed.is_empty() {
                    if let Some(range) = range {
                        self.month = first_of(range.start.date);
                    }
                    self.show(range, cx);
                }
            }
            FieldEvent::Submitted => self.leave(DateEvent::Entered, window, cx),
            FieldEvent::Tabbed(forward) if self.whole => {
                self.leave(DateEvent::Tabbed(*forward), window, cx);
            }
            FieldEvent::Tabbed(_) => window.focus(&self.from.focus_handle(cx), cx),
            FieldEvent::Cancelled => self.tell(DateEvent::Cancelled, window, cx),
            FieldEvent::Left(_) | FieldEvent::Blurred => {}
        }
    }

    fn time_event(&mut self, at_end: bool, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let field = if at_end { &self.until } else { &self.from };
        let typed = read_time(field.read(cx).text());
        let range = self.range();
        let now = if at_end { range.end.and_then(|end| end.time) } else { range.start.time };
        let set = |picker: &mut Self, time: Option<NaiveTime>, window: &mut Window, cx: &mut Context<Self>| {
            if let Some(time) = time.filter(|time| now != Some(*time)) {
                picker.pick(Some(timed(range, time, at_end)), window, cx);
            }
        };
        match event {
            FieldEvent::Changed => {}
            // What cannot be read goes back to what it was.
            FieldEvent::Blurred => {
                set(self, typed, window, cx);
                let shown = if at_end { self.range().end } else { Some(self.range().start) };
                if let Some(time) = shown.and_then(|stamp| stamp.time) {
                    let field = if at_end { &self.until } else { &self.from };
                    let text = time.format("%H:%M").to_string();
                    field.update(cx, |field, cx| field.set_text(&text, cx));
                }
            }
            FieldEvent::Left(down) => set(self, typed.or(now).map(|time| quarter(time, !down)), window, cx),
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
    fn leave(&self, event: DateEvent, window: &mut Window, cx: &mut App) {
        if self.is_readable(cx) {
            self.tell(event, window, cx);
        } else {
            window.play_system_bell();
        }
    }

    /// Whoever hears of it may well ask this for more, and so only once this is done.
    fn tell(&self, event: DateEvent, window: &mut Window, cx: &mut App) {
        let tell = self.tell.clone();
        window.defer(cx, move |window, cx| tell(event, window, cx));
    }

    // ------------------------------------------------------------ what goes with the day

    fn time(&mut self, timing: Timing, window: &mut Window, cx: &mut Context<Self>) {
        self.due = self.due.map(|due| match timing {
            Timing::Remind(remind) => Due { remind, ..due },
            Timing::Repeat(repeat) => Due { repeat, ..due },
        });
        self.tell(DateEvent::Timing(timing), window, cx);
        cx.notify();
    }

    /// The day to be reminded on, if it has one of its own.
    fn own_day(&self) -> Option<NaiveDateTime> {
        match self.due?.remind? {
            Remind::At(then) => Some(then),
            Remind::Before(_) => None,
        }
    }

    fn due_with_custom(&self, cx: &App) -> Option<Due> {
        let custom = self.custom.as_ref().and_then(|custom| custom.view.read(cx).moment(cx));
        self.due.map(|due| Due { remind: custom.map(Remind::At).or(due.remind), ..due })
    }

    /// What is typed, as a day with a time.
    fn moment(&self, cx: &App) -> Option<NaiveDateTime> {
        let Stamp { date, time } = read(&self.typed(cx))?.start;
        Some(date.and_time(time.or(self.range().start.time).unwrap_or_default()))
    }

    /// Opens another beside this, for the day to be reminded on.
    fn open_custom(&mut self, then: NaiveDateTime, window: &mut Window, cx: &mut Context<Self>) {
        let owner = cx.weak_entity();
        let tell = move |event, window: &mut Window, cx: &mut App| {
            owner.update(cx, |picker: &mut Self, cx| picker.custom_event(event, window, cx)).ok();
        };
        let range = Some(DateRange::on(Stamp { date: then.date(), time: Some(then.time()) }));
        let place = self.remind_place.clone();
        self.custom = Some(present(&place, Side::Beside, range, None, false, window, cx, Rc::new(tell)));
    }

    fn custom_event(&mut self, event: DateEvent, window: &mut Window, cx: &mut Context<Self>) {
        let then = self.custom.as_ref().and_then(|custom| custom.view.read(cx).moment(cx));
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
    fn menus(due: Due, start: Stamp) -> [Menu<Timing>; 2] {
        // One of its own begins as when the reminder would have come anyway.
        let custom = due.remind.unwrap_or(Remind::Before(0)).when(start).map(Remind::At);
        let remind = timing::remind_menu(due.remind, start.time.is_some(), custom, |timing| timing);
        [remind, timing::repeat_menu(due.repeat, |timing| timing)]
    }

    // ------------------------------------------------------------ drawing

    fn draw_day(&self, day: NaiveDate, cx: &mut Context<Self>) -> AnyElement {
        let range = self.range;
        let is_end = range.is_some_and(|range| day == range.start.date || day == range.last_day());
        let within = range.is_some_and(|range| day > range.start.date && day < range.last_day());
        let today = day == Stamp::today().date;
        let ink = match () {
            _ if is_end => theme::on_accent(),
            _ if today => theme::accent_text(),
            _ if first_of(day) != self.month => theme::tertiary(),
            _ => theme::label(),
        };
        div()
            .id(("day", day.num_days_from_ce() as usize))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .h(px(32.))
            .rounded(theme::corner())
            .role(gpui::Role::Button)
            .aria_label(day.format("%-d %B %Y").to_string())
            .aria_selected(is_end || within)
            .text_color(ink)
            .when(today, |cell| cell.font_weight(gpui::FontWeight::BOLD))
            .when(within, |cell| cell.bg(theme::accent().opacity(0.16)))
            .when(is_end, |cell| cell.bg(theme::accent()))
            .when(!is_end && !within, |cell| {
                cell.hover(|cell| cell.bg(theme::hover())).active(|cell| cell.bg(theme::pressed()))
            })
            // The field keeps the keys.
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(move |picker, _, window, cx| {
                let range = day_picked(picker.range, day);
                picker.pick(Some(range), window, cx);
            }))
            .child(day.day().to_string())
            .into_any_element()
    }

    fn draw_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = cx.entity();
        let turn = move |step: Step| {
            let picker = picker.clone();
            move |_: &mut Window, cx: &mut App| {
                picker.update(cx, |picker, cx| {
                    picker.month = first_of(step.from(picker.month));
                    cx.notify();
                });
            }
        };
        let title = div().flex_1().pl(px(8.)).font_weight(gpui::FontWeight::SEMIBOLD);
        let bar = div()
            .flex()
            .items_center()
            .child(title.child(self.month.format("%B %Y").to_string()))
            .child(tool("date-earlier", "chevron.left", "Previous month", true, turn(Step::Back)))
            .child(tool("date-later", "chevron.right", "Next month", true, turn(Step::Onward)));
        let names = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(|name| {
            div().flex_1().flex().justify_center().text_size(px(12.)).text_color(theme::secondary()).child(name)
        });
        let weeks: Vec<_> = month_grid(self.month.year(), self.month.month())
            .into_iter()
            .map(|week| div().flex().gap(px(2.)).children(week.map(|day| self.draw_day(day, cx))))
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(bar)
            .child(div().flex().gap(px(2.)).children(names))
            .children(weeks)
    }

    /// A name, and at the other end the one control that goes with it.
    fn line(name: &'static str, control: impl IntoElement) -> AnyElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(40.))
            .child(name)
            .child(control)
            .into_any_element()
    }

    fn switch(
        id: &'static str,
        name: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let picker = cx.entity();
        let switch = Switch::new(id).checked(on).accessibility_label(name);
        Self::line(name, switch.on_change(move |_, window, cx| {
            picker.update(cx, |picker, cx| act(picker, window, cx));
        }))
    }

    fn draw_menu(&self, repeat: bool, due: Due, cx: &mut Context<Self>) -> AnyElement {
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
                    if let Some(then) = picker.own_day().filter(|_| matches!(timing, Timing::Remind(_))) {
                        picker.open_custom(then, window, cx);
                    }
                });
            },
        );
        Self::line(name, div().w(px(172.)).child(control))
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let DateRange { start, end } = self.range();
        let time = |field: &Entity<Field>, window: &Window, cx: &App| {
            div().w(px(96.)).child(text_box(field, false, window, cx))
        };
        let first = match (self.whole, end) {
            (false, _) => "Time",
            (true, Some(_)) => "Starts",
            (true, None) => "At",
        };
        let from = start.time.map(|_| Self::line(first, time(&self.from, window, cx)));
        let until = end.and_then(|end| end.time);
        let until = until.map(|_| Self::line("Ends", time(&self.until, window, cx)));
        let switches = self.whole.then(|| {
            let has_end = Self::switch("date-end", "End Date", end.is_some(), cx, |picker, window, cx| {
                picker.pick(Some(end_toggled(picker.range())), window, cx);
            });
            let has_time = Self::switch("date-time", "Time", start.time.is_some(), cx, |picker, window, cx| {
                let range = time_toggled(picker.range());
                picker.pick(Some(range), window, cx);
                // The time is only a first guess, so another can be typed at once.
                if range.start.time.is_some() {
                    window.focus(&picker.from.focus_handle(cx), cx);
                    picker.from.update(cx, |field, cx| field.select_all(cx));
                }
            });
            [has_end, has_time]
        });
        let due = self.due.map(|due| {
            let rule = div().h(px(1.)).my(px(4.)).mx(-MARGIN).bg(theme::separator());
            div()
                .child(rule)
                .child(self.draw_menu(false, due, cx))
                .when(due.doable, |lines| lines.child(self.draw_menu(true, due, cx)))
        });
        let clear = self.whole.then(|| {
            let clear = button("date-clear", "Clear")
                .disabled(self.range.is_none())
                .on_click(cx.listener(|picker, _, window, cx| picker.pick(None, window, cx)));
            div().flex().justify_end().pt(px(8.)).child(clear)
        });
        let field = text_box(&self.field, false, window, cx);
        div()
            .w(WIDTH)
            .p(MARGIN)
            .text_size(text())
            .line_height(px(20.))
            .text_color(theme::label())
            .child(field)
            .child(div().py(px(8.)).child(self.draw_calendar(cx)))
            .children(switches.into_iter().flatten())
            .children(from)
            .children(until)
            .children(due)
            .children(clear)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        read(text).unwrap().start.date
    }

    #[test]
    fn days_and_ranges_are_read_as_people_type_them() {
        let range = read("2026-03-01 → 2026-03-04").unwrap();
        assert_eq!(as_typed(range), "01/03/2026 → 04/03/2026");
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
        assert_eq!(as_typed(read("01/03/2026").unwrap()), "01/03/2026");
    }

    #[test]
    fn near_days_have_names_and_may_have_a_time() {
        let today = Stamp::today().date;
        let tomorrow = Stamp::day(today + Days::new(1));
        assert_eq!(read(" Tomorrow "), Some(DateRange::on(tomorrow)));
        let evening = Stamp { time: NaiveTime::from_hms_opt(18, 0, 0), ..tomorrow };
        assert_eq!(read("tomorrow 18:00"), Some(DateRange::on(evening)));
        let range = DateRange { start: Stamp::day(today), end: Some(evening) };
        assert_eq!(read("today to tomorrow 18:00"), Some(range));
        assert_eq!(read("tomorrow evening"), None);
    }

    #[test]
    fn a_time_is_added_to_both_ends_and_taken_from_both() {
        for (plain, timed) in [
            ("01/03/2026", "01/03/2026 09:00"),
            ("01/03/2026 → 04/03/2026", "01/03/2026 09:00 → 04/03/2026 09:00"),
        ] {
            let with = time_toggled(read(plain).unwrap());
            assert_eq!(as_typed(with), timed);
            // What the field shows is read back as the same.
            assert_eq!(read(timed), Some(with));
            assert_eq!(as_typed(time_toggled(with)), plain);
        }
    }

    #[test]
    fn a_click_moves_the_end_or_the_start() {
        let picked = |range: &str, date: &str| as_typed(day_picked(read(range), day(date)));
        assert_eq!(picked("", "05/03/2026"), "05/03/2026");
        assert_eq!(picked("01/03/2026 18:00", "05/03/2026"), "05/03/2026 18:00");
        let range = "02/03/2026 → 04/03/2026";
        assert_eq!(picked(range, "09/03/2026"), "02/03/2026 → 09/03/2026");
        assert_eq!(picked(range, "02/03/2026"), "02/03/2026 → 02/03/2026");
        assert_eq!(picked(range, "01/03/2026"), "01/03/2026 → 04/03/2026");
    }

    #[test]
    fn an_end_comes_a_day_later_and_goes_again() {
        let with = end_toggled(read("31/03/2026 18:00").unwrap());
        assert_eq!(as_typed(with), "31/03/2026 18:00 → 01/04/2026 18:00");
        assert_eq!(as_typed(end_toggled(with)), "31/03/2026 18:00");
    }

    #[test]
    fn within_a_day_no_end_comes_before_its_start() {
        let range = read("01/03/2026 09:00 → 01/03/2026 10:00").unwrap();
        let at = |hour| NaiveTime::from_hms_opt(hour, 0, 0).unwrap();
        assert_eq!(as_typed(timed(range, at(12), false)), "01/03/2026 12:00 → 01/03/2026 12:00");
        assert_eq!(as_typed(timed(range, at(8), true)), "01/03/2026 08:00 → 01/03/2026 08:00");
        assert_eq!(as_typed(timed(range, at(11), true)), "01/03/2026 09:00 → 01/03/2026 11:00");
    }

    #[test]
    fn times_are_read_as_people_type_them() {
        let at = |hour, minute| NaiveTime::from_hms_opt(hour, minute, 0);
        for text in ["18:00", "18.00", "1800", "18", "6 pm", "6:00PM"] {
            assert_eq!(read_time(text), at(18, 0), "{text}");
        }
        assert_eq!(read_time("930"), at(9, 30));
        assert_eq!(read_time("12 am"), at(0, 0));
        for text in ["", "25", "18:0", "18:75", "13 pm", "six"] {
            assert_eq!(read_time(text), None, "{text}");
        }
    }

    #[test]
    fn arrows_go_from_quarter_to_quarter() {
        let at = |hour, minute| NaiveTime::from_hms_opt(hour, minute, 0).unwrap();
        assert_eq!(quarter(at(9, 0), true), at(9, 15));
        assert_eq!(quarter(at(9, 7), true), at(9, 15));
        assert_eq!(quarter(at(9, 7), false), at(9, 0));
        assert_eq!(quarter(at(9, 0), false), at(8, 45));
        assert_eq!(quarter(at(23, 50), true), at(0, 0));
        assert_eq!(quarter(at(0, 0), false), at(23, 45));
    }
}
