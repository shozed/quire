//! Emoji where the sidebar has its icons. In the title an emoji would hop, as AppKit draws it a little
//! higher in the row that is selected.
//!
//! Symbols that someone chose come the same way, with or without a colour. Their names are those of the
//! icons of pages.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2_app_kit::{NSColor, NSFont, NSFontAttributeName, NSImage, NSImageSymbolConfiguration, NSStringDrawing};
use objc2_foundation::{NSDictionary, NSRect, NSString};
use quire_core::Color;
use quire_core::icon::Symbol;

use crate::colors;

/// What the names of emoji start with. No symbol has a colon in its name.
const EMOJI: &str = "emoji:";
/// As large as in the text beside it.
const SIZE: f64 = 13.;

/// The name to give the sidebar for an emoji.
pub fn name(emoji: &str) -> String {
    format!("{EMOJI}{emoji}")
}

/// What there is to see for a name, unless it is that of one of the system's symbols.
pub fn image(name: &str) -> Option<Retained<NSImage>> {
    if let Some(emoji) = name.strip_prefix(EMOJI) {
        return Some(draw(emoji));
    }
    let Symbol { name, color } = Symbol::parse(name)?;
    ink(name, color)
}

/// A symbol that has its colour already. The sidebar would have AppKit blend the colour with what is
/// behind the window, which makes it brighter than the same one on the page.
///
/// Without a colour it is that of text, as it is on the page, and not that of the symbols of pages for
/// which none was chosen.
fn ink(name: &str, color: Option<Color>) -> Option<Retained<NSImage>> {
    let color = color.map_or_else(NSColor::labelColor, colors::page_color);
    let tint = NSImageSymbolConfiguration::configurationWithHierarchicalColor(&color);
    let name = NSString::from_str(name);
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)?
        .imageWithSymbolConfiguration(&tint)?;
    image.setTemplate(false);
    Some(image)
}

/// What a colour looks like, for a menu.
pub fn dot(color: Color) -> Option<Retained<NSImage>> {
    ink("circle.fill", Some(color))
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
    fn finds_emoji_and_symbols_that_were_chosen() {
        let wave = image(&name("👋")).unwrap();
        assert!(!wave.isTemplate(), "or it would be drawn in one colour");
        assert!(wave.size().width > SIZE);
        assert!(image("trash").is_none(), "that is the system's");
        assert!(!image("symbol:trash:blue").unwrap().isTemplate(), "or it would be blended");
        assert!(!image("symbol:trash").unwrap().isTemplate(), "or it would be in the accent colour");
        assert!(image("symbol:no.such.symbol:blue").is_none());
    }
}
