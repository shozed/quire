//! Colours and symbols, all from the system, so that light, dark and the accent just work.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::Arc;

use block2::RcBlock;
use gpui::{
    App, FontWeight, Hsla, ImageId, IntoElement, ParentElement, Pixels, RenderImage, SharedString,
    Styled, div, img, px,
};
use image::{Frame, RgbaImage};
use native_gpui::tokens::{self, SymbolColor, sf_symbol_colored, system_color};
pub use native_gpui::tokens::{Appearance, SystemColor};
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSBitmapImageRep, NSButton, NSButtonType,
    NSCellImagePosition, NSColor, NSControlStateValueOff, NSControlStateValueOn,
    NSDeviceRGBColorSpace,
};
use objc2_foundation::NSSize;
use quire_core::Color;
use quire_core::icon::Symbol;

use crate::prefs::{self, Fill};

pub const BODY: Pixels = px(15.);

/// What may not be as it was meant.
pub const CAUTION: SystemColor = SystemColor::SystemOrange;

/// The family of the system.
pub fn font() -> SharedString {
    tokens::system_font_family().into()
}

/// New York. The system has it for all apps, but under its own name it is only there for those who have installed
/// it themselves.
pub fn serif() -> SharedString {
    ".AppleSystemUIFontSerif".into()
}

/// The family for code.
pub fn mono() -> SharedString {
    "Menlo".into()
}

/// Puts the app in light or in dark, or as the system is.
pub fn dress(appearance: Option<Appearance>, _: &mut App) {
    tokens::set_app_appearance(appearance);
}

/// Around small things, such as a row that the pointer is over.
pub fn corner() -> Pixels {
    px(6.)
}

/// Around what is set into a page, such as a picture or a block of code.
pub fn block_corner() -> Pixels {
    px(8.)
}

/// Around what floats over one, and cards.
pub fn overlay_corner() -> Pixels {
    px(12.)
}

/// On something in the accent colour.
pub fn on_accent() -> Hsla {
    gpui::white()
}

/// Text beside a symbol, or in a small box. That of other systems has to be moved to be in the middle.
pub fn level(text: impl IntoElement) -> gpui::Div {
    div().child(text)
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
    system_color(SystemColor::Separator)
}

/// What a page is written on.
pub fn paper() -> Hsla {
    system_color(SystemColor::TextBackground)
}

/// What lies over a page, which in the dark is a little lighter than it.
pub fn raised() -> Hsla {
    let paper = paper();
    if paper.l > 0.5 {
        paper
    } else {
        Hsla {
            l: paper.l + 0.045,
            ..paper
        }
    }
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

/// Where something is given another name right in its place, as in the Finder.
pub fn name_box() -> gpui::Div {
    let ring = gpui::BoxShadow {
        color: system_color(SystemColor::KeyboardFocusIndicator),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(3.),
        inset: false,
    };
    let shape = div()
        .relative()
        .flex()
        .items_center()
        .h(px(21.))
        .px(px(3.))
        .rounded(px(5.));
    shape.bg(paper()).text_color(label()).shadow(vec![ring])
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
    system_color(SystemColor::SystemRed)
}

/// What a colour is unless another was chosen for it in the settings.
pub fn system(color: Color) -> SystemColor {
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
    prefs::color(color, tokens::current_appearance()).unwrap_or_else(|| system_color(system(color)))
}

/// The same as it is in light or in dark, whichever of them there is now.
pub fn ink_in(color: Color, appearance: Appearance) -> Hsla {
    let own = prefs::color(color, appearance).or_else(|| system(color).try_resolve(appearance));
    own.unwrap_or_else(|| system_color(system(color)))
}

/// The same for AppKit.
pub fn ns_color(color: Color) -> Retained<NSColor> {
    chosen_or(color, move |_| system(color).ns_color())
}

/// What was chosen for a colour, and else what is given, in light and in dark. AppKit asks for it again
/// when it goes from one to the other.
fn chosen_or(
    color: Color,
    usual: impl Fn(Appearance) -> Retained<NSColor> + 'static,
) -> Retained<NSColor> {
    let resolve = RcBlock::new(move |appearance: NonNull<NSAppearance>| {
        // SAFETY: AppKit gives one that lasts as long as the call.
        let appearance = Appearance::of(unsafe { appearance.as_ref() });
        let color = prefs::color(color, appearance).map_or_else(|| usual(appearance), fixed);
        NonNull::new(Retained::autorelease_ptr(color)).expect("a colour is never null")
    });
    // SAFETY: What the block returns lives as long as AppKit's pool.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &resolve) }
}

/// The same for the sidebar, where the system has brighter colours than it has on a page.
pub fn page_color(color: Color) -> Retained<NSColor> {
    let system = system(color);
    chosen_or(color, move |appearance| {
        system
            .try_resolve(appearance)
            .map_or_else(|| system.ns_color(), fixed)
    })
}

/// The same for what has white text on it. In the dark, the system's own would be too bright for that.
pub fn deep_color(color: Color) -> Retained<NSColor> {
    chosen_or(color, move |_| own_color(color))
}

/// The same, whatever was chosen for it in the settings.
pub fn own_color(color: Color) -> Retained<NSColor> {
    let system = system(color);
    system
        .try_resolve(Appearance::Light)
        .map_or_else(|| system.ns_color(), fixed)
}

fn fixed(color: Hsla) -> Retained<NSColor> {
    let color = gpui::Rgba::from(color);
    let [red, green, blue] = [color.r, color.g, color.b].map(f64::from);
    NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, 1.)
}

