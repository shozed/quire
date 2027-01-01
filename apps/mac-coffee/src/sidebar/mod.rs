//! The sidebar, which is the system's own: an outline view in a split view, beside a pane that has the view
//! that Coffee draws in.
//!
//! Most of what is in this folder comes from NativeGPUI, https://github.com/Cafekery/NativeGPUI at 63a384c,
//! under the licence beside this file. What Quire has no use for is left out.

mod cell;
mod diff;
pub mod drops;
mod model;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, Message, define_class, msg_send};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSControl, NSControlTextEditingDelegate, NSDragOperation, NSDraggingInfo, NSOutlineView,
    NSOutlineViewDataSource, NSOutlineViewDelegate, NSPasteboardWriting, NSResponder, NSScrollView,
    NSSplitViewController, NSSplitViewDidResizeSubviewsNotification, NSSplitViewItem, NSTableColumn,
    NSTableColumnResizingOptions, NSTableView, NSTableViewColumnAutoresizingStyle, NSTableViewRowSizeStyle,
    NSTableViewStyle, NSView, NSViewController, NSWindow, NSWindowDidBecomeKeyNotification,
    NSWindowDidResignKeyNotification, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSArray, NSIndexSet, NSInteger, NSKeyValueObservingOptions, NSNotification, NSNotificationCenter,
    NSNumber, NSObject, NSObjectNSKeyValueObserverRegistration, NSPoint, NSRect, NSSize, NSString, ns_string,
};
use objc2_quartz_core::CAAutoresizingMask;

use self::diff::{apply_diff, plan_diff, reveal};
use self::model::{Model, Node};
use crate::pull_down::PullDown;
use crate::{nesting, tiles};

pub use self::model::key_of;

pub const WIDTH: f64 = 236.;
const LEAST: f64 = 180.;
const MOST: f64 = 420.;
/// What there is of the page at the least.
const PAGE: f64 = 460.;

/// A row, or a group of them.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub symbol: Option<String>,
    pub group: bool,
    pub children: Vec<Item>,
}

impl Item {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self { id: id.into(), title: title.into(), symbol: None, group: false, children: Vec::new() }
    }

    pub fn group(id: &str, title: &str, children: impl IntoIterator<Item = Item>) -> Self {
        Self { group: true, children: children.into_iter().collect(), ..Self::new(id, title) }
    }

    pub fn symbol(self, name: impl Into<String>) -> Self {
        Self { symbol: Some(name.into()), ..self }
    }
}

/// What the sidebar leaves to the page, in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: f64,
    pub top: f64,
    pub hidden: bool,
}

/// What someone did there.
#[derive(Clone, Debug, PartialEq)]
pub enum Told {
    Picked(String),
    Unfolded(String, bool),
    /// A page has gone to another place among its neighbours.
    Moved { id: String, parent: Option<String>, index: usize },
    Laid(Insets),
}

pub struct Shared {
    model: RefCell<Model>,
    interned: RefCell<HashMap<u64, Retained<NSNumber>>>,
    told: Rc<dyn Fn(Told)>,
    suppress: Cell<u32>,
    expanding: Cell<u32>,
    outline: Retained<NSOutlineView>,
}

impl Shared {
    // NSOutlineView tracks items by identity, so each key keeps one NSNumber.
    fn item(&self, key: u64) -> Retained<AnyObject> {
        let mut interned = self.interned.borrow_mut();
        let number = interned.entry(key).or_insert_with(|| NSNumber::new_i64(key as i64)).clone();
        unsafe { Retained::cast_unchecked::<AnyObject>(number) }
    }

    pub fn key_of_item(item: &AnyObject) -> u64 {
        let raw: i64 = unsafe { msg_send![item, longLongValue] };
        raw as u64
    }

    fn item_for_id(&self, id: &str) -> Option<Retained<AnyObject>> {
        self.model.borrow().key_for_id(id).map(|key| self.item(key))
    }

    fn node_is(&self, key: u64, test: impl FnOnce(&Node) -> bool) -> bool {
        self.model.borrow().node(key).is_some_and(test)
    }

