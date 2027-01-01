//! The system's colours, which are not the same in light and in dark, and change with what people chose in
//! System Settings.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ptr::NonNull;

use block2::{RcBlock, StackBlock};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication,
    NSBitmapImageRep, NSColor, NSColorSpace, NSDeviceRGBColorSpace,
    NSSystemColorsDidChangeNotification, NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSNotification, NSNotificationCenter};
use quire_core::Color as Ink;

use crate::prefs;

/// Those that the app has a use for.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum System {
    Label,
    Secondary,
    Tertiary,
    Separator,
    /// What a page is written on.
    Paper,
    Accent,
    Selection,
    Ink(Ink),
}

impl System {
    fn color(self) -> Retained<NSColor> {
        match self {
            Self::Label => NSColor::labelColor(),
            Self::Secondary => NSColor::secondaryLabelColor(),
            Self::Tertiary => NSColor::tertiaryLabelColor(),
            Self::Separator => NSColor::separatorColor(),
            Self::Paper => NSColor::textBackgroundColor(),
            Self::Accent => NSColor::controlAccentColor(),
            Self::Selection => NSColor::selectedTextBackgroundColor(),
            Self::Ink(ink) => match ink {
                Ink::Gray => NSColor::systemGrayColor(),
                Ink::Brown => NSColor::systemBrownColor(),
                Ink::Orange => NSColor::systemOrangeColor(),
                Ink::Yellow => NSColor::systemYellowColor(),
                Ink::Green => NSColor::systemGreenColor(),
                Ink::Blue => NSColor::systemBlueColor(),
                Ink::Purple => NSColor::systemPurpleColor(),
                Ink::Pink => NSColor::systemPinkColor(),
                Ink::Red => NSColor::systemRedColor(),
            },
        }
    }
}

thread_local! {
    static KNOWN: RefCell<HashMap<(System, bool), coffee::Color>> = RefCell::default();
}

fn forget() {
    KNOWN.with_borrow_mut(HashMap::clear);
}

/// Has the windows drawn again when the system has other colours: another accent, more contrast, or light
/// for dark. To be called once.
pub fn watch() {
    let again = RcBlock::new(|_: NonNull<NSNotification>| {
        forget();
        coffee::on_main(|cx| cx.refresh_windows());
    });
    // SAFETY: These are constants of AppKit's, and the block takes what it is given. It stays for as long as
    // the app runs.
    unsafe {
        let colors = NSSystemColorsDidChangeNotification;
        let center = NSNotificationCenter::defaultCenter();
        std::mem::forget(center.addObserverForName_object_queue_usingBlock(Some(colors), None, None, &again));
        let access = NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification;
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        std::mem::forget(center.addObserverForName_object_queue_usingBlock(Some(access), None, None, &again));
    }
}

/// What one of them is in light or in dark.
pub fn resolve(system: System, dark: bool) -> coffee::Color {
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&(system, dark)).copied()) {
        return known;
    }
    let found = Cell::new(coffee::Color::BLACK);
    let look = || {
        if let Some(color) = system.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace()) {
            found.set(coffee::Color {
                r: color.redComponent() as f32,
                g: color.greenComponent() as f32,
                b: color.blueComponent() as f32,
                a: color.alphaComponent() as f32,
            });
        }
    };
    // The app's own appearance also knows whether people asked for more contrast.
    let own = MainThreadMarker::new().map(|main| NSApplication::sharedApplication(main).effectiveAppearance());
    match own.filter(|own| is_dark(own) == dark).or_else(|| appearance(dark)) {
        Some(appearance) => appearance.performAsCurrentDrawingAppearance(&StackBlock::new(look)),
        None => look(),
    }
    KNOWN.with_borrow_mut(|known| known.insert((system, dark), found.get()));
    found.get()
}

fn appearance(dark: bool) -> Option<Retained<NSAppearance>> {
    // SAFETY: These are constants of AppKit's.
    NSAppearance::appearanceNamed(unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } })
}

fn is_dark(appearance: &NSAppearance) -> bool {
    // SAFETY: As above.
    let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let best = appearance.bestMatchFromAppearancesWithNames(&NSArray::from_slice(&[light, dark]));
    best.is_some_and(|name| &*name == dark)
}

/// What was chosen for a colour in the settings.
fn chosen(ink: Ink, dark: bool) -> Option<coffee::Color> {
    let prefs = prefs::get();
    prefs.colors[usize::from(dark)][ink as usize].as_deref().and_then(coffee::Color::parse_hex)
}

pub fn ink(ink: Ink, dark: bool) -> coffee::Color {
    chosen(ink, dark).unwrap_or_else(|| resolve(System::Ink(ink), dark))
}

/// The same for AppKit.
pub fn ns_color(ink: Ink) -> Retained<NSColor> {
    chosen_or(ink, move |_| System::Ink(ink).color())
}

/// What was chosen for a colour, and else what is given, in light and in dark. AppKit asks for it again when
/// it goes from one to the other.
fn chosen_or(ink: Ink, usual: impl Fn(bool) -> Retained<NSColor> + 'static) -> Retained<NSColor> {
    let resolve = RcBlock::new(move |appearance: NonNull<NSAppearance>| {
        // SAFETY: AppKit gives one that lasts as long as the call.
        let dark = is_dark(unsafe { appearance.as_ref() });
        let color = chosen(ink, dark).map_or_else(|| usual(dark), fixed);
        NonNull::new(Retained::autorelease_ptr(color)).expect("a colour is never null")
    });
    // SAFETY: What the block returns lives as long as AppKit's pool.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &resolve) }
}

/// The same for the sidebar, where the system has brighter colours than it has on a page.
pub fn page_color(ink: Ink) -> Retained<NSColor> {
    chosen_or(ink, move |dark| fixed(resolve(System::Ink(ink), dark)))
}

/// The same for what has white text on it. In the dark, the system's own would be too bright for that.
pub fn deep_color(ink: Ink) -> Retained<NSColor> {
    chosen_or(ink, move |_| fixed(resolve(System::Ink(ink), false)))
}

fn fixed(color: coffee::Color) -> Retained<NSColor> {
    let [red, green, blue] = [color.r, color.g, color.b].map(f64::from);
    NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, 1.)
}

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
