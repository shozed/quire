//! The bar behind the toolbar. It shows once the text of a page goes under it, so that the toolbar can
//! be read, and while the pointer is there, so that there is something to see where the window is
//! taken hold of. Otherwise the page runs on to the top of the window.
//!
//! An AppKit view, as it has to blur what GPUI draws, and as the toolbar takes the pointer's events.

use std::cell::Cell;

use gpui::{IntoElement, Styled, canvas};
use native_gpui::{Layer, NativeHost};
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSAutoresizingMaskOptions, NSEvent,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{
    NSArray, NSNumber, NSObject, NSObjectNSKeyValueCoding, NSPoint, NSRect, NSString, ns_string,
};

/// Tells it apart from the other native views of the window.
const KEY: u64 = u64::from_be_bytes(*b"quiretop");
/// How long it takes to come and go, in seconds.
const FADE: f64 = 0.18;
/// How far it blurs, in points: little enough to tell what goes under it, as in Music.
const RADIUS: f64 = 4.;

/// Lies over what it is to blur, as large as the toolbar. With `text_under`, it shows also while the
/// pointer is elsewhere.
pub fn top_bar(text_under: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let mask = window.content_mask().bounds;
            let host = NativeHost::get(window, cx);
            let bar = host.place(KEY, Layer::Above, bounds, mask, |mtm, _| TopBar::new(mtm));
            bar.ivars().text_under.set(text_under);
            bar.show();
        },
    )
    .size_full()
}

struct Ivars {
    blur: Retained<Blur>,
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

define_class!(
    #[unsafe(super(NSVisualEffectView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireTopBarBlur"]
    struct Blur;

    impl Blur {
        /// AppKit sets its layers up anew here, also when changing between light and dark.
        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            let _: () = unsafe { msg_send![super(self), updateLayer] };
            let layer: Option<Retained<NSObject>> = unsafe { msg_send![self, layer] };
            if let Some(layer) = layer {
                soften(&layer);
            }
        }
    }
);

/// Has the layer that blurs, wherever it is below this one, do so by `RADIUS`. AppKit has no setting
/// for it, and all its materials make a haze of what is under them. Should it build them in another
/// way one day, the blur stays as strong as AppKit has it.
fn soften(layer: &NSObject) {
    let filters: Option<Retained<NSArray<NSObject>>> = unsafe { msg_send![layer, filters] };
    let blurs = filters.is_some_and(|filters| {
        filters.iter().any(|filter| {
            let name = filter.valueForKey(ns_string!("name"));
            let name = name.and_then(|name| name.downcast::<NSString>().ok());
            name.is_some_and(|name| name.to_string() == "gaussianBlur")
        })
    });
    if blurs {
        let radius = NSNumber::new_f64(RADIUS);
        let path = ns_string!("filters.gaussianBlur.inputRadius");
        unsafe { layer.setValue_forKeyPath(Some(&radius), path) };
    }
    let below: Option<Retained<NSArray<NSObject>>> = unsafe { msg_send![layer, sublayers] };
    for layer in below.iter().flat_map(|below| below.iter()) {
        soften(&layer);
    }
}

impl TopBar {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let blur = Blur::alloc(mtm).set_ivars(());
        let blur: Retained<Blur> = unsafe { msg_send![super(blur), initWithFrame: NSRect::ZERO] };
        // What is under it shines through, as in Music. Those meant for headers hide nearly all of it.
        blur.setMaterial(NSVisualEffectMaterial::Popover);
        blur.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        // Or it would be opaque while another app is active.
        blur.setState(NSVisualEffectState::Active);
        blur.setAlphaValue(0.);
        blur.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let this = Self::alloc(mtm).set_ivars(Ivars {
            blur,
            hovered: Cell::new(false),
            text_under: Cell::new(false),
            shown: Cell::new(false),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.ivars().blur.setFrame(this.bounds());
        this.addSubview(&this.ivars().blur);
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

    /// Has it come or go, if it is to.
    fn show(&self) {
        let own = self.ivars();
        let shown = own.hovered.get() || own.text_under.get();
        if own.shown.replace(shown) == shown {
            return;
        }
        NSAnimationContext::beginGrouping();
        NSAnimationContext::currentContext().setDuration(FADE);
        own.blur.animator().setAlphaValue(if shown { 1. } else { 0. });
        NSAnimationContext::endGrouping();
    }
}
