//! A month on screen, as a calendar of one database has it and that of several.

use std::rc::Rc;

use chrono::{Datelike, Months, NaiveDate};
use gpui::{
    div, prelude::*, px, AnyElement, App, CursorStyle, Div, ElementId, FontWeight, Hsla,
    SharedString, Stateful, Window,
};
use quire_core::database::Row;
use quire_core::date::{month_grid, DateRange, Stamp};
use quire_core::system::MAC;

use crate::records::{title_of, DraggedRow};
use crate::theme::{self, SystemColor};

pub fn first_of(date: NaiveDate) -> NaiveDate {
    date.with_day(1).unwrap_or(date)
}

/// To another month.
#[derive(Clone, Copy)]
pub enum Step {
    Back,
    Today,
    Onward,
}

impl Step {
    pub fn from(self, month: NaiveDate) -> NaiveDate {
        let by = Months::new(1);
        match self {
            Step::Back => month.checked_sub_months(by).unwrap_or(month),
            Step::Today => first_of(Stamp::today().date),
            Step::Onward => month.checked_add_months(by).unwrap_or(month),
        }
    }
}

/// The name of the month, and the way to others.
pub fn bar(title: String, step: impl Fn(&Step, &mut Window, &mut App) + 'static) -> Div {
    let step = Rc::new(step);
    let button = |id: &'static str, by: Step| {
        let step = step.clone();
        div()
            .id(ElementId::from(id))
            .rounded(theme::corner())
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(theme::hover()))
            .on_click(move |_, window, cx| step(&by, window, cx))
    };
    let arrow = |symbol| theme::symbol(symbol, px(12.), SystemColor::SecondaryLabel);
    div()
        .flex()
        .items_center()
        .gap_1()
        .py_1()
        .child(
            div()
                .flex_1()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            button("earlier", Step::Back)
                .p(px(5.))
                .child(arrow("chevron.left")),
        )
        .child(
            button("today", Step::Today)
                .px_2()
                .py(px(3.))
                .text_color(theme::accent())
                .child("Today"),
        )
        .child(
            button("later", Step::Onward)
                .p(px(5.))
                .child(arrow("chevron.right")),
        )
}

/// The weeks that the month is in, with what `day` makes of their days.
pub fn grid<T: IntoElement>(month: NaiveDate, mut day: impl FnMut(NaiveDate) -> T) -> Div {
    let line = theme::separator();
    let weeks = month_grid(month.year(), month.month())
        .into_iter()
        .map(|week| {
            div()
                .flex()
                .border_b_1()
                .border_color(line)
                .children(week.map(&mut day))
        });
    let weeks: Vec<_> = weeks.collect();
    let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    div()
        .border_t_1()
        .border_l_1()
        .border_color(line)
        .child(
            div()
                .flex()
                .border_b_1()
                .border_r_1()
                .border_color(line)
                .text_size(px(11.))
                .text_color(theme::secondary())
                .children(
                    names.map(|day| div().flex_1().py_1().flex().justify_center().child(day)),
                ),
        )
        .children(weeks)
}

fn group(day: NaiveDate) -> SharedString {
    format!("day-{day}").into()
}

/// A day, with a button that adds to it. Rows can be dropped there.
pub fn day(day: NaiveDate, month: NaiveDate, plus: Option<AnyElement>) -> Stateful<Div> {
    let today = day == Stamp::today().date;
    div()
        .id(SharedString::from(format!("cell-{day}")))
        .group(group(day))
        .flex_1()
        .min_w_0()
        .min_h(px(98.))
        .p(px(4.))
        .flex()
        .flex_col()
        .gap(px(3.))
        .border_r_1()
        .border_color(theme::separator())
        .when(day.month() != month.month(), |cell| {
            cell.text_color(theme::tertiary())
        })
        .child(
            div()
                .flex()
                .justify_between()
                .child(div().children(plus))
                .child(
                    div()
                        .min_w(px(20.))
                        .px(px(5.))
                        .rounded_full()
                        .text_size(px(12.))
                        .when(today, |number| {
                            number
                                .bg(if MAC { theme::alarm() } else { theme::accent() })
                                .text_color(theme::on_accent())
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .child(day.day().to_string()),
                ),
        )
        .drag_over::<DraggedRow>(|style, _, _, _| style.bg(theme::accent().opacity(0.1)))
}

/// Whether a click on a day is the second of two, which adds to it as in Apple's Calendar.
pub fn adds(event: &gpui::ClickEvent) -> bool {
    event.click_count() == 2
}

/// Seen while the pointer is over the day.
pub fn plus(day: NaiveDate) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("plus-{day}")))
        .invisible()
        .group_hover(group(day), |style| style.visible())
        // A larger mark to hit than to see.
        .p(px(4.))
        .m(px(-4.))
        .cursor(CursorStyle::PointingHand)
        .child(theme::symbol("plus", px(11.), SystemColor::SecondaryLabel))
}

/// A row on one of its days.
pub fn entry(day: NaiveDate, row: &Row, range: DateRange, color: Hsla) -> Stateful<Div> {
    let time = range.start.time.filter(|_| range.start.date == day);
    div()
        .id(SharedString::from(format!("entry-{day}-{}", row.id)))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(5.))
        .bg(color.opacity(0.16))
        .hover(|style| style.bg(color.opacity(0.26)))
        .cursor(CursorStyle::PointingHand)
        .text_size(px(12.))
        .truncate()
        .child(match time {
            Some(time) => format!("{} {}", time.format("%H:%M"), title_of(row)),
            None => title_of(row).to_owned(),
        })
        .on_drag(DraggedRow::new(row, None), |dragged, _, _, cx| {
            cx.new(|_| dragged.clone())
        })
}
