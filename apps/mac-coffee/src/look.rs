//! Colours, fonts and small pieces that the whole app is made of.

use std::path::Path;

use coffee::*;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication};
use quire_core::Color as Ink;
use quire_core::icon::Symbol;
use quire_core::store::{Node as Page, Typeface};

use crate::colors::{self, System};
use crate::prefs::{self, Fill};

pub const BODY: f32 = 15.;

/// The colours of the window as it is now, light or dark.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub dark: bool,
    pub accent: Color,
    /// Whether the window is the one in use.
    pub key: bool,
}

impl Look {
    pub fn of(cx: &mut Cx) -> Self {
        let dark = cx.is_dark();
        Self { dark, accent: colors::resolve(System::Accent, dark), key: cx.is_key_window() }
    }

    fn system(self, which: System) -> Color {
        colors::resolve(which, self.dark)
    }

    pub fn label(self) -> Color {
        self.system(System::Label)
    }

    pub fn secondary(self) -> Color {
        self.system(System::Secondary)
    }

    pub fn tertiary(self) -> Color {
        self.system(System::Tertiary)
    }

    pub fn line(self) -> Color {
        self.system(System::Separator)
    }

    /// What a page is written on.
    pub fn paper(self) -> Color {
        self.system(System::Paper)
    }

    /// What lies over a page, which in the dark is a little lighter than it.
    pub fn raised(self) -> Color {
        let paper = self.paper();
        if paper.r + paper.g + paper.b > 1.5 {
            return paper;
        }
        Color { r: paper.r + 0.045, g: paper.g + 0.045, b: paper.b + 0.045, a: paper.a }
    }

    /// Behind what the pointer is over.
    pub fn hover(self) -> Color {
        faint(self.label(), 0.06)
    }

    /// What is chosen in a list, or held down.
    pub fn pressed(self) -> Color {
        faint(self.label(), 0.12)
    }

    /// Behind code, callouts and other blocks set apart from the text.
    pub fn inset(self) -> Color {
        faint(self.label(), 0.05)
    }

    pub fn selection(self) -> Color {
        self.system(System::Selection)
    }

    /// What went wrong, is late, or is today. It stays red, whatever people have for red.
    pub fn alarm(self) -> Color {
        self.system(System::Ink(Ink::Red))
    }

