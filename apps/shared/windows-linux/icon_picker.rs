//! Picks an icon: an emoji, a symbol of the system in a colour, or a picture.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, App, Context, Entity, Focusable, Pixels, Render,
    ScrollStrategy, Subscription, UniformListScrollHandle, Window,
};
use quire_core::emoji;
use quire_core::icon::Symbol;
use quire_core::Color;

use crate::controls::{button, choice, field_look, hinted, text, text_box};
use crate::field::{Field, FieldEvent};
use crate::float::{self, Floating, Side, SurfaceAnchor};
use crate::ink::Icon;
use crate::keys::{Left, Right};
use crate::{symbols, theme};

#[derive(Clone, Debug)]
pub enum IconEvent {
    /// With `done`, there is nothing more to pick. Otherwise it was only given another colour.
    Picked {
        icon: String,
        done: bool,
    },
    /// A picture is to be chosen.
    Picture,
    Removed,
    Closed,
    /// There was a click beside it, which has its own thing to do.
    Left,
}

const ACROSS: usize = 9;
const CELL: f32 = 40.;
/// How many rows there are to see at once. The half says that there are more.
const DOWN: f32 = 7.5;
const MARGIN: Pixels = px(12.);
/// Around the choice at the top, which on Windows has some room of its own.
const KINDS: Pixels = if cfg!(windows) { px(4.) } else { MARGIN };
const WIDTH: Pixels = px(ACROSS as f32 * CELL + 24.);

/// What there is to pick from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kinds {
    All,
    /// All but pictures.
    Signs,
    /// Only symbols, in the colour of whatever they are for.
    Symbols,
}

type Tell = Rc<dyn Fn(&IconEvent, &mut Window, &mut App)>;

/// Closes with it.
pub struct IconPicker(#[allow(dead_code)] Floating);

/// Opens it beside `anchor`. Whoever asked keeps it for as long as it is to be there.
pub fn open(
    anchor: &SurfaceAnchor,
    current: Option<String>,
    of: Kinds,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(&IconEvent, &mut Window, &mut App) + 'static,
) -> Option<IconPicker> {
    let tell: Tell = Rc::new(tell);
    let view = cx.new(|cx| Picker::new(current, of, tell.clone(), window, cx));
    let left = move |window: &mut Window, cx: &mut App| tell(&IconEvent::Left, window, cx);
    let floating = float::open(anchor, Side::Below, view.clone(), window, cx, left);
    let field = view.read(cx).field.focus_handle(cx);
    window.focus(&field, cx);
    Some(IconPicker(floating))
}

/// A way to go from cell to cell with the keys.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Left,
    Right,
    Up,
    Down,
}

/// The cell that a step leads to. Up from the first row, it goes back to the field.
fn step(from: Option<usize>, count: usize, step: Step) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(from) = from else {
        return (step == Step::Down).then_some(0);
    };
    match step {
        Step::Left => Some(from.saturating_sub(1)),
        Step::Right => Some((from + 1).min(last)),
        Step::Up => from.checked_sub(ACROSS),
        // The last row may be shorter than the one above it.
        Step::Down if from / ACROSS < last / ACROSS => Some((from + ACROSS).min(last)),
        Step::Down => Some(from),
    }
}

/// What something found is called.
fn title(found: &str) -> String {
    emoji::title(found).unwrap_or_else(|| found.replace('.', " "))
}

struct Picker {
    field: Entity<Field>,
    /// The icon there is.
    current: Option<String>,
    of: Kinds,
    /// Whether it shows symbols, and not emoji.
    symbols: bool,
    /// The colour that symbols are picked in.
    color: Option<Color>,
    found: Vec<&'static str>,
    chosen: Option<usize>,
    /// Whether the arrows have left the field, and so do not move the caret in it.
    walked: bool,
    scroll: UniformListScrollHandle,
    tell: Tell,
    _field: Subscription,
}

impl Picker {
    fn new(
        current: Option<String>,
        of: Kinds,
        tell: Tell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let own = current.as_deref().and_then(Symbol::parse);
        let (symbols, color) = (
            own.is_some() || of == Kinds::Symbols,
            own.and_then(|own| own.color),
        );
        let field = cx.new(|cx| {
            Field::new("", field_look(), window, cx)
                .placeholder("Search")
                .single()
        });
        let events = cx.subscribe_in(&field, window, Self::field_event);
        let mut picker = Self {
            field,
            current,
            of,
            symbols,
            color,
            found: Vec::new(),
            chosen: None,
            walked: false,
            scroll: UniformListScrollHandle::new(),
            tell,
            _field: events,
        };
        picker.search(cx);
        if let Some(at) = picker
            .found
            .iter()
            .position(|found| picker.is_current(found))
        {
            picker
                .scroll
                .scroll_to_item(at / ACROSS, ScrollStrategy::Center);
        }
        picker
    }

