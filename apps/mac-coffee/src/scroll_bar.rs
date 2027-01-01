//! The bar at the right of a page. Coffee can draw one, but only as tall as what is scrolled, and a page is
//! scrolled up to the top of the window. This is AppKit's own, beside no more than what can be seen below the
//! toolbar.
//!
//! After NativeGPUI, which is under the MIT licence; it is in `sidebar/LICENSE`.

use std::cell::Cell;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use coffee::{Cx, Node, col, native, pt};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSEvent, NSScrollView, NSView, NSViewBoundsDidChangeNotification};
use objc2_foundation::{NSNotificationCenter, NSPoint, NSRect, NSSize};

use crate::shell;

/// How wide a strip there is for it.
const WIDTH: f32 = 16.;
const FLASH_EVERY: Duration = Duration::from_millis(500);

thread_local! {
    /// The one that is on screen, for as long as Coffee has it.
    static SHOWN: Cell<*const ScrollBar> = const { Cell::new(std::ptr::null()) };
}

/// The bar at the right of what has the key `page`, from below the toolbar on.
pub fn beside_page(cx: &mut Cx) -> Node {
    let made = native::keyed("page-bar", || {
        let main = MainThreadMarker::new().expect("windows are drawn on the main thread");
        Retained::into_raw(ScrollBar::new(main)).cast()
    });
    if made.is_null() {
        return col();
    }
    let scroll = cx.scroll("page");
    // SAFETY: It is the one made above, for as long as the window has it.
    let bar = unsafe { &*made.cast::<ScrollBar>() };
    SHOWN.set(bar);
    bar.follow(&scroll);
    // How tall the page is now is only known once it is drawn.
    coffee::on_main(follow_page);
    unsafe { native::view(made) }.absolute().top(shell::top()).right(0).bottom(0).w(WIDTH)
}

/// Has it go along with the page.
pub fn follow_page(cx: &mut Cx) {
    // SAFETY: It is taken out of there when it goes away.
    if let Some(bar) = unsafe { SHOWN.get().as_ref() } {
        bar.follow(&cx.scroll("page"));
    }
}

struct Ivars {
    syncing: Cell<bool>,
    shown: Cell<bool>,
    flashed: Cell<Option<Instant>>,
}

define_class!(
    #[unsafe(super(NSScrollView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireScrollBar"]
    #[ivars = Ivars]
    struct ScrollBar;

    impl ScrollBar {
        /// Only the bar takes clicks, not what is beside it.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, at: NSPoint) -> *mut NSView {
            let hit: *mut NSView = unsafe { msg_send![super(self), hitTest: at] };
            // SAFETY: AppKit gives one of the views in here, or none.
            let Some(view) = (unsafe { hit.as_ref() }) else {
                return hit;
            };
            let on_it = self.verticalScroller().is_some_and(|bar| view.isDescendantOf(&bar));
            if on_it { hit } else { null_mut() }
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            if let Some(next) = unsafe { self.nextResponder() } {
                next.scrollWheel(event);
            }
        }

        #[unsafe(method(clipMoved))]
        fn clip_moved(&self) {
            if !self.ivars().syncing.get() {
                let y = self.contentView().bounds().origin.y as f32;
                shell::later(move |_, cx| cx.scroll_to("page", pt(0., y), false));
            }
        }
    }
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireScrollDocument"]
    struct Document;

    impl Document {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

impl ScrollBar {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars {
            syncing: Cell::new(false),
            shown: Cell::new(false),
            flashed: Cell::new(None),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setDrawsBackground(false);
        this.setAutohidesScrollers(true);
        let document: Retained<Document> = unsafe { msg_send![Document::alloc(main), initWithFrame: NSRect::ZERO] };
        this.setDocumentView(Some(&document));
        let clip = this.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        // SAFETY: The method is there, and the centre lets go of the view by itself when that goes away.
        unsafe {
            NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
                &this,
                sel!(clipMoved),
                Some(NSViewBoundsDidChangeNotification),
                Some(&clip),
            );
        }
        this
    }

    /// Goes by how much taller the page is than what there is of it to see, and by how far it is scrolled.
    fn follow(&self, scroll: &coffee::Scroll) {
        if scroll.viewport.h > 0. {
            let room = (WIDTH, scroll.viewport.h - shell::top());
            self.fit(room, (scroll.content.h - scroll.viewport.h).max(0.), scroll.offset.y);
        }
    }

    fn fit(&self, room: (f32, f32), over: f32, at: f32) {
        let own = self.ivars();
        own.syncing.set(true);
        self.setHasVerticalScroller(over >= 1.);
        let content = NSSize::new(room.0.into(), (room.1 + over.max(0.)).into());
        if let Some(document) = self.documentView().filter(|document| document.frame().size != content) {
            document.setFrameSize(content);
        }
        let clip = self.contentView();
        let to = NSPoint::new(0., at.clamp(0., over.max(0.)).into());
        if (clip.bounds().origin.y - to.y).abs() > 0.1 {
            clip.scrollToPoint(to);
            self.reflectScrolledClipView(&clip);
            // Each time has AppKit look for the cursors of the whole window again.
            let due = own.flashed.get().is_none_or(|at| at.elapsed() >= FLASH_EVERY);
            if own.shown.get() && due {
                self.flashScrollers();
                own.flashed.set(Some(Instant::now()));
            }
        }
        own.syncing.set(false);
        own.shown.set(true);
    }
}

impl Drop for ScrollBar {
    fn drop(&mut self) {
        // There may be another by now, as in a window that was opened since.
        if std::ptr::eq(SHOWN.get(), self) {
            SHOWN.set(std::ptr::null());
        }
    }
}
