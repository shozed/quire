//! Menus of AppKit's that are filled whenever they open: in the sidebar, on its large buttons, and in the
//! toolbar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSControlStateValueOn, NSEvent, NSImage, NSMenu, NSMenuDelegate, NSMenuItem};
use objc2_foundation::{MainThreadMarker, NSString};

use coffee::Cx;

use crate::shell::{self, Shell};

type Act = Rc<dyn Fn(&mut Shell, &mut Cx)>;

struct Entry {
    title: String,
    picture: Option<Retained<NSImage>>,
    ticked: bool,
    act: Option<Act>,
    inner: Rows,
}

/// What a menu has in it. None is a line between two rows.
#[derive(Default)]
pub struct Rows(Vec<Option<Entry>>);

impl Rows {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn item(self, title: &str, symbol: &str, act: impl Fn(&mut Shell, &mut Cx) + 'static) -> Self {
        let name = NSString::from_str(symbol);
        let picture = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None);
        self.pictured(title, picture, act)
    }

    pub fn pictured(
        mut self,
        title: &str,
        picture: Option<Retained<NSImage>>,
        act: impl Fn(&mut Shell, &mut Cx) + 'static,
    ) -> Self {
        let act: Option<Act> = Some(Rc::new(act));
        self.0.push(Some(Entry { title: title.to_owned(), picture, ticked: false, act, inner: Rows::new() }));
        self
    }

    /// Puts a tick beside the row added last, if it is to have one.
    pub fn ticked(mut self, on: bool) -> Self {
        if let Some(Some(last)) = self.0.last_mut() {
            last.ticked = on;
        }
        self
    }

    pub fn line(mut self) -> Self {
        self.0.push(None);
        self
    }

    pub fn inside(mut self, title: &str, symbol: &str, inner: Rows) -> Self {
        let name = NSString::from_str(symbol);
        let picture = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None);
        self.0.push(Some(Entry { title: title.to_owned(), picture, ticked: false, act: None, inner }));
        self
    }

    /// What its rows say.
    pub fn titles(&self) -> Vec<String> {
        self.0.iter().flatten().map(|entry| entry.title.clone()).collect()
    }

    pub fn when(self, on: bool, then: impl FnOnce(Self) -> Self) -> Self {
        if on { then(self) } else { self }
    }
}

type Build = Box<dyn Fn() -> Option<Rows>>;

pub struct Ivars {
    build: Build,
    /// What the rows do, by their tags.
    acts: RefCell<Vec<Act>>,
    /// Whether it is the menu of a button, where AppKit takes the first row for the title and leaves it out.
    titled: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuirePullDown"]
    #[ivars = Ivars]
    pub struct PullDown;

    unsafe impl NSObjectProtocol for PullDown {}

    impl PullDown {
        #[unsafe(method(quirePick:))]
        fn pick(&self, item: &NSMenuItem) {
            let act = self.ivars().acts.borrow().get(item.tag() as usize).cloned();
            if let Some(act) = act {
                // AppKit is in the middle of closing the menu.
                coffee::run_loop_soon(move || shell::later(move |shell, cx| act(shell, cx)));
            }
        }
    }

    unsafe impl NSMenuDelegate for PullDown {
        #[unsafe(method(menuNeedsUpdate:))]
        fn needs_update(&self, menu: &NSMenu) {
            self.fill(menu);
        }
    }
);

impl PullDown {
    pub fn new(main: MainThreadMarker, build: impl Fn() -> Option<Rows> + 'static) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(Ivars { build: Box::new(build), acts: RefCell::default(), titled: Cell::default() });
        unsafe { msg_send![super(this), init] }
    }

    /// A menu that asks for its rows each time. It does not hold on to this.
    pub fn menu(&self) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm());
        menu.setAutoenablesItems(false);
        menu.setDelegate(Some(ProtocolObject::from_ref(self)));
        menu
    }

    /// The same for a button of the toolbar.
    pub fn button_menu(&self) -> Retained<NSMenu> {
        self.ivars().titled.set(true);
        let menu = self.menu();
        menu.addItem(&self.title());
        menu
    }

    fn title(&self) -> Retained<NSMenuItem> {
        let item = NSMenuItem::new(self.mtm());
        item.setHidden(true);
        item
    }

    /// Opens it where the pointer is, and waits until something is picked.
    pub fn ask(&self) {
        let menu = NSMenu::new(self.mtm());
        menu.setAutoenablesItems(false);
        self.fill(&menu);
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
    }

    fn fill(&self, menu: &NSMenu) {
        menu.removeAllItems();
        self.ivars().acts.borrow_mut().clear();
        if self.ivars().titled.get() {
            menu.addItem(&self.title());
        }
        if let Some(rows) = (self.ivars().build)() {
            self.add(menu, rows);
        }
    }

    fn add(&self, menu: &NSMenu, rows: Rows) {
        let main = self.mtm();
        for entry in rows.0 {
            let Some(Entry { title, picture, ticked, act, inner }) = entry else {
                menu.addItem(&NSMenuItem::separatorItem(main));
                continue;
            };
            let item = NSMenuItem::new(main);
            item.setTitle(&NSString::from_str(&title));
            item.setImage(picture.as_deref());
            // macOS 27 leaves the pictures of a menu out unless it is asked for them.
            if item.respondsToSelector(sel!(setPreferredImageVisibility:)) {
                let _: () = unsafe { msg_send![&*item, setPreferredImageVisibility: 1isize] };
            }
            if ticked {
                item.setState(NSControlStateValueOn);
            }
            if let Some(act) = act {
                let mut acts = self.ivars().acts.borrow_mut();
                item.setTag(acts.len() as isize);
                acts.push(act);
                unsafe {
                    item.setTarget(Some(self));
                    item.setAction(Some(sel!(quirePick:)));
                }
            } else {
                let below = NSMenu::new(main);
                below.setAutoenablesItems(false);
                self.add(&below, inner);
                item.setSubmenu(Some(&below));
            }
            menu.addItem(&item);
        }
    }
}