pub fn wash(color: Color) -> Hsla {
    ink(color).opacity(0.18)
}

/// The same colour for menus, which want it as bytes.
pub fn dot(color: Color) -> (u8, u8, u8) {
    prefs::bytes(ink(color))
}

type Repainted = HashMap<(ImageId, (u8, u8, u8)), Arc<RenderImage>>;

/// A symbol in one of the colours that people can change. NativeGPUI has them in those of the system
/// only, so in another one its picture is painted over.
fn inked(name: &str, points: Pixels, color: Color) -> Option<tokens::Symbol> {
    /// More than are ever seen at once, but not all that one passes on the way to a new colour.
    const KEPT: usize = 512;
    thread_local! {
        static REPAINTED: RefCell<Repainted> = RefCell::default();
    }
    let kind = SymbolColor::Hierarchical(system(color));
    let mut drawn = sf_symbol_colored(name, points, FontWeight::NORMAL, &kind)?;
    let Some(own) = prefs::color(color, tokens::current_appearance()).map(prefs::bytes) else {
        return Some(drawn);
    };
    let key = (drawn.image.id, own);
    drawn.image = REPAINTED.with_borrow_mut(|kept| {
        if let Some(image) = kept.get(&key) {
            return Some(image.clone());
        }
        let size = drawn.image.size(0);
        let mut bytes = drawn.image.as_bytes(0)?.to_vec();
        // How much of it there is at each place stays the same.
        for pixel in bytes.chunks_exact_mut(4) {
            pixel[..3].copy_from_slice(&[own.2, own.1, own.0]);
        }
        let (width, height) = (size.width.0 as u32, size.height.0 as u32);
        let frame = Frame::new(RgbaImage::from_raw(width, height, bytes)?);
        let image = Arc::new(RenderImage::new(vec![frame]));
        if kept.len() >= KEPT {
            kept.clear();
        }
        kept.insert(key, image.clone());
        Some(image)
    })?;
    Some(drawn)
}

/// As `symbol`, in one of the colours that people can change.
pub fn symbol_inked(name: &str, size: Pixels, color: Color) -> gpui::AnyElement {
    let drawn = inked(name, size, color);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .children(drawn.map(|symbol| symbol.img()))
        .into_any_element()
}

/// A symbol on something in the accent colour.
pub fn symbol_white(name: &str, size: Pixels) -> gpui::AnyElement {
    symbol(name, size, SystemColor::AlternateSelectedControlText)
}

pub fn symbol(name: &str, size: Pixels, color: SystemColor) -> gpui::AnyElement {
    symbol_weighted(name, size, FontWeight::NORMAL, color)
}

/// A circle to tick. A ticked one is as the system's are, white on the accent; the symbol by itself would
/// only have a paler shade of it around the tick.
pub fn tick(size: Pixels, on: bool) -> gpui::AnyElement {
    let kind = SymbolColor::Palette(vec![
        SystemColor::AlternateSelectedControlText,
        SystemColor::ControlAccent,
    ]);
    if !on {
        return symbol("circle", size, SystemColor::TertiaryLabel);
    }
    let drawn = sf_symbol_colored("checkmark.circle.fill", size, FontWeight::NORMAL, &kind);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .children(drawn.map(|symbol| symbol.img()))
        .into_any_element()
}

/// What a task in a page has before it, and one in a list, which can be in a colour of its own.
pub fn todo_tick(on: bool) -> gpui::AnyElement {
    tick(px(17.), on)
}

pub fn task_tick(on: bool, color: Color) -> gpui::AnyElement {
    if on {
        tick_inked(px(16.), color)
    } else {
        symbol("circle", px(16.), SystemColor::TertiaryLabel)
    }
}