    fn typed(&self, cx: &App) -> String {
        self.field.read(cx).text().trim().to_owned()
    }

    /// What Enter picks before the arrows are used.
    fn first(&self, cx: &App) -> Option<usize> {
        (!self.typed(cx).is_empty() && !self.found.is_empty()).then_some(0)
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let typed = self.typed(cx);
        // An emoji that is pasted is meant to be one.
        if self.of != Kinds::Symbols && self.symbols && emojis::get(&typed).is_some() {
            self.symbols = false;
        }
        self.found = if self.symbols {
            symbols::find(&typed)
        } else {
            emoji::find(&typed)
        };
        self.walked = false;
        self.chosen = self.first(cx);
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    fn turn(&mut self, symbols: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.symbols = symbols;
        self.search(cx);
        window.focus(&self.field.focus_handle(cx), cx);
    }

    fn field_event(
        &mut self,
        _: &Entity<Field>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => self.search(cx),
            FieldEvent::Submitted => match self.chosen {
                Some(chosen) => self.pick(chosen, window, cx),
                None if self.typed(cx).is_empty() => self.tell(IconEvent::Closed, window, cx),
                None => {}
            },
            FieldEvent::Cancelled if self.field.read(cx).text().is_empty() => {
                self.tell(IconEvent::Closed, window, cx);
            }
            FieldEvent::Cancelled => {
                self.field.update(cx, |field, cx| field.set_text("", cx));
                self.search(cx);
            }
            FieldEvent::Left(down) => self.walk(if *down { Step::Down } else { Step::Up }, cx),
            FieldEvent::Tabbed(_) | FieldEvent::Blurred => {}
        }
    }

