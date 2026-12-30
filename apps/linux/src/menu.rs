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

#[path = "../../shared/windows-linux/menu.rs"]
mod paired;
pub use paired::*;

// ---------------------------------------------------------------- rows

impl MenuEntry {
}

impl<T> Menu<T> {
}

impl<T: 'static> Menu<T> {
}

// ---------------------------------------------------------------- opening one

impl ContextMenu {
}

// ---------------------------------------------------------------- one that is open

#[derive(Clone, Default)]
struct Level {
    /// The row that is pointed at, or that the arrows have come to.
    chosen: Option<usize>,
    scroll: ScrollHandle,
}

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
