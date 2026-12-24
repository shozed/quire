//! Emoji where the sidebar has its icons. It takes only the names of system symbols for those, and
//! asks AppKit for them, so AppKit is taught names for emoji as well. In the title an emoji would
//! hop, as AppKit draws it a little higher in the row that is selected.

use std::sync::OnceLock;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{ClassType, sel};
use objc2_app_kit::{NSFont, NSFontAttributeName, NSImage, NSStringDrawing};
use objc2_foundation::{NSDictionary, NSRect, NSString};

/// What the names of emoji start with. No symbol has a colon in its name.
const EMOJI: &str = "emoji:";
/// As large as in the text beside it.
const SIZE: f64 = 13.;

type Find = unsafe extern "C-unwind" fn(
    &AnyClass,
    Sel,
    Option<&NSString>,
    Option<&NSString>,
) -> *mut NSImage;

/// How AppKit itself finds a symbol.
static SYMBOL: OnceLock<Find> = OnceLock::new();

/// The name to give the sidebar for an emoji.
pub fn name(emoji: &str) -> String {
    format!("{EMOJI}{emoji}")
}

/// Has AppKit know these names. To be called before the sidebar is filled.
pub fn install() {
    SYMBOL.get_or_init(|| {
        let find = sel!(imageWithSystemSymbolName:accessibilityDescription:);
        let method = NSImage::class().class_method(find).expect("AppKit has had symbols since 11");
        // SAFETY: Both are of the type that AppKit declares for this method.
        unsafe {
            let own = std::mem::transmute::<Imp, Find>(method.implementation());
            // `find_any` waits for `SYMBOL`, should another thread ask right now.
            method.set_implementation(std::mem::transmute::<Find, Imp>(find_any));
            own
        }
    });
}

unsafe extern "C-unwind" fn find_any(
    class: &AnyClass,
    selector: Sel,
    name: Option<&NSString>,
    description: Option<&NSString>,
) -> *mut NSImage {
    let emoji = name.map(|name| name.to_string());
    if let Some(emoji) = emoji.as_deref().and_then(|name| name.strip_prefix(EMOJI)) {
        return Retained::autorelease_ptr(draw(emoji));
    }
    unsafe { SYMBOL.wait()(class, selector, name, description) }
}

fn draw(emoji: &str) -> Retained<NSImage> {
    let emoji = NSString::from_str(emoji);
    let font = NSFont::systemFontOfSize(SIZE);
    let value: &AnyObject = font.as_ref();
    let look = NSDictionary::from_slices(&[unsafe { NSFontAttributeName }], &[value]);
    let size = unsafe { emoji.sizeWithAttributes(Some(&look)) };
    let text = emoji.clone();
    let draw = RcBlock::new(move |bounds: NSRect| {
        unsafe { text.drawAtPoint_withAttributes(bounds.origin, Some(&look)) };
        Bool::YES
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(size, false, &draw);
    image.setAccessibilityDescription(Some(&emoji));
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_emoji_and_still_finds_symbols() {
        install();
        install();
        let find = |name: &str| {
            let name = NSString::from_str(name);
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)
        };
        let wave = find(&name("👋")).unwrap();
        assert!(!wave.isTemplate(), "or it would be drawn in one colour");
        assert!(wave.size().width > SIZE);
        assert!(find("trash").unwrap().isTemplate());
        assert!(find("no.such.symbol").is_none());
    }
}