    fn walk(&mut self, way: Step, cx: &mut Context<Self>) {
        let from = self.chosen.filter(|_| self.walked);
        let to = step(from, self.found.len(), way);
        self.walked = to.is_some();
        self.chosen = to.or_else(|| self.first(cx));
        if let Some(to) = to {
            self.scroll
                .scroll_to_item(to / ACROSS, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// What is found as pages have it.
    fn icon(&self, found: &str) -> String {
        if self.symbols {
            Symbol {
                name: found,
                color: self.color,
            }
            .to_string()
        } else {
            found.to_owned()
        }
    }

    fn is_current(&self, found: &str) -> bool {
        self.current.as_deref() == Some(self.icon(found).as_str())
    }

    fn pick(&self, cell: usize, window: &mut Window, cx: &mut App) {
        if let Some(found) = self.found.get(cell) {
            self.tell(
                IconEvent::Picked {
                    icon: self.icon(found),
                    done: true,
                },
                window,
                cx,
            );
        }
    }

    /// A symbol that is there already takes the colour at once.
    fn tint(&mut self, color: Option<Color>, window: &mut Window, cx: &mut Context<Self>) {
        self.color = color;
        let icon = self.current.as_deref().and_then(Symbol::parse);
        if let Some(icon) = icon.map(|own| Symbol { color, ..own }.to_string()) {
            self.current = Some(icon.clone());
            self.tell(IconEvent::Picked { icon, done: false }, window, cx);
        }
        cx.notify();
    }

    fn tell(&self, event: IconEvent, window: &mut Window, cx: &mut App) {
        let tell = self.tell.clone();
        window.defer(cx, move |window, cx| tell(&event, window, cx));
    }

    fn draw_cell(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(found) = self.found.get(index).copied() else {
            return div().size(px(CELL)).into_any_element();
        };
        let (icon, side) = if self.symbols {
            (Icon::Chosen(found.to_owned(), self.color), px(20.))
        } else {
            (Icon::Emoji(found.to_owned()), px(24.))
        };
        let cell = div()
            .id(index)
            .role(gpui::Role::Button)
            .aria_label(title(found))
            .size(px(CELL - 2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::corner())
            .border_1()
            .border_color(if self.chosen == Some(index) {
                theme::accent()
            } else {
                gpui::transparent_black()
            })
            .when(self.is_current(found), |cell| cell.bg(theme::selection()))
            .hover(|cell| cell.bg(theme::hover()))
            .active(|cell| cell.bg(theme::pressed()))
            .child(icon.draw(side, theme::label()))
            .on_click(cx.listener(move |picker, _, window, cx| picker.pick(index, window, cx)));
        div()
            .size(px(CELL))
            .p(px(1.))
            .child(hinted(("icon-tip", index), title(found), cell))
            .into_any_element()
    }

    fn draw_colors(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = [None].into_iter().chain(Color::ALL.map(Some)).enumerate();
        div()
            .flex()
            .justify_between()
            .px(MARGIN)
            .pb(px(8.))
            .children(colors.map(|(place, color)| {
                let name = color.map_or("Same as Text", Color::label);
                let ink = color.map_or_else(theme::label, theme::ink);
                let on = color == self.color;
                let disc = div()
                    .id(("tint", place))
                    .role(gpui::Role::Button)
                    .aria_label(name)
                    .size(px(28.))
                    .p(px(3.))
                    .rounded_full()
                    .border_2()
                    .border_color(if on {
                        theme::accent()
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(|disc| disc.bg(theme::hover()))
                    .child(div().size_full().rounded_full().bg(ink))
                    .on_click(
                        cx.listener(move |picker, _, window, cx| picker.tint(color, window, cx)),
                    );
                hinted(("tint-tip", place), name, disc)
            }))
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let picker = cx.entity();
        let kinds = choice(
            "icon-kinds",
            &["Emoji", "Symbols"],
            self.symbols.into(),
            move |index, window, cx| {
                picker.update(cx, |picker, cx| picker.turn(index == 1, window, cx));
            },
        );
        let none = self.found.is_empty().then(|| {
            let none = if self.symbols {
                "No symbols found"
            } else {
                "No emoji found"
            };
            let none = div().text_color(theme::secondary()).child(none);
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(none)
        });
        let rows = uniform_list(
            "icons",
            self.found.len().div_ceil(ACROSS),
            cx.processor(|picker, range: std::ops::Range<usize>, _, cx| {
                let row = |row: usize| {
                    let cells =
                        (row * ACROSS..(row + 1) * ACROSS).map(|cell| picker.draw_cell(cell, cx));
                    div()
                        .flex()
                        .h(px(CELL))
                        .px(MARGIN)
                        .children(cells.collect::<Vec<_>>())
                };
                range.map(row).collect::<Vec<_>>()
            }),
        );
        let field = text_box(&self.field, true, window, cx);
        let picture = (self.of == Kinds::All).then(|| {
            button("icon-picture", "Choose Picture…").on_click(
                cx.listener(|picker, _, window, cx| picker.tell(IconEvent::Picture, window, cx)),
            )
        });
        let remove = self.current.is_some().then(|| {
            button("icon-remove", "Remove").on_click(
                cx.listener(|picker, _, window, cx| picker.tell(IconEvent::Removed, window, cx)),
            )
        });
        let has_foot = picture.is_some() || remove.is_some();
        div()
            .w(WIDTH)
            .text_size(text())
            .line_height(px(20.))
            .text_color(theme::label())
            // Once the arrows are among the icons, these two go on there and not in the field.
            .capture_action(cx.listener(|picker, _: &Left, _, cx| {
                if picker.walked {
                    cx.stop_propagation();
                    picker.walk(Step::Left, cx);
                }
            }))
            .capture_action(cx.listener(|picker, _: &Right, _, cx| {
                if picker.walked {
                    cx.stop_propagation();
                    picker.walk(Step::Right, cx);
                }
            }))
            .when(self.of != Kinds::Symbols, |all| {
                all.child(div().px(KINDS).pt(KINDS).child(kinds))
            })
            .child(div().p(MARGIN).pt(px(8.)).pb(px(8.)).child(field))
            .when(self.symbols && self.of != Kinds::Symbols, |all| {
                all.child(self.draw_colors(cx))
            })
            .child(
                div()
                    .relative()
                    .h(px(DOWN * CELL))
                    .children(none)
                    .child(rows.track_scroll(&self.scroll).size_full()),
            )
            .when(has_foot, |all| {
                let foot = div().flex().justify_between().p(MARGIN).border_t_1();
                all.child(
                    foot.border_color(theme::separator())
                        .children(picture)
                        .children(remove),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_go_from_cell_to_cell_and_back_to_the_field() {
        assert_eq!(step(None, 25, Step::Down), Some(0));
        assert_eq!(step(None, 25, Step::Up), None);
        assert_eq!(step(None, 0, Step::Down), None);
        assert_eq!(step(Some(3), 25, Step::Down), Some(12));
        assert_eq!(step(Some(12), 25, Step::Up), Some(3));
        assert_eq!(step(Some(3), 25, Step::Up), None);
        assert_eq!(step(Some(0), 25, Step::Left), Some(0));
        assert_eq!(step(Some(9), 25, Step::Right), Some(10));
        assert_eq!(step(Some(24), 25, Step::Right), Some(24));
    }

    #[test]
    fn down_reaches_a_last_row_that_is_shorter() {
        assert_eq!(step(Some(16), 25, Step::Down), Some(24));
        assert_eq!(step(Some(22), 25, Step::Down), Some(22));
    }
}
