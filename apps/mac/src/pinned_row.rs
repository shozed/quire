//! The Bin, below all else in the sidebar, where it stays while the rest scrolls.
//!
//! It is a list of a single row, so that AppKit draws it, and shows it as selected, like the rows of the
//! sidebar.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAutoresizingMaskOptions, NSColor, NSControlTextEditingDelegate, NSImage, NSImageScaling,
    NSImageView, NSLineBreakMode, NSSplitViewController, NSSplitViewItemAccessoryViewController,
    NSTableCellView, NSTableColumn, NSTableColumnResizingOptions, NSTableView,
    NSTableViewColumnAutoresizingStyle, NSTableViewDataSource, NSTableViewDelegate,
    NSTableViewStyle, NSTextField, NSView, NSWindow,
};
use objc2_foundation::{NSIndexSet, NSInteger, NSRect, NSString};

use crate::ink::rect;
use crate::nesting;

/// What AppKit leaves free at either side of what is below a sidebar.
const SIDE: f64 = 10.;

struct Ivars {
    title: String,
    symbol: String,
    told: Box<dyn Fn()>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuirePinnedRowSource"]
    #[ivars = Ivars]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    impl Source {
        #[unsafe(method(quirePick:))]
        fn pick(&self, table: &NSTableView) {
            if table.clickedRow() == 0 {
                (self.ivars().told)();
            }
        }
    }

    unsafe impl NSTableViewDataSource for Source {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn count(&self, _: &NSTableView) -> NSInteger {
            1
        }
    }

    unsafe impl NSControlTextEditingDelegate for Source {}

    unsafe impl NSTableViewDelegate for Source {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn view_for(
            &self,
            table: &NSTableView,
            _: Option<&NSTableColumn>,
            _: NSInteger,
        ) -> Option<Retained<NSView>> {
            let main = table.mtm();
            let cell = NSTableCellView::new(main);
            let title = NSString::from_str(&self.ivars().title);
            let label = NSTextField::labelWithString(&title, main);
            label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            let symbol = NSString::from_str(&self.ivars().symbol);
            let icon = NSImageView::new(main);
            icon.setImageScaling(NSImageScaling::ScaleProportionallyDown);
            icon.setImage(
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&symbol, None).as_deref(),
            );
            cell.addSubview(&label);
            cell.addSubview(&icon);
            unsafe {
                cell.setTextField(Some(&label));
                cell.setImageView(Some(&icon));
            }
            Some(Retained::into_super(cell))
        }
    }
);

define_class!(
    #[unsafe(super(NSTableView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuirePinnedRow"]
    struct List;

    impl List {
        // The keys stay with the page, as they do for the rest of the sidebar.
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            false
        }

        // In line with the rows above, which leave room for the arrows of those that open.
        #[unsafe(method(frameOfCellAtColumn:row:))]
        fn frame_of_cell(&self, column: NSInteger, row: NSInteger) -> NSRect {
            let own: NSRect =
                unsafe { msg_send![super(self), frameOfCellAtColumn: column, row: row] };
            let Some(left) = self.window().and_then(|window| left_of_rows(&window)) else {
                return own;
            };
            let right = own.origin.x + own.size.width;
            rect(left, own.origin.y, right - left, own.size.height)
        }
    }
);

/// Where the icons of the outermost rows of the sidebar start.
fn left_of_rows(window: &NSWindow) -> Option<f64> {
    let outline = nesting::outline(window)?;
    let is_group = |row| {
        let item = outline.itemAtRow(row)?;
        let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*outline, delegate] };
        let group: bool =
            unsafe { msg_send![&*delegate?, outlineView: &*outline, isGroupItem: &*item] };
        Some(group)
    };
    let rows = (0..outline.numberOfRows()).filter(|row| is_group(*row) == Some(false));
    // Those in others are further in, and so are rows of large buttons.
    rows.map(|row| outline.frameOfCellAtColumn_row(0, row).origin.x)
        .min_by(f64::total_cmp)
}

