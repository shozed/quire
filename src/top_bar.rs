//! The bar that shows behind the toolbar while the pointer is there, so that there is something to
//! see where the window is taken hold of. Otherwise the page runs on to the top of the window.
//!
//! An AppKit view, as it has to blur what GPUI draws, and as the toolbar takes the pointer's events.

use gpui::{IntoElement, Styled, canvas};
use native_gpui::{Layer, NativeHost};
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAnimatablePropertyContainer, NSAnimationContext, NSAutoresizingMaskOptions, NSEvent,
    NSTrackingArea, NSTrackingAreaOptions, NSView, NSVisualEffectBlendingMode,
    NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{NSPoint, NSRect};

/// Tells it apart from the other native views of the window.
const KEY: u64 = u64::from_be_bytes(*b"quiretop");
/// How long it takes to come and go, in seconds.
const FADE: f64 = 0.18;

/// Lies over what it is to blur, as large as the toolbar.
pub fn top_bar() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, cx| {
            let mask = window.content_mask().bounds;
            let host = NativeHost::get(window, cx);
            host.place(KEY, Layer::Above, bounds, mask, |mtm, _| TopBar::new(mtm));
        },
    )
    .size_full()
}

struct Ivars {
    blur: Retained<NSVisualEffectView>,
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
            self.fade_to(1.);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.fade_to(0.);
        }
    }
);

impl TopBar {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let blur = NSVisualEffectView::new(mtm);
        // What is under it shines through, as in Music. Those meant for headers hide nearly all of it.
        blur.setMaterial(NSVisualEffectMaterial::Popover);
        blur.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        // Or it would be opaque while another app is active.
        blur.setState(NSVisualEffectState::Active);
        blur.setAlphaValue(0.);
        blur.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        let this = Self::alloc(mtm).set_ivars(Ivars { blur });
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

    fn fade_to(&self, alpha: f64) {
        NSAnimationContext::beginGrouping();
        NSAnimationContext::currentContext().setDuration(FADE);
        self.ivars().blur.animator().setAlphaValue(alpha);
        NSAnimationContext::endGrouping();
    }
}
