//! The bar over a selection. To add a link, it makes way for a field on the
//! same surface.
//!
//! It only draws, and what lies over it takes the clicks.

use gpui::{div, point, prelude::*, px, Bounds, FontWeight, Hsla, IntoElement, Pixels, Point};

use crate::float::card;
use crate::theme;

pub const HEIGHT: f32 = 44.;
/// How wide each button is.
pub const BUTTON: f32 = 40.;
/// Between the edge and the buttons.
pub const EDGE: f32 = 4.;

/// How wide it is, with its nine buttons. The field gets as much room.
pub const WIDTH: f32 = 2. * EDGE + 9. * BUTTON;
/// Where a field has room beside its symbol.
pub const FIELD_LEFT: f32 = EDGE + BUTTON - 2.;

const ICON: Pixels = px(16.);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign {
    Symbol(&'static str),
    /// A letter with a line of this colour under it, for the colour of the text.
    Text(Hsla),
    /// A letter on a patch of this colour, for the one behind it.
    Background(Hsla),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub sign: Sign,
    /// Whether the selection has this style already.
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Contents {
    Buttons(Vec<Button>),
    /// The caller puts the field over it, `FIELD_LEFT` from its edge.
    Field {
        /// The symbol in front of the field.
        symbol: &'static str,
    },
}

/// Where to put a bar of this width: in the middle above what is selected, or below it if there
/// is no room. Nowhere if nothing of the selection is to be seen. `page` is what is to be seen of the page.
pub fn place(selected: Bounds<Pixels>, width: f32, page: Bounds<Pixels>) -> Option<Point<Pixels>> {
    /// Between the bar and the selection.
    const GAP: Pixels = px(8.);
    /// What is left free above and below it.
    const TOP: Pixels = px(8.);
    const BOTTOM: Pixels = px(12.);
    const SIDE: Pixels = px(12.);
    let (highest, lowest) = (page.top() + TOP, page.bottom() - BOTTOM - px(HEIGHT));
    if selected.bottom() <= highest || selected.top() >= page.bottom() {
        return None;
    }
    let above = selected.top() - GAP - px(HEIGHT);
    let below = selected.bottom() + GAP;
    let top = if above >= highest {
        above
    } else if below <= lowest {
        below
    } else {
        highest
    };
    let left = selected.center().x - px(width / 2.);
    let left = left
        .min(page.right() - SIDE - px(width))
        .max(page.left() + SIDE);
    Some(point(left.round(), top.round()))
}

fn draw_sign(sign: Sign, color: Hsla) -> impl IntoElement {
    let letter = |size: f32, color: Hsla| {
        div()
            .text_size(px(size))
            .line_height(px(size + 2.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color)
            .child("A")
    };
    match sign {
        Sign::Symbol(symbol) => theme::symbol_in(symbol, ICON, color),
        Sign::Text(paint) => div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(1.))
            .child(letter(14., color))
            .child(div().w(px(16.)).h(px(3.)).rounded(px(1.5)).bg(paint))
            .into_any_element(),
        Sign::Background(paint) => {
            let ink = if is_bright(paint) {
                gpui::black().opacity(0.85)
            } else {
                gpui::white()
            };
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded(theme::corner())
                .bg(paint)
                .child(letter(12., ink))
                .into_any_element()
        }
    }
}

/// Whether a letter on it has to be dark.
fn is_bright(paint: Hsla) -> bool {
    let color = gpui::Rgba::from(paint);
    0.299 * color.r + 0.587 * color.g + 0.114 * color.b > 0.6
}

/// As large as what it is in, which is to be of `WIDTH` and `HEIGHT`.
pub fn style_bar(contents: Contents) -> impl IntoElement {
    let slot = || {
        div()
            .flex()
            .items_center()
            .justify_center()
            .w(px(BUTTON))
            .h_full()
            .p(px(2.))
    };
    let face = |index: usize| {
        div()
            .id(("style", index))
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(theme::corner())
    };
    // One less than the edge, as the line around it takes room as well.
    let bar = card()
        .size_full()
        .flex()
        .items_center()
        .px(px(EDGE - 1.))
        .py(px(3.));
    match contents {
        Contents::Buttons(buttons) => {
            bar.children(buttons.into_iter().enumerate().map(|(index, button)| {
                let ink = if button.on {
                    theme::system_color(theme::SystemColor::OnAccent)
                } else {
                    theme::label()
                };
                let face = face(index).child(draw_sign(button.sign, ink));
                slot().child(match button.on {
                    true => face.bg(theme::accent()),
                    false => face.hover(|face| face.bg(theme::hover())),
                })
            }))
        }
        Contents::Field { symbol } => {
            bar.child(slot().child(theme::symbol_in(symbol, ICON, theme::secondary())))
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    fn placed(left: f32, top: f32, wide: f32, high: f32) -> Option<(f32, f32)> {
        let selected = Bounds::new(point(px(left), px(top)), size(px(wide), px(high)));
        let page = Bounds::new(point(px(200.), px(0.)), size(px(700.), px(600.)));
        place(selected, 300., page).map(|at| (at.x.into(), at.y.into()))
    }

    #[test]
    fn the_letter_can_be_read_on_any_patch() {
        assert!(is_bright(gpui::rgb(0xffcc00).into()));
        assert!(!is_bright(gpui::rgb(0x007aff).into()));
        assert!(!is_bright(gpui::rgb(0x282828).into()));
    }

    #[test]
    fn it_is_in_the_middle_above_the_selection() {
        assert_eq!(placed(400., 300., 100., 20.), Some((300., 248.)));
    }

    #[test]
    fn it_stays_within_the_page() {
        assert_eq!(placed(220., 300., 40., 20.), Some((212., 248.)));
        assert_eq!(placed(850., 300., 40., 20.), Some((588., 248.)));
    }

    #[test]
    fn it_goes_below_where_there_is_no_room_above() {
        assert_eq!(placed(400., 40., 100., 20.), Some((300., 68.)));
    }

    #[test]
    fn it_stays_at_the_top_of_a_selection_that_fills_the_window() {
        assert_eq!(placed(400., -50., 100., 900.), Some((300., 8.)));
    }

    #[test]
    fn it_goes_with_a_selection_that_is_scrolled_away() {
        assert_eq!(placed(400., -40., 100., 20.), None);
        assert_eq!(placed(400., 700., 100., 20.), None);
    }
}