#[derive(Clone)]
pub struct PinnedRow {
    list: Retained<List>,
    /// AppKit does not hold on to it.
    _source: Retained<Source>,
}

impl PinnedRow {
    /// Puts one below the sidebar of the window. `told` hears when it is clicked.
    pub fn install(
        window: &NSWindow,
        title: &str,
        symbol: &str,
        told: impl Fn() + 'static,
    ) -> Option<Self> {
        let main = MainThreadMarker::from(window);
        let split = window
            .contentViewController()?
            .downcast::<NSSplitViewController>()
            .ok()?;
        let sidebar = split.splitViewItems().firstObject()?;
        let rows = nesting::outline(window)?;

        let source = Source::alloc(main).set_ivars(Ivars {
            title: title.to_owned(),
            symbol: symbol.to_owned(),
            told: Box::new(told),
        });
        let source: Retained<Source> = unsafe { msg_send![super(source), init] };
        let width = rows.bounds().size.width;
        let list = List::alloc(main).set_ivars(());
        let list: Retained<List> =
            unsafe { msg_send![super(list), initWithFrame: rect(0., 0., width, 10.)] };
        let column = NSTableColumn::initWithIdentifier(
            NSTableColumn::alloc(main),
            &NSString::from_str("QuirePinnedRow"),
        );
        column.setResizingMask(NSTableColumnResizingOptions::AutoresizingMask);
        list.addTableColumn(&column);
        list.setColumnAutoresizingStyle(
            NSTableViewColumnAutoresizingStyle::LastColumnOnlyAutoresizingStyle,
        );
        list.setHeaderView(None);
        list.setStyle(NSTableViewStyle::SourceList);
        // Only after the style, which has a height of its own.
        list.setRowSizeStyle(rows.rowSizeStyle());
        list.setBackgroundColor(&NSColor::clearColor());
        unsafe {
            list.setDataSource(Some(ProtocolObject::from_ref(&*source)));
            list.setDelegate(Some(ProtocolObject::from_ref(&*source)));
            list.setTarget(Some(&source));
            list.setAction(Some(sel!(quirePick:)));
        }
        list.reloadData();

        let high = list.rectOfRow(0).size.height;
        let frame = NSView::initWithFrame(NSView::alloc(main), rect(0., 0., width, high));
        list.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        frame.addSubview(&list);
        frame.setTranslatesAutoresizingMaskIntoConstraints(false);
        frame
            .heightAnchor()
            .constraintEqualToConstant(high)
            .setActive(true);
        let below = NSSplitViewItemAccessoryViewController::new(main);
        below.setView(&frame);
        sidebar.addBottomAlignedAccessoryViewController(&below);
        Some(Self {
            list,
            _source: source,
        })
    }

    pub fn select(&self, on: bool) {
        if on {
            self.list
                .selectRowIndexes_byExtendingSelection(&NSIndexSet::indexSetWithIndex(0), false);
        } else {
            unsafe { self.list.deselectAll(None) };
        }
        self.align();
    }

    /// To be called when the rows above may have moved in or out.
    pub fn align(&self) {
        self.list.tile();
        // Both AppKit and the list itself leave room around the row, which would be twice as much as there
        // is around those above.
        if let Some(around) = unsafe { self.list.superview() } {
            let (room, row) = (around.bounds().size, self.list.rectOfRow(0));
            let high = self.list.frame().size.height;
            let bottom = room.height + row.origin.y - high;
            self.list
                .setFrame(rect(-SIDE, bottom, room.width + 2. * SIDE, high));
        }
        self.list.sizeLastColumnToFit();
        if let Some(cell) = self.list.viewAtColumn_row_makeIfNecessary(0, 0, false) {
            // What it is in, which is the row, has a place of its own in the list.
            let own = self.list.frameOfCellAtColumn_row(0, 0);
            let within = unsafe { cell.superview() };
            cell.setFrame(self.list.convertRect_toView(own, within.as_deref()));
        }
    }
}
