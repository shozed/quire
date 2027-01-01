//! The toolbar, which is the system's own: the button for the sidebar, back and forward, the tabs, and what
//! there is to do with pages.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSControl, NSImage, NSMenu, NSMenuItem, NSMenuToolbarItem, NSSegmentStyle, NSSegmentSwitchTracking,
    NSSegmentedControl, NSToolbar, NSToolbarDelegate, NSToolbarDisplayMode, NSToolbarFlexibleSpaceItemIdentifier,
    NSToolbarItem, NSToolbarSidebarTrackingSeparatorItemIdentifier, NSToolbarToggleSidebarItemIdentifier, NSWindow,
    NSWindowToolbarStyle,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSString, ns_string};

use crate::pull_down::{PullDown, Rows};
use crate::shell;
use crate::tab_bar::TabBar;

const STEPS: &str = "steps";
const TABS: &str = "tabs";
const PAGE: &str = "page";
/// The buttons with a symbol: what each is called here, its symbol, its name, what it says to a pointer that
/// stays, and the command that it stands for.
const BUTTONS: [(&str, &str, &str, &str, &str); 3] = [
    ("tab", "plus", "New Tab", "New tab", "NewTab"),
    ("search", "magnifyingglass", "Search", "Search all pages", "QuickOpen"),
    ("new", "square.and.pencil", "New Page", "New page", "NewPage"),
];
const WAYS: [(&str, &str, &str); 2] = [("chevron.left", "Back", "Back"), ("chevron.right", "Forward", "Forward")];

struct Ivars {
    tabs: Retained<TabBar>,
    menu: Retained<PullDown>,
    items: RefCell<Vec<(String, Retained<NSToolbarItem>)>>,
}

fn picture(symbol: &str, says: &str) -> Option<Retained<NSImage>> {
    let (symbol, says) = (NSString::from_str(symbol), NSString::from_str(says));
    NSImage::imageWithSystemSymbolName_accessibilityDescription(&symbol, Some(&says))
}

/// What something does, and its keys if it has some.
fn hint(says: &str, command: &str) -> Retained<NSString> {
    let keys = crate::prefs::get().keybinds.keys(command).first().map(|key| key.shown(shell::SYSTEM));
    NSString::from_str(&match keys {
        Some(keys) => format!("{says} ({keys})"),
        None => says.to_owned(),
    })
}