    fn id_at_row(&self, row: NSInteger) -> Option<String> {
        let item = self.outline.itemAtRow(usize::try_from(row).ok()? as NSInteger)?;
        self.model.borrow().id_for(Self::key_of_item(&item))
    }

    fn quietly(&self, change: impl FnOnce()) {
        raised(&self.suppress, change);
    }

    // The outline view tells its delegate of `expandItem:` exactly as of a click on a disclosure.
    fn expanding<R>(&self, change: impl FnOnce() -> R) -> R {
        raised(&self.expanding, change)
    }

    /// Says it once AppKit is done with what it is in the middle of.
    fn tell(&self, what: Told) {
        let told = self.told.clone();
        coffee::run_loop_soon(move || told(what));
    }
}

fn raised<R>(depth: &Cell<u32>, change: impl FnOnce() -> R) -> R {
    depth.set(depth.get() + 1);
    let result = change();
    depth.set(depth.get() - 1);
    result
}

struct State {
    scroll: Retained<NSScrollView>,
    split: Retained<NSSplitViewController>,
    /// Kept for as long as the views in them.
    _item: Retained<NSSplitViewItem>,
    _pane: Retained<Pane>,
    window: Retained<NSWindow>,
    insets: Retained<InsetObserver>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    shared: Rc<Shared>,
    _source: Retained<Source>,
    _menu: Retained<PullDown>,
}

impl Drop for State {
    fn drop(&mut self) {
        unsafe { self.window.removeObserver_forKeyPath(&self.insets, ns_string!("contentLayoutRect")) };
        let center = NSNotificationCenter::defaultCenter();
        for observer in &self.observers {
            unsafe { center.removeObserver(observer.as_ref()) };
        }
        // Rows kept past their source throw.
        let outline = &self.shared.outline;
        unsafe {
            outline.setDataSource(None);
            outline.setDelegate(None);
        }
        outline.reloadData();
    }
}

#[derive(Clone)]
pub struct Sidebar(Rc<State>);

impl Sidebar {
    /// Puts the view that Coffee draws in beside a sidebar. `menu` is what a right click on a row brings up.
    /// None if either is not there, as in tests.
    pub fn install(
        window: *mut c_void,
        view: *mut c_void,
        width: f64,
        hidden: bool,
        told: impl Fn(Told) + 'static,
        menu: impl Fn(&str) -> Option<crate::pull_down::Rows> + 'static,
    ) -> Option<Self> {
        // SAFETY: Coffee gives the window and the view that it has, or null.
        let (window, view) = unsafe { (Retained::retain(window.cast::<NSWindow>())?, Retained::retain(view.cast::<NSView>())?) };
        Some(build(window, view, width.clamp(LEAST, MOST), hidden, Rc::new(told), Rc::new(menu)))
    }

    pub fn window(&self) -> &NSWindow {
        &self.0.window
    }

    /// Gives the window the name of what is open in it.
    pub fn name(&self, title: &str) {
        let title = NSString::from_str(title);
        if self.0.window.title() != title {
            self.0.window.setTitle(&title);
        }
    }

    pub fn update(&self, items: &[Item]) {
        let state = &*self.0;
        let next = Model::build(items);
        // Model first, AppKit second: every delta call in `apply_diff` re-enters the data source.
        let plan = plan_diff(&state.shared.model.borrow(), &next);
        *state.shared.model.borrow_mut() = next;
        state.shared.expanding(|| apply_diff(state, plan));
    }