/// A box to tick, which is that of the system: AppKit draws one, and this is the picture of it. A table
/// has too many for each to be a view of its own, and those would lie over what GPUI draws on top.
pub fn tick_box(on: bool) -> gpui::AnyElement {
    let Some(picture) = tick_box_picture(on) else {
        return div().into_any_element();
    };
    let size = picture.size(0).map(|side| px(side.0 as f32 / SCALE as f32));
    img(picture)
        .flex_none()
        .w(size.width)
        .h(size.height)
        .into_any_element()
}

/// Pixels to a point, as on every display of today's Macs.
const SCALE: f64 = 2.;

type Boxes = HashMap<(bool, bool, (u8, u8, u8)), Arc<RenderImage>>;

fn tick_box_picture(on: bool) -> Option<Arc<RenderImage>> {
    thread_local! {
        static DRAWN: RefCell<Boxes> = RefCell::default();
    }
    let appearance = tokens::current_appearance();
    let key = (on, appearance == Appearance::Dark, prefs::bytes(accent()));
    if let Some(picture) = DRAWN.with_borrow(|drawn| drawn.get(&key).cloned()) {
        return Some(picture);
    }
    let picture = draw_tick_box(on, appearance)?;
    DRAWN.with_borrow_mut(|drawn| drawn.insert(key, picture.clone()));
    Some(picture)
}

fn draw_tick_box(on: bool, appearance: Appearance) -> Option<Arc<RenderImage>> {
    let button = NSButton::new(MainThreadMarker::new()?);
    button.setButtonType(NSButtonType::Switch);
    button.setImagePosition(NSCellImagePosition::ImageOnly);
    button.setAppearance(Some(&appearance.ns_appearance()));
    button.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
    let size = button.fittingSize();
    let size = NSSize::new(size.width.ceil(), size.height.ceil());
    button.setFrameSize(size);
    let (width, height) = (
        (size.width * SCALE) as usize,
        (size.height * SCALE) as usize,
    );
    let picture = bitmap(width, height)?;
    picture.setSize(size);
    button.cacheDisplayInRect_toBitmapImageRep(button.bounds(), &picture);
    // SAFETY: It is as large as was asked for, and lives until the end.
    let bytes = unsafe { std::slice::from_raw_parts(picture.bitmapData(), 4 * width * height) };
    let mut bytes = bytes.to_vec();
    // GPUI wants blue first, and colours that are not multiplied with how opaque they are.
    for pixel in bytes.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        let alpha = u32::from(pixel[3]);
        for part in pixel[..3].iter_mut().filter(|_| alpha > 0) {
            *part = (u32::from(*part) * 255 / alpha).min(255) as u8;
        }
    }
    let frame = Frame::new(RgbaImage::from_raw(width as u32, height as u32, bytes)?);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

/// Something to draw on, with four bytes for each pixel, of which the last is how opaque it is.
pub fn bitmap(width: usize, height: usize) -> Option<Retained<NSBitmapImageRep>> {
    // SAFETY: Without planes given, it makes room for them itself.
    unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            width as isize,
            height as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            4 * width as isize,
            32,
        )
    }
}

/// A ticked circle in one of the colours that people can change.
pub fn tick_inked(size: Pixels, color: Color) -> gpui::AnyElement {
    let white = SystemColor::AlternateSelectedControlText;
    div()
        .relative()
        .child(symbol_inked("circle.fill", size, color))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(symbol_weighted(
                    "checkmark",
                    size * 0.55,
                    FontWeight::BOLD,
                    white,
                )),
        )
        .into_any_element()
}

/// A symbol that was chosen for an icon, in a square of `size`.
pub fn icon(symbol: Symbol, size: Pixels) -> gpui::AnyElement {
    let named = |name: &str, points| match symbol.color {
        Some(color) => inked(name, points, color),
        None => {
            let label = SymbolColor::Hierarchical(SystemColor::Label);
            sf_symbol_colored(name, points, FontWeight::NORMAL, &label)
        }
    };
    let draw = |points| named(symbol.name, points);
    // About as large as an emoji there, but some are much wider than they are tall. An older system
    // may not have it at all.
    let points = size * 0.8;
    let drawn = draw(points)
        .and_then(|drawn| {
            let most = drawn.size.width.max(drawn.size.height);
            if most > size {
                draw((points * (size / most)).floor())
            } else {
                Some(drawn)
            }
        })
        .or_else(|| named("questionmark.square.dashed", points));
    div()
        .size(size)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .children(drawn.map(|symbol| symbol.img()))
        .into_any_element()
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
