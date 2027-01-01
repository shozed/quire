//! Dragging rows to other places among their neighbours. What goes into another page is asked for in
//! `nesting` first.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{
    NSDragOperation, NSDraggingInfo, NSOutlineView, NSOutlineViewDropOnItemIndex, NSPasteboardItem, NSPasteboardWriting,
};
use objc2_foundation::{NSInteger, NSString, ns_string};

use super::{Shared, Told};

/// What a row is on the pasteboard, by its number.
pub const ROW: &str = "co.shoze.quire.sidebar-row";

fn dragged_key(info: &ProtocolObject<dyn NSDraggingInfo>) -> Option<u64> {
    let text = info.draggingPasteboard().stringForType(ns_string!(ROW))?;
    text.to_string().parse().ok()
}

fn drop_target(
    shared: &Shared,
    outline: &NSOutlineView,
    info: &ProtocolObject<dyn NSDraggingInfo>,
    item: Option<&AnyObject>,
    index: NSInteger,
) -> Option<(Option<u64>, usize)> {
    if index != NSOutlineViewDropOnItemIndex as NSInteger {
        return Some((item.map(Shared::key_of_item), index.max(0) as usize));
    }
    let key = Shared::key_of_item(item?);
    let model = shared.model.borrow();
    if model.node(key)?.group {
        return Some((Some(key), 0));
    }
    let parent = model.parent_key(key);
    let at = model.child_keys(parent).position(|other| other == key)?;
    let rect = outline.rectOfRow(unsafe { outline.rowForItem(item) });
    let point = outline.convertPoint_fromView(info.draggingLocation(), None);
    let below = point.y > rect.origin.y + rect.size.height / 2.;
    Some((parent, at + usize::from(below)))
}

pub(super) fn pasteboard_item(
    shared: &Shared,
    item: &AnyObject,
) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
    let key = Shared::key_of_item(item);
    if !shared.node_is(key, |node| !node.group) {
        return None;
    }
    let entry = NSPasteboardItem::new();
    entry.setString_forType(&NSString::from_str(&key.to_string()), ns_string!(ROW));
    Some(ProtocolObject::from_retained(entry))
}

pub fn may_drop(
    shared: &Shared,
    outline: &NSOutlineView,
    info: &ProtocolObject<dyn NSDraggingInfo>,
    item: Option<&AnyObject>,
    index: NSInteger,
) -> NSDragOperation {
    let target = dragged_key(info).zip(drop_target(shared, outline, info, item, index));
    let Some((source, (parent, at))) = target else {
        return NSDragOperation::empty();
    };
    if shared.model.borrow().parent_key(source) != parent {
        return NSDragOperation::empty();
    }
    let parent = parent.map(|key| shared.item(key));
    unsafe { outline.setDropItem_dropChildIndex(parent.as_deref(), at as NSInteger) };
    NSDragOperation::Move
}

pub fn dropped(
    shared: &Shared,
    outline: &NSOutlineView,
    info: &ProtocolObject<dyn NSDraggingInfo>,
    item: Option<&AnyObject>,
    index: NSInteger,
) -> bool {
    let (Some(source), Ok(index)) = (dragged_key(info), usize::try_from(index)) else {
        return false;
    };
    let parent = item.map(Shared::key_of_item);
    let from = shared.model.borrow().child_keys(parent).position(|key| key == source);
    let Some(from) = from else {
        return false;
    };
    // AppKit's index counts the dragged row; the moves count the list without it.
    let to = index.saturating_sub(usize::from(index > from));
    if to == from {
        return true;
    }
    if !shared.model.borrow_mut().move_child(parent, from, to) {
        return false;
    }
    let inside = parent.map(|key| shared.item(key));
    unsafe {
        outline.moveItemAtIndex_inParent_toIndex_inParent(
            from as NSInteger,
            inside.as_deref(),
            to as NSInteger,
            inside.as_deref(),
        );
    }
    let model = shared.model.borrow();
    shared.tell(Told::Moved {
        id: model.id_for(source).unwrap_or_default(),
        parent: parent.and_then(|key| model.id_for(key)),
        index: to,
    });
    true
}
