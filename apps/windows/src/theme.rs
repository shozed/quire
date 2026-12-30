//! Colours and symbols, all from the theme of Windows, so that light, dark and the accent just work.

use std::cell::RefCell;
use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, App, FontWeight, Hsla, Image, ImageFormat, IntoElement, ParentElement, Pixels,
    SharedString, Styled, div, img, px, rgb,
};
use gpui_winui::icons::{Glyph, glyphs};
use gpui_winui::paint::hsla;
use gpui_winui::text::TextSpec;
use gpui_winui::theme::{ResourceKey, Theme, ThemeVariant, keys};
use gpui_winui::{RequestedTheme, set_requested_theme};
use quire_core::Color;
use quire_core::icon::Symbol;

use crate::glyphs as symbols;
use crate::prefs::{self, Fill};

pub const BODY: Pixels = px(15.);

/// What may not be as it was meant.
pub const CAUTION: SystemColor = SystemColor::Caution;

/// The family of the system.
pub fn font() -> SharedString {
    "Segoe UI Variable Text".into()
}

pub fn serif() -> SharedString {
    "Cambria".into()
}

/// The family for code.
pub fn mono() -> SharedString {
    "Cascadia Mono".into()
}

/// The family for emoji, where it has to be said.
pub fn emoji() -> Option<SharedString> {
    None
}

/// Around small things, such as a row that the pointer is over.
pub fn corner() -> Pixels {
    px(4.)
}

/// Around what is set into a page, such as a picture or a block of code.
pub fn block_corner() -> Pixels {
    corner()
}

/// Around what floats over one, and cards.
pub fn overlay_corner() -> Pixels {
    px(8.)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

/// The colours that symbols and texts have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemColor {
    Label,
    SecondaryLabel,
    TertiaryLabel,
    ControlAccent,
    /// On something in the accent colour.
    OnAccent,
    /// What went wrong, is late, or is today.
    Alarm,
    /// What may not be as it was meant.
    Caution,
}

thread_local! {
    /// Much is drawn where there is no `App` to ask for it, such as while text is laid out.
    static THEME: RefCell<Theme> = RefCell::new(Theme::new(ThemeVariant::Light));
}

/// Puts the app in light or in dark, or as the system is.
pub fn dress(appearance: Option<Appearance>, cx: &mut App) {
    let theme = match appearance {
        None => RequestedTheme::Default,
        Some(Appearance::Light) => RequestedTheme::Light,
        Some(Appearance::Dark) => RequestedTheme::Dark,
    };
    set_requested_theme(theme, cx);
    refresh(cx);
}

/// Takes over the theme that holds now. To be called before anything of a window is drawn.
pub fn refresh(cx: &App) {
    let now = gpui_winui::active_theme(cx);
    THEME.with_borrow_mut(|theme| {
        if theme != now {
            *theme = now.clone();
        }
    });
}

pub fn current() -> Theme {
    THEME.with_borrow(Theme::clone)
}

/// One of the colours that WinUI has for its own controls.
pub fn key(key: ResourceKey) -> Hsla {
    THEME.with_borrow(|theme| hsla(theme.color(key)))
}

pub fn is_dark() -> bool {
    label().l > 0.5
}

/// Whether the app is light or dark now, whatever that comes from.
fn appearance() -> Appearance {
    if is_dark() {
        Appearance::Dark
    } else {
        Appearance::Light
    }
}

pub fn system_color(color: SystemColor) -> Hsla {
    key(match color {
        SystemColor::Label => keys::TEXT_FILL_COLOR_PRIMARY,
        SystemColor::SecondaryLabel => keys::TEXT_FILL_COLOR_SECONDARY,
        SystemColor::TertiaryLabel => keys::TEXT_FILL_COLOR_TERTIARY,
        SystemColor::ControlAccent => keys::ACCENT_FILL_COLOR_DEFAULT_BRUSH,
        SystemColor::OnAccent => keys::TEXT_ON_ACCENT_FILL_COLOR_PRIMARY,
        SystemColor::Alarm => keys::SYSTEM_FILL_COLOR_CRITICAL,
        SystemColor::Caution => keys::SYSTEM_FILL_COLOR_CAUTION,
    })
}

/// Text on the accent colour, which is light where the app is dark.
pub fn on_accent() -> Hsla {
    system_color(SystemColor::OnAccent)
}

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
    key(keys::DIVIDER_STROKE_COLOR_DEFAULT)
}

