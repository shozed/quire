//! Picks a date: typed, or from a calendar, with an end and a time if it has them, and with what goes with
//! the day a row is due by.

use std::rc::Rc;

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, Focusable, Pixels, Render, SharedString,
    Subscription, Window,
};
use gpui_winui::{CalendarView, CalendarViewSelectionMode, Date, DayOfWeek, ToggleSwitch};
use quire_core::date::{typing_hint, DateRange, Remind, Repeat, Stamp};

use crate::controls::{button, drop_down, field_look, text, text_box};
use crate::field::{Field, FieldEvent};
use crate::float::{self, Floating, Side, SurfaceAnchor};
use crate::menu::Menu;
use crate::theme;
use crate::timing::{self, Timing};

#[path = "../../shared/windows-linux/dates.rs"]
mod paired;
pub use paired::*;

#[path = "../../shared/dates.rs"]
mod alike;
pub use alike::*;

// ---------------------------------------------------------------- the calendar

/// The most days of a range that are marked, which is more than there are to see.
const MARKED: u64 = 400;

fn to_day(date: NaiveDate) -> Option<Date> {
    Date::new(date.year(), date.month(), date.day())
}

fn from_day(date: Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(date.year(), date.month(), date.day())
}

/// The days of a range, as the calendar marks them.
fn marked(range: DateRange) -> Vec<NaiveDate> {
    range
        .start
        .date
        .iter_days()
        .take_while(|day| *day <= range.last_day())
        .take(MARKED as usize)
        .collect()
}

/// The day that was clicked, by what is marked before and after. Nothing marked any more means the only
/// one there was.
fn clicked(before: &[NaiveDate], after: &[NaiveDate]) -> Option<NaiveDate> {
    let new = after.iter().find(|day| !before.contains(day));
    new.or_else(|| before.iter().find(|day| !after.contains(day)))
        .copied()
}

/// A quarter of an hour later or earlier, on the quarters, round at midnight.
fn quarter(time: NaiveTime, later: bool) -> NaiveTime {
    let minutes = time.hour() * 60 + time.minute();
    let to = if later {
        (minutes / 15 + 1) * 15
    } else {
        (minutes + 14) / 15 * 15 + 24 * 60 - 15
    };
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

impl DatePicker {}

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
    /// Another one for each time that the calendar is to go to a month by itself.
    turned: usize,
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
        let text = range.map(DateRange::as_typed).unwrap_or_default();
        let mut field = |text: &str, hint: SharedString| {
            cx.new(|cx| {
                Field::new(text, field_look(), window, cx)
                    .placeholder(hint)
                    .single()
            })
        };
        let (field, from, until) = (
            field(&text, typing_hint().into()),
            field("", "18:00".into()),
            field("", "18:00".into()),
        );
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
            turned: 0,
            tell,
            _fields: events,
        };
        picker.show_times(cx);
        picker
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
                    let month =
                        |range: DateRange| (range.start.date.year(), range.start.date.month());
                    if range.is_some_and(|range| month(range) != month(self.range())) {
                        self.turned += 1;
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

    // ------------------------------------------------------------ drawing

    fn draw_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let range = self.range();
        let before = if self.range.is_some() {
            marked(range)
        } else {
            Vec::new()
        };
        let mode = match range.end {
            Some(_) => CalendarViewSelectionMode::Multiple,
            None => CalendarViewSelectionMode::Single,
        };
        let picker = cx.entity();
        let calendar = CalendarView::new(("days", self.turned));
        let calendar = match to_day(range.start.date) {
            Some(day) => calendar.display_date(day),
            None => calendar,
        };
        calendar
            .selection_mode(mode)
            .selected_dates(before.iter().copied().filter_map(to_day))
            .first_day_of_week(DayOfWeek::Monday)
            .on_selected_dates_changed(move |after, window, cx| {
                let after: Vec<_> = after.iter().copied().filter_map(from_day).collect();
                if let Some(day) = clicked(&before, &after) {
                    picker.update(cx, |picker, cx| {
                        let range = day_picked(picker.range, day);
                        picker.pick(Some(range), window, cx);
                    });
                }
            })
    }

    fn switch(
        id: &'static str,
        name: &'static str,
        on: bool,
        cx: &mut Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let picker = cx.entity();
        let switch = ToggleSwitch::new(id)
            .is_on(on)
            .on_content("")
            .off_content("");
        let switch = switch.on_change(move |_, window, cx| {
            picker.update(cx, |picker, cx| act(picker, window, cx));
        });
        // Without a text, it still leaves room for one.
        Self::line(name, div().w(px(40.)).overflow_hidden().child(switch))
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
        let from = start
            .time
            .map(|_| Self::line(first, time(&self.from, window, cx)));
        let until = end.and_then(|end| end.time);
        let until = until.map(|_| Self::line("Ends", time(&self.until, window, cx)));
        let switches = self.whole.then(|| {
            let has_end = Self::switch(
                "date-end",
                "End Date",
                end.is_some(),
                cx,
                |picker, window, cx| {
                    picker.pick(Some(end_toggled(picker.range())), window, cx);
                },
            );
            let has_time = Self::switch(
                "date-time",
                "Time",
                start.time.is_some(),
                cx,
                |picker, window, cx| {
                    let range = time_toggled(picker.range());
                    picker.pick(Some(range), window, cx);
                    // The time is only a first guess, so another can be typed at once.
                    if range.start.time.is_some() {
                        window.focus(&picker.from.focus_handle(cx), cx);
                        picker.from.update(cx, |field, cx| field.select_all(cx));
                    }
                },
            );
            [has_end, has_time]
        });
        let due = self.due.map(|due| {
            let rule = div()
                .h(px(1.))
                .my(px(4.))
                .mx(-MARGIN)
                .bg(theme::separator());
            div()
                .child(rule)
                .child(self.draw_menu(false, due, cx))
                .when(due.doable, |lines| {
                    lines.child(self.draw_menu(true, due, cx))
                })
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
            .child(
                div()
                    .flex()
                    .justify_center()
                    .py(px(8.))
                    .child(self.draw_calendar(cx)),
            )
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
    fn a_click_is_told_by_what_it_changes() {
        let days = |text: &str| marked(read(text).unwrap());
        let range = days("02/03/2026 → 04/03/2026");
        assert_eq!(range.len(), 3);
        let mut more = range.clone();
        more.push(day("09/03/2026"));
        assert_eq!(clicked(&range, &more), Some(day("09/03/2026")));
        assert_eq!(clicked(&range, &range[1..]), Some(day("02/03/2026")));
        assert_eq!(
            clicked(&range[..1], &[day("05/03/2026")]),
            Some(day("05/03/2026"))
        );
        assert_eq!(clicked(&range[..1], &[]), Some(day("02/03/2026")));
    }
}
