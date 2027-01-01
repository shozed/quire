//! The bar behind the toolbar. It shows once the text of a page goes under it, so that the toolbar can
//! be read, and while the pointer is there, so that there is something to see where the window is
//! taken hold of. Otherwise the page runs on to the top of the window.
//!
//! It has no edge: what goes under it blurs more and more towards the top of the window and takes on
//! the colour of the page, as under the clock of an iPhone. The numbers are measured from there.
//!
//! An AppKit view, as it has to blur what Coffee draws, and as the toolbar takes the pointer's events.

use std::cell::Cell;

use coffee::{Color, Node, col, native};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSAutoresizingMaskOptions, NSBitmapImageRep,
    NSColor, NSDeviceRGBColorSpace, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWorkspace,
};
use objc2_core_graphics::{CGColor, CGImage};
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSSize, NSString, ns_string};
use objc2_quartz_core::{CAGradientLayer, CALayer, CATransaction};

use crate::look::Look;

/// How long it takes to come and go, in seconds.
const FADE: f64 = 0.18;
/// How far it blurs at the very top, in points. From there it gets less evenly.
const RADIUS: f64 = 9.;
/// How much of the page's colour there is at the most, on light and on dark pages.
const LIGHT: f64 = 0.34;
const DARK: f64 = 0.6;
/// How far up a dark page has the most of its colour, where 1 is the top. A light one has it there.
const DARK_FULL: f64 = 0.7;
/// In how many steps the colour runs out. Between them it does so evenly.
const STEPS: usize = 12;

/// Lies over what it is to blur, as large as the toolbar. With `under`, it shows also while the pointer is
/// elsewhere, as there is text under it.
pub fn top_bar(look: Look, under: bool) -> Node {
    let made = native::keyed("top-bar", || {
        let main = MainThreadMarker::new().expect("windows are drawn on the main thread");
        Retained::into_raw(TopBar::new(main)).cast()
    });
    if made.is_null() {
        return col();
    }
    // SAFETY: It is the one made above, for as long as the window has it.
    let bar = unsafe { &*made.cast::<TopBar>() };
    bar.ivars().text_under.set(under);
    bar.ivars().paper.set(Some((look.paper(), look.dark)));
    bar.fit();
    bar.show();
    unsafe { native::view(made) }
}

struct Ivars {
    /// Holds the layers, to have them come and go together.
    veil: Retained<NSView>,
    blur: Option<Retained<CALayer>>,
    tint: Retained<CAGradientLayer>,
    /// What the tint has been made for: the page's colour, and whether nothing is to shine through.
    tinted: Cell<Option<(Color, bool)>>,
    /// The page's colour, and whether that is a dark one.
    paper: Cell<Option<(Color, bool)>>,
    hovered: Cell<bool>,
    text_under: Cell<bool>,
    shown: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireTopBar"]
    #[ivars = Ivars]
    struct TopBar;

    impl TopBar {
        /// Clicks and drags go on to the title bar, which moves the window.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            false
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.fit();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, _: &NSEvent) {
            self.ivars().hovered.set(true);
            self.show();
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.ivars().hovered.set(false);
            self.show();
        }
    }
);

/// How much there is of something that starts slowly and ends slowly, `along` the way from 0 to 1.
fn eased(along: f64) -> f64 {
    let along = along.clamp(0., 1.);
    along * along * (3. - 2. * along)
}

/// How much of the page's colour there is so far `up`, where 0 is the bottom of the bar and 1 the top.
fn tint(up: f64, dark: bool) -> f64 {
    if dark {
        DARK * eased(up / DARK_FULL)
    } else {
        LIGHT * eased(up)
    }
}

/// A layer that blurs what is under it, the more the further up. AppKit has only blurs that are the
/// same all over, so this is the one from Core Animation that they are made of. Should it be gone one
/// day, there is just the tint.
fn blur() -> Option<Retained<CALayer>> {
    let filter: Option<Retained<AnyObject>> = unsafe {
        msg_send![AnyClass::get(c"CAFilter")?, filterWithType: ns_string!("variableBlur")]
    };
    let filter = filter?;
    let mask = fading()?;
    let set = |key: &NSString, value: &AnyObject| {
        let _: () = unsafe { msg_send![&*filter, setValue: value, forKey: key] };
    };
    set(ns_string!("inputRadius"), &NSNumber::new_f64(RADIUS));
    set(ns_string!("inputMaskImage"), (*mask).as_ref());
    // Or it would mix in nothing at all from beyond the edges, and be see-through there.
    set(ns_string!("inputNormalizeEdges"), &NSNumber::new_bool(true));
    let layer: Option<Retained<CALayer>> =
        unsafe { msg_send![AnyClass::get(c"CABackdropLayer")?, layer] };
    let layer = layer?;
    unsafe { layer.setFilters(Some(&NSArray::from_retained_slice(&[filter]))) };
    Some(layer)
}