/// What a page is written on.
pub fn paper() -> Hsla {
    key(keys::SOLID_BACKGROUND_FILL_COLOR_TERTIARY)
}

/// Has it on a card of its own, for which it needs a border.
pub fn on_card<E: Styled>(it: E) -> E {
    it.bg(key(keys::CARD_BACKGROUND_FILL_COLOR_DEFAULT))
        .border_color(key(keys::CARD_STROKE_COLOR_DEFAULT))
}

/// Of the row with the menus, and of the tab above it that is shown.
pub fn bar() -> Hsla {
    paper()
}

/// What lies over a page, which is a little lighter than it.
pub fn raised() -> Hsla {
    key(keys::SOLID_BACKGROUND_FILL_COLOR_QUARTERNARY)
}

pub fn accent() -> Hsla {
    system_color(SystemColor::ControlAccent)
}

/// Text and links in the accent colour, which are a little darker or lighter than what is filled with it.
pub fn accent_text() -> Hsla {
    key(keys::ACCENT_TEXT_FILL_COLOR_PRIMARY_BRUSH)
}

/// Behind chosen text. The text keeps its colours, so it must be seen through.
pub fn selection() -> Hsla {
    accent().opacity(0.32)
}

/// Behind what the pointer is over.
pub fn hover() -> Hsla {
    key(keys::SUBTLE_FILL_COLOR_SECONDARY)
}

/// Behind what is pressed, or chosen without being where the keys go.
pub fn pressed() -> Hsla {
    key(keys::SUBTLE_FILL_COLOR_TERTIARY)
}

/// Where something is given another name right in its place, as in File Explorer. A text box of WinUI, but
/// no higher than what is around it.
pub fn name_box() -> gpui::Div {
    let under = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(2.))
        .bg(accent());
    let shape = div()
        .relative()
        .flex()
        .items_center()
        .h(px(24.))
        .px(px(2.))
        .rounded(corner());
    shape
        .overflow_hidden()
        .bg(key(keys::TEXT_CONTROL_BACKGROUND_FOCUSED))
        .border_1()
        .border_color(key(keys::CONTROL_STROKE_COLOR_DEFAULT))
        .text_color(label())
        .child(under)
}

/// Behind code, callouts and other blocks set apart from the text.
pub fn inset() -> Hsla {
    label().opacity(0.05)
}

/// Behind code within a line, if there is to be anything.
pub fn code_fill() -> Option<Hsla> {
    match prefs::get().code_fill {
        Fill::Usual => Some(inset()),
        Fill::Nothing => None,
        Fill::Of(color) => Some(wash(color)),
    }
}

/// What went wrong, is late, or is today. It stays red, whatever people have for red.
pub fn alarm() -> Hsla {
    system_color(SystemColor::Alarm)
}

/// What a colour is unless another was chosen for it in the settings: that of Fluent, which in the dark
/// is lighter.
fn system(color: Color, appearance: Appearance) -> Hsla {
    let (light, dark) = shades(color);
    rgb(match appearance {
        Appearance::Light => light,
        Appearance::Dark => dark,
    })
    .into()
}

/// For what has white text on it. In the dark, the system's own would be too bright for that.
pub fn deep(color: Color) -> Hsla {
    prefs::color(color, appearance()).unwrap_or_else(|| system(color, Appearance::Light))
}

/// Of the system, for where the app is light and for where it is dark.
fn shades(color: Color) -> (u32, u32) {
    match color {
        Color::Gray => (0x69797e, 0xa0aeb2),
        Color::Brown => (0x8e562e, 0xbb8f6f),
        Color::Orange => (0xca5010, 0xf7894a),
        Color::Yellow => (0xb88700, 0xf2c661),
        Color::Green => (0x107c10, 0x5ec75a),
        Color::Blue => (0x0f6cbd, 0x62abf5),
        Color::Purple => (0x8764b8, 0xb4a0ff),
        Color::Pink => (0xbf0077, 0xee5fb7),
        Color::Red => (0xc50f1f, 0xf1707b),
    }
}

pub fn ink(color: Color) -> Hsla {
    ink_in(color, appearance())
}

