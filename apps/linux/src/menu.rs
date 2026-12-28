//! Menus whose rows carry what they do, so that nothing has to count rows. They look as those of the
//! desktop do, and can also have the colours of people in them, which those cannot.

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, Keystroke, LayoutId, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, ScrollHandle, SharedString, Window, anchored, canvas, div, point, prelude::*, px,
};
use quire_core::Color;

use crate::controls::text;
use crate::float::{self, Layer};
use crate::theme::{self, MenuLook};

// ---------------------------------------------------------------- rows

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item {
        title: String,
        symbol: Option<String>,
        dot: Option<Hsla>,
        checked: bool,
        enabled: bool,
        /// The keys that do the same, as they are to be read.
        key: Option<String>,
        submenu: Vec<MenuEntry>,
    },
    Separator,
}

impl MenuEntry {
    pub fn item(title: impl Into<String>) -> Self {
        Self::Item {
            title: title.into(),
            symbol: None,
            dot: None,
            checked: false,
            enabled: true,
            key: None,
            submenu: Vec::new(),
        }
    }

    pub fn separator() -> Self {
        Self::Separator
    }

    pub fn symbol(mut self, name: impl Into<String>) -> Self {
        if let Self::Item { symbol, .. } = &mut self {
            *symbol = Some(name.into()).filter(|name| !name.is_empty());
        }
        self
    }

    pub fn dot(mut self, color: Hsla) -> Self {
        if let Self::Item { dot, .. } = &mut self {
            *dot = Some(color);
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        if let Self::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        if let Self::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }

    pub fn disabled(self) -> Self {
        self.enabled(false)
    }

    pub fn key(mut self, keys: impl Into<String>) -> Self {
        if let Self::Item { key, .. } = &mut self {
            *key = Some(keys.into()).filter(|key| !key.is_empty());
        }
        self
    }

    pub fn submenu(mut self, entries: Vec<MenuEntry>) -> Self {
        if let Self::Item { submenu, .. } = &mut self {
            *submenu = entries;
        }
        self
    }

    /// Its title, if it is what is chosen.
    pub fn checked_title(&self) -> Option<&str> {
        match self {
            Self::Item { title, checked: true, .. } => Some(title),
            _ => None,
        }
    }

    fn inner(&self) -> &[MenuEntry] {
        match self {
            Self::Item { submenu, .. } => submenu,
            Self::Separator => &[],
        }
    }

    fn can_be_chosen(&self) -> bool {
        matches!(self, Self::Item { enabled: true, .. })
    }

    /// How many rows it is with those in it.
    fn count(&self) -> usize {
        1 + self.inner().iter().map(Self::count).sum::<usize>()
    }
}

pub struct Menu<T> {
    pub entries: Vec<MenuEntry>,
    /// What each row picks, counted depth first with separators and submenus.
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
        self.entry(MenuEntry::item(title).symbol(symbol), pick)
    }

    /// A row that only says something.
    pub fn note(mut self, title: impl Into<String>) -> Self {
        self.entries.push(MenuEntry::item(title).disabled());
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
        self.entries.push(MenuEntry::item(title).symbol(symbol).submenu(inner.entries));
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

impl<T: 'static> Menu<T> {
    /// Opens it with its corner at `at`.
    pub fn open(
        self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
        act: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) {
        let picks = self.picks;
        float::open_menu(self.entries, at, window, cx, move |index, window, cx| {
            if let Some(Some(pick)) = picks.get(index) {
                act(pick, window, cx);
            }
        });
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
                .dot(theme::ink(color))
                .checked(current == Some(color));
            menu.entry(entry, pick(Some(color)))
        })
}

/// Where a menu goes that belongs to a button.
pub fn below(button: Bounds<Pixels>) -> Point<Pixels> {
    point(button.left(), button.bottom() + px(4.))
}

// ---------------------------------------------------------------- opening one

/// Puts a menu on `child`, for a right click; `.opens_on_click()` makes that any click.
pub fn menu_on<T: 'static>(
    id: impl Into<ElementId>,
    child: impl IntoElement,
    build: impl Fn(&App) -> Menu<T> + 'static,
    act: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> ContextMenu {
    let build = Rc::new(build);
    let again = build.clone();
    plain_menu_on(id, child, move |cx| build(cx).entries).on_select(move |index, window, cx| {
        if let Some(Some(pick)) = again(cx).picks.get(*index) {
            act(pick, window, cx);
        }
    })
}

/// The same for rows that are told apart by where they are.
pub fn plain_menu_on(
    _: impl Into<ElementId>,
    child: impl IntoElement,
    entries: impl Fn(&App) -> Vec<MenuEntry> + 'static,
) -> ContextMenu {
    ContextMenu {
        child: child.into_any_element(),
        entries: Rc::new(entries),
        act: Rc::new(|_, _, _| {}),
        any_click: false,
    }
}

