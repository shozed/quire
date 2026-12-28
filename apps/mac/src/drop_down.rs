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
    NSApplication, NSBezierPath, NSColor, NSControlStateValueOn, NSEvent, NSImage, NSMenu, NSMenuItem,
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
/// Answers with the place of what was picked among `entries`, counted as `Menu` does.
pub fn ask(entries: &[MenuEntry], button: Bounds<Pixels>) -> Option<usize> {
    let mtm = MainThreadMarker::new()?;
    let window = NSApplication::sharedApplication(mtm).keyWindow()?;
    let page = window.contentView()?;
    let picked = Picked::new(mtm);
    let menu = picked.menu(entries, &mut 0);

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

/// The same beside a row of something that looks like a menu itself.
pub fn ask_beside(entries: &[MenuEntry], row: Bounds<Pixels>) -> Option<usize> {
    let mtm = MainThreadMarker::new()?;
    let page = NSApplication::sharedApplication(mtm).keyWindow()?.contentView()?;
    let picked = Picked::new(mtm);
    let menu = picked.menu(entries, &mut 0);
    let y = f64::from(row.top());
    let y = if page.isFlipped() { y } else { page.bounds().size.height - y };
    let corner = NSPoint::new(f64::from(row.right()), y);
    menu.popUpMenuPositioningItem_atLocation_inView(None, corner, Some(&page));
    picked.ivars().get()
}

/// The same where the pointer is.
pub fn ask_here(entries: &[MenuEntry]) -> Option<usize> {
    let picked = Picked::new(MainThreadMarker::new()?);
    let menu = picked.menu(entries, &mut 0);
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
    picked.ivars().get()
}

impl Picked {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Cell::new(None));
        unsafe { msg_send![super(this), init] }
    }

    /// A menu that tells of what is picked. Its rows are counted from `next` on, depth first with
    /// separators and submenus.
    fn menu(&self, entries: &[MenuEntry], next: &mut isize) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        menu.setAutoenablesItems(false);
        for entry in entries {
            let tag = *next;
            *next += 1;
            let MenuEntry::Item { title, symbol, dot: color, checked, enabled, submenu, .. } = entry else {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                continue;
            };
            let item = NSMenuItem::new(mtm);
            item.setTitle(&NSString::from_str(title));
            item.setTag(tag);
            item.setEnabled(*enabled);
            let symbol = symbol.as_ref().and_then(|name| {
                let name = NSString::from_str(name);
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)
            });
            item.setImage(color.map(dot).or(symbol).as_deref());
            // macOS 27 leaves the pictures of a menu out unless it is asked for them.
            if item.respondsToSelector(sel!(setPreferredImageVisibility:)) {
                let _: () = unsafe { msg_send![&*item, setPreferredImageVisibility: 1isize] };
            }
            if *checked == CheckState::On {
                item.setState(NSControlStateValueOn);
            }
            if submenu.is_empty() {
                unsafe {
                    item.setTarget(Some(self.as_ref()));
                    item.setAction(Some(sel!(quirePick:)));
                }
            } else {
                item.setSubmenu(Some(&self.menu(submenu, next)));
            }
            menu.addItem(&item);
        }
        menu
    }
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