/// The same as it is in light or in dark, whichever of them there is now.
pub fn ink_in(color: Color, appearance: Appearance) -> Hsla {
    prefs::color(color, appearance).unwrap_or_else(|| system(color, appearance))
}

/// The same for menus.
pub fn dot(color: Color) -> Hsla {
    ink(color)
}

pub fn wash(color: Color) -> Hsla {
    ink(color).opacity(0.18)
}

/// A symbol in one of the colours that people can change.
pub fn symbol_inked(name: &str, size: Pixels, color: Color) -> AnyElement {
    symbol_in(name, size, ink(color))
}

/// A symbol on something in the accent colour.
pub fn symbol_white(name: &str, size: Pixels) -> AnyElement {
    symbol(name, size, SystemColor::OnAccent)
}

pub fn symbol(name: &str, size: Pixels, color: SystemColor) -> AnyElement {
    symbol_in(name, size, system_color(color))
}

/// A symbol as tall as a line of text of `size`. One that there is not leaves its place empty.
pub fn symbol_in(name: &str, size: Pixels, color: Hsla) -> AnyElement {
    glyph_in(symbols::glyph(name), size, color)
}

/// The same for one of WinUI's own.
pub fn glyph_in(glyph: Option<Glyph>, size: Pixels, color: Hsla) -> AnyElement {
    let spec = THEME.with_borrow(|theme| TextSpec::symbol(theme, size.into()));
    let glyph = glyph.map(|glyph| glyph.char().to_string());
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .font(spec.font())
        .text_size(size)
        .line_height(size)
        .text_color(color)
        .children(glyph)
        .into_any_element()
}

/// Text beside a symbol, or in a small box. Segoe UI leaves more room above its letters than below them, so in
/// the middle of its line they look too low.
pub fn level(text: impl IntoElement) -> gpui::Div {
    div().relative().top(px(-1.)).child(text)
}

/// The same for what was chosen for an icon.
pub fn symbol_chosen(name: &str, size: Pixels, color: Hsla) -> AnyElement {
    symbol_in(name, size, color)
}

pub fn symbol_weighted(name: &str, size: Pixels, _: FontWeight, color: SystemColor) -> AnyElement {
    // The icons of Windows have a single weight.
    symbol(name, size, color)
}

/// A ticked box in one of the colours that people can change.
pub fn tick_box_inked(color: Color) -> AnyElement {
    ticked(true, ink(color))
}

/// What a task in a page has before it, and one in a list, which can be in a colour of its own.
pub fn todo_tick(on: bool) -> AnyElement {
    tick_box(on)
}

pub fn task_tick(on: bool, color: Color) -> AnyElement {
    if on {
        tick_box_inked(color)
    } else {
        tick_box(false)
    }
}

/// How large a box to tick is.
const BOX: Pixels = px(18.);

/// A box to tick. A table has too many for each to be a control of its own.
pub fn tick_box(on: bool) -> AnyElement {
    ticked(on, accent())
}

fn ticked(on: bool, fill: Hsla) -> AnyElement {
    let shape = div()
        .size(BOX)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(corner());
    if !on {
        return shape
            .border_1()
            .border_color(key(keys::CONTROL_STRONG_STROKE_COLOR_DEFAULT))
            .bg(key(keys::CONTROL_ALT_FILL_COLOR_SECONDARY))
            .into_any_element();
    }
    let mark = THEME.with_borrow(|theme| TextSpec::symbol(theme, 12.));
    let mark = div()
        .font(mark.font())
        .text_size(BOX * 0.66)
        .line_height(BOX)
        .text_color(on_accent())
        .child(glyphs::CHECK_MARK.char().to_string());
    shape.bg(fill).child(mark).into_any_element()
}

/// A symbol that was chosen for an icon, in a square of `size`.
pub fn icon(symbol: Symbol, size: Pixels) -> AnyElement {
    let color = symbol.color.map_or_else(label, ink);
    let name = if symbols::glyph(symbol.name).is_some() {
        symbol.name
    } else {
        "questionmark.square.dashed"
    };
    // About as large as an emoji there.
    div()
        .size(size)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .child(symbol_in(name, size * 0.82, color))
        .into_any_element()
}

/// The app's own icon.
pub fn emblem(size: Pixels) -> AnyElement {
    static ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/quire.png").to_vec(),
        ))
    });
    img(ICON.clone()).size(size).flex_none().into_any_element()
}
