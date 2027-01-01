//! A month with what is on its days, for the calendar of a database and for that of all of them.

use chrono::{Datelike, Months, NaiveDate};
use coffee::*;
use quire_core::Color as Ink;
use quire_core::date::{DateRange, month_grid};

use crate::look::{self, Look};

pub struct Entry {
    pub id: String,
    pub title: String,
    pub color: Ink,
    pub range: DateRange,
    pub done: bool,
    /// Whether it can be put on another day.
    pub moves: bool,
}

pub enum Act {
    Show(NaiveDate),
    Open(String),
    New(NaiveDate),
    /// It is held over a day, or over none.
    Over(Option<NaiveDate>),
    Move(String, NaiveDate),
    Menu(String, Rect),
}

pub fn first_of(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

const LINE: f32 = 21.;
const HEAD: f32 = 30.;
/// The bar with the month's name, and the names of the days.
pub const TOP: f32 = 58.;

/// The day that a point in the window is on.
fn under(at: Point, month: NaiveDate, cx: &mut Cx) -> Option<NaiveDate> {
    let days = month_grid(month.year(), month.month());
    days.into_iter().flatten().find(|day| {
        cx.anchor(&format!("day-{day}")).is_some_and(|place| {
            (place.x..place.x + place.w).contains(&at.x) && (place.y..place.y + place.h).contains(&at.y)
        })
    })
}

pub fn draw<V: View>(
    month: NaiveDate,
    entries: &[Entry],
    over: Option<NaiveDate>,
    (width, height): (f32, f32),
    look: Look,
    act: fn(&mut V, Act, &mut Cx),
) -> Node {
    let today = chrono::Local::now().date_naive();
    let step = |sign: &str, says: &str, to: NaiveDate| {
        look::small_button(sign, says, look).on_click(move |this: &mut V, _, cx| act(this, Act::Show(to), cx))
    };
    let back = month.checked_sub_months(Months::new(1)).unwrap_or(month);
    let onward = month.checked_add_months(Months::new(1)).unwrap_or(month);
    let bar = row()
        .h(TOP - 28.)
        .gap(2)
        .items_center()
        .child(text(month.format("%B %Y").to_string()).size(15).weight(600).color(look.label()))
        .child(spacer())
        .child(step("chevron.left", "Previous Month", back))
        .child(
            button(text("Today").size(13).color(look.accent))
                .px(9)
                .h(24)
                .rounded(6)
                .items_center()
                .hover(move |node| node.bg(look.hover()))
                .on_click(move |this: &mut V, _, cx| act(this, Act::Show(first_of(today)), cx)),
        )
        .child(step("chevron.right", "Next Month", onward));
    let weeks = month_grid(month.year(), month.month());
    let wide = (width / 7.).floor();
    let tall = ((height - TOP) / weeks.len().max(1) as f32).floor().max(96.);
    let names = weeks.first().into_iter().flatten().map(|day| {
        let name = text(day.format("%a").to_string()).size(11).color(look.secondary());
        row().w(wide).h(28).items_center().justify_center().child(name)
    });
    let mut grid = col()
        .w(wide * 7.)
        .border_t(1, look.line())
        .border_l(1, look.line())
        .child(row().border_b(1, look.line()).border_r(1, look.line()).children(names));
    for week in &weeks {
        let mut line = row().h(tall);
        for day in week.iter().copied() {
            let own: Vec<&Entry> = entries.iter().filter(|entry| entry.range.covers(day)).collect();
            let fits = ((tall - HEAD) / LINE).floor().max(1.) as usize;
            // The last line says how many more there are, if there are.
            let shown = if own.len() > fits { fits - 1 } else { own.len() };
            let within = (day.year(), day.month()) == (month.year(), month.month());
            let color = match () {
                _ if day == today => Color::WHITE,
                _ if within => look.label(),
                _ => look.tertiary(),
            };
            let number = row()
                .w(22)
                .h(22)
                .rounded_full()
                .items_center()
                .justify_center()
                .when(day == today, |node| node.bg(look.alarm()))
                .child(text(day.day()).size(12).weight(if day == today { 600 } else { 400 }).color(color));
            let mut cell = col()
                .key(format!("day-{day}"))
                .w(wide)
                .h(tall)
                .p(3)
                .clip()
                .border_r(1, look.line())
                .border_b(1, look.line())
                .when(over == Some(day), |node| node.bg(look.selection()))
                .on_click(move |this: &mut V, e, cx| {
                    if e.clicks == 2 {
                        act(this, Act::New(day), cx);
                    }
                })
                .child(row().h(HEAD - 6.).child(spacer()).child(number));
            for entry in own.iter().take(shown) {
                cell = cell.child(draw_entry(entry, day, month, look, act));
            }
            if own.len() > shown {
                let rest: Vec<(String, String)> =
                    own[shown..].iter().map(|entry| (entry.id.clone(), entry.title.clone())).collect();
                cell = cell.child(
                    button(text(format!("{} more", rest.len())).size(11.5).color(look.secondary()))
                        .h(LINE - 2.)
                        .px(5)
                        .rounded(5)
                        .hover(move |node| node.bg(look.hover()))
                        .on_click(move |_: &mut V, _, cx| {
                            let menu = rest.iter().fold(Menu::new(""), |menu, (id, title)| {
                                let id = id.clone();
                                menu.action(title, move |this: &mut V, _, cx| act(this, Act::Open(id.clone()), cx))
                            });
                            cx.context_menu(menu);
                        }),
                );
            }
            line = line.child(cell);
        }
        grid = grid.child(line);
    }
    col().w(wide * 7.).child(bar).child(grid)
}

fn draw_entry<V: View>(entry: &Entry, day: NaiveDate, month: NaiveDate, look: Look, act: fn(&mut V, Act, &mut Cx)) -> Node {
    let time = entry.range.start.time.filter(|_| entry.range.start.date == day);
    let (open, menu, held) = (entry.id.clone(), entry.id.clone(), entry.id.clone());
    row()
        .key(format!("entry-{}-{day}", entry.id))
        .h(LINE - 2.)
        .mb(2)
        .px(6)
        .gap(5)
        .rounded(5)
        .items_center()
        .bg(look.ink(entry.color).alpha(0.16))
        .hover({
            let fill = look.ink(entry.color).alpha(0.26);
            move |node| node.bg(fill)
        })
        .cursor(Cursor::Pointer)
        .child(
            text(&entry.title)
                .size(12)
                .color(if entry.done { look.secondary() } else { look.label() })
                .grow()
                .truncate(),
        )
        .child(time.map(|time| {
            text(time.format("%H:%M").to_string()).size(11).font(Font::TABULAR).color(look.secondary()).shrink(0.)
        }))
        .on_click(move |this: &mut V, _, cx| act(this, Act::Open(open.clone()), cx))
        .on_right_click(move |this: &mut V, e, cx| {
            let at = Rect::new(e.window_pos.x, e.window_pos.y, 1., 1.);
            act(this, Act::Menu(menu.clone(), at), cx);
        })
        .when(entry.moves, |node| {
            node.on_drag(move |this: &mut V, e, cx| {
                let day = under(e.window_pos, month, cx);
                match e.phase {
                    Phase::Began => {}
                    Phase::Changed => act(this, Act::Over(day), cx),
                    _ => {
                        act(this, Act::Over(None), cx);
                        if let Some(day) = day {
                            act(this, Act::Move(held.clone(), day), cx);
                        }
                    }
                }
            })
        })
}