    pub fn ink(self, color: Ink) -> Color {
        colors::ink(color, self.dark)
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

/// As much of a colour as is given, of what there is of it.
pub fn faint(color: Color, much: f32) -> Color {
    color.alpha(color.a * much)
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

/// New York. The system has it for all apps, but under its own name it is only there for those who have
/// installed it themselves.
const SERIF: &str = ".AppleSystemUIFontSerif";
const MONO: &str = "Menlo";

/// The name of the family that a font was made from, unless it is the system's.
pub fn family(font: Font) -> Option<String> {
    let typeface = Typeface::ALL.into_iter().find(|typeface| self::font(*typeface) == font)?;
    let own = prefs::get().fonts[typeface as usize].clone();
    own.or(match typeface {
        Typeface::System => None,
        Typeface::Serif => Some(SERIF.to_owned()),
        Typeface::Mono => Some(MONO.to_owned()),
    })
}

pub fn font(typeface: Typeface) -> Font {
    let own = &prefs::get().fonts[typeface as usize];
    match (own, typeface) {
        (Some(family), _) => Font::family(family.as_str()),
        (None, Typeface::System) => Font::SYSTEM,
        (None, Typeface::Serif) => Font::family(SERIF),
        (None, Typeface::Mono) => Font::family(MONO),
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

/// The colours there are, and none. `current` has a tick.
pub fn colors_menu<V: 'static>(
    name: &str,
    current: Option<(&Entity<V>, Option<Ink>)>,
    set: impl Fn(&mut V, Option<Ink>, &mut Cx) + Copy + 'static,
) -> Menu {
    let ticked = |menu: Menu, color: Option<Ink>| match current {
        Some((view, own)) => menu.checked(view, move |_: &V| own == color),
        None => menu,
    };
    let none = ticked(Menu::new(name).action("Default", move |this: &mut V, _, cx| set(this, None, cx)), None);
    Ink::ALL.into_iter().fold(none, |menu, color| {
        let menu = menu.action(color.label(), move |this: &mut V, _, cx| set(this, Some(color), cx));
        ticked(menu.icon_pixels(&dot(color)), Some(color))
    })
}

/// A dot of a colour, for menus, which are made before it is known whether they are light or dark.
pub fn dot(color: Ink) -> Pixels {
    const SIDE: u32 = 24;
    let ink = colors::ink(color, false);
    let middle = SIDE as f32 / 2.;
    let mut data = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    for (y, x) in (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (y, x))) {
        let far = (x as f32 + 0.5 - middle).hypot(y as f32 + 0.5 - middle);
        let much = (middle - 1. - far).clamp(0., 1.);
        data.extend([ink.b, ink.g, ink.r, 1.].map(|part| (part * much * 255.).round() as u8));
    }
    Pixels::new(SIDE, SIDE, 2., data)
}

/// The icon of a page in a list, or the symbol that stands for one.
pub fn page_icon(page: &Page, root: &Path, side: f32, look: Look) -> Node {
    small_icon(page.look.icon.as_deref(), page.is_database(), root, side, look)
}

/// The same for one of which only this is known.
pub fn small_icon(own: Option<&str>, database: bool, root: &Path, side: f32, look: Look) -> Node {
    match own {
        Some(own) => icon(own, root, side, look),
        None => sign(if database { "tablecells" } else { "doc.text" }, side, look.secondary()),
    }
}

/// A symbol in the middle of a square.
pub fn sign(name: &str, side: f32, color: Color) -> Node {
    let shape = symbol(name).size(side * 0.8).color(color);
    row().w(side).h(side).shrink(0.).items_center().justify_center().child(shape)
}

/// A small button with nothing but a symbol, and what it says to those who hover or cannot see it.
pub fn small_button(name: &str, says: &str, look: Look) -> Node {
    button(sign(name, 15., look.secondary()))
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

/// What a page or an entry is made with, in the accent colour.
pub fn new_button(look: Look) -> Node {
    button(text("New").size(13).weight(500).color(Color::WHITE))
        .shrink(0.)
        .px(11)
        .h(28)
        .rounded_full()
        .items_center()
        .bg(look.accent)
        .hover(move |node| node.bg(look.accent.alpha(0.88)))
        .active(move |node| node.bg(look.accent.alpha(0.76)))
        .label("New")
}

/// The same with a second half, for what else it could be made from: what the first does, and the second.
pub fn new_halves(look: Look) -> (Node, Node) {
    // Otherwise Coffee puts a faint white in place of the colour while it is pressed, and while the menu is open.
    let over = |node: Node| {
        let node = node.hover(move |node| node.bg(look.accent.alpha(0.88)));
        node.active(move |node| node.bg(look.accent.alpha(0.76)))
    };
    let new = button(text("New").size(13).weight(500).color(Color::WHITE)).h(28).pl(12).pr(7).items_center();
    let arrow = button(symbol("chevron.down").size(9).color(Color::WHITE)).h(28).pl(6).pr(9).items_center();
    // Each half has its own round end, as that of the whole does not cut it off.
    let new = over(new.bg(look.accent).corners(14., 0., 0., 14.)).label("New");
    (new, over(arrow.bg(look.accent).corners(0., 14., 14., 0.)).label("New from a Template"))
}

/// A line of a menu that floats over the page.
pub fn menu_row(name: &str, says: &str, chosen: bool, look: Look) -> Node {
    pick_row(sign(name, 16., if chosen { Color::WHITE } else { look.label() }), says, "", chosen, look)
}

/// The same with any icon, and with more about it at its end.
pub fn pick_row(icon: Node, says: &str, detail: &str, chosen: bool, look: Look) -> Node {
    let (strong, faint) = match chosen {
        true => (Color::WHITE, Color::WHITE.alpha(0.75)),
        false => (look.label(), look.tertiary()),
    };
    row()
        .h(24)
        .px(9)
        .gap(7)
        .rounded(8)
        .items_center()
        .when(chosen, |node| node.bg(look.accent))
        .child(icon)
        .child(text(says).size(13).color(strong).grow().truncate())
        .child((!detail.is_empty()).then(|| text(detail).size(13).color(faint).lines(1).shrink(0.)))
}

/// Something that floats: glass with its content over it.
pub fn floating(corner: f32, width: f32, height: f32, content: Node) -> Node {
    stack()
        .w(width)
        .h(height)
        .opaque()
        .child(native::glass(corner).w(width).h(height))
        .child(content.w(width).h(height).above_native())
}

/// What lies over a page without being glass.
pub fn card(content: Node, look: Look) -> Node {
    let shadow = Shadow { x: 0., y: 8., blur: 28., spread: 0., color: Color::BLACK.alpha(0.2) };
    content
        .opaque()
        .rounded(13)
        .bg(look.raised())
        .border(1, look.line())
        .shadow(shadow)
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