type Entries = Rc<dyn Fn(&App) -> Vec<MenuEntry>>;
type Select = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// Lays out and draws `child` as it is, and opens a menu for clicks on it.
pub struct ContextMenu {
    child: AnyElement,
    entries: Entries,
    act: Select,
    any_click: bool,
}

impl ContextMenu {
    pub fn opens_on_click(mut self) -> Self {
        self.any_click = true;
        self
    }

    pub fn on_select(mut self, act: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.act = Rc::new(act);
        self
    }
}

impl Element for ContextMenu {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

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
    ) -> Hitbox {
        let place = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        place
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        place: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let open = {
            let (entries, act) = (self.entries.clone(), self.act.clone());
            move |at: Point<Pixels>, window: &mut Window, cx: &mut App| {
                let entries = entries(cx);
                if entries.is_empty() {
                    return false;
                }
                let act = act.clone();
                float::open_menu(entries, at, window, cx, move |index, window, cx| act(&index, window, cx));
                true
            }
        };
        // What was heard of last is asked first, so a menu on something within has to come after this.
        let (within, opens) = (place.clone(), open.clone());
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            let here = phase == DispatchPhase::Bubble && event.button == MouseButton::Right;
            if here && within.is_hovered(window) && opens(event.position, window, cx) {
                cx.stop_propagation();
            }
        });
        if self.any_click {
            let within = place.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                let here = phase == DispatchPhase::Bubble && event.button == MouseButton::Left;
                if here && within.is_hovered(window) && open(below(within.bounds), window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            });
        }
        self.child.paint(window, cx);
    }
}

// ---------------------------------------------------------------- one that is open

pub enum Key {
    Stay,
    Close,
    Pick(usize),
}

#[derive(Clone, Default)]
struct Level {
    /// The row that is pointed at, or that the arrows have come to.
    chosen: Option<usize>,
    scroll: ScrollHandle,
}

/// Where each row is, by its level and its place there.
type Rows = Rc<RefCell<HashMap<(usize, usize), Bounds<Pixels>>>>;

pub struct OpenMenu {
    name: usize,
    entries: Rc<Vec<MenuEntry>>,
    at: Point<Pixels>,
    pub act: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    /// Whether one of its rows is chosen for good, as in what a drop-down opens.
    choice: bool,
    /// The menu itself, and the submenus that are open.
    levels: Vec<Level>,
    rows: Rows,
    /// Whether the arrows are used, and not the pointer.
    by_keys: bool,
}

const CHECK: Pixels = px(12.);
const ICON: Pixels = px(16.);
/// From one row's icon to its title.
const SLOT: Pixels = px(26.);
const LEAST: Pixels = px(120.);
const MOST: Pixels = px(456.);

impl OpenMenu {
    pub fn new(
        name: usize,
        entries: Vec<MenuEntry>,
        at: Point<Pixels>,
        choice: bool,
        act: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    ) -> Self {
        Self {
            name,
            entries: Rc::new(entries),
            at,
            act,
            choice,
            levels: vec![Level::default()],
            rows: Rc::default(),
            by_keys: false,
        }
    }

    /// The rows of a level.
    fn list(&self, level: usize) -> &[MenuEntry] {
        self.levels[..level].iter().fold(&self.entries[..], |list, level| {
            level.chosen.and_then(|chosen| list.get(chosen)).map_or(&[], MenuEntry::inner)
        })
    }

    /// The place of a row among all of them.
    fn index(&self, level: usize, row: usize) -> usize {
        let before = |list: &[MenuEntry], row: usize| list[..row].iter().map(MenuEntry::count).sum::<usize>();
        let outer = (0..level).map(|level| {
            before(self.list(level), self.levels[level].chosen.unwrap_or_default()) + 1
        });
        outer.sum::<usize>() + before(self.list(level), row)
    }

    fn open_inner(&mut self, level: usize, row: usize) {
        self.levels.truncate(level + 1);
        self.levels[level].chosen = Some(row);
        self.levels.push(Level::default());
    }

