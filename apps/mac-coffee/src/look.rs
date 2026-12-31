//! Colours, fonts and small pieces that the whole app is made of.

use std::path::Path;

use coffee::*;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication};
use quire_core::Color as Ink;
use quire_core::icon::Symbol;
use quire_core::store::{Node as Page, Typeface};

use crate::prefs::{self, Fill};

pub const BODY: f32 = 15.;

/// The colours of the window as it is now, light or dark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    pub accent: Color,
}

impl Look {
    pub fn of(cx: &mut Cx) -> Self {
        Self { dark: cx.is_dark(), accent: cx.accent_color() }
    }

    fn either(self, light: u32, dark: u32) -> Color {
        rgba(if self.dark { dark } else { light })
    }

    pub fn label(self) -> Color {
        self.either(0x000000d9, 0xffffffd9)
    }

    pub fn secondary(self) -> Color {
        self.either(0x0000007f, 0xffffff8c)
    }

    pub fn tertiary(self) -> Color {
        self.either(0x00000042, 0xffffff40)
    }

    pub fn line(self) -> Color {
        self.either(0x0000001a, 0xffffff1a)
    }

    /// What a page is written on.
    pub fn paper(self) -> Color {
        self.either(0xffffffff, 0x1e1e1eff)
    }

    /// What lies over a page, such as a card.
    pub fn raised(self) -> Color {
        self.either(0xffffffff, 0x2a2a2cff)
    }

    pub fn hover(self) -> Color {
        self.either(0x0000000f, 0xffffff12)
    }

    /// What is chosen in a list, or held down.
    pub fn pressed(self) -> Color {
        self.either(0x0000001a, 0xffffff1f)
    }

    /// Behind code, callouts and other blocks set apart from the text.
    pub fn inset(self) -> Color {
        self.either(0x0000000d, 0xffffff0f)
    }

    pub fn selection(self) -> Color {
        self.accent.alpha(if self.dark { 0.45 } else { 0.28 })
    }

    /// What went wrong, is late, or is today.
    pub fn alarm(self) -> Color {
        self.either(0xff383cff, 0xff4245ff)
    }

    pub fn ink(self, color: Ink) -> Color {
        let own = &prefs::get().colors[usize::from(self.dark)][color as usize];
        if let Some(own) = own.as_deref().and_then(Color::parse_hex) {
            return own;
        }
        let (light, dark) = match color {
            Ink::Gray => (0x8e8e93ff, 0x98989dff),
            Ink::Brown => (0xac7f5eff, 0xb78a66ff),
            Ink::Orange => (0xff8d28ff, 0xff9230ff),
            Ink::Yellow => (0xe6b400ff, 0xffd600ff),
            Ink::Green => (0x34c759ff, 0x30d158ff),
            Ink::Blue => (0x0088ffff, 0x0091ffff),
            Ink::Purple => (0xcb30e0ff, 0xdb34f2ff),
            Ink::Pink => (0xff2d55ff, 0xff375fff),
            Ink::Red => (0xff383cff, 0xff4245ff),
        };
        self.either(light, dark)
    }

    pub fn wash(self, color: Ink) -> Color {
        self.ink(color).alpha(0.18)
    }

    pub fn code(self) -> Option<Color> {
        prefs::get().code.map(|color| self.ink(color))
    }

    pub fn code_fill(self) -> Option<Color> {
        match prefs::get().code_fill {
            Fill::Usual => Some(self.inset()),
            Fill::Nothing => None,
            Fill::Of(color) => Some(self.wash(color)),
        }
    }
}

/// Puts the app in light or in dark, or as the system is.
pub fn dress() {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: These are constants of AppKit's.
    let name = prefs::get().dark.map(|dark| unsafe {
        if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua }
    });
    let appearance = name.and_then(NSAppearance::appearanceNamed);
    NSApplication::sharedApplication(main).setAppearance(appearance.as_deref());
}

