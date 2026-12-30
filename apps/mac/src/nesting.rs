//! Dragging pages into others in the sidebar. NativeGPUI has rows change places with their
//! neighbours only, and turns every other drop away. So what it has AppKit ask is asked here first,
//! and it hears of no more than the drops that it can do.

use std::cell::RefCell;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, ProtocolObject, Sel};
use objc2::{Message, msg_send, sel};
use objc2_app_kit::{
    NSDragOperation, NSDraggingInfo, NSOutlineView, NSOutlineViewDropOnItemIndex, NSView, NSWindow,
};
use objc2_foundation::{NSInteger, NSString};

/// What NativeGPUI calls the rows that it puts on the pasteboard, by their number.
const ROW: &str = "com.native-gpui.sidebar-row";
const ONTO: NSInteger = NSOutlineViewDropOnItemIndex as NSInteger;

type Info = ProtocolObject<dyn NSDraggingInfo>;
type Ask<T> = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    &NSOutlineView,
    &Info,
    Option<&AnyObject>,
    NSInteger,
) -> T;

/// How NativeGPUI itself answers whether a row can be dropped, and drops it.
static THEIRS: OnceLock<(Ask<NSDragOperation>, Ask<Bool>)> = OnceLock::new();

/// A row of the sidebar and those in it, in their order.
#[derive(Debug, Default)]
pub struct Row {
    pub id: String,
    pub inner: Vec<Row>,
    /// Pages go into it, but nowhere in particular, and no other database does.
    pub database: bool,
}

impl Row {
    pub fn new(id: impl Into<String>, inner: impl IntoIterator<Item = Row>) -> Self {
        Self {
            id: id.into(),
            inner: inner.into_iter().collect(),
            database: false,
        }
    }
}

/// A page that was dropped where it was not before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nested {
    pub id: String,
    /// The row it goes into, which can be a group.
    pub parent: String,
    /// Before which of the rows there, or after all of them.
    pub index: Option<usize>,
}

#[derive(Default)]
struct Sidebar {
    rows: Vec<Row>,
    /// The group with the pages. Others are not for dropping.
    pages: String,
    told: Option<Box<dyn Fn(Nested)>>,
}

thread_local! {
    static SIDEBAR: RefCell<Sidebar> = RefCell::default();
}

/// To be called when there is a sidebar whose rows can be dragged.
pub fn install(pages: &str, told: impl Fn(Nested) + 'static) {
    let pages = pages.to_owned();
    SIDEBAR.set(Sidebar {
        rows: Vec::new(),
        pages,
        told: Some(Box::new(told)),
    });
    THEIRS.get_or_init(|| {
        let class = AnyClass::get(c"NGSidebarReorderSource").expect("the sidebar has been made");
        let find = |selector| {
            class
                .instance_method(selector)
                .expect("it is asked about drops")
        };
        let may = find(sel!(outlineView:validateDrop:proposedItem:proposedChildIndex:));
        let drop = find(sel!(outlineView:acceptDrop:item:childIndex:));
        // SAFETY: These are of the types that AppKit declares for these methods. Both are only
        // called on the main thread, so not before this is done.
        unsafe {
            (
                std::mem::transmute::<Imp, Ask<NSDragOperation>>(may.set_implementation(
                    std::mem::transmute::<Ask<NSDragOperation>, Imp>(may_drop),
                )),
                std::mem::transmute::<Imp, Ask<Bool>>(
                    drop.set_implementation(std::mem::transmute::<Ask<Bool>, Imp>(dropped)),
                ),
            )
        }
    });
}

/// To be called whenever the sidebar has been filled. Whether it then needs a `reload`.
pub fn fill(rows: Vec<Row>) -> bool {
    SIDEBAR.with_borrow_mut(|sidebar| {
        let first = sidebar.rows.is_empty();
        let deep = sidebar.is_deep();
        sidebar.rows = rows;
        !first && deep != sidebar.is_deep()
    })
}

/// Whether it was last filled without any pages. AppKit closes a group with nothing in it.
pub fn is_bare() -> bool {
    SIDEBAR.with_borrow(|sidebar| {
        sidebar
            .rows
            .iter()
            .any(|row| row.id == sidebar.pages && row.inner.is_empty())
    })
}

/// AppKit makes room for the arrows of pages with others in them once it has such a page, but looks
/// for one only when it loads all rows, and not while it still moves them. Those that are open stay
/// so, but none is selected after this.
pub fn reload(window: &NSWindow) {
    if let Some(outline) = outline(window) {
        outline.reloadData();
    }
}

/// The rows of the sidebar, as AppKit has them.
pub fn outline(window: &NSWindow) -> Option<Retained<NSOutlineView>> {
    window.contentView().and_then(|view| find(&view))
}