    pub fn select(&self, id: Option<&str>) {
        let state = &*self.0;
        let outline = &state.shared.outline;
        let wanted = id.and_then(|id| state.shared.model.borrow().key_for_id(id));
        let row = wanted.map_or(-1, |key| {
            state.shared.expanding(|| reveal(state, key));
            unsafe { outline.rowForItem(Some(&state.shared.item(key))) }
        });
        if row == outline.selectedRow() {
            return;
        }
        state.shared.quietly(|| match usize::try_from(row) {
            Ok(row) => {
                outline.selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(row), false);
            }
            Err(_) => unsafe { outline.deselectAll(None) },
        });
    }

    pub fn selected(&self) -> Option<String> {
        self.0.shared.id_at_row(self.0.shared.outline.selectedRow())
    }

    /// Slides it in or out.
    pub fn toggle(&self) {
        unsafe { self.0.split.toggleSidebar(None) };
    }

    pub fn expand(&self, id: &str, on: bool) {
        let shared = &self.0.shared;
        let Some(item) = shared.item_for_id(id) else {
            return;
        };
        if self.is_expanded(id) != on {
            shared.expanding(|| unsafe {
                if on {
                    shared.outline.expandItem(Some(&item));
                } else {
                    shared.outline.collapseItem(Some(&item));
                }
            });
        }
    }

    pub fn is_expanded(&self, id: &str) -> bool {
        let shared = &self.0.shared;
        shared.item_for_id(id).is_some_and(|item| unsafe { shared.outline.isItemExpanded(Some(&item)) })
    }

    /// How wide it is, whether or not it can be seen just now.
    pub fn width(&self) -> f64 {
        self.0.scroll.frame().size.width
    }
}

// ------------------------------------------------------------ the pane with the page

struct PaneShared {
    view: Retained<NSView>,
    insets: Cell<Insets>,
    told: Rc<dyn Fn(Told)>,
}

fn equal(one: NSRect, other: NSRect) -> bool {
    let near = |one: f64, other: f64| (one - other).abs() < 0.01;
    near(one.origin.x, other.origin.x)
        && near(one.origin.y, other.origin.y)
        && near(one.size.width, other.size.width)
        && near(one.size.height, other.size.height)
}

impl PaneShared {
    /// Keeps Coffee's view as large as the window, wherever the pane is. So a place in it is the same place
    /// in the window, and the glass of the sidebar has the page beneath it.
    fn align(&self, pane: &NSView) {
        let Some(content) = pane.window().and_then(|window| window.contentView()) else {
            return;
        };
        let size = content.frame().size;
        // The split item's wrapper, not the pane: in a divider drag the pane lags it by a turn.
        let host = unsafe { pane.superview() }.unwrap_or_else(|| pane.retain());
        let place = host.convertRect_toView(host.bounds(), Some(&content));
        let safe = pane.safeAreaInsets();
        // Unclipped, so the floating sidebar's glass has Coffee's view beneath it to blur.
        for view in [pane, &*host] {
            if view.clipsToBounds() {
                view.setClipsToBounds(false);
            }
        }
        let wanted = NSRect::new(NSPoint::new(-place.origin.x, -place.origin.y), size);
        if !equal(self.view.frame(), wanted) {
            self.view.setFrame(wanted);
        }
        let above = size.height - (place.origin.y + place.size.height);
        let insets = Insets {
            left: place.origin.x + safe.left,
            top: above + safe.top,
            hidden: place.origin.x <= 1.,
        };
        if self.insets.replace(insets) != insets {
            // At once, for the page to stay beside the edge while that is dragged.
            (self.told)(Told::Laid(insets));
        }
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "NGSidebarContentPane"]
    #[ivars = Rc<PaneShared>]
    struct Pane;

    impl Pane {
        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            self.ivars().align(self);
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.ivars().align(self);
        }

        #[unsafe(method(setFrameOrigin:))]
        fn set_frame_origin(&self, origin: NSPoint) {
            let _: () = unsafe { msg_send![super(self), setFrameOrigin: origin] };
            self.ivars().align(self);
        }

        // setFrame: bypasses setFrameSize: and setFrameOrigin:.
        #[unsafe(method(setFrame:))]
        fn set_frame(&self, frame: NSRect) {
            let _: () = unsafe { msg_send![super(self), setFrame: frame] };
            self.ivars().align(self);
        }
    }
);