pub fn font(typeface: Typeface) -> Font {
    let own = &prefs::get().fonts[typeface as usize];
    match (own, typeface) {
        (Some(family), _) => Font::family(family.as_str()),
        (None, Typeface::System) => Font::SYSTEM,
        (None, Typeface::Serif) => Font::family("New York"),
        (None, Typeface::Mono) => Font::family("Menlo"),
    }
}

/// An icon as its page has it: an emoji, a symbol, or a picture in the folder.
pub fn icon(icon: &str, root: &Path, side: f32, look: Look) -> Node {
    let shape = if icon.contains('/') {
        image(root.join(icon).as_path()).w(side).h(side).rounded(side * 0.18)
    } else if let Some(own) = Symbol::parse(icon) {
        let color = own.color.map_or(look.secondary(), |color| look.ink(color));
        symbol(own.name).size(side * 0.86).color(color)
    } else {
        text(icon).size(side * 0.86)
    };
    row().w(side).h(side).shrink(0.).items_center().justify_center().child(shape)
}

/// The icon of a page in a list, or the symbol that stands for one.
pub fn page_icon(page: &Page, root: &Path, side: f32, look: Look) -> Node {
    match &page.look.icon {
        Some(own) => icon(own, root, side, look),
        None => {
            let name = if page.is_database() { "tablecells" } else { "doc.text" };
            sign(name, side, look.secondary())
        }
    }
}

/// A symbol in the middle of a square.
pub fn sign(name: &str, side: f32, color: Color) -> Node {
    let shape = symbol(name).size(side * 0.8).color(color);
    row().w(side).h(side).shrink(0.).items_center().justify_center().child(shape)
}

/// A small button with nothing but a symbol, and what it says to those who hover or cannot see it.
pub fn small_button(name: &str, says: &str, look: Look) -> Node {
    button(sign(name, 16., look.secondary()))
        .shrink(0.)
        .p(4)
        .rounded(6)
        .hover(move |node| node.bg(look.hover()))
        .tooltip(says)
        .label(says)
}

/// A choice of a property, or anything else with a colour.
pub fn chip(says: &str, color: Option<Ink>, look: Look) -> Node {
    let fill = color.map_or(look.inset(), |color| look.wash(color));
    row()
        .px(7)
        .h(20)
        .rounded(5)
        .bg(fill)
        .items_center()
        .shrink(0.)
        .child(text(says).size(12.5).color(look.label()).lines(1))
}

/// A line of a menu that floats over the page.
pub fn menu_row(name: &str, says: &str, chosen: bool, look: Look) -> Node {
    let (ink, faint) = if chosen { (Color::WHITE, Color::WHITE) } else { (look.label(), look.secondary()) };
    row()
        .h(26)
        .px(8)
        .gap(8)
        .rounded(7)
        .items_center()
        .when(chosen, |node| node.bg(look.accent))
        .child(sign(name, 16., faint))
        .child(text(says).size(13).color(ink).lines(1))
}

/// Something that floats: glass with its content over it.
pub fn floating(width: f32, height: f32, content: Node) -> Node {
    stack()
        .w(width)
        .h(height)
        .opaque()
        .child(native::glass(14.).w(width).h(height))
        .child(content.w(width).h(height).above_native())
}

/// A picture or a colour that fills a band.
pub fn picture(cover: &str, root: &Path, width: f32, height: f32, look: Look) -> Node {
    if let Some(color) = cover.strip_prefix("color:").and_then(Ink::parse) {
        return col().size_full().bg(look.ink(color).alpha(0.5));
    }
    let file = root.join(cover);
    let Some((w, h)) = image_size(&file.to_string_lossy()) else {
        return col();
    };
    let ratio = w as f32 / h.max(1) as f32;
    let (w, h) = if width / ratio > height { (width, width / ratio) } else { (height * ratio, height) };
    image(file.as_path()).w(w).h(h).absolute().left((width - w) / 2.).top((height - h) / 2.)
}
