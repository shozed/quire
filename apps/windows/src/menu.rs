//! Menus whose rows carry what they do, so that nothing has to count rows. They look as those of WinUI do,
//! and can also have the colours of people in them, which those cannot.

use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::Location;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, DispatchPhase, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, Hsla, InspectorElementId, IntoElement, Keystroke, LayoutId, MouseButton, MouseDownEvent,
    MouseUpEvent, Pixels, Point, SharedString, Window, anchored, canvas, div, point, prelude::*, px,
};
use gpui_winui::common::overlay::{OverlaySurface, PresenterChrome};
use gpui_winui::shadow::elevation_depth;
use gpui_winui::text::{TextSpec, TypeRamp};
use gpui_winui::theme::keys;
use quire_core::Color;

use crate::float::{self, Layer};
use crate::theme;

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

#[derive(Clone, Copy, Default)]
struct Level {
    /// The row that is pointed at, or that the arrows have come to.
    chosen: Option<usize>,
}

pub struct OpenMenu {
    name: usize,
    entries: Rc<Vec<MenuEntry>>,
    at: Point<Pixels>,
    pub act: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    /// The menu itself, and the submenus that are open.
    levels: Vec<Level>,
    rows: Rows,
    /// Whether the arrows are used, and not the pointer.
    by_keys: bool,
}

/// From one row's icon to its title.
const SLOT: Pixels = px(28.);

impl OpenMenu {
    pub fn new(
        name: usize,
        entries: Vec<MenuEntry>,
        at: Point<Pixels>,
        act: Rc<dyn Fn(usize, &mut Window, &mut App)>,
    ) -> Self {
        Self {
            name,
            entries: Rc::new(entries),
            at,
            act,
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
        Key::Stay
    }

    pub fn draw(&mut self, window: &mut Window, cx: &mut gpui::Context<Layer>) -> Vec<AnyElement> {
        let theme = theme::current();
        let room = window.viewport_size().height - px(16.);
        let mut drawn = Vec::new();
        for level in 0..self.levels.len() {
            let at = match level {
                0 => Some(self.at),
                _ => {
                    let owner = self.levels[level - 1].chosen.map(|row| (level - 1, row));
                    let owner = owner.and_then(|owner| self.rows.borrow().get(&owner).copied());
                    // Four over the menu it is of, as WinUI has it, and with its first row beside the owner.
                    let width = self.rows.borrow().get(&(level, 0)).map_or(px(0.), |row| row.size.width + px(10.));
                    owner.map(|owner| {
                        let (right, left) = (owner.right() - px(4.), owner.left() + px(4.) - width);
                        // On the left where there is no room for it on the right.
                        let turned = right + width + px(8.) > window.viewport_size().width && left > px(8.);
                        point(if turned { left } else { right }, owner.top() - px(4.))
                    })
                }
            };
            let Some(at) = at else {
                window.request_animation_frame();
                break;
            };
            let mut chrome = PresenterChrome::menu_flyout(&theme);
            chrome.max_height = Some(room.into());
            chrome.max_width = Some(chrome.max_width.unwrap_or(456.));
            let rows = self.draw_rows(level, window, cx);
            let name = SharedString::from(format!("menu-{}-{level}", self.name));
            let surface = OverlaySurface::new(name.clone(), chrome, elevation_depth(level as u32), &theme);
            let panel = div().relative().occlude().child(surface.children(rows));
            let panel = float::enter(SharedString::from(format!("{name}-in")), panel);
            let panel = anchored().position(at).snap_to_window_with_margin(px(8.)).child(panel);
            drawn.push(panel.into_any_element());
        }
        drawn
    }

    fn draw_rows(&self, level: usize, window: &Window, cx: &mut gpui::Context<Layer>) -> Vec<AnyElement> {
        let theme = theme::current();
        let list = self.list(level);
        let ticks = list.iter().any(|entry| matches!(entry, MenuEntry::Item { checked: true, .. }));
        let icons = list.iter().any(|entry| {
            matches!(entry, MenuEntry::Item { symbol: Some(_), .. } | MenuEntry::Item { dot: Some(_), .. })
        });
        let text = TextSpec::control(&theme);
        let caption = TextSpec::ramp(&theme, TypeRamp::Caption);
        let margin = theme.thickness(keys::MENU_FLYOUT_ITEM_MARGIN);
        let padding = theme.thickness(keys::MENU_FLYOUT_ITEM_THEME_PADDING_NARROW);
        let chosen = self.levels[level].chosen;
        let rows = list.iter().enumerate().map(|(row, entry)| {
            let MenuEntry::Item { title, symbol, dot, checked, enabled, key, submenu } = entry else {
                return div()
                    .flex_none()
                    .h(px(1.))
                    .my(px(1.))
                    .bg(theme::separator())
                    .into_any_element();
            };
            let enabled = *enabled;
            let ink = if enabled { theme::label() } else { theme::key(keys::TEXT_FILL_COLOR_DISABLED) };
            let fainter = if enabled { theme::secondary() } else { ink };
            let is_chosen = chosen == Some(row) && enabled;
            let place = {
                let places = self.rows.clone();
                let keep = move |bounds, _: &mut Window, _: &mut App| {
                    places.borrow_mut().insert((level, row), bounds);
                };
                canvas(keep, |_, _, _, _| {}).absolute().inset_0()
            };
            let has_inner = !submenu.is_empty();
            let index = self.index(level, row);
            let mark = checked.then(|| theme::symbol_in("checkmark", CHECK, ink));
            let icon = match (dot, symbol) {
                (Some(color), _) => Some(div().size(CHECK).rounded_full().bg(*color).into_any_element()),
                (None, Some(name)) => Some(theme::symbol_in(name, ICON, ink)),
                (None, None) => None,
            };
            let icon = div().w(ICON).flex().justify_center().children(icon);
            div()
                .id(("menu-row", row))
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .mx(px(margin.left))
                .my(px(margin.top))
                .pl(px(padding.left))
                .pr(px(padding.right))
                .pt(px(padding.top))
                .pb(px(padding.bottom))
                .rounded(theme::corner())
                .font(text.font())
                .text_size(text.size)
                .line_height(text.line_height(window))
                .text_color(ink)
                .when(is_chosen, |row| row.bg(theme::hover()))
                .when(is_chosen && self.by_keys, |row| row.border_1().border_color(theme::label()))
                .when(!(is_chosen && self.by_keys), |row| row.border_1().border_color(gpui::transparent_black()))
                .child(place)
                .when(ticks, |row| row.child(div().w(SLOT).flex_none().children(mark)))
                .when(icons, |row| row.child(div().w(SLOT).flex_none().child(icon)))
                .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                .children(key.clone().map(|key| {
                    div().flex_none().ml(px(24.)).text_size(caption.size).text_color(fainter).child(key)
                }))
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
        OpenMenu::new(0, menu.entries, Point::default(), Rc::new(|_, _, _| {}))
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
