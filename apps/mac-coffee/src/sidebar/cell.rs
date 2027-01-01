//! What is in a row: a symbol, if it has one, and a title.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{ClassType, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSColor, NSImage, NSImageAlignment, NSImageScaling, NSImageView, NSLineBreakMode, NSOutlineView, NSTableCellView,
    NSTextField, NSUserInterfaceItemIdentification, NSView,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSProcessInfo, NSString, ns_string};

use super::Shared;
use super::model::Node;
use crate::emblem;

const GROUP_BASELINE_DROP: f64 = 2.0;
const INACTIVE_LABEL_ALPHA: f64 = 0.47;

define_class!(
    #[unsafe(super(NSTableCellView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NGSidebarCell"]
    /// Whether it is the name of a group.
    #[ivars = bool]
    struct Cell;

    impl Cell {
        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            // AppKit restyles a group row's label on display, so this reapplies after every layout.
            if *self.ivars() && let Some(title) = unsafe { self.textField() } {
                let at = title.frame().origin;
                title.setFrameOrigin(NSPoint::new(at.x, at.y - GROUP_BASELINE_DROP));
                title.setTextColor(Some(&NSColor::tertiaryLabelColor()));
            }
        }
    }
);

fn make(main: MainThreadMarker, identifier: &NSString, group: bool, icon: bool) -> Retained<Cell> {
    let cell: Retained<Cell> = unsafe { msg_send![super(Cell::alloc(main).set_ivars(group)), init] };
    cell.setIdentifier(Some(identifier));
    let title = NSTextField::labelWithString(ns_string!(""), main);
    title.setUsesSingleLineMode(true);
    title.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    cell.addSubview(&title);
    unsafe { cell.setTextField(Some(&title)) };
    if icon {
        let icon = NSImageView::new(main);
        icon.setImageScaling(NSImageScaling::ScaleProportionallyDown);
        icon.setImageAlignment(NSImageAlignment::AlignCenter);
        cell.addSubview(&icon);
        unsafe { cell.setImageView(Some(&icon)) };
    }
    cell
}

/// Before macOS 27, AppKit left the names of rows as they were in a window that is not in use.
fn label_fades_itself() -> bool {
    static SELF_FADE: OnceLock<bool> = OnceLock::new();
    *SELF_FADE.get_or_init(|| NSProcessInfo::processInfo().operatingSystemVersion().majorVersion < 27)
}

fn tint(cell: &Cell, selected: bool, key: bool) {
    let Some(title) = (unsafe { cell.textField() }) else {
        return;
    };
    let fade = label_fades_itself() && !key && !cell.ivars();
    let color = match fade && selected {
        // An explicit colour loses the accent AppKit substitutes on a selected row.
        true => NSColor::controlAccentColor(),
        false => NSColor::labelColor(),
    };
    let color = if fade { color.colorWithAlphaComponent(INACTIVE_LABEL_ALPHA) } else { color };
    title.setTextColor(Some(&color));
}

pub(super) fn tint_rows(outline: &NSOutlineView) {
    let key = is_key(outline);
    for row in 0..outline.numberOfRows() {
        let view = outline.viewAtColumn_row_makeIfNecessary(0, row, false);
        if let Some(view) = view.filter(|view| view.isKindOfClass(Cell::class())) {
            let cell = unsafe { Retained::cast_unchecked::<Cell>(view) };
            tint(&cell, outline.isRowSelected(row), key);
        }
    }
}

fn is_key(view: &NSOutlineView) -> bool {
    view.window().is_some_and(|window| window.isKeyWindow())
}

fn image_of(name: &str) -> Option<Retained<NSImage>> {
    let symbol = || NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None);
    emblem::image(name).or_else(symbol)
}

fn fill(cell: &Cell, node: &Node) {
    if let Some(title) = unsafe { cell.textField() } {
        let wanted = NSString::from_str(&node.title);
        if title.stringValue() != wanted {
            title.setStringValue(&wanted);
        }
    }
    if let Some(view) = unsafe { cell.imageView() } {
        view.setImage(node.symbol.as_deref().and_then(image_of).as_deref());
    }
    cell.setNeedsLayout(true);
}

pub(super) fn row_view(shared: &Shared, outline: &NSOutlineView, item: &AnyObject) -> Option<Retained<NSView>> {
    let model = shared.model.borrow();
    let node = model.node(Shared::key_of_item(item))?;
    // One identifier per row shape: a recycled cell keeps its subviews and whether it is a group.
    let icon = !node.group && node.symbol.is_some();
    let identifier = match (node.group, icon) {
        (true, _) => ns_string!("NGSidebarGroupRow"),
        (false, true) => ns_string!("NGSidebarIconRow"),
        (false, false) => ns_string!("NGSidebarPlainRow"),
    };
    let cell = match unsafe { outline.makeViewWithIdentifier_owner(identifier, Some(outline)) } {
        Some(view) => unsafe { Retained::cast_unchecked::<Cell>(view) },
        None => make(outline.mtm(), identifier, node.group, icon),
    };
    fill(&cell, node);
    let row = unsafe { outline.rowForItem(Some(item)) };
    tint(&cell, outline.isRowSelected(row), is_key(outline));
    Some(Retained::into_super(Retained::into_super(cell)))
}