/// Does what a command stands for, once AppKit is done with the click.
fn act(command: &'static str) {
    coffee::run_loop_soon(move || shell::later(move |shell, cx| shell.act(command, cx)));
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireToolbarSource"]
    #[ivars = Ivars]
    struct Source;

    unsafe impl NSObjectProtocol for Source {}

    impl Source {
        #[unsafe(method(quireAct:))]
        fn acted(&self, item: &NSToolbarItem) {
            let id = item.itemIdentifier().to_string();
            if let Some((.., command)) = BUTTONS.iter().find(|(own, ..)| *own == id) {
                act(command);
            }
        }

        #[unsafe(method(quireStep:))]
        fn stepped(&self, control: &NSSegmentedControl) {
            self.step(control.selectedSegment());
        }

        #[unsafe(method(quireStepRow:))]
        fn stepped_row(&self, row: &NSMenuItem) {
            self.step(row.tag());
        }
    }

    unsafe impl NSToolbarDelegate for Source {
        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn item(&self, _: &NSToolbar, id: &NSString, _: bool) -> Option<Retained<NSToolbarItem>> {
            let name = id.to_string();
            let item = self.make(id, &name);
            if let Some(item) = &item {
                self.ivars().items.borrow_mut().push((name, item.clone()));
            }
            item
        }

        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn usual(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            identifiers()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSString>> {
            identifiers()
        }
    }
);

fn identifiers() -> Retained<NSArray<NSString>> {
    // The system's own, which know their pictures, their places and what to do.
    let (flexible, toggle, edge) = unsafe {
        (
            NSToolbarFlexibleSpaceItemIdentifier,
            NSToolbarToggleSidebarItemIdentifier,
            NSToolbarSidebarTrackingSeparatorItemIdentifier,
        )
    };
    let own = |id: &str| NSString::from_str(id);
    let [tab, search, new] = BUTTONS.map(|(id, ..)| own(id));
    let (steps, tabs, page) = (own(STEPS), own(TABS), own(PAGE));
    NSArray::from_slice(&[flexible, toggle, edge, &steps, &tabs, &tab, &search, &new, &page])
}

impl Source {
    fn step(&self, way: isize) {
        if let Some((.., command)) = usize::try_from(way).ok().and_then(|way| WAYS.get(way)) {
            act(command);
        }
    }

    fn make(&self, id: &NSString, name: &str) -> Option<Retained<NSToolbarItem>> {
        let main = self.mtm();
        let plain = || NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(main), id);
        if let Some((_, symbol, title, says, command)) = BUTTONS.iter().find(|(own, ..)| *own == name) {
            let item = plain();
            item.setLabel(&NSString::from_str(title));
            item.setBordered(true);
            item.setImage(picture(symbol, title).as_deref());
            item.setToolTip(Some(&hint(says, command)));
            unsafe {
                item.setTarget(Some(self));
                item.setAction(Some(sel!(quireAct:)));
            }
            return Some(item);
        }
        match name {
            STEPS => {
                let item = plain();
                item.setLabel(ns_string!("Back and Forward"));
                self.make_steps(&item);
                Some(item)
            }
            TABS => {
                let item = plain();
                item.setLabel(ns_string!("Tabs"));
                item.setView(Some(&self.ivars().tabs));
                // AppKit puts glass behind every item, which the tabs do without.
                item.setBordered(false);
                Some(item)
            }
            PAGE => {
                let item = NSMenuToolbarItem::initWithItemIdentifier(NSMenuToolbarItem::alloc(main), id);
                item.setLabel(ns_string!("Page Options"));
                item.setToolTip(Some(ns_string!("Page options")));
                item.setBordered(true);
                item.setImage(picture("ellipsis", "Page Options").as_deref());
                item.setShowsIndicator(false);
                item.setAutovalidates(false);
                item.setMenu(&self.ivars().menu.button_menu());
                Some(Retained::into_super(item))
            }
            _ => None,
        }
    }

    /// Made with both ways, and only then made to fit, so that its overflow menu has both too.
    fn make_steps(&self, item: &NSToolbarItem) {
        let main = self.mtm();
        let pictures: Vec<_> = WAYS.iter().filter_map(|(symbol, title, _)| picture(symbol, title)).collect();
        let control = unsafe {
            NSSegmentedControl::segmentedControlWithImages_trackingMode_target_action(
                &NSArray::from_retained_slice(&pictures),
                NSSegmentSwitchTracking::Momentary,
                Some(self),
                Some(sel!(quireStep:)),
                main,
            )
        };
        control.setSegmentStyle(NSSegmentStyle::Separated);
        let rows = NSMenu::new(main);
        rows.setAutoenablesItems(false);
        for (tag, (_, title, _)) in (0..).zip(&WAYS) {
            let row = NSMenuItem::new(main);
            row.setTitle(&NSString::from_str(title));
            row.setTag(tag);
            unsafe {
                row.setTarget(Some(self));
                row.setAction(Some(sel!(quireStepRow:)));
            }
            rows.addItem(&row);
        }
        let overflow = NSMenuItem::new(main);
        overflow.setTitle(ns_string!("Back and Forward"));
        overflow.setSubmenu(Some(&rows));
        item.setView(Some(&control));
        item.setMenuFormRepresentation(Some(&overflow));
    }

    fn find(&self, name: &str) -> Option<Retained<NSToolbarItem>> {
        let items = self.ivars().items.borrow();
        items.iter().rev().find(|(own, _)| own == name).map(|(_, item)| item.clone())
    }
}

pub struct Bar {
    source: Retained<Source>,
    toolbar: Retained<NSToolbar>,
}

impl Bar {
    /// Gives the window its toolbar, with these tabs in it. `menu` is what the last button brings up.
    pub fn install(window: &NSWindow, tabs: Retained<TabBar>, menu: impl Fn() -> Option<Rows> + 'static) -> Self {
        let main = MainThreadMarker::from(window);
        let ivars = Ivars { tabs, menu: PullDown::new(main, menu), items: RefCell::default() };
        let source: Retained<Source> = unsafe { msg_send![super(Source::alloc(main).set_ivars(ivars)), init] };
        let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(main), ns_string!("QuireToolbar"));
        toolbar.setDelegate(Some(ProtocolObject::from_ref(&*source)));
        toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        toolbar.setAllowsUserCustomization(false);
        window.setToolbarStyle(NSWindowToolbarStyle::Unified);
        window.setToolbar(Some(&toolbar));
        Self { source, toolbar }
    }

    /// Has the button to go forward only while there is somewhere to go, as in Safari.
    pub fn show(&self, back: bool, onward: bool, page: bool) {
        if let Some(item) = self.source.find(PAGE).filter(|item| item.isEnabled() != page) {
            item.setEnabled(page);
        }
        let Some(item) = self.source.find(STEPS) else {
            return;
        };
        let Some(control) = item.view().and_then(|view| view.downcast::<NSSegmentedControl>().ok()) else {
            return;
        };
        control.setEnabled_forSegment(back, 0);
        if let Some(rows) = item.menuFormRepresentation().and_then(|row| row.submenu()) {
            for (row, on) in rows.itemArray().iter().zip([back, onward]) {
                row.setEnabled(on);
            }
        }
        let count = if onward { 2 } else { 1 };
        if control.segmentCount() == count {
            return;
        }
        control.setSegmentCount(count);
        if onward {
            control.setImage_forSegment(picture(WAYS[1].0, WAYS[1].1).as_deref(), 1);
        }
        control.invalidateIntrinsicContentSize();
        NSControl::sizeToFit(&control);
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        self.toolbar.setDelegate(None);
    }
}
