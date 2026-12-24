//! Icons and text for the views that AppKit draws: the tabs, and lists to pick from.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSFontWeight, NSFontWeightBold,
    NSFontWeightRegular, NSForegroundColorAttributeName, NSGraphicsContext, NSImage,
    NSImageSymbolConfiguration, NSLineBreakMode, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSStringDrawing,
};
use objc2_foundation::{NSDictionary, NSPoint, NSRect, NSSize, NSString};
use quire_core::store::{Node, Workspace};

#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Symbol(&'static str),
    Emoji(String),
    Picture(PathBuf),
    /// A letter or two, where no symbol says it better.
    Letters(&'static str),
}

/// The icon of a page, or the symbol that stands for one.
pub fn icon_of(node: &Node, workspace: &Workspace) -> Icon {
    match &node.look.icon {
        Some(icon) if icon.contains('/') => Icon::Picture(workspace.root().join(icon)),
        Some(icon) => Icon::Emoji(icon.clone()),
        None if node.is_database() => Icon::Symbol("tablecells"),
        None => Icon::Symbol("doc.text"),
    }
}

pub fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width.max(0.), height.max(0.)))
}

pub fn contains(rect: NSRect, point: NSPoint) -> bool {
    (rect.origin.x..rect.origin.x + rect.size.width).contains(&point.x)
        && (rect.origin.y..rect.origin.y + rect.size.height).contains(&point.y)
}

pub type Look = Retained<NSDictionary<NSString, AnyObject>>;

pub fn attributes(size: f64, color: &NSColor) -> Look {
    weighted(size, unsafe { NSFontWeightRegular }, color)
}

fn weighted(size: f64, weight: NSFontWeight, color: &NSColor) -> Look {
    let style = NSMutableParagraphStyle::new();
    style.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    let font = NSFont::systemFontOfSize_weight(size, weight);
    let keys = unsafe {
        [
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSParagraphStyleAttributeName,
        ]
    };
    let values: [&AnyObject; 3] = [font.as_ref(), color.as_ref(), style.as_ref()];
    NSDictionary::from_slices(&keys, &values)
}

pub fn symbol(name: &str, points: f64, color: &NSColor) -> Option<Retained<NSImage>> {
    let weight = unsafe { NSFontWeightRegular };
    let size = NSImageSymbolConfiguration::configurationWithPointSize_weight(points, weight);
    let tint = NSImageSymbolConfiguration::configurationWithHierarchicalColor(color);
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?
        .imageWithSymbolConfiguration(&size.configurationByApplyingConfiguration(&tint))
}

/// Draws icons, and keeps the pictures among them from being read again each time.
#[derive(Default)]
pub struct Icons(RefCell<HashMap<PathBuf, Option<Retained<NSImage>>>>);

impl Icons {
    /// Draws one in the middle of a square, beside text of the size `points`.
    pub fn draw(&self, icon: &Icon, into: NSRect, points: f64, color: &NSColor) {
        let side = into.size.width;
        let write = |text: &str, look: &Look| {
            let text = NSString::from_str(text);
            let size = unsafe { text.sizeWithAttributes(Some(look)) };
            let x = into.origin.x + (side - size.width) / 2.;
            let y = into.origin.y + (side - size.height) / 2.;
            unsafe { text.drawAtPoint_withAttributes(NSPoint::new(x, y), Some(look)) };
        };
        let image = match icon {
            Icon::Emoji(emoji) => return write(emoji, &attributes(points, color)),
            Icon::Letters(letters) => {
                let bold = unsafe { NSFontWeightBold };
                return write(letters, &weighted(points - 2., bold, color));
            }
            Icon::Symbol(name) => symbol(name, points - 0.5, color),
            Icon::Picture(path) => {
                let mut pictures = self.0.borrow_mut();
                let load = || {
                    let path = NSString::from_str(&path.to_string_lossy());
                    NSImage::initWithContentsOfFile(NSImage::alloc(), &path)
                };
                pictures.entry(path.clone()).or_insert_with(load).clone()
            }
        };
        let Some(image) = image else {
            return;
        };
        let size = image.size();
        let is_picture = matches!(icon, Icon::Picture(_));
        // Symbols keep their size; pictures fill the square, with what does not fit cut off.
        let (across, down) = (side / size.width, side / size.height);
        let scale = if is_picture { across.max(down) } else { across.min(down).min(1.) };
        let (width, height) = (size.width * scale, size.height * scale);
        let at = rect(
            into.origin.x + (side - width) / 2.,
            into.origin.y + (side - height) / 2.,
            width,
            height,
        );
        NSGraphicsContext::saveGraphicsState_class();
        if is_picture {
            let radius = side * 0.19;
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(into, radius, radius).addClip();
        }
        image.drawInRect(at);
        NSGraphicsContext::restoreGraphicsState_class();
    }
}
