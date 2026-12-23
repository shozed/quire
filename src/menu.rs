//! Native menus whose rows carry what they do, so that nothing has to count rows.

use std::rc::Rc;

use gpui::{App, ElementId, IntoElement, Window};
use native_gpui::{MenuEntry, NativeContextMenu, native_context_menu};
use quire_core::Color;

use crate::theme;

pub struct Menu<T> {
    pub entries: Vec<MenuEntry>,
    /// What each row picks, counted depth first with separators and submenus, as AppKit does.
    pub picks: Vec<Option<T>>,
}

impl<T> Default for Menu<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            picks: Vec::new(),
        }
    }
}

impl<T> Menu<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entry(mut self, entry: MenuEntry, pick: T) -> Self {
        self.entries.push(entry);
        self.picks.push(Some(pick));
        self
    }

    pub fn item(self, title: impl Into<String>, symbol: &str, pick: T) -> Self {
        let entry = MenuEntry::item(title.into());
        let entry = if symbol.is_empty() {
            entry
        } else {
            entry.symbol(symbol.to_owned())
        };
        self.entry(entry, pick)
    }

    /// A row that only says something.
    pub fn note(mut self, title: impl Into<String>) -> Self {
        self.entries.push(MenuEntry::item(title.into()).disabled());
        self.picks.push(None);
        self
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::separator());
        self.picks.push(None);
        self
    }

    /// Left out altogether if there is nothing in it.
    pub fn submenu(mut self, title: impl Into<String>, symbol: &str, inner: Menu<T>) -> Self {
        if inner.entries.is_empty() {
            return self;
        }
        let entry = MenuEntry::item(title.into());
        let entry = if symbol.is_empty() {
            entry
        } else {
            entry.symbol(symbol.to_owned())
        };
        self.entries.push(entry.submenu(inner.entries));
        self.picks.push(None);
        self.picks.extend(inner.picks);
        self
    }

    pub fn when(self, on: bool, add: impl FnOnce(Self) -> Self) -> Self {
        if on { add(self) } else { self }
    }

    pub fn each<I: IntoIterator>(self, items: I, add: impl Fn(Self, I::Item) -> Self) -> Self {
        items.into_iter().fold(self, add)
    }
}

pub fn title_case(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// Every colour, and none.
pub fn colors<T>(current: Option<Color>, pick: impl Fn(Option<Color>) -> T) -> Menu<T> {
    let none = MenuEntry::item("Default").checked(current.is_none());
    Menu::new()
        .entry(none, pick(None))
        .each(Color::ALL, |menu, color| {
            let entry = MenuEntry::item(title_case(color.name()))
                .dot(theme::dot(color))
                .checked(current == Some(color));
            menu.entry(entry, pick(Some(color)))
        })
}

/// Puts a menu on `child`, for a right click; `.opens_on_click()` makes that any click.
pub fn menu_on<T: 'static>(
    id: impl Into<ElementId>,
    child: impl IntoElement,
    build: impl Fn(&App) -> Menu<T> + 'static,
    act: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> NativeContextMenu {
    let build = Rc::new(build);
    let again = build.clone();
    native_context_menu(id, child)
        .entries_at(move |_, _, cx| build(cx).entries)
        .on_select(move |index, window, cx| {
            if let Some(Some(pick)) = again(cx).picks.get(*index) {
                act(pick, window, cx);
            }
        })
}