define_class!(
    /// Hiding the toolbar moves the safe area but never resizes the pane.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NGSidebarInsetObserver"]
    #[ivars = Retained<Pane>]
    struct InsetObserver;

    unsafe impl NSObjectProtocol for InsetObserver {}

    impl InsetObserver {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe_value(&self, _: Option<&NSString>, _: *mut AnyObject, _: *mut AnyObject, _: *mut c_void) {
            self.ivars().setNeedsLayout(true);
        }
    }
);

// ------------------------------------------------------------ the rows

define_class!(
    // Never first responder, so the selected row wears the source list's unfocused pill.
    #[unsafe(super(NSOutlineView, NSTableView, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NGSidebarOutline"]
    struct Outline;

    impl Outline {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            false
        }
    }
);

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "NGSidebarReorderSource"]
    #[ivars = Rc<Shared>]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    unsafe impl NSOutlineViewDataSource for Source {
        #[unsafe(method(outlineView:numberOfChildrenOfItem:))]
        fn number_of_children(&self, _: &NSOutlineView, item: Option<&AnyObject>) -> NSInteger {
            self.ivars().model.borrow().children_of(item.map(Shared::key_of_item)).len() as NSInteger
        }

        #[unsafe(method_id(outlineView:child:ofItem:))]
        fn child(&self, _: &NSOutlineView, index: NSInteger, item: Option<&AnyObject>) -> Retained<AnyObject> {
            let shared = self.ivars();
            let key = shared.model.borrow().child_keys(item.map(Shared::key_of_item)).nth(index as usize);
            shared.item(key.unwrap_or(0))
        }

        #[unsafe(method(outlineView:isItemExpandable:))]
        fn is_expandable(&self, _: &NSOutlineView, item: &AnyObject) -> bool {
            self.ivars().node_is(Shared::key_of_item(item), |node| !node.children.is_empty())
        }

        #[unsafe(method(outlineView:validateDrop:proposedItem:proposedChildIndex:))]
        fn validate_drop(
            &self,
            outline: &NSOutlineView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            item: Option<&AnyObject>,
            index: NSInteger,
        ) -> NSDragOperation {
            nesting::may_drop(self.ivars(), outline, info, item, index)
        }

        #[unsafe(method(outlineView:acceptDrop:item:childIndex:))]
        fn accept_drop(
            &self,
            outline: &NSOutlineView,
            info: &ProtocolObject<dyn NSDraggingInfo>,
            item: Option<&AnyObject>,
            index: NSInteger,
        ) -> bool {
            nesting::dropped(self.ivars(), outline, info, item, index)
        }

        #[unsafe(method_id(outlineView:pasteboardWriterForItem:))]
        fn pasteboard_writer(
            &self,
            _: &NSOutlineView,
            item: &AnyObject,
        ) -> Option<Retained<ProtocolObject<dyn NSPasteboardWriting>>> {
            if tiles::are_in(item) { None } else { drops::pasteboard_item(self.ivars(), item) }
        }
    }

    unsafe impl NSControlTextEditingDelegate for Source {}

    unsafe impl NSOutlineViewDelegate for Source {
        #[unsafe(method(outlineView:isGroupItem:))]
        fn is_group_item(&self, _: &NSOutlineView, item: &AnyObject) -> bool {
            self.ivars().node_is(Shared::key_of_item(item), |node| node.group)
        }

        #[unsafe(method(outlineView:shouldSelectItem:))]
        fn should_select(&self, _: &NSOutlineView, item: &AnyObject) -> bool {
            !tiles::are_in(item) && self.ivars().node_is(Shared::key_of_item(item), |node| !node.group)
        }

        #[unsafe(method_id(outlineView:viewForTableColumn:item:))]
        fn view_for_item(
            &self,
            outline: &NSOutlineView,
            _: Option<&NSTableColumn>,
            item: &AnyObject,
        ) -> Option<Retained<NSView>> {
            tiles::view_for(outline, item).or_else(|| cell::row_view(self.ivars(), outline, item))
        }

        #[unsafe(method(outlineViewSelectionDidChange:))]
        fn selection_did_change(&self, _: &NSNotification) {
            let shared = self.ivars();
            cell::tint_rows(&shared.outline);
            if shared.suppress.get() == 0
                && let Some(id) = shared.id_at_row(shared.outline.selectedRow())
            {
                shared.tell(Told::Picked(id));
            }
        }

        #[unsafe(method(outlineViewItemDidExpand:))]
        fn item_did_expand(&self, note: &NSNotification) {
            self.unfolded(note, true);
        }

        #[unsafe(method(outlineViewItemDidCollapse:))]
        fn item_did_collapse(&self, note: &NSNotification) {
            self.unfolded(note, false);
        }
    }
);

