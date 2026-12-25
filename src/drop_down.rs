//! The menu that a button opens to pick one of several, such as a colour in the bar over a selection.
//!
//! NativeGPUI opens its menus as those of a right click, and AppKit adds AutoFill to such a menu over
//! text. This one opens below its button as that of a pop-up button does, and AppKit leaves it alone.

use std::cell::Cell;

use block2::RcBlock;
use gpui::{Bounds, Pixels};
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBezierPath, NSColor, NSControlStateValueOn, NSImage, NSMenu, NSMenuItem,
};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use native_gpui::{CheckState, MenuEntry};

/// Between the button and the menu.
const GAP: f64 = 4.;

define_class!(
    /// Keeps the tag of the row that was picked.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireDropDownPick"]
    #[ivars = Cell<Option<usize>>]
    struct Picked;

    impl Picked {
        #[unsafe(method(quirePick:))]
        fn pick(&self, item: &NSMenuItem) {
            self.ivars().set(usize::try_from(item.tag()).ok());
        }
    }
);

/// Opens the menu below `button`, in the window that has the keys, and waits until it is closed. As the
/// app goes on meanwhile, nothing of GPUI's may be borrowed.
///
/// Answers with the place of what was picked among `entries`, of which none may have a submenu.
pub fn ask(entries: &[MenuEntry], button: Bounds<Pixels>) -> Option<usize> {
    let mtm = MainThreadMarker::new()?;
    let window = NSApplication::sharedApplication(mtm).keyWindow()?;
    let page = window.contentView()?;
    let picked = Picked::alloc(mtm).set_ivars(Cell::new(None));
    let picked: Retained<Picked> = unsafe { msg_send![super(picked), init] };

    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    for (index, entry) in entries.iter().enumerate() {
        let MenuEntry::Item { title, dot: color, checked, .. } = entry else {
            menu.addItem(&NSMenuItem::separatorItem(mtm));
            continue;
        };
        let item = NSMenuItem::new(mtm);
        item.setTitle(&NSString::from_str(title));
        item.setTag(index as isize);
        item.setImage(color.map(dot).as_deref());
        // macOS 27 leaves the pictures of a menu out unless it is asked for them.
        if item.respondsToSelector(sel!(setPreferredImageVisibility:)) {
            let _: () = unsafe { msg_send![&*item, setPreferredImageVisibility: 1isize] };
        }
        if *checked == CheckState::On {
            item.setState(NSControlStateValueOn);
        }
        unsafe {
            item.setTarget(Some(picked.as_ref()));
            item.setAction(Some(sel!(quirePick:)));
        }
        menu.addItem(&item);
    }

    let place = |y: f64| {
        let y = if page.isFlipped() { y } else { page.bounds().size.height - y };
        NSPoint::new(f64::from(button.left()), y)
    };
    let high = menu.size().height;
    let below = place(f64::from(button.bottom()) + GAP);
    let lowest = window.convertPointToScreen(page.convertPoint_toView(below, None)).y - high;
    // Left to itself, it would go over the button where there is no room, and letting go of the button
    // would pick a row.
    let fits = window.screen().is_none_or(|screen| lowest >= screen.visibleFrame().origin.y);
    let corner = if fits { below } else { place(f64::from(button.top()) - GAP - high) };
    menu.popUpMenuPositioningItem_atLocation_inView(None, corner, Some(&page));
    picked.ivars().get()
}

/// As large as those of the other menus.
fn dot((red, green, blue): (u8, u8, u8)) -> Retained<NSImage> {
    const SIDE: f64 = 13.;
    let share = |byte: u8| f64::from(byte) / 255.;
    let draw = RcBlock::new(move |area: NSRect| {
        NSColor::colorWithSRGBRed_green_blue_alpha(share(red), share(green), share(blue), 1.).setFill();
        NSBezierPath::bezierPathWithOvalInRect(area).fill();
        Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(SIDE, SIDE), false, &draw)
}