    pub fn key(&mut self, key: &Keystroke) -> Key {
        self.by_keys = true;
        let level = self.levels.len() - 1;
        let list = self.list(level);
        let chosen = self.levels[level].chosen;
        let has_inner = |row: usize| list.get(row).is_some_and(|entry| !entry.inner().is_empty());
        match key.key.as_str() {
            "up" => self.levels[level].chosen = step(list, chosen, false),
            "down" | "tab" => self.levels[level].chosen = step(list, chosen, true),
            "home" => self.levels[level].chosen = step(list, None, true),
            "end" => self.levels[level].chosen = step(list, None, false),
            "enter" | "space" | "right" => match chosen {
                Some(row) if has_inner(row) => {
                    self.open_inner(level, row);
                    self.levels[level + 1].chosen = step(self.list(level + 1), None, true);
                }
                Some(row) if key.key != "right" => return Key::Pick(self.index(level, row)),
                _ => {}
            },
            "left" | "escape" if level > 0 => {
                self.levels.pop();
            }
            "escape" | "alt" => return Key::Close,
            letter if letter.chars().count() == 1 => {
                // The next row that begins with it.
                let begins = |row: &usize| match &list[*row] {
                    MenuEntry::Item { title, enabled, .. } => {
                        *enabled && title.to_lowercase().starts_with(letter)
                    }
                    MenuEntry::Separator => false,
                };
                let after = chosen.map_or(0, |chosen| chosen + 1);
                let next = (after..list.len()).chain(0..after.min(list.len())).find(begins);
                self.levels[level].chosen = next.or(chosen);
            }
            _ => {}
        }
        if let Some(Level { chosen: Some(row), scroll }) = self.levels.last() {
            scroll.scroll_to_item(*row);
        }
        Key::Stay
    }

    /// The pointer has come to a row, which opens what is in it.
    fn point(&mut self, level: usize, row: usize) {
        self.by_keys = false;
        if self.levels.get(level).is_none_or(|now| now.chosen == Some(row)) {
            return;
        }
        self.levels.truncate(level + 1);
        self.levels[level].chosen = Some(row);
        if let Some(MenuEntry::Item { enabled: true, submenu, .. }) = self.list(level).get(row)
            && !submenu.is_empty()
        {
            self.levels.push(Level::default());
        }
    }

    pub fn draw(&mut self, window: &mut Window, cx: &mut gpui::Context<Layer>) -> Vec<AnyElement> {
        let look = theme::look().menu.clone();
        let room = window.viewport_size().height - px(16.);
        let mut drawn = Vec::new();
        for level in 0..self.levels.len() {
            let at = match level {
                0 => Some(self.at),
                _ => {
                    let owner = self.levels[level - 1].chosen.map(|row| (level - 1, row));
                    let owner = owner.and_then(|owner| self.rows.borrow().get(&owner).copied());
                    // With its first row beside the owner.
                    let around = look.padding + if theme::adwaita() { px(0.) } else { px(1.) };
                    let width = self.rows.borrow().get(&(level, 0)).map_or(px(0.), |row| row.size.width + around * 2.);
                    owner.map(|owner| {
                        let (right, left) = (owner.right() + around, owner.left() - around - width);
                        // On the left where there is no room for it on the right.
                        let turned = right + width + px(8.) > window.viewport_size().width && left > px(8.);
                        point(if turned { left } else { right }, owner.top() - around)
                    })
                }
            };
            let Some(at) = at else {
                window.request_animation_frame();
                break;
            };
            let rows = self.draw_rows(level, &look, cx);
            let name = SharedString::from(format!("menu-{}-{level}", self.name));
            let panel = float::card()
                .child(
                    div()
                        .id(name.clone())
                        .flex()
                        .flex_col()
                        .min_w(LEAST)
                        .max_w(MOST)
                        .max_h(room)
                        .p(look.padding)
                        .overflow_y_scroll()
                        .track_scroll(&self.levels[level].scroll)
                        .children(rows),
                );
            let panel = float::enter(SharedString::from(format!("{name}-in")), panel);
            let panel = anchored().position(at).snap_to_window_with_margin(px(8.)).child(panel);
            drawn.push(panel.into_any_element());
        }
        drawn
    }

