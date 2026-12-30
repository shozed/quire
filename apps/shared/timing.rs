//! What a row does with its date beyond having one: to come round again, and to be told of.

use std::io;

use gpui::{div, prelude::*, px, AnyElement};
use quire_core::database::{PropertyKind, Row, Value};
use quire_core::date::{Remind, Repeat};
use quire_core::store::Workspace;

use crate::menu::{Menu, MenuEntry};
use crate::theme::{self, SystemColor};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Timing {
    Repeat(Option<Repeat>),
    Remind(Option<Remind>),
}

impl Timing {
    pub fn set(self, workspace: &mut Workspace, row: &str) -> io::Result<()> {
        match self {
            Self::Repeat(repeat) => workspace.set_repeat(row, repeat),
            Self::Remind(remind) => workspace.set_remind(row, remind),
        }
    }
}

/// Whether a row has a date that it is due by, and whether it can be done.
pub fn fits(workspace: &Workspace, row: &str) -> (bool, bool) {
    let Some((_, data)) = workspace.database_of(row) else {
        return (false, false);
    };
    let dated = data
        .day_property()
        .is_some_and(|day| day.kind == PropertyKind::Date);
    (dated, dated && data.done_property().is_some())
}

/// Whether the day a row is due by has a time.
fn is_timed(workspace: &Workspace, row: &str) -> bool {
    let day = workspace
        .database_of(row)
        .and_then(|(_, data)| data.day_property());
    let value = day
        .zip(workspace.node(row))
        .and_then(|(day, node)| node.row.values.get(&day.id));
    value
        .and_then(Value::date)
        .is_some_and(|date| date.start.time.is_some())
}

pub fn repeat_menu<T>(now: Option<Repeat>, pick: impl Fn(Timing) -> T) -> Menu<T> {
    let none = MenuEntry::item("Never").checked(now.is_none());
    // One that was written into the file by hand is there as well.
    let own = now.filter(|now| !Repeat::USUAL.contains(now));
    Menu::new()
        .entry(none, pick(Timing::Repeat(None)))
        .separator()
        .each(Repeat::USUAL.into_iter().chain(own), |menu, repeat| {
            let entry = MenuEntry::item(repeat.label()).checked(now == Some(repeat));
            menu.entry(entry, pick(Timing::Repeat(Some(repeat))))
        })
}

/// With `custom`, there is also a day of its own to pick, which is that one until it is.
pub fn remind_menu<T>(
    now: Option<Remind>,
    timed: bool,
    custom: Option<Remind>,
    pick: impl Fn(Timing) -> T,
) -> Menu<T> {
    let none = MenuEntry::item("Never").checked(now.is_none());
    let usual = Remind::usual(timed);
    let own = now.filter(|now| !usual.contains(now));
    let menu = Menu::new()
        .entry(none, pick(Timing::Remind(None)))
        .separator()
        .each(usual.iter().copied().chain(own), |menu, remind| {
            let entry = MenuEntry::item(remind.label(timed)).checked(now == Some(remind));
            menu.entry(entry, pick(Timing::Remind(Some(remind))))
        });
    match custom {
        Some(_) => menu.separator().entry(
            MenuEntry::item("Custom Date…"),
            pick(Timing::Remind(custom)),
        ),
        None => menu,
    }
}

/// Adds both to the menu of a row, as far as they make sense for it.
pub fn submenus<T>(
    menu: Menu<T>,
    workspace: &Workspace,
    id: &str,
    pick: impl Fn(Timing) -> T,
) -> Menu<T> {
    let Some(node) = workspace.node(id) else {
        return menu;
    };
    let (dated, doable) = fits(workspace, id);
    let row = &node.row;
    menu.when(dated, |menu| {
        let timed = is_timed(workspace, id);
        menu.separator()
            .submenu(
                "Remind Me",
                "bell",
                remind_menu(row.remind, timed, None, &pick),
            )
            .when(doable, |menu| {
                menu.submenu("Repeat", "repeat", repeat_menu(row.repeat, &pick))
            })
    })
}

/// Small signs beside a date for what goes with it.
pub fn signs(row: &Row) -> Option<AnyElement> {
    if row.repeat.is_none() && row.remind.is_none() {
        return None;
    }
    let sign = |name| theme::symbol(name, px(10.), SystemColor::SecondaryLabel);
    let signs = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(3.))
        .children(row.remind.map(|_| sign("bell")))
        .children(row.repeat.map(|_| sign("repeat")));
    Some(signs.into_any_element())
}
