//! Native menus whose rows carry what they do, so that nothing has to count rows.

use std::cell::RefCell;
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior,
    InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};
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

    /// All rows of another menu below these.
    pub fn then(mut self, other: Menu<T>) -> Self {
        self.entries.extend(other.entries);
        self.picks.extend(other.picks);
        self
    }

    pub fn when(self, on: bool, add: impl FnOnce(Self) -> Self) -> Self {
        if on { add(self) } else { self }
    }

    pub fn each<I: IntoIterator>(self, items: I, add: impl Fn(Self, I::Item) -> Self) -> Self {
        items.into_iter().fold(self, add)
    }
}

/// A row of a menu by itself, to be shown in some other way.
pub struct Part<T> {
    pub title: String,
    pub symbol: Option<String>,
    /// Whether a line parts it from the row before.
    pub apart: bool,
    pub pick: Option<T>,
    pub inner: Menu<T>,
}

impl<T> Menu<T> {
    /// Its rows, each with the menu that it opens.
    pub fn parts(self) -> Vec<Part<T>> {
        fn count(entry: &MenuEntry) -> usize {
            match entry {
                MenuEntry::Item { submenu, .. } => 1 + submenu.iter().map(count).sum::<usize>(),
                _ => 1,
            }
        }
        let mut picks = self.picks.into_iter();
        let mut parts: Vec<Part<T>> = Vec::new();
        let mut apart = false;
        for entry in self.entries {
            let within = count(&entry) - 1;
            let pick = picks.next().flatten();
            let MenuEntry::Item { title, symbol, submenu, .. } = entry else {
                apart = !parts.is_empty();
                continue;
            };
            let inner = Menu { entries: submenu, picks: picks.by_ref().take(within).collect() };
            parts.push(Part { title, symbol, apart, pick, inner });
            apart = false;
        }
        parts
    }
}

/// Every colour, and none.
pub fn colors<T>(current: Option<Color>, pick: impl Fn(Option<Color>) -> T) -> Menu<T> {
    let none = MenuEntry::item("Default").checked(current.is_none());
    Menu::new()
        .entry(none, pick(None))
        .each(Color::ALL, |menu, color| {
            let entry = MenuEntry::item(color.label())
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
    plain_menu_on(id, child, move |cx| build(cx).entries).on_select(move |index, window, cx| {
        if let Some(Some(pick)) = again(cx).picks.get(*index) {
            act(pick, window, cx);
        }
    })
}

/// The same for rows that are told apart by where they are.
///
/// NativeGPUI's own opens for any click within its bounds, also for one on what lies over it.
pub fn plain_menu_on(
    id: impl Into<ElementId>,
    child: impl IntoElement,
    entries: impl Fn(&App) -> Vec<MenuEntry> + 'static,
) -> NativeContextMenu {
    let place = Rc::new(RefCell::new(None::<Hitbox>));
    let child = Placed {
        child: child.into_any_element(),
        place: place.clone(),
    };
    native_context_menu(id, child).entries_at(move |_, window, cx| {
        let at = window.mouse_position();
        let reached = place.borrow().as_ref().is_some_and(|place| place.is_hovered_at(at, window));
        // Without entries it does not open.
        if reached { entries(cx) } else { Vec::new() }
    })
}

/// Lays out and draws `child` as it is, and keeps where that is among all that takes clicks.
struct Placed {
    child: AnyElement,
    place: Rc<RefCell<Option<Hitbox>>>,
}

impl Element for Placed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let place = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.place.replace(Some(place));
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

impl IntoElement for Placed {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