    fn draw_rows(&self, level: usize, look: &MenuLook, cx: &mut gpui::Context<Layer>) -> Vec<AnyElement> {
        let list = self.list(level);
        // Menus of GNOME have no icons, and its drop-downs have the tick behind what is chosen.
        let plain = theme::adwaita();
        let behind = plain && self.choice;
        let ticks = !behind && list.iter().any(|entry| matches!(entry, MenuEntry::Item { checked: true, .. }));
        let icons = list.iter().any(|entry| match entry {
            MenuEntry::Item { dot: Some(_), .. } => true,
            MenuEntry::Item { symbol, .. } => symbol.is_some() && !plain,
            MenuEntry::Separator => false,
        });
        let chosen = self.levels[level].chosen;
        let rows = list.iter().enumerate().map(|(row, entry)| {
            let MenuEntry::Item { title, symbol, dot, checked, enabled, key, submenu } = entry else {
                return div()
                    .flex_none()
                    .h(px(1.))
                    .my(px(if plain { 6. } else { 5. }))
                    .bg(theme::separator())
                    .into_any_element();
            };
            let enabled = *enabled;
            let is_chosen = chosen == Some(row) && enabled;
            let (ink, fainter) = match (enabled, is_chosen) {
                (false, _) => (theme::disabled(), theme::disabled()),
                (true, true) => (look.chosen_ink, look.chosen_ink),
                (true, false) => (theme::label(), look.key_ink),
            };
            let place = {
                let places = self.rows.clone();
                let keep = move |bounds, _: &mut Window, _: &mut App| {
                    places.borrow_mut().insert((level, row), bounds);
                };
                canvas(keep, |_, _, _, _| {}).absolute().inset_0()
            };
            let has_inner = !submenu.is_empty();
            let index = self.index(level, row);
            let tick = if plain { ICON } else { CHECK };
            let mark = checked.then(|| theme::symbol_in("checkmark", tick, ink));
            let (mark, end) = if behind { (None, mark) } else { (mark, None) };
            let icon = match (dot, symbol) {
                (Some(color), _) => Some(div().size(CHECK).rounded_full().bg(*color).into_any_element()),
                (None, Some(name)) if !plain => Some(theme::symbol_in(name, ICON, ink)),
                _ => None,
            };
            let icon = div().w(ICON).flex().justify_center().children(icon);
            div()
                .id(("menu-row", row))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .h(look.row_height)
                .px(look.row_x)
                .rounded(look.row_corner)
                .text_size(text())
                .line_height(px(20.))
                .text_color(ink)
                .when(is_chosen, |row| row.bg(look.chosen))
                .child(place)
                .when(ticks, |row| row.child(div().w(SLOT).flex_none().children(mark)))
                .when(icons, |row| row.child(div().w(SLOT).flex_none().child(icon)))
                .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                .children(key.clone().map(|key| {
                    div().flex_none().ml(px(24.)).when(!plain, |key| key.text_size(px(12.5))).text_color(fainter).child(key)
                }))
                .children(end.map(|mark| div().flex_none().ml(px(12.)).child(mark)))
                .when(has_inner, |row| {
                    let chevron = theme::symbol_in("chevron.right", CHECK, fainter);
                    row.child(div().flex_none().ml(px(24.)).child(chevron))
                })
                .on_mouse_move(cx.listener(move |layer, _, _, cx| {
                    if let Some(menu) = layer.menu()
                        && (menu.levels.get(level).is_some_and(|now| now.chosen != Some(row)) || menu.by_keys)
                    {
                        menu.point(level, row);
                        cx.notify();
                    }
                }))
                .when(enabled && !has_inner, |row| {
                    let layer = cx.entity();
                    row.on_click(move |_: &ClickEvent, window, cx| float::pick(&layer, index, window, cx))
                })
                .into_any_element()
        });
        rows.collect()
    }
}

/// The row that an arrow leads to, round at both ends and past what cannot be picked.
fn step(list: &[MenuEntry], from: Option<usize>, down: bool) -> Option<usize> {
    let count = list.len();
    let start = match (from, down) {
        (Some(from), true) => from + 1,
        (Some(from), false) => from + count - 1,
        (None, true) => 0,
        (None, false) => count.wrapping_sub(1),
    };
    let way = |by: usize| if down { (start + by) % count } else { (start + count - by) % count };
    (0..count).map(way).find(|row| list[*row].can_be_chosen())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> OpenMenu {
        let menu = Menu::new()
            .item("Open", "", 0)
            .separator()
            .submenu("Colour", "", Menu::new().item("Red", "", 1).item("Blue", "", 2))
            .note("Nothing")
            .item("Delete", "", 3);
        assert_eq!(menu.picks, [Some(0), None, None, Some(1), Some(2), None, Some(3)]);
        OpenMenu::new(0, menu.entries, Point::default(), false, Rc::new(|_, _, _| {}))
    }

    fn press(menu: &mut OpenMenu, keys: &'static str) -> Option<usize> {
        keys.split(' ').fold(None, |_, key| match menu.key(&Keystroke::parse(key).unwrap()) {
            Key::Pick(index) => Some(index),
            _ => None,
        })
    }

    #[test]
    fn arrows_pass_over_what_cannot_be_picked() {
        assert_eq!(press(&mut sample(), "down enter"), Some(0));
        assert_eq!(press(&mut sample(), "up enter"), Some(6));
        assert_eq!(press(&mut sample(), "down down down enter"), Some(6));
        assert_eq!(press(&mut sample(), "up down enter"), Some(0));
    }

    #[test]
    fn submenus_are_counted_with_the_rest() {
        assert_eq!(press(&mut sample(), "down down right enter"), Some(3));
        assert_eq!(press(&mut sample(), "down down right down enter"), Some(4));
        assert_eq!(press(&mut sample(), "down down right left down enter"), Some(6));
        assert_eq!(press(&mut sample(), "d enter"), Some(6));
    }
}
