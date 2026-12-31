//! Choosing a day, with or without a time and an end, and what goes with it: how often it comes round again,
//! and when to be told of it.

use chrono::{NaiveDate, NaiveTime};
use coffee::*;
use quire_core::database::Value;
use quire_core::date::{DateRange, Remind, Repeat, Stamp};

use crate::cells::At;
use crate::look::Look;

struct Day {
    at: At,
    range: Option<DateRange>,
    id: Option<PopoverId>,
}

pub fn ask(at: At, range: Option<DateRange>, place: Rect, cx: &mut Cx) {
    let day = cx.new(Day { at, range, id: None });
    let id = cx.popover(Popover::new(place, Edge::Bottom).size(290., 280.), day);
    day.update(cx, |day, _| day.id = Some(id));
}

/// The time that a day gets when it is to have one.
const MORNING: u32 = 9;

impl Day {
    fn give(&mut self, range: Option<DateRange>, cx: &mut Cx) {
        self.range = range.map(|range| match range.end {
            // The end is never before the start.
            Some(end) if end < range.start => DateRange { end: Some(range.start), ..range },
            _ => range,
        });
        self.at.set(self.range.map_or(Value::Empty, Value::Date), cx);
    }

    fn change(&mut self, cx: &mut Cx, change: impl FnOnce(&mut DateRange)) {
        let mut range = self.range.unwrap_or(DateRange::on(Stamp::today()));
        change(&mut range);
        self.give(Some(range), cx);
    }

    /// The day and the time of one end.
    fn draw_end(&self, title: &str, stamp: Stamp, end: bool, look: Look) -> Node {
        fn set(range: &mut DateRange, end: bool) -> &mut Stamp {
            if end { range.end.get_or_insert(range.start) } else { &mut range.start }
        }
        let day = native::date_picker(&stamp.date.to_string()).key(format!("day{end}")).w(118).h(24).on_change(
            move |this: &mut Day, e, cx| {
                if let Ok(date) = e.text.parse::<NaiveDate>() {
                    this.change(cx, |range| {
                        if end {
                            set(range, true).date = date;
                        } else {
                            // The whole of it moves, as long as it was.
                            *range = range.moved_to(date);
                        }
                    });
                }
            },
        );
        let time = stamp.time.map(|time| {
            native::field(&time.format("%H:%M").to_string()).key(format!("time{end}")).w(58).h(22).on_change(
                move |this: &mut Day, e, cx| {
                    let typed = e.text.trim().replace(['.', ' '], ":");
                    if let Ok(time) = NaiveTime::parse_from_str(&typed, "%H:%M") {
                        this.change(cx, |range| set(range, end).time = Some(time));
                    }
                },
            )
        });
        line(title, look).child(day).child(time)
    }
}

fn line(title: &str, look: Look) -> Node {
    row().h(30).gap(6).items_center().child(text(title).size(13).color(look.label())).child(spacer())
}

impl View for Day {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        let range = self.range;
        let start = range.map_or(Stamp::today(), |range| range.start);
        let timed = start.time.is_some();
        let switch = |on: bool, key: &str| native::small_switch(on).key(key).w(44).h(20);
        let own = self.at.library.read(cx).workspace.row_in(&self.at.database, &self.at.row);
        let (repeat, remind) = own.map(|row| (row.repeat, row.remind)).unwrap_or_default();
        let mut repeats: Vec<Option<Repeat>> = vec![None];
        repeats.extend(Repeat::USUAL.map(Some));
        if !repeats.contains(&repeat) {
            repeats.push(repeat);
        }
        let mut reminds: Vec<Option<Remind>> = vec![None];
        reminds.extend(Remind::usual(timed).iter().copied().map(Some));
        if !reminds.contains(&remind) {
            reminds.push(remind);
        }
        let names: Vec<String> = repeats.iter().map(|one| one.map_or("Never".into(), Repeat::label)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let at = repeats.iter().position(|one| *one == repeat).unwrap_or(0);
        let again = native::popup(&names, at).key("repeat").w(150).h(24).on_change(move |this: &mut Day, e, cx| {
            let repeat = repeats.get(e.value as usize).copied().flatten();
            let row = this.at.row.clone();
            this.at.library.update(cx, |library, _| {
                library.attempt("change how it repeats", |workspace| workspace.set_repeat(&row, repeat));
            });
        });
        let names: Vec<String> = reminds.iter().map(|one| one.map_or("Never".into(), |one| one.label(timed))).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let at = reminds.iter().position(|one| *one == remind).unwrap_or(0);
        let told = native::popup(&names, at).key("remind").w(150).h(24).on_change(move |this: &mut Day, e, cx| {
            let remind = reminds.get(e.value as usize).copied().flatten();
            let row = this.at.row.clone();
            this.at.library.update(cx, |library, _| {
                library.attempt("change the reminder", |workspace| workspace.set_remind(&row, remind));
            });
        });
        let end = range.and_then(|range| range.end);
        col()
            .w(290)
            .p(14)
            .gap(2)
            .self_start()
            .on_key("escape", |this: &mut Day, _, cx| {
                if let Some(id) = this.id {
                    cx.close_popover(id);
                }
            })
            .child(self.draw_end(if end.is_some() { "From" } else { "Date" }, start, false, look))
            .child(end.map(|end| self.draw_end("To", end, true, look)))
            .child(line("End Date", look).child(switch(end.is_some(), "ends").on_change(|this: &mut Day, e, cx| {
                let on = e.value > 0.;
                this.change(cx, |range| range.end = on.then_some(range.start));
            })))
            .child(line("Time", look).child(switch(timed, "timed").on_change(|this: &mut Day, e, cx| {
                let time = NaiveTime::from_hms_opt(MORNING, 0, 0).filter(|_| e.value > 0.);
                this.change(cx, |range| {
                    range.start.time = time;
                    if let Some(end) = &mut range.end {
                        end.time = time;
                    }
                });
            })))
            .child(line("Repeat", look).child(again))
            .child(line("Remind Me", look).child(told))
            .child(
                row().h(32).items_end().child(spacer()).child(
                    button(text("Clear").size(12.5).color(look.accent)).px(8).py(4).rounded(6).on_click(
                        |this: &mut Day, _, cx| {
                            this.give(None, cx);
                            if let Some(id) = this.id {
                                cx.close_popover(id);
                            }
                        },
                    ),
                ),
            )
    }
}
