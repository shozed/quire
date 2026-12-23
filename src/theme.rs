//! Colours and symbols, all from the system, so that light, dark and the accent just work.

use gpui::{FontWeight, Hsla, IntoElement, ParentElement, Pixels, Styled, div, px};
use native_gpui::tokens::{SymbolColor, SystemColor, sf_symbol_colored, system_color};
use quire_core::Color;

pub const BODY: Pixels = px(15.);

pub fn label() -> Hsla {
    system_color(SystemColor::Label)
}

pub fn secondary() -> Hsla {
    system_color(SystemColor::SecondaryLabel)
}

pub fn tertiary() -> Hsla {
    system_color(SystemColor::TertiaryLabel)
}

pub fn separator() -> Hsla {
    system_color(SystemColor::Separator)
}

/// What a page is written on.
pub fn paper() -> Hsla {
    system_color(SystemColor::TextBackground)
}

pub fn accent() -> Hsla {
    system_color(SystemColor::ControlAccent)
}

pub fn selection() -> Hsla {
    system_color(SystemColor::SelectedTextBackground)
}

/// Behind what the pointer is over.
pub fn hover() -> Hsla {
    label().opacity(0.06)
}

/// Behind code, callouts and other blocks set apart from the text.
pub fn inset() -> Hsla {
    label().opacity(0.05)
}

fn system(color: Color) -> SystemColor {
    match color {
        Color::Gray => SystemColor::SystemGray,
        Color::Brown => SystemColor::SystemBrown,
        Color::Orange => SystemColor::SystemOrange,
        Color::Yellow => SystemColor::SystemYellow,
        Color::Green => SystemColor::SystemGreen,
        Color::Blue => SystemColor::SystemBlue,
        Color::Purple => SystemColor::SystemPurple,
        Color::Pink => SystemColor::SystemPink,
        Color::Red => SystemColor::SystemRed,
    }
}

pub fn ink(color: Color) -> Hsla {
    system_color(system(color))
}

pub fn wash(color: Color) -> Hsla {
    ink(color).opacity(0.18)
}

/// The same colour for menus, which want it as bytes.
pub fn dot(color: Color) -> (u8, u8, u8) {
    let color = gpui::Rgba::from(ink(color));
    let byte = |part: f32| (part.clamp(0., 1.) * 255.).round() as u8;
    (byte(color.r), byte(color.g), byte(color.b))
}

pub fn symbol(name: &str, size: Pixels, color: SystemColor) -> gpui::AnyElement {
    symbol_weighted(name, size, FontWeight::NORMAL, color)
}

pub fn symbol_weighted(
    name: &str,
    size: Pixels,
    weight: FontWeight,
    color: SystemColor,
) -> gpui::AnyElement {
    let drawn = sf_symbol_colored(name, size, weight, &SymbolColor::Hierarchical(color));
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .children(drawn.map(|symbol| symbol.img()))
        .into_any_element()
}
