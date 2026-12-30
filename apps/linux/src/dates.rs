//! Picks a date: typed, or from a calendar, with an end and a time if it has them, and with what goes with
//! the day a row is due by.

use std::rc::Rc;

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, Entity, Focusable, Pixels, Render, SharedString,
    Subscription, Window,
};
use native_theme_gpui::widgets::Switch;
use quire_core::date::{month_grid, typing_hint, DateRange, Remind, Repeat, Stamp};

use crate::controls::{button, drop_down, field_look, text, text_box, tool};
use crate::field::{Field, FieldEvent};
use crate::float::{self, Floating, Side, SurfaceAnchor};
use crate::menu::Menu;
use crate::month::{first_of, Step};
use crate::theme;
use crate::timing::{self, Timing};

#[path = "../../shared/windows-linux/dates.rs"]
mod paired;
pub use paired::*;

// ---------------------------------------------------------------- the time

/// A quarter of an hour later or earlier, on the quarters, round at midnight.
fn quarter(time: NaiveTime, later: bool) -> NaiveTime {
    let minutes = time.hour() * 60 + time.minute();
    let to = if later {
        (minutes / 15 + 1) * 15
    } else {
        minutes.div_ceil(15) * 15 + 24 * 60 - 15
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
            month: first_of(range.map_or(Stamp::today(), |range| range.start).date),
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
                cell.hover(|cell| cell.bg(theme::hover()))
                    .active(|cell| cell.bg(theme::pressed()))
            })
            // The field keeps the keys.
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                window.prevent_default()
            })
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
        let title = div()
            .flex_1()
            .pl(px(8.))
            .font_weight(gpui::FontWeight::SEMIBOLD);
        let bar = div()
            .flex()
            .items_center()
            .child(title.child(self.month.format("%B %Y").to_string()))
            .child(tool(
                "date-earlier",
                "chevron.left",
                "Previous month",
                true,
                turn(Step::Back),
            ))
            .child(tool(
                "date-later",
                "chevron.right",
                "Next month",
                true,
                turn(Step::Onward),
            ));
        let names = ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(|name| {
            div()
                .flex_1()
                .flex()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::secondary())
                .child(name)
        });
        let weeks: Vec<_> = month_grid(self.month.year(), self.month.month())
            .into_iter()
            .map(|week| {
                div()
                    .flex()
                    .gap(px(2.))
                    .children(week.map(|day| self.draw_day(day, cx)))
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(bar)
            .child(div().flex().gap(px(2.)).children(names))
            .children(weeks)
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
        Self::line(
            name,
            switch.on_change(move |_, window, cx| {
                picker.update(cx, |picker, cx| act(picker, window, cx));
            }),
        )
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
    fn a_click_moves_the_end_or_the_start() {
        let picked = |range: &str, date: &str| DateRange::as_typed(day_picked(read(range), day(date)));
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
        assert_eq!(DateRange::as_typed(with), "31/03/2026 18:00 → 01/04/2026 18:00");
        assert_eq!(DateRange::as_typed(end_toggled(with)), "31/03/2026 18:00");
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
