//! What comes up next, at the end of the row of Home in the sidebar. NativeGPUI has a place for a number
//! there, and this looks like it, but it is in words.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSFont, NSLineBreakMode, NSTableCellView, NSTextField,
    NSView,
};
use objc2_foundation::{NSPoint, NSString};

use crate::agenda::Next;
use crate::ink::rect;

/// To the name of the row, and between the two parts of this.
const GAP: f64 = 10.;
const BETWEEN: f64 = 6.;
/// Less than this of a title says nothing.
const LEAST: f64 = 24.;

struct EndIvars {
    what: Retained<NSTextField>,
    when: Retained<NSTextField>,
    next: RefCell<Option<Next>>,
}

define_class!(
    /// It is as large as the row, as only AppKit knows when that changes.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireRowEnd"]
    #[ivars = EndIvars]
    struct End;

    impl End {
        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            self.arrange();
        }

        /// The row below is what is clicked.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }

    unsafe impl NSObjectProtocol for End {}
);

impl End {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let label = || {
            let label = NSTextField::labelWithString(&NSString::new(), main);
            label.setUsesSingleLineMode(true);
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            label.setFont(Some(&NSFont::systemFontOfSize(NSFont::smallSystemFontSize())));
            label.setTextColor(Some(&NSColor::secondaryLabelColor()));
            label
        };
        let this = Self::alloc(main).set_ivars(EndIvars {
            what: label(),
            when: label(),
            next: RefCell::default(),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.addSubview(&this.ivars().what);
        this.addSubview(&this.ivars().when);
        this.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        this
    }

    fn show(&self, next: &Next) {
        if self.ivars().next.borrow().as_ref() != Some(next) {
            let EndIvars { what, when, .. } = self.ivars();
            what.setStringValue(&NSString::from_str(&next.title));
            when.setStringValue(&NSString::from_str(next.brief()));
            self.ivars().next.replace(Some(next.clone()));
        }
        self.setNeedsLayout(true);
    }

    /// When it is is always there. What it is gets the room that is left beside the name.
    fn arrange(&self) {
        let EndIvars { what, when, .. } = self.ivars();
        let size = self.bounds().size;
        let cell = unsafe { self.superview() };
        let cell = cell.and_then(|cell| cell.downcast::<NSTableCellView>().ok());
        let name = cell.and_then(|cell| unsafe { cell.textField() });
        let from = name.map_or(0., |name| name.frame().origin.x + name.fittingSize().width + GAP);
        let put = |label: &NSTextField, right: f64| {
            let own = label.fittingSize();
            let wide = own.width.min(right - from).max(0.);
            let y = ((size.height - own.height) / 2.).round();
            label.setFrame(rect(right - wide, y, wide, own.height));
            right - wide
        };
        let left = put(when, size.width);
        let room = left - BETWEEN - from;
        what.setHidden(room < LEAST.min(what.fittingSize().width));
        put(what, left - BETWEEN);
    }
}

/// Has a row say this at its end, or nothing. AppKit uses what it has made for one row for others too.
pub fn show(cell: &NSView, next: Option<&Next>) {
    let there = cell
        .subviews()
        .iter()
        .find_map(|view| view.downcast::<End>().ok());
    let Some(next) = next else {
        if let Some(end) = there {
            end.removeFromSuperview();
            cell.setToolTip(None);
        }
        return;
    };
    let end = there.unwrap_or_else(|| {
        let end = End::new(cell.mtm());
        end.setFrame(cell.bounds());
        cell.addSubview(&end);
        end
    });
    end.show(next);
    cell.setToolTip(Some(&NSString::from_str(&next.full())));
}