impl Source {
    fn unfolded(&self, note: &NSNotification, on: bool) {
        let shared = self.ivars();
        if shared.expanding.get() > 0 {
            return;
        }
        let info = note.userInfo();
        let item: Option<Retained<AnyObject>> =
            info.and_then(|info| unsafe { msg_send![&*info, objectForKey: ns_string!("NSObject")] });
        let id = item.and_then(|item| shared.model.borrow().id_for(Shared::key_of_item(&item)));
        if let Some(id) = id {
            shared.tell(Told::Unfolded(id, on));
        }
    }
}

// ------------------------------------------------------------ putting it together

type Asked = Rc<dyn Fn(&str) -> Option<crate::pull_down::Rows>>;

fn build(
    window: Retained<NSWindow>,
    view: Retained<NSView>,
    width: f64,
    hidden: bool,
    told: Rc<dyn Fn(Told)>,
    asked: Asked,
) -> Sidebar {
    let main = MainThreadMarker::from(&*window);
    let size = window.contentView().map_or(window.frame().size, |content| content.frame().size);
    let strip = NSRect::new(NSPoint::ZERO, NSSize::new(width, size.height));
    let (outline, source, shared) = make_outline(main, strip, told.clone());

    let rows = shared.clone();
    let menu = PullDown::new(main, move || asked(&rows.id_at_row(rows.outline.clickedRow())?));
    unsafe { outline.setMenu(Some(&menu.menu())) };

    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(main), strip);
    scroll.setDocumentView(Some(&outline));
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(false);
    scroll.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );

    let beside = NSViewController::init(NSViewController::alloc(main));
    beside.setView(&scroll);
    let item = NSSplitViewItem::sidebarWithViewController(&beside);
    item.setMinimumThickness(LEAST);
    item.setMaximumThickness(MOST);
    item.setCanCollapse(true);
    item.setAllowsFullHeightLayout(true);

    let pane_shared = Rc::new(PaneShared { view: view.clone(), insets: Cell::default(), told });
    let pane = NSRect::new(NSPoint::ZERO, NSSize::new(size.width - width, size.height));
    let pane: Retained<Pane> =
        unsafe { msg_send![super(Pane::alloc(main).set_ivars(pane_shared.clone())), initWithFrame: pane] };
    pane.setWantsLayer(true);
    if let Some(layer) = pane.layer() {
        layer.setMasksToBounds(true);
    }
    let page = NSViewController::init(NSViewController::alloc(main));
    page.setView(&pane);
    let content = NSSplitViewItem::splitViewItemWithViewController(&page);
    content.setMinimumThickness(PAGE);

    let split = NSSplitViewController::init(NSSplitViewController::alloc(main));
    split.addSplitViewItem(&item);
    split.addSplitViewItem(&content);

    window.setStyleMask(window.styleMask() | NSWindowStyleMask::FullSizeContentView);
    // Opaque, AppKit shows its toolbar background again on key changes.
    window.setTitlebarAppearsTransparent(true);

    // Setting the controller takes the view out of the window, so that has to be done before.
    view.removeFromSuperview();
    view.setAutoresizingMask(NSAutoresizingMaskOptions::empty());
    window.setContentViewController(Some(&split));
    split.view().layoutSubtreeIfNeeded();
    pane.addSubview(&view);
    // The view outgrows the pane, so CA's autoresizing would apply each resize to the layer twice.
    if let Some(layer) = view.layer() {
        layer.setAutoresizingMask(CAAutoresizingMask::empty());
    }
    split.view().layoutSubtreeIfNeeded();
    pane_shared.align(&pane);
    // `setContentViewController:` reset the first responder.
    window.makeFirstResponder(Some(&*view));
    if hidden {
        item.setCollapsed(true);
        split.view().layoutSubtreeIfNeeded();
    }
    // FullSizeContentView and the content view controller each resized the window.
    window.setContentSize(size);
    split.view().layoutSubtreeIfNeeded();
    pane_shared.align(&pane);
    outline.sizeLastColumnToFit();

    let insets = InsetObserver::alloc(main).set_ivars(pane.clone());
    let insets: Retained<InsetObserver> = unsafe { msg_send![super(insets), init] };
    unsafe {
        window.addObserver_forKeyPath_options_context(
            &insets,
            ns_string!("contentLayoutRect"),
            NSKeyValueObservingOptions::empty(),
            std::ptr::null_mut(),
        );
    }
    let center = NSNotificationCenter::defaultCenter();
    let on_key = |name| {
        let shared = shared.clone();
        let block = RcBlock::new(move |_: NonNull<NSNotification>| cell::tint_rows(&shared.outline));
        unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), Some(&window), None, &block) }
    };
    let names = unsafe { [NSWindowDidBecomeKeyNotification, NSWindowDidResignKeyNotification] };
    let mut observers: Vec<_> = names.into_iter().map(on_key).collect();
    // Sliding out moves the pane without a word to it.
    let (watched, moved) = (pane.clone(), pane_shared.clone());
    let block = RcBlock::new(move |_: NonNull<NSNotification>| moved.align(&watched));
    observers.push(unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSSplitViewDidResizeSubviewsNotification),
            Some(&split.splitView()),
            None,
            &block,
        )
    });
    Sidebar(Rc::new(State { scroll, split, _item: item, _pane: pane, window, insets, observers, shared, _source: source, _menu: menu }))
}