/// A picture whose opacity says how much to blur, to be stretched over the bar.
fn fading() -> Option<Retained<CGImage>> {
    const HEIGHT: usize = 128;
    let picture = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            1,
            HEIGHT as isize,
            8,
            4,
            true,
            false,
            NSDeviceRGBColorSpace,
            4,
            32,
        )
    }?;
    let bytes = unsafe { std::slice::from_raw_parts_mut(picture.bitmapData(), HEIGHT * 4) };
    for (row, pixel) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let up = 1. - row as f64 / (HEIGHT - 1) as f64;
        pixel.copy_from_slice(&[0, 0, 0, (up * up * 255.).round() as u8]);
    }
    picture.CGImage()
}

impl TopBar {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let veil = NSView::new(mtm);
        veil.setWantsLayer(true);
        veil.setAlphaValue(0.);
        veil.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let (blur, tint) = (blur(), CAGradientLayer::new());
        // From the bottom to the top.
        tint.setStartPoint(NSPoint::new(0.5, 0.));
        tint.setEndPoint(NSPoint::new(0.5, 1.));
        if let Some(layer) = veil.layer() {
            if let Some(blur) = &blur {
                layer.addSublayer(blur);
            }
            layer.addSublayer(&tint);
        }
        let this = Self::alloc(mtm).set_ivars(Ivars {
            veil,
            blur,
            tint,
            tinted: Cell::new(None),
            paper: Cell::new(None),
            hovered: Cell::new(false),
            text_under: Cell::new(false),
            shown: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.ivars().veil.setFrame(this.bounds());
        this.addSubview(&this.ivars().veil);
        // Told of the pointer wherever it is within, also over the buttons in front. Always, as the
        // window can be moved while another app is active.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::InVisibleRect
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways,
                Some(this.as_ref()),
                None,
            )
        };
        this.addTrackingArea(&area);
        this
    }

    /// Has the layers follow its size and the colour of the page, at once.
    fn fit(&self) {
        let own = self.ivars();
        let Some((paper, dark)) = own.paper.get() else {
            return;
        };
        let bounds = own.veil.bounds();
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        if let Some(blur) = &own.blur {
            blur.setFrame(bounds);
        }
        own.tint.setFrame(bounds);
        let solid = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceTransparency();
        if own.tinted.replace(Some((paper, solid))) != Some((paper, solid)) {
            let Color { r, g, b, .. } = paper;
            let colors = (0..=STEPS).map(|step| {
                let up = step as f64 / STEPS as f64;
                let alpha = if solid {
                    eased(up / DARK_FULL)
                } else {
                    tint(up, dark)
                };
                let color =
                    NSColor::colorWithSRGBRed_green_blue_alpha(r.into(), g.into(), b.into(), alpha);
                let color: Retained<CGColor> = color.CGColor();
                // Any object will do for the array.
                unsafe { Retained::cast_unchecked::<AnyObject>(color) }
            });
            let colors = NSArray::from_retained_slice(&colors.collect::<Vec<_>>());
            unsafe { own.tint.setColors(Some(&colors)) };
        }
        CATransaction::commit();
    }

    /// Has it come or go, if it is to.
    fn show(&self) {
        let own = self.ivars();
        let shown = own.hovered.get() || own.text_under.get();
        if own.shown.replace(shown) == shown {
            return;
        }
        NSAnimationContext::beginGrouping();
        NSAnimationContext::currentContext().setDuration(FADE);
        own.veil
            .animator()
            .setAlphaValue(if shown { 1. } else { 0. });
        NSAnimationContext::endGrouping();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_as_much_of_the_page_as_an_iphone() {
        // Measured from pictures of one, at these heights.
        for (up, dark) in [
            (0.12, 0.04),
            (0.24, 0.15),
            (0.35, 0.30),
            (0.47, 0.44),
            (1., 0.6),
        ] {
            assert!(
                (tint(up, true) - dark).abs() < 0.03,
                "{up}: {}",
                tint(up, true)
            );
        }
        for (up, light) in [(0.2, 0.03), (0.31, 0.06), (0.41, 0.13), (1., 0.34)] {
            assert!(
                (tint(up, false) - light).abs() < 0.03,
                "{up}: {}",
                tint(up, false)
            );
        }
    }
}