fn find(view: &NSView) -> Option<Retained<NSOutlineView>> {
    view.subviews().iter().find_map(|inner| {
        inner
            .downcast_ref::<NSOutlineView>()
            .map(Message::retain)
            .or_else(|| find(&inner))
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Answer {
    /// It only changes places, or is nothing of ours.
    Theirs,
    Never,
    /// Into the row that this path leads to, before the one at the index or after all.
    Into(Vec<usize>, Option<usize>),
}

impl Sidebar {
    /// Whether any page has others in it.
    fn is_deep(&self) -> bool {
        let mut pages = self.rows.iter().filter(|row| row.id == self.pages);
        pages.any(|row| row.inner.iter().any(|page| !page.inner.is_empty()))
    }

    fn row(&self, path: &[usize]) -> Option<&Row> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(self.rows.get(*first)?, |row, index| row.inner.get(*index))
    }

    /// Paths lead from the outermost row to the one that is meant, by their places. That of `onto`
    /// is empty below all rows, and `index` is none on a row rather than between two.
    fn answer(&self, from: &[usize], onto: &[usize], index: Option<usize>) -> Answer {
        let Some(pages) = self.rows.iter().position(|row| row.id == self.pages) else {
            return Answer::Theirs;
        };
        // The calendar and the tasks stay where they are, above the groups.
        if from.len() == 1 {
            return Answer::Never;
        }
        let Some((_, parent)) = from
            .split_last()
            .filter(|_| from[0] == pages && from.len() > 1)
        else {
            return Answer::Theirs;
        };
        let is_database = |path| self.row(path).is_some_and(|row| row.database);
        match onto {
            // Above the group, by the calendar and the tasks, that is before all pages.
            [] if index.is_some_and(|index| index <= pages) => Answer::Into(vec![pages], Some(0)),
            [] => Answer::Into(vec![pages], Some(self.rows[pages].inner.len())),
            [group, ..] if *group != pages => Answer::Never,
            _ if onto.starts_with(from) => Answer::Never,
            _ if is_database(onto) && (index.is_some() || is_database(from)) => Answer::Never,
            [_] if index.is_none() => Answer::Into(vec![pages], Some(0)),
            _ if onto == parent && index.is_some() => Answer::Theirs,
            // It is in there already.
            _ if onto == parent => Answer::Never,
            _ => Answer::Into(onto.to_vec(), index),
        }
    }
}

/// Where a row is, from the outermost it is in.
fn path(outline: &NSOutlineView, item: &AnyObject) -> Option<Vec<usize>> {
    // SAFETY: The items are the outline's own.
    let place = |item: &AnyObject| unsafe { outline.childIndexForItem(item) };
    let mut path = vec![usize::try_from(place(item)).ok()?];
    let mut outer = unsafe { outline.parentForItem(Some(item)) };
    while let Some(item) = outer {
        path.push(usize::try_from(place(&item)).ok()?);
        outer = unsafe { outline.parentForItem(Some(&item)) };
    }
    path.reverse();
    Some(path)
}

fn at(outline: &NSOutlineView, path: &[usize]) -> Option<Retained<AnyObject>> {
    let mut item = None;
    for index in path {
        // SAFETY: As above.
        item = Some(unsafe { outline.child_ofItem(*index as NSInteger, item.as_deref()) }?);
    }
    item
}

/// The row that is being dragged, if it is one.
fn dragged(outline: &NSOutlineView, info: &Info) -> Option<Vec<usize>> {
    let number = info
        .draggingPasteboard()
        .stringForType(&NSString::from_str(ROW))?;
    let number: u64 = number.to_string().parse().ok()?;
    let item = (0..outline.numberOfRows())
        .filter_map(|row| outline.itemAtRow(row))
        .find(|item| {
            // SAFETY: NativeGPUI has numbers for items. They are signed there, but not on the pasteboard.
            let own: u64 = unsafe { msg_send![&**item, unsignedLongLongValue] };
            own == number
        })?;
    path(outline, &item)
}

fn answer(
    outline: &NSOutlineView,
    info: &Info,
    item: Option<&AnyObject>,
    index: NSInteger,
) -> (Vec<usize>, Answer) {
    let Some(from) = dragged(outline, info) else {
        return (Vec::new(), Answer::Theirs);
    };
    let Some(onto) = item.map_or(Some(Vec::new()), |item| path(outline, item)) else {
        return (from, Answer::Never);
    };
    let index = usize::try_from(index).ok();
    let answer = SIDEBAR.with_borrow(|sidebar| sidebar.answer(&from, &onto, index));
    (from, answer)
}

unsafe extern "C-unwind" fn may_drop(
    this: &AnyObject,
    selector: Sel,
    outline: &NSOutlineView,
    info: &Info,
    item: Option<&AnyObject>,
    index: NSInteger,
) -> NSDragOperation {
    match answer(outline, info, item, index).1 {
        Answer::Theirs => unsafe { (THEIRS.wait().0)(this, selector, outline, info, item, index) },
        Answer::Never => NSDragOperation::empty(),
        Answer::Into(path, index) => {
            let Some(item) = at(outline, &path) else {
                return NSDragOperation::empty();
            };
            let index = index.map_or(ONTO, |index| index as NSInteger);
            unsafe { outline.setDropItem_dropChildIndex(Some(&item), index) };
            NSDragOperation::Move
        }
    }
}

unsafe extern "C-unwind" fn dropped(
    this: &AnyObject,
    selector: Sel,
    outline: &NSOutlineView,
    info: &Info,
    item: Option<&AnyObject>,
    index: NSInteger,
) -> Bool {
    let (from, answer) = answer(outline, info, item, index);
    match answer {
        Answer::Theirs => unsafe { (THEIRS.wait().1)(this, selector, outline, info, item, index) },
        Answer::Never => Bool::NO,
        Answer::Into(onto, index) => SIDEBAR.with_borrow(|sidebar| {
            let (Some(row), Some(parent), Some(told)) =
                (sidebar.row(&from), sidebar.row(&onto), &sidebar.told)
            else {
                return Bool::NO;
            };
            told(Nested {
                id: row.id.clone(),
                parent: parent.id.clone(),
                index,
            });
            Bool::YES
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_go_into_others_but_not_into_themselves() {
        let page = |id: &str| Row::new(id, []);
        let sidebar = Sidebar {
            rows: vec![
                Row::new("favourites", [page("star")]),
                Row::new("pages", [Row::new("a", [page("b"), page("c")]), page("d")]),
                Row::new("more", [page("bin")]),
            ],
            pages: "pages".into(),
            told: None,
        };
        assert_eq!(sidebar.row(&[1, 0, 1]).unwrap().id, "c");
        assert!(sidebar.is_deep());
        let (a, b, d) = ([1, 0], [1, 0, 0], [1, 1]);
        let into = |path: &[usize], index| Answer::Into(path.to_vec(), index);
        // Onto a page, whether or not there are others in it.
        assert_eq!(sidebar.answer(&d, &a, None), into(&a, None));
        assert_eq!(sidebar.answer(&a, &d, None), into(&d, None));
        // Between those of another page, and out again.
        assert_eq!(sidebar.answer(&d, &a, Some(1)), into(&a, Some(1)));
        assert_eq!(sidebar.answer(&b, &[1], Some(2)), into(&[1], Some(2)));
        assert_eq!(sidebar.answer(&b, &[1], None), into(&[1], Some(0)));
        assert_eq!(sidebar.answer(&b, &[], None), into(&[1], Some(2)));
        // Among its neighbours.
        assert_eq!(sidebar.answer(&a, &[1], Some(2)), Answer::Theirs);
        assert_eq!(sidebar.answer(&b, &a, None), Answer::Never);
        for own in [&a[..], &b[..]] {
            assert_eq!(sidebar.answer(&a, own, None), Answer::Never);
        }
        // Databases go into pages, and only pages into databases.
        let base = |id: &str, inner| Row {
            database: true,
            ..Row::new(id, inner)
        };
        let sidebar = Sidebar {
            rows: vec![Row::new(
                "pages",
                [
                    page("a"),
                    base("b", vec![base("c", vec![])]),
                    base("d", vec![]),
                ],
            )],
            pages: "pages".into(),
            told: None,
        };
        let (a, b, c, d) = ([0, 0], [0, 1], [0, 1, 0], [0, 2]);
        assert_eq!(sidebar.answer(&a, &d, None), into(&d, None));
        assert_eq!(sidebar.answer(&a, &b, Some(0)), Answer::Never);
        assert_eq!(sidebar.answer(&b, &d, None), Answer::Never);
        assert_eq!(sidebar.answer(&d, &b, Some(1)), Answer::Never);
        assert_eq!(sidebar.answer(&d, &a, None), into(&a, None));
        assert_eq!(sidebar.answer(&c, &[], None), into(&[0], Some(3)));
    }

    #[test]
    fn other_groups_are_left_alone() {
        let page = |id: &str| Row::new(id, []);
        let sidebar = Sidebar {
            rows: vec![
                Row::new("favourites", [page("star")]),
                Row::new("pages", [page("a"), page("d")]),
                Row::new("more", [page("bin")]),
            ],
            pages: "pages".into(),
            told: None,
        };
        let d = [1, 1];
        // Neither the favourites nor the bin.
        assert_eq!(sidebar.answer(&d, &[0], Some(0)), Answer::Never);
        assert_eq!(sidebar.answer(&d, &[2, 0], None), Answer::Never);
        assert_eq!(sidebar.answer(&[0, 0], &d, None), Answer::Theirs);
    }

    #[test]
    fn what_is_in_no_group_stays_there() {
        let page = |id: &str| Row::new(id, []);
        let sidebar = Sidebar {
            rows: vec![
                page("calendar"),
                page("tasks"),
                Row::new("pages", [page("a"), page("b")]),
            ],
            pages: "pages".into(),
            told: None,
        };
        let b = [2, 1];
        assert_eq!(sidebar.answer(&[0], &[], Some(2)), Answer::Never);
        assert_eq!(sidebar.answer(&[0], &b, None), Answer::Never);
        assert_eq!(sidebar.answer(&b, &[1], None), Answer::Never);
        // Between the two, the nearest place for a page is before all others.
        assert_eq!(
            sidebar.answer(&b, &[], Some(1)),
            Answer::Into(vec![2], Some(0))
        );
        assert_eq!(
            sidebar.answer(&b, &[], None),
            Answer::Into(vec![2], Some(2))
        );
    }
}