/// The rows, without anything around them.
fn make_outline(
    main: MainThreadMarker,
    strip: NSRect,
    told: Rc<dyn Fn(Told)>,
) -> (Retained<NSOutlineView>, Retained<Source>, Rc<Shared>) {
    let outline: Retained<Outline> = unsafe { msg_send![Outline::alloc(main), initWithFrame: strip] };
    let outline: Retained<NSOutlineView> = Retained::into_super(outline);
    let column = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(main), ns_string!("NGSidebarColumn"));
    column.setMinWidth(40.);
    column.setWidth(40.);
    column.setMaxWidth(4000.);
    column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
    outline.addTableColumn(&column);
    // Not Uniform: that only redistributes on a frame change, and there is none.
    outline.setColumnAutoresizingStyle(NSTableViewColumnAutoresizingStyle::LastColumnOnlyAutoresizingStyle);
    unsafe { outline.setOutlineTableColumn(Some(&column)) };
    outline.setHeaderView(None);
    outline.setStyle(NSTableViewStyle::SourceList);
    // After `.sourceList`, never before: that style overwrites `rowHeight` and the indentation.
    outline.setRowSizeStyle(NSTableViewRowSizeStyle::Default);
    outline.setFloatsGroupRows(false);
    let shared = Rc::new(Shared {
        model: RefCell::default(),
        interned: RefCell::default(),
        told,
        suppress: Cell::new(0),
        expanding: Cell::new(0),
        outline: outline.clone(),
    });
    let source: Retained<Source> = unsafe { msg_send![super(Source::alloc(main).set_ivars(shared.clone())), init] };
    unsafe {
        outline.setDataSource(Some(ProtocolObject::from_ref(&*source)));
        outline.setDelegate(Some(ProtocolObject::from_ref(&*source)));
    }
    outline.setDraggingSourceOperationMask_forLocal(NSDragOperation::Move, true);
    outline.setDraggingSourceOperationMask_forLocal(NSDragOperation::empty(), false);
    outline.registerForDraggedTypes(&NSArray::from_slice(&[ns_string!(drops::ROW)]));
    (outline, source, shared)
}
