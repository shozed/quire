//! The window: the sidebar with all pages, the toolbar, and the page that is open.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use gpui::{
    AnyElement, App, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Focusable, FontWeight,
    MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollHandle, SharedString, Window, canvas,
    div, prelude::*, px,
};
use native_gpui::sidebar::{
    NativeSidebar, SidebarExpand, SidebarItem, SidebarMove, SidebarOptions,
    sidebar_group, sidebar_item,
};
use native_gpui::tokens::SystemColor;
use native_gpui::{
    ButtonBezel, MenuEntry, ToolbarItem, ToolbarSegment, ToolbarSelection, ToolbarStyle,
    chrome_host, focus_gpui, native_button, native_text_field, set_toolbar,
    toolbar_item_view,
};
use objc2::{ClassType, MainThreadMarker};
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags, NSImage, NSMenuToolbarItem, NSSegmentedControl, NSText,
    NSToolbarSidebarTrackingSeparatorItemIdentifier, NSToolbarToggleSidebarItemIdentifier, NSView,
};
use objc2_foundation::{NSObjectProtocol, NSString};
use quire_core::Color;
use quire_core::date::Stamp;
use quire_core::icon::Symbol;
use quire_core::store::{Node, Overview, Typeface, Workspace};

use crate::agenda::{self, Agenda, AgendaEvent};
use crate::ask::{self, Trouble};
use crate::bounce::Bounce;
use crate::editor::{matches, panel};
use crate::emblem;
use crate::ink::{Icon, icon_of};
use crate::keys::*;
use crate::library::Library;
use crate::menu::{self, Menu};
use crate::menus;
use crate::nesting::{self, Nested, Row};
use crate::page::{PageEvent, PageView};
use crate::pdf;
use crate::permissions::{self, Permissions};
use crate::pinned_row::PinnedRow;
use crate::pick_list::{self, Dress, List, ListEvent, pick_list};
use crate::prefs;
use crate::root::root as with_views;
use crate::settings::Settings;
use crate::settings_window;
use crate::sheet;
use crate::tab_bar::{Face, Shown, TabBar, TabEvent};
use crate::tabs::{Place, Tab, Tabs};
use crate::tex;
use crate::theme;
use crate::tiles::{self, Tile, TileEvent};
use crate::top_bar::top_bar;
use crate::trade;

const FAVORITE: &str = "favorite:";
const PAGES: &str = "group:pages";
/// The rows of the sidebar that have large buttons in them.
const OVERVIEW_TILES: &str = "tiles:overviews";
const FAVORITE_TILES: &str = "tiles:favorites";
/// The toolbar item to go back and forward.
const STEPS: &str = "steps";
/// The toolbar item with the tabs.
const TABS: &str = "tabs";

const SPLIT: &str = "rectangle.split.2x1";
/// The least that is left of each of two pages, and how wide one is that has less room at its sides.
const LEAST: Pixels = px(240.);
const NARROW: Pixels = px(620.);

/// How long the pointer rests on a tab before it says more about its page.
const HINT_AFTER: Duration = Duration::from_millis(700);

/// What a page's menu can do, in the sidebar and in the toolbar.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    NewTab,
    /// Shows it beside what is shown.
    Beside,
    CloseBeside,
    NewPage,
    NewDatabase,
    Favorite,
    /// The colour of its large button in the sidebar.
    Color(Option<Color>),
    Duplicate,
    Move,
    CopyLink,
    Reveal,
    Trash,
    Icon,
    FullWidth,
    SmallText,
    Font(Typeface),
    Template,
    Markdown,
    Html,
    Pdf,
}

/// What the palette is open for.
#[derive(Clone, Debug, PartialEq)]
enum Aim {
    Open,
    /// To move this page into what is picked.
    Move(String),
    /// To make a page like the one that is picked.
    Template,
    /// To have what is picked beside what is shown.
    Beside,
}

/// A page beside what the tab shows. It is the same whichever tab that is.
struct Side {
    /// Where it has been, as a tab has it.
    tab: Tab,
    page: Entity<PageView>,
    /// Whether it was clicked last, and so is what commands are about.
    active: bool,
    focus: FocusHandle,
    _events: gpui::Subscription,
}

/// Says more about the tab under the pointer.
struct Hint {
    tab: usize,
    /// The middle of the tab.
    x: Pixels,
    /// It waits a little, unless that of another tab was there.
    ready: bool,
    _wait: gpui::Task<()>,
}

struct Palette {
    typed: String,
    index: usize,
    aim: Aim,
    /// Whether its field is to take the keys once it is there.
    asks: Cell<bool>,
}

#[derive(Clone)]
enum Found {
    Page {
        id: String,
        path: SharedString,
        excerpt: SharedString,
    },
    TopLevel,
    Create(String),
}

pub struct Shell {
    settings: Settings,
    library: Option<Entity<Library>>,
    /// The folder that was chosen at first, while the person is asked for permissions.
    setup: Option<(PathBuf, Entity<Permissions>)>,
    sidebar: Option<NativeSidebar>,
    /// The row for the Bin, below the sidebar's own.
    bin: Option<PinnedRow>,
    /// Ids of the favourites, where the sidebar's menus can see them.
    favorites: Rc<RefCell<Vec<String>>>,
    /// What was clicked last in the sidebar. A favourite is there twice, once as a row or a large button.
    picked: RefCell<Option<String>>,
    /// And those of databases.
    databases: Rc<RefCell<Vec<String>>>,
    /// And the colours that were chosen for large buttons.
    tints: Rc<RefCell<HashMap<String, Color>>>,
    page: Option<Entity<PageView>>,
    side: Option<Side>,
    /// Whether the line between the two is being dragged.
    parting: bool,
    /// The calendar or the tasks, if that is what is shown.
    agenda: Option<Entity<Agenda>>,
    trash_scroll: ScrollHandle,
    trash_bounce: Bounce,
    tabs: Tabs,
    tab_bar: Option<Retained<TabBar>>,
    hint: Option<Hint>,
    palette: Option<Palette>,
    /// Whether the palette's field had the keys. They are not given back by themselves.
    asked: bool,
    focus: FocusHandle,
    /// The colours that the sidebar and the tabs are drawn in, which GPUI does not draw again.
    colors: [prefs::Palette; 2],
    /// What the sidebar has large buttons for, and the day it was filled on, which they show.
    tiles: prefs::Tiles,
    day: Cell<NaiveDate>,
    /// The sidebar or toolbar no longer shows what is there.
    stale: bool,
    /// Went wrong, and has yet to be told.
    trouble: Option<Trouble>,
    telling: bool,
    subscriptions: Vec<gpui::Subscription>,
    page_events: Option<gpui::Subscription>,
    watch: Option<gpui::Task<()>>,
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A step on the way in, for what there is to do in it to follow.
fn greeting(symbol: &'static str, title: &'static str, text: &'static str) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .bg(theme::paper())
        .text_color(theme::label())
        .child(theme::symbol(symbol, px(64.), SystemColor::ControlAccent))
        .child(div().text_size(px(30.)).font_weight(FontWeight::BOLD).child(title))
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(px(14.))
                .text_color(theme::secondary())
                .child(text),
        )
}

/// `whole` for the toolbar's menu, which has what is about the page itself too. `colors` are for that of
/// its large button in the sidebar, if it has one.
fn page_menu(
    node: Option<&Node>,
    database: bool,
    favorite: bool,
    template: bool,
    whole: bool,
    split: bool,
    colors: Menu<Act>,
) -> Menu<Act> {
    let look = node.map(|node| node.look.clone()).unwrap_or_default();
    let star = if favorite {
        ("Remove from Favourites", "star.slash")
    } else {
        ("Add to Favourites", "star")
    };
    let export = Menu::new()
        .item(
            if database { "CSV…" } else { "Markdown…" },
            "doc.plaintext",
            Act::Markdown,
        )
        .item("HTML…", "globe", Act::Html)
        .item("PDF…", "doc.richtext", Act::Pdf);
    let fonts = Menu::new().each(
        [
            ("System", Typeface::System),
            ("Serif", Typeface::Serif),
            ("Mono", Typeface::Mono),
        ],
        |menu, (name, font)| {
            let entry = MenuEntry::item(name).checked(look.typeface == font);
            menu.entry(entry, Act::Font(font))
        },
    );
    Menu::new()
        .when(!whole, |menu| {
            menu.item("Open in New Tab", "macwindow.badge.plus", Act::NewTab)
                .item("Open in Split View", SPLIT, Act::Beside)
                .separator()
        })
        .when(whole, |menu| {
            // Of two pages, it says which it is about.
            let name = node.filter(|_| split).map(|node| node.title().to_owned());
            let menu = name.into_iter().fold(menu, |menu, name| menu.note(name));
            let act = if split { Act::CloseBeside } else { Act::Beside };
            menu.item(menus::split(split), SPLIT, act).separator()
        })
        .when(!whole, |menu| {
            menu.item("New Page Inside", "doc.badge.plus", Act::NewPage)
                .when(!database, |menu| {
                    menu.item("New Database Inside", "tablecells", Act::NewDatabase)
                })
                .separator()
        })
        .item(star.0, star.1, Act::Favorite)
        .submenu("Colour", "paintpalette", colors)
        .when(whole, |menu| {
            menu.when(!database, |menu| {
                let small = MenuEntry::item("Small Text")
                    .symbol("textformat.size.smaller")
                    .checked(look.small_text);
                let wide = MenuEntry::item("Full Width")
                    .symbol("arrow.left.and.right")
                    .checked(look.full_width);
                menu.separator()
                    .submenu("Font", "textformat", fonts)
                    .entry(small, Act::SmallText)
                    .entry(wide, Act::FullWidth)
            })
            .separator()
            .entry(
                MenuEntry::item("Use as Template").symbol("doc.on.doc").checked(template),
                Act::Template,
            )
            .separator()
        })
        .item("Duplicate", "plus.square.on.square", Act::Duplicate)
        .item("Move To…", "arrow.turn.down.right", Act::Move)
        .item("Copy Link", "link", Act::CopyLink)
        .item("Show in Finder", "folder", Act::Reveal)
        .when(whole, |menu| {
            menu.submenu("Export", "square.and.arrow.up", export)
        })
        .separator()
        .item("Move to Bin", "trash", Act::Trash)
}

/// A number that changes when anything in the folder does.
fn picture(root: &std::path::Path) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    fn walk(folder: &std::path::Path, hasher: &mut DefaultHasher) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            name.hash(hasher);
            let Ok(about) = entry.metadata() else {
                continue;
            };
            if about.is_dir() {
                walk(&entry.path(), hasher);
            } else {
                about.len().hash(hasher);
                about.modified().ok().hash(hasher);
            }
        }
    }
    let mut hasher = DefaultHasher::new();
    walk(root, &mut hasher);
    hasher.finish()
}

/// Whether a text field of AppKit has the keys.
fn is_writing_natively() -> bool {
    MainThreadMarker::new()
        .and_then(|main| NSApplication::sharedApplication(main).keyWindow()?.firstResponder())
        .is_some_and(|responder| responder.isKindOfClass(NSText::class()))
}

/// Loads all rows of the sidebar again once AppKit is done with those it has.
fn reload(sidebar: &NativeSidebar, bin: Option<&PinnedRow>, cx: &App) {
    let (sidebar, bin) = (sidebar.clone(), bin.cloned());
    cx.spawn(async move |_| {
        let selected = sidebar.selected();
        if let Some(window) = sidebar.window_frame_window() {
            nesting::reload(&window);
        }
        sidebar.set_selected(selected.as_deref());
        if let Some(bin) = bin {
            bin.align();
        }
    })
    .detach();
}

impl Shell {
    pub fn new(settings: Settings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut shell = Self {
            library: None,
            setup: None,
            sidebar: None,
            bin: None,
            favorites: Rc::default(),
            picked: RefCell::default(),
            databases: Rc::default(),
            tints: Rc::default(),
            page: None,
            side: None,
            parting: false,
            agenda: None,
            trash_scroll: ScrollHandle::new(),
            trash_bounce: Bounce::default(),
            tabs: Tabs::new([], 0),
            tab_bar: None,
            hint: None,
            colors: prefs::get().colors,
            tiles: prefs::get().tiles,
            day: Cell::new(Stamp::today().date),
            palette: None,
            asked: false,
            focus: cx.focus_handle(),
            stale: true,
            trouble: None,
            telling: false,
            subscriptions: Vec::new(),
            page_events: None,
            watch: None,
            settings,
        };
        if let Some(folder) = shell.settings.folder.clone() {
            // A folder that has gone, such as on a disk not connected, must not be made anew.
            if folder.is_dir() {
                shell.open_folder(folder, window, cx);
            } else {
                shell.trouble = Some(Trouble::new(
                    "Your folder cannot be found.",
                    format!("It was at {}", folder.display()),
                ));
            }
        }
        window.focus(&shell.focus, cx);
        shell
    }

    fn open_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let mut workspace = match Workspace::open(&folder) {
            Ok(workspace) => workspace,
            Err(error) => {
                self.trouble = Some(Trouble::new(
                    format!("Quire could not open {}.", folder.display()),
                    error,
                ));
                return cx.notify();
            }
        };
        let mut tabs = self.settings.tabs.clone();
        let mut first = tabs.get(self.settings.tab).cloned().or(self.settings.page.clone());
        if workspace.nodes().next().is_none() {
            match crate::welcome::fill(&mut workspace) {
                Ok(id) => {
                    tabs.clear();
                    first = Some(id);
                }
                Err(error) => {
                    self.trouble = Some(Trouble::new(
                        format!("Quire could not write to {}.", folder.display()),
                        error,
                    ));
                    return cx.notify();
                }
            }
        }
        let library = cx.new(|cx| {
            let mut library = Library::new(workspace);
            library.calendars_soon(cx);
            library.reminders_soon(cx);
            library
        });
        self.subscriptions = vec![
            cx.observe(&library, |shell, _, cx| {
                shell.stale = true;
                cx.notify();
            }),
            cx.observe_window_activation(window, |shell, window, cx| {
                if window.is_window_active() {
                    shell.refresh(cx);
                    if let Some(library) = &shell.library {
                        library.update(cx, |library, cx| library.retry_reminders(cx));
                    }
                }
            }),
        ];
        self.trouble = None;
        self.palette = None;
        self.page = None;
        self.side = None;
        self.hint = None;
        self.settings.folder = Some(folder.clone());
        self.settings.save();
        self.stale = true;
        let (pages, shown) = {
            let workspace = &library.read(cx).workspace;
            let exists = |id: &String| match Place::of(id) {
                Place::Page(id) => workspace.node(&id).is_some(),
                _ => true,
            };
            tabs.retain(exists);
            if tabs.is_empty() {
                let first = first
                    .clone()
                    .filter(exists)
                    .or_else(|| workspace.children(None).next().map(|node| node.row.id.clone()));
                tabs.extend(first);
            }
            let shown = tabs.iter().position(|id| Some(id) == first.as_ref());
            (tabs, shown.unwrap_or(0))
        };
        self.library = Some(library);
        self.tabs = Tabs::new(pages.iter().map(|id| Place::of(id)), shown);
        let beside = self.settings.beside.take();
        self.load(window, cx);
        if let Some(id) = beside.filter(|id| self.current().as_ref() != Some(id)) {
            self.fill_side(Tab::new(Place::Page(id)), window, cx);
        }
        // Other apps, and sync services, write to the folder too.
        self.watch = Some(cx.spawn(async move |shell, cx| {
            let mut before = None;
            loop {
                let root = folder.clone();
                let look = cx.background_executor().spawn(async move { picture(&root) });
                let now = Some(look.await);
                if before.is_some()
                    && now != before
                    && shell.update(cx, |shell, cx| shell.refresh(cx)).is_err()
                {
                    break;
                }
                before = now;
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(library) = &self.library {
            library.update(cx, |library, cx| library.refresh(cx));
        }
        let gone = match (&self.tabs.here().place, &self.library) {
            (Place::Page(id), Some(library)) => library.read(cx).workspace.node(id).is_none(),
            _ => false,
        };
        // Another day may have begun, which the calendar's large button shows.
        self.stale |= self.tiles.overviews && self.day.get() != Stamp::today().date;
        if gone {
            self.page = None;
            self.tabs.here_mut().place = Place::Nothing;
            self.stale = true;
        }
        if let (Some(side), Some(library)) = (&self.side, &self.library)
            && library.read(cx).workspace.node(&side.page.read(cx).id).is_none()
        {
            self.side = None;
            self.stale = true;
        }
    }

    /// Follows a link that an event in Apple Calendar has.
    pub fn open_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = crate::calendar::page_of(link) {
            self.go(Place::Page(page), window, cx);
        }
    }

    pub fn flush(&mut self, cx: &mut Context<Self>) {
        for page in self.pages().cloned().collect::<Vec<_>>() {
            page.update(cx, |page, cx| page.flush(cx));
        }
    }

    fn ask_for_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Keep Notes Here".into()),
        });
        cx.spawn_in(window, async move |shell, cx| {
            if let Ok(Ok(Some(paths))) = asked.await
                && let Some(folder) = paths.into_iter().next()
            {
                let first = shell.read_with(cx, |shell, _| shell.library.is_none()).unwrap_or(false);
                let asks = first && permissions::any_open().await;
                shell
                    .update_in(cx, |shell, window, cx| {
                        shell.settings.fleeting = false;
                        if asks {
                            shell.set_up(folder, window, cx);
                        } else {
                            shell.open_folder(folder, window, cx);
                        }
                    })
                    .ok();
            }
        })
        .detach();
    }

    /// The second step on the way in, before the folder is opened.
    fn set_up(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let permissions = cx.new(|cx| Permissions::new(window, cx));
        cx.observe(&permissions, |_, _, cx| cx.notify()).detach();
        self.setup = Some((folder, permissions));
        self.trouble = None;
        cx.notify();
    }

    /// What the button of a step on the way in does.
    fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.setup.take() {
            Some((folder, _)) => self.open_folder(folder, window, cx),
            None => self.ask_for_folder(window, cx),
        }
    }

    // ------------------------------------------------------------ going places

    fn go(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.here_mut().note(&place);
        self.show(place, window, cx);
    }

    /// Goes where a click leads: with the Command key held, in a new tab behind this one.
    fn follow(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command) {
            self.open_behind(place, cx);
        } else {
            self.go(place, window, cx);
        }
    }

    /// As `follow`, from the sidebar, where `picked` was clicked.
    fn follow_from(&mut self, picked: &str, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        // With ⌘ it opens behind this one, which stays the one that is selected.
        if !NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command) {
            *self.picked.borrow_mut() = Some(picked.to_owned());
        }
        self.follow(place, window, cx);
    }

    /// As `follow`. One without a title has just been made, or still wants one.
    fn follow_page(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(Place::Page(id.to_owned()), window, cx);
        let library = self.library.as_ref().map(|library| library.read(cx));
        let untitled = library.is_some_and(|library| {
            library.workspace.node(id).is_some_and(|node| node.row.title.is_empty())
        });
        if untitled
            && self.current().as_deref() == Some(id)
            && let Some(page) = &self.page
        {
            page.update(cx, |page, cx| page.focus_title(window, cx));
        }
    }

    /// What the menu bar shows about the page that is open.
    fn tell_menus(&self, cx: &App) {
        let tab = self.tabs.here();
        let workspace = self.library.as_ref().map(|library| &library.read(cx).workspace);
        let node = self.active_id().zip(workspace).and_then(|(id, workspace)| {
            Some((workspace.node(&id)?, workspace.is_favorite(&id), workspace.is_template(&id)))
        });
        menus::tell(menus::Here {
            back: self.active_side().map_or(tab.at > 0, |_| self.beside_at(-1, cx).is_some()),
            onward: self
                .active_side()
                .map_or(tab.at + 1 < tab.history.len(), |_| self.beside_at(1, cx).is_some()),
            split: self.side.is_some(),
            shown: tab.place != Place::Nothing,
            page: node.is_some(),
            text: node.is_some_and(|(node, ..)| node.database.is_none()),
            favorite: node.is_some_and(|(_, favorite, _)| favorite),
            template: node.is_some_and(|(.., template)| template),
            look: node.map(|(node, ..)| node.look.clone()).unwrap_or_default(),
        });
    }

    fn show(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.here().place == place {
            self.palette = None;
            self.activate(false, window, cx);
            self.stale = true;
            return cx.notify();
        }
        self.flush(cx);
        let tab = self.tabs.here_mut();
        let old = std::mem::replace(&mut tab.place, place);
        tab.scroll = Default::default();
        // The page beside it cannot be shown twice, so the two change places.
        let trades = matches!(old, Place::Page(_))
            && self.side.as_ref().is_some_and(|side| side.tab.place == self.tabs.here().place);
        if let Some(side) = self.side.as_mut().filter(|_| trades) {
            side.tab.note(&old);
            side.tab.place = old;
        }
        self.load(window, cx);
        if trades {
            self.load_side(window, cx);
            self.activate(false, window, cx);
        }
    }

    /// Makes the page of the tab that is shown. Those of the others are not kept, since a page that
    /// is open twice would write over itself.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.hint = None;
        self.stale = true;
        self.page = None;
        self.agenda = None;
        self.page_events = None;
        if self.side.as_ref().is_some_and(|side| side.tab.place == self.tabs.here().place) {
            self.side = None;
        }
        if let Some(side) = &mut self.side {
            side.active = false;
        }
        let tab = self.tabs.here();
        let overview = match tab.place {
            Place::Calendar => Some(Overview::Calendar),
            Place::Tasks => Some(Overview::Tasks),
            _ => None,
        };
        if let (Some(overview), Some(library)) = (overview, &self.library) {
            let agenda = cx.new(|cx| Agenda::new(library.clone(), overview, cx));
            agenda.read(cx).scroll.set_offset(tab.scroll);
            let events = cx.subscribe_in(&agenda, window, |shell, _, event, window, cx| {
                let AgendaEvent::Open(id) = event;
                shell.follow_page(id, window, cx);
            });
            self.page_events = Some(events);
            self.agenda = Some(agenda);
        }
        if let (Place::Page(id), Some(library)) = (tab.place.clone(), &self.library) {
            if library.read(cx).workspace.node(&id).is_none() {
                self.trouble = Some(Trouble::new("That page is no longer here.", "It may have been moved or deleted."));
                self.tabs.here_mut().place = Place::Nothing;
                return cx.notify();
            }
            let page = cx.new(|cx| PageView::new(library.clone(), &id, window, cx));
            page.read(cx).scroll.set_offset(tab.scroll);
            let events = cx.subscribe_in(&page, window, |shell, _, event, window, cx| match event {
                PageEvent::Open(id) => shell.follow_page(id, window, cx),
                PageEvent::Renamed => {
                    if let Some(side) = &shell.side {
                        side.page.update(cx, |page, cx| page.read_again(cx));
                    }
                }
            });
            self.page_events = Some(events);
            self.page = Some(page);
            self.settings.page = Some(id);
        }
        self.remember_tabs();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn step_active(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_side() {
            Some(_) => self.step_beside(by, window, cx),
            None => self.step(by, window, cx),
        }
    }

    fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.here_mut();
        let Some(at) = tab.at.checked_add_signed(by) else {
            return;
        };
        if let Some(place) = tab.history.get(at).cloned() {
            tab.at = at;
            self.show(place, window, cx);
        }
    }

    // ------------------------------------------------------------ two pages at once

    /// The pages that are shown.
    fn pages(&self) -> impl Iterator<Item = &Entity<PageView>> {
        self.page.iter().chain(self.side.iter().map(|side| &side.page))
    }

    fn active_side(&self) -> Option<&Side> {
        self.side.as_ref().filter(|side| side.active)
    }

    /// The page that commands are about: of two, the one that was clicked last.
    fn active(&self) -> Option<&Entity<PageView>> {
        self.active_side().map(|side| &side.page).or(self.page.as_ref())
    }

    fn active_id(&self) -> Option<String> {
        match self.active_side().map(|side| &side.tab.place) {
            Some(Place::Page(id)) => Some(id.clone()),
            _ => self.current(),
        }
    }

    /// To be called when one of the two is clicked, before what is in it hears of that.
    fn activate(&mut self, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(side) = self.side.as_mut().filter(|side| side.active != beside) else {
            return;
        };
        side.active = beside;
        let focus = if beside { &side.focus } else { &self.focus };
        window.focus(focus, cx);
        self.stale = true;
        cx.notify();
    }

    /// Shows a page beside what is shown, which another one makes way for.
    fn open_beside(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.here().place == Place::Nothing {
            return self.go(Place::Page(id.to_owned()), window, cx);
        }
        if self.current().as_deref() == Some(id) {
            // It cannot be beside itself.
            return self.open_palette(Aim::Beside, window, cx);
        }
        let place = Place::Page(id.to_owned());
        if self.side.as_ref().is_some_and(|side| side.tab.place == place) {
            return self.activate(true, window, cx);
        }
        self.flush(cx);
        let tab = match self.side.take() {
            Some(Side { mut tab, .. }) => {
                tab.note(&place);
                tab.place = place;
                tab
            }
            None => Tab::new(place),
        };
        self.fill_side(tab, window, cx);
        self.activate(true, window, cx);
    }

    fn load_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(side) = self.side.take() {
            self.fill_side(side.tab, window, cx);
        }
    }

    fn fill_side(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.stale = true;
        if let (Place::Page(id), Some(library)) = (&tab.place, &self.library)
            && library.read(cx).workspace.node(id).is_some()
        {
            let page = cx.new(|cx| PageView::new(library.clone(), id, window, cx));
            page.update(cx, |page, _| page.beside = true);
            let events = cx.subscribe_in(&page, window, |shell, _, event, window, cx| match event {
                PageEvent::Open(id) => shell.follow_beside(id, window, cx),
                PageEvent::Renamed => {
                    if let Some(page) = &shell.page {
                        page.update(cx, |page, cx| page.read_again(cx));
                    }
                }
            });
            self.side = Some(Side { tab, page, active: false, focus: cx.focus_handle(), _events: events });
        }
        self.remember_tabs();
        cx.notify();
    }

    /// Goes where a click in the page beside leads, and stays there.
    fn follow_beside(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command) {
            return self.open_behind(Place::Page(id.to_owned()), cx);
        }
        if self.current().as_deref() == Some(id) {
            // It is there already.
            return self.activate(false, window, cx);
        }
        self.open_beside(id, window, cx);
        let library = self.library.as_ref().map(|library| library.read(cx));
        let node = library.and_then(|library| library.workspace.node(id));
        if node.is_some_and(|node| node.row.title.is_empty())
            && let Some(side) = &self.side
        {
            side.page.update(cx, |page, cx| page.focus_title(window, cx));
        }
    }

    /// Where a step back or forward in the page beside leads. What is gone is passed over, and so is
    /// what is shown already.
    fn beside_at(&self, by: isize, cx: &App) -> Option<usize> {
        let tab = &self.side.as_ref()?.tab;
        let workspace = &self.library.as_ref()?.read(cx).workspace;
        let fits = |place: &Place| match place {
            Place::Page(id) => workspace.node(id).is_some() && *place != self.tabs.here().place,
            _ => false,
        };
        let mut at = tab.at.checked_add_signed(by)?;
        while !fits(tab.history.get(at)?) {
            at = at.checked_add_signed(by)?;
        }
        Some(at)
    }

    fn step_beside(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.beside_at(by, cx) else {
            return;
        };
        self.flush(cx);
        if let Some(side) = &mut self.side {
            side.tab.at = at;
            side.tab.place = side.tab.history[at].clone();
        }
        self.load_side(window, cx);
        self.activate(true, window, cx);
    }

    fn close_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        self.side = None;
        self.stale = true;
        self.remember_tabs();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.is_some() {
            self.close_beside(window, cx);
        } else if self.tabs.here().place != Place::Nothing {
            self.open_palette(Aim::Beside, window, cx);
        }
    }

    /// Both of them, with the line between them that can be moved. `first` is what the tab shows.
    fn draw_split(
        &self,
        first: AnyElement,
        side: &Side,
        left: Pixels,
        top: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let room = window.viewport_size().width - left;
        let width = (room * self.settings.share.unwrap_or(0.5)).round();
        for (page, width) in [(self.page.as_ref(), width), (Some(&side.page), room - width)] {
            if let Some(page) = page {
                page.update(cx, |page, _| {
                    page.top = top;
                    page.narrow = width < NARROW;
                });
            }
        }
        let bar = |index, text_under| {
            div().absolute().top_0().left_0().right_0().h(top).child(top_bar(index, text_under))
        };
        let round = |id: &'static str, name: &'static str, symbol: &'static str| {
            native_button(id, name).symbol(symbol).bezel_style(ButtonBezel::Circular).square(28.)
        };
        let back = self.beside_at(-1, cx).is_some().then(|| {
            round("beside-back", "Back", "chevron.left")
                .on_click(cx.listener(|shell, _, window, cx| shell.step_beside(-1, window, cx)))
        });
        let close = round("beside-close", "Close Split View", "xmark")
            .on_click(cx.listener(|shell, _, window, cx| shell.close_beside(window, cx)));
        let part = div()
            .id("part")
            .absolute()
            .top(top)
            .bottom_0()
            .left(width - px(4.))
            .w(px(8.))
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, _, cx| {
                    shell.parting = true;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        div()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(width)
                    .overflow_hidden()
                    .child(first)
                    .child(bar(0, self.is_text_under(cx)))
                    .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
                        shell.activate(false, window, cx);
                    })),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(width)
                    .right_0()
                    .overflow_hidden()
                    .border_l_1()
                    .border_color(theme::separator())
                    .track_focus(&side.focus)
                    .child(side.page.clone())
                    .child(bar(1, side.page.read(cx).is_text_under(cx)))
                    .child(
                        div()
                            .absolute()
                            .top(top + px(6.))
                            .right(px(14.))
                            .flex()
                            .gap_2()
                            .children(back)
                            .child(close),
                    )
                    .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
                        shell.activate(true, window, cx);
                    })),
            )
            .child(part)
            .children(self.parting.then(|| self.follow_part(left, room, cx)))
            .into_any_element()
    }

    /// While it is held, the line goes with the pointer, which can also be elsewhere in the window.
    fn follow_part(&self, left: Pixels, room: Pixels, cx: &Context<Self>) -> impl IntoElement + use<> {
        let shell = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let released = shell.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        shell.update(cx, |shell, cx| {
                            let least = (LEAST / room).min(0.5);
                            let share = (event.position.x - left) / room;
                            shell.settings.share = Some(share.clamp(least, 1. - least));
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        released.update(cx, |shell, cx| {
                            shell.parting = false;
                            shell.settings.save();
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Whether there is something under the toolbar, in what the tab shows.
    fn is_text_under(&self, cx: &App) -> bool {
        match (&self.tabs.here().place, &self.page) {
            (Place::Page(_), Some(page)) => page.read(cx).is_text_under(cx),
            // The others have but a little room above their titles.
            _ => {
                let scroll = self.agenda.as_ref().map(|agenda| agenda.read(cx).scroll.offset());
                scroll.unwrap_or(self.trash_scroll.offset()).y <= px(-16.)
            }
        }
    }

    // ------------------------------------------------------------ tabs

    fn remember_tabs(&mut self) {
        self.settings.beside =
            self.side.as_ref().and_then(|side| side.tab.place.id()).map(str::to_owned);
        (self.settings.tabs, self.settings.tab) = self.tabs.places();
        self.settings.save();
    }

    /// To be called before another tab is shown.
    fn leave_tab(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        if let Some(page) = &self.page {
            self.tabs.here_mut().scroll = page.read(cx).scroll.offset();
        }
        if let Some(agenda) = &self.agenda {
            self.tabs.here_mut().scroll = agenda.read(cx).scroll.offset();
        }
    }

    fn show_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.hint = None;
        if index == self.tabs.shown() || index >= self.tabs.len() {
            return cx.notify();
        }
        self.leave_tab(cx);
        self.tabs.show(index);
        self.load(window, cx);
    }

    /// An empty tab, which asks what to open in it.
    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.is_none() {
            return;
        }
        let index = self.tabs.add(Place::Nothing);
        self.show_tab(index, window, cx);
    }

    fn open_behind(&mut self, place: Place, cx: &mut Context<Self>) {
        self.tabs.add(place);
        self.remember_tabs();
        self.stale = true;
        cx.notify();
    }

    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.hint = None;
        if index == self.tabs.shown() {
            self.leave_tab(cx);
            self.tabs.close(index);
            self.load(window, cx);
        } else {
            self.tabs.close(index);
            self.remember_tabs();
            self.stale = true;
            cx.notify();
        }
    }

    fn tab_event(&mut self, event: TabEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TabEvent::Show(index) => self.show_tab(index, window, cx),
            TabEvent::Close(index) if self.tabs.len() > 1 => self.close_tab(index, window, cx),
            TabEvent::Close(_) => {}
            TabEvent::CloseOthers(index) => {
                self.show_tab(index, window, cx);
                for other in (0..self.tabs.len()).rev() {
                    if other != self.tabs.shown() {
                        self.tabs.close(other);
                    }
                }
                self.remember_tabs();
                self.stale = true;
                cx.notify();
            }
            TabEvent::Move(from, to) => {
                self.hint = None;
                self.tabs.shift(from, to);
                self.remember_tabs();
                self.stale = true;
                cx.notify();
            }
            TabEvent::Hover(over) => {
                let ready = self.hint.as_ref().is_some_and(|hint| hint.ready);
                self.hint = over.map(|(tab, x)| Hint {
                    tab,
                    x: px(x),
                    ready,
                    _wait: cx.spawn(async move |shell, cx| {
                        cx.background_executor().timer(HINT_AFTER).await;
                        shell
                            .update(cx, |shell, cx| {
                                if let Some(hint) = &mut shell.hint {
                                    hint.ready = true;
                                    cx.notify();
                                }
                            })
                            .ok();
                    }),
                });
                cx.notify();
            }
        }
    }

    fn fill_tab_bar(&mut self, left: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let bar = self.tab_bar.get_or_insert_with(|| {
            let shell = cx.weak_entity();
            let cx = window.to_async(cx);
            let main = MainThreadMarker::new().expect("windows are drawn on the main thread");
            TabBar::new(main, move |event| {
                // AppKit may be in the middle of something that the app started.
                let shell = shell.clone();
                cx.spawn(async move |cx| {
                    shell
                        .update_in(cx, |shell, window, cx| shell.tab_event(event, window, cx))
                        .ok();
                })
                .detach();
            })
        });
        let workspace = self.library.as_ref().map(|library| &library.read(cx).workspace);
        let face = |tab: &Tab| {
            let place = &tab.place;
            let node = match place {
                Place::Page(id) => workspace.and_then(|workspace| workspace.node(id)),
                _ => None,
            };
            let icon = match (place, node, workspace) {
                (_, Some(node), Some(workspace)) => icon_of(node, workspace),
                _ => Icon::Symbol(place.label().map_or("plus.square.dashed", |(_, symbol)| symbol)),
            };
            let title = match place.label() {
                Some((name, _)) => name.to_owned(),
                None => node.map_or("New Tab", Node::title).to_owned(),
            };
            Face { key: tab.key, icon, title }
        };
        let width = window.viewport_size().width;
        bar.show(Shown {
            faces: self.tabs.iter().map(face).collect(),
            open: self.tabs.shown(),
            middle: f64::from(left + width) / 2.,
            active: window.is_window_active(),
        });
    }

    /// The whole title of the tab under the pointer, and where its page is.
    fn draw_hint(&self, left: Pixels, top: Pixels, cx: &Context<Self>) -> Option<AnyElement> {
        let hint = self.hint.as_ref().filter(|hint| hint.ready)?;
        let workspace = &self.library.as_ref()?.read(cx).workspace;
        let Place::Page(id) = &self.tabs.iter().nth(hint.tab)?.place else {
            return None;
        };
        let title = workspace.node(id)?.title().to_owned();
        let path: Vec<&str> = workspace.ancestors(id).into_iter().map(Node::title).collect();
        let width = px(260.);
        Some(
            panel()
                .absolute()
                .top(top)
                .left((hint.x - left - width / 2.).max(px(8.)))
                .w(width)
                .px_3()
                .py_2()
                .rounded_xl()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .when(!path.is_empty(), |card| {
                    let path = path.join(" › ");
                    card.child(div().text_color(theme::secondary()).child(path))
                })
                .into_any_element(),
        )
    }

    fn current(&self) -> Option<String> {
        match &self.tabs.here().place {
            Place::Page(id) => Some(id.clone()),
            _ => None,
        }
    }

    fn attempt<T>(
        &mut self,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> std::io::Result<T>,
    ) -> Option<T> {
        let library = self.library.clone()?;
        library.update(cx, |library, cx| library.attempt(what, cx, act))
    }

    fn create(
        &mut self,
        parent: Option<String>,
        title: &str,
        database: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let made = self.attempt("make a page", cx, |workspace| {
            if database {
                workspace.add_database(parent.as_deref(), title)
            } else {
                workspace.add_page(parent.as_deref(), title)
            }
        });
        if let Some(id) = made {
            if let (Some(parent), Some(sidebar)) = (parent, &self.sidebar) {
                sidebar.set_expanded(&parent, true);
            }
            self.go(Place::Page(id), window, cx);
            if let Some(page) = &self.page {
                page.update(cx, |page, cx| page.focus(window, cx));
            }
        }
    }

    fn make_from(&mut self, template: &str, window: &mut Window, cx: &mut Context<Self>) {
        // What was just typed in it belongs in what is made from it.
        self.flush(cx);
        let made = self.attempt("make a page", cx, |workspace| workspace.make_from(template));
        if let Some(id) = made {
            self.go(Place::Page(id), window, cx);
            if let Some(page) = &self.page {
                page.update(cx, |page, cx| page.focus_title(window, cx));
            }
        }
    }

    /// Undoes in a database that is open, when no text has the keys.
    fn undo(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(agenda) = self.agenda.as_ref().filter(|_| self.active_side().is_none()) {
            agenda.update(cx, |agenda, cx| agenda.undo(back, cx));
        } else if let Some(page) = self.active() {
            page.update(cx, |page, cx| page.undo(back, window, cx));
        }
    }

    // ------------------------------------------------------------ what a page's menu does

    fn act(&mut self, act: Act, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // What was just typed belongs in a copy, an export, or the trash too.
        self.flush(cx);
        let Some(library) = self.library.clone() else {
            return;
        };
        match act {
            Act::NewTab => self.open_behind(Place::of(id), cx),
            Act::Beside => self.open_beside(id, window, cx),
            Act::CloseBeside => self.close_beside(window, cx),
            Act::NewPage => self.create(Some(id.to_owned()), "", false, window, cx),
            Act::NewDatabase => self.create(Some(id.to_owned()), "", true, window, cx),
            Act::Favorite => {
                let on = !library.read(cx).workspace.is_favorite(id);
                self.attempt("change the favourites", cx, |workspace| {
                    workspace.set_favorite(id, on)
                });
            }
            Act::Color(color) => {
                self.attempt("change the colour", cx, |workspace| workspace.set_tile_color(id, color));
            }
            Act::Duplicate => {
                let copy = self.attempt("copy the page", cx, |workspace| workspace.duplicate(id));
                if let Some(copy) = copy {
                    self.go(Place::Page(copy), window, cx);
                }
            }
            Act::Move => self.open_palette(Aim::Move(id.to_owned()), window, cx),
            Act::CopyLink => {
                let workspace = &library.read(cx).workspace;
                if let Some(node) = workspace.node(id) {
                    let link = format!("[{}](page:{id})", node.title());
                    let link = workspace.markdown_of(None, &link);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                }
            }
            Act::Reveal => {
                if let Some(file) = library.read(cx).workspace.file(id) {
                    cx.reveal_path(&file);
                }
            }
            Act::Trash => {
                let inside = self
                    .current()
                    .is_some_and(|open| library.read(cx).workspace.is_inside(&open, id));
                let parent = library
                    .read(cx)
                    .workspace
                    .node(id)
                    .and_then(|node| node.parent.clone());
                let side = self.side.as_ref().map(|side| side.page.read(cx).id.clone());
                if side.is_some_and(|open| library.read(cx).workspace.is_inside(&open, id)) {
                    self.close_beside(window, cx);
                }
                if inside {
                    // Leaves first: an open page would write itself back.
                    self.page = None;
                    self.tabs.here_mut().place = Place::Nothing;
                }
                let done = self.attempt("move the page to the bin", cx, |workspace| {
                    workspace.move_to_trash(id)
                });
                if inside {
                    let place = match (done, parent) {
                        (None, _) => Place::Page(id.to_owned()),
                        (Some(()), Some(parent)) => Place::Page(parent),
                        (Some(()), None) => self
                            .library
                            .as_ref()
                            .and_then(|library| {
                                let workspace = &library.read(cx).workspace;
                                workspace.children(None).next().map(|node| node.row.id.clone())
                            })
                            .map_or(Place::Nothing, Place::Page),
                    };
                    self.go(place, window, cx);
                }
            }
            Act::Icon => {
                if let Some(page) = self.pages().find(|page| page.read(cx).id == id) {
                    page.update(cx, |page, cx| page.reveal_icons(window, cx));
                }
            }
            Act::FullWidth => self.look(id, cx, |look| look.full_width = !look.full_width),
            Act::SmallText => self.look(id, cx, |look| look.small_text = !look.small_text),
            Act::Font(font) => self.look(id, cx, |look| look.typeface = font),
            Act::Template => {
                let on = !library.read(cx).workspace.is_template(id);
                self.attempt("remember the template", cx, |workspace| {
                    workspace.set_template(id, on)
                });
            }
            Act::Markdown | Act::Html => self.export(id, act == Act::Html, cx),
            Act::Pdf => self.export_pdf(id, cx),
        }
        cx.notify();
    }

    fn look(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut quire_core::store::Look),
    ) {
        self.attempt("save the page", cx, |workspace| {
            workspace.update(id, |node| change(&mut node.look))
        });
    }

    fn act_here(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_id() {
            self.act(act, &id, window, cx);
        }
    }

    fn export(&mut self, id: &str, html: bool, cx: &mut Context<Self>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        let workspace = &library.read(cx).workspace;
        let Some(node) = workspace.node(id) else {
            return;
        };
        let (extension, text) = if html {
            ("html", trade::html_page(workspace, id))
        } else if node.is_database() {
            ("csv", trade::csv(workspace, id))
        } else {
            let body = workspace.markdown(id).unwrap_or_default();
            ("md", format!("# {}\n\n{body}", node.title()))
        };
        let name = format!("{}.{extension}", node.title().replace(['/', ':'], "-"));
        let folder = std::env::home_dir().unwrap_or_default().join("Downloads");
        let asked = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |shell, cx| {
            if let Ok(Ok(Some(path))) = asked.await
                && let Err(error) = std::fs::write(&path, text)
            {
                shell
                    .update(cx, |shell, cx| {
                        shell.trouble = Some(Trouble::new("Quire could not export the page.", error));
                        cx.notify();
                    })
                    .ok();
            }
        })
        .detach();
    }

    fn export_pdf(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        let title = library.read(cx).workspace.node(id).map(|node| node.title().to_owned());
        let Some(title) = title else {
            return;
        };
        let name = format!("{}.pdf", title.replace(['/', ':'], "-"));
        let folder = std::env::home_dir().unwrap_or_default().join("Downloads");
        let window = self.sidebar.as_ref().and_then(NativeSidebar::window_frame_window);
        let Some(window) = window else {
            return;
        };
        let equations = trade::equations(&library.read(cx).workspace, id);
        let id = id.to_owned();
        cx.spawn(async move |shell, cx| {
            let asked = sheet::ask(&name, &folder, prefs::get().sheet, &window).await;
            let Some((path, sheet)) = asked else {
                return;
            };
            cx.update(|cx| prefs::change(cx, |prefs| prefs.sheet = sheet));
            let set = cx.background_spawn(async move {
                let set = equations.into_iter().filter_map(|(source, display)| {
                    let html = tex::html(&source, display)?;
                    Some(((source, display), html))
                });
                set.collect::<HashMap<_, _>>()
            });
            let set = set.await;
            let html = library.read_with(cx, |library, _| {
                trade::page_with(&library.workspace, &id, sheet.scale(), &|source, display| {
                    set.get(&(source.to_owned(), display)).cloned()
                })
            });
            let done = pdf::write(&html, sheet, &path, cx).await;
            if let Err(error) = done {
                shell
                    .update(cx, |shell, cx| {
                        shell.trouble = Some(Trouble::new("Quire could not export the page.", error));
                        cx.notify();
                    })
                    .ok();
            }
        })
        .detach();
    }

    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |shell, cx| {
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            shell
                .update_in(cx, |shell, window, cx| {
                    let mut last = None;
                    for path in paths {
                        last = shell
                            .attempt("import a file", cx, |workspace| {
                                trade::import(workspace, &path)
                            })
                            .or(last);
                    }
                    if let Some(id) = last {
                        shell.go(Place::Page(id), window, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    // ------------------------------------------------------------ search

    fn open_palette(
        &mut self,
        aim: Aim,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.library.is_none() {
            return;
        }
        // What the page has selected is not to be cut or styled from here.
        window.focus(&self.focus, cx);
        self.palette = Some(Palette {
            typed: String::new(),
            index: 0,
            aim,
            asks: Cell::new(true),
        });
        cx.notify();
    }

    fn step_palette(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.found(cx).len().max(1);
        if let Some(palette) = &mut self.palette {
            palette.index = (palette.index + if down { 1 } else { count - 1 }) % count;
        }
        cx.notify();
    }

    fn pick_at(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picked) = self.found(cx).into_iter().nth(index) {
            self.pick(picked, window, cx);
        }
    }

    fn found(&self, cx: &App) -> Vec<Found> {
        let (Some(palette), Some(library)) = (&self.palette, &self.library) else {
            return Vec::new();
        };
        let workspace = &library.read(cx).workspace;
        let query = palette.typed.trim().to_owned();
        let entry = |id: &str, excerpt: String| {
            let path: Vec<&str> = workspace
                .ancestors(id)
                .into_iter()
                .map(Node::title)
                .collect();
            Found::Page {
                id: id.to_owned(),
                path: path.join(" › ").into(),
                excerpt: excerpt.into(),
            }
        };
        if palette.aim == Aim::Template {
            let templates = workspace.templates(None).into_iter();
            let fitting = templates.filter(|node| matches(node.title(), &query).is_some());
            return fitting.map(|node| entry(&node.row.id, String::new())).collect();
        }
        if let Aim::Move(moving) = &palette.aim {
            let database = workspace.node(moving).is_some_and(Node::is_database);
            let mut list: Vec<(usize, &Node)> = workspace
                .nodes()
                .filter(|node| !workspace.is_inside(&node.row.id, moving))
                .filter(|node| !(database && node.is_database()))
                .filter_map(|node| Some((matches(node.title(), &query)?, node)))
                .collect();
            list.sort_by_key(|(score, node)| (*score, node.title().to_lowercase()));
            let top = matches("Top Level", &query).map(|_| Found::TopLevel);
            let pages = list.into_iter().take(50);
            return top
                .into_iter()
                .chain(pages.map(|(_, node)| entry(&node.row.id, String::new())))
                .collect();
        }
        // One cannot be beside itself.
        let here = self.current().filter(|_| palette.aim == Aim::Beside);
        let is_free = |id: &str| here.as_deref() != Some(id);
        if query.is_empty() {
            let mut recent: Vec<&Node> =
                workspace.nodes().filter(|node| is_free(&node.row.id)).collect();
            recent.sort_by_key(|node| std::cmp::Reverse(node.row.edited));
            return recent
                .into_iter()
                .take(20)
                .map(|node| entry(&node.row.id, String::new()))
                .collect();
        }
        let hits = workspace.search(&query);
        hits.into_iter()
            .filter(|hit| is_free(&hit.id))
            .take(50)
            .map(|hit| entry(&hit.id, hit.excerpt))
            .chain([Found::Create(query)])
            .collect()
    }

    fn pick(&mut self, picked: Found, window: &mut Window, cx: &mut Context<Self>) {
        let aim = self.palette.take().map_or(Aim::Open, |palette| palette.aim);
        let target = match (picked, aim) {
            (Found::Create(title), Aim::Beside) => {
                let made = self.attempt("make a page", cx, |workspace| workspace.add_page(None, &title));
                if let Some(id) = made {
                    self.open_beside(&id, window, cx);
                }
                return;
            }
            (Found::Page { id, .. }, Aim::Beside) => return self.open_beside(&id, window, cx),
            (Found::Create(title), _) => return self.create(None, &title, false, window, cx),
            (Found::Page { id, .. }, Aim::Open) => return self.go(Place::Page(id), window, cx),
            (Found::Page { id, .. }, Aim::Template) => return self.make_from(&id, window, cx),
            (Found::TopLevel, Aim::Open | Aim::Template | Aim::Beside) => return,
            (Found::Page { id, .. }, Aim::Move(moving)) => (Some(id), moving),
            (Found::TopLevel, Aim::Move(moving)) => (None, moving),
        };
        let (parent, moving) = target;
        self.attempt("move the page", cx, |workspace| {
            workspace.move_to(&moving, parent.as_deref(), usize::MAX)
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn draw_palette(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        const TOP: Pixels = px(96.);
        const BOTTOM: Pixels = px(16.);
        let palette = self.palette.as_ref()?;
        let library = self.library.as_ref()?;
        let workspace = &library.read(cx).workspace;
        let rows = self.found(cx).into_iter().map(|found| {
            let row = |icon, title: String| pick_list::Row {
                icon,
                title,
                detail: String::new(),
                below: String::new(),
                apart: false,
            };
            match found {
                Found::Page { id, path, excerpt } => pick_list::Row {
                    detail: path.to_string(),
                    below: excerpt.to_string(),
                    ..match workspace.node(&id) {
                        Some(node) => row(icon_of(node, workspace), node.title().to_owned()),
                        None => row(Icon::Symbol("doc.text"), String::new()),
                    }
                },
                Found::TopLevel => row(Icon::Symbol("tray"), "Top Level".into()),
                Found::Create(title) => row(Icon::Symbol("plus"), format!("New page “{title}”")),
            }
        });
        let (symbol, hint) = match palette.aim {
            Aim::Open => ("magnifyingglass", "Search or open a page…"),
            Aim::Move(_) => ("arrow.turn.down.right", "Move to…"),
            Aim::Template => ("doc.on.doc", "New page from…"),
            Aim::Beside => (SPLIT, "Open in split view…"),
        };
        let list = List {
            dress: Dress::Search { symbol },
            rows: rows.collect(),
            chosen: palette.index,
            none: if palette.aim == Aim::Template && workspace.templates(None).is_empty() {
                "No templates yet. Open a page and choose Page ▸ Use as Template."
            } else if workspace.nodes().next().is_none() {
                "No pages yet. Press ⌘N for a new one."
            } else {
                "Nothing found"
            },
        };
        let room = window.viewport_size().height - TOP - BOTTOM;
        let height = px(list.height()).min(px(470.)).min(room);
        let told = cx.listener(|shell, event: &ListEvent, window, cx| match *event {
            ListEvent::Over(index) => {
                if let Some(palette) = &mut shell.palette {
                    palette.index = index;
                    cx.notify();
                }
            }
            ListEvent::Pick(index) => shell.pick_at(index, window, cx),
        });
        let mut field = native_text_field("palette-field", &palette.typed)
            .placeholder(hint)
            .borderless()
            .font_size(20.)
            .stretch()
            .on_change(cx.listener(|shell, typed: &String, _, cx| {
                if let Some(palette) = &mut shell.palette {
                    palette.typed.clone_from(typed);
                    palette.index = 0;
                    cx.notify();
                }
            }))
            .on_submit(cx.listener(|shell, _: &String, window, cx| {
                if let Some(palette) = &shell.palette {
                    shell.pick_at(palette.index, window, cx);
                }
            }))
            .on_cancel(cx.listener(|shell, _: &String, _, cx| {
                // An empty tab gets a new one at once.
                shell.palette = None;
                cx.notify();
            }))
            // Tab has nowhere to go from here, and is taken for it to stay.
            .on_command(&["moveUp:", "moveDown:", "insertTab:", "insertBacktab:"], {
                let step = cx.listener(|shell, down: &bool, _, cx| shell.step_palette(*down, cx));
                move |command, _, window, cx| match command {
                    "moveUp:" => step(&false, window, cx),
                    "moveDown:" => step(&true, window, cx),
                    _ => {}
                }
            });
        if palette.asks.take() {
            let end = palette.typed.chars().count();
            field = field.editing(end..end);
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(TOP)
                .px_4()
                .child(
                    div()
                        .occlude()
                        .relative()
                        .w_full()
                        .max_w(px(620.))
                        .h(height)
                        .on_mouse_down_out(cx.listener(|shell, _, _, cx| {
                            let nowhere = shell.tabs.here().place == Place::Nothing;
                            match &shell.palette {
                                // The click has taken the keys from the field, which stays.
                                Some(palette) if nowhere && palette.aim == Aim::Open => {
                                    palette.asks.set(true);
                                }
                                _ => shell.palette = None,
                            }
                            cx.notify();
                        }))
                        .child(pick_list(list, told))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                // AppKit keeps room around the text for a border that is not there.
                                .left(px(pick_list::FIELD_LEFT - 2.))
                                .right(px(20.))
                                .h(px(pick_list::HEAD))
                                .pt(px(8.))
                                .flex()
                                .items_center()
                                .child(field),
                        ),
                )
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------ sidebar and toolbar

    fn install_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = SidebarOptions {
            thickness: px(236.),
            min_thickness: px(180.),
            max_thickness: px(420.),
            reorderable: true,
            // Groups open by hand below, so that pages do not all unfold with them.
            expand_groups: false,
            content_min_thickness: px(460.),
            collapsed: self.settings.hidden,
            ..SidebarOptions::default()
        };
        emblem::install();
        let sidebar = NativeSidebar::install(window, cx, options);
        sidebar.on_select(cx.listener(|shell, id: &Option<SharedString>, window, cx| {
            let place = match id.as_deref() {
                Some(id) if id.starts_with("group:") => return,
                Some(id) => Place::of(id.strip_prefix(FAVORITE).unwrap_or(id)),
                None => return,
            };
            shell.follow_from(id.as_deref().unwrap_or_default(), place, window, cx);
        }));
        let (favorites, databases) = (self.favorites.clone(), self.databases.clone());
        let menu = move |id: &str| {
            let id = id.strip_prefix(FAVORITE).unwrap_or(id);
            if id.contains(':') {
                return Menu::new();
            }
            let favorite = favorites.borrow().iter().any(|favorite| favorite == id);
            let database = databases.borrow().iter().any(|database| database == id);
            page_menu(None, database, favorite, false, false, false, Menu::new())
        };
        let shown = menu.clone();
        let entity = cx.entity();
        sidebar.on_menu(
            move |id| shown(id).entries,
            move |id, index, window, cx| {
                if let Some(Some(act)) = menu(id).picks.get(index).cloned() {
                    let id = id.strip_prefix(FAVORITE).unwrap_or(id).to_owned();
                    entity.update(cx, |shell, cx| shell.act(act, &id, window, cx));
                }
            },
        );
        sidebar.on_reorder(cx.listener(|shell, moved: &SidebarMove, _, cx| {
            shell.stale = true;
            let id = moved.id.to_string();
            if id.contains(':') {
                return cx.notify();
            }
            let parent = moved.parent.as_deref().filter(|parent| *parent != PAGES);
            let index = moved.index;
            shell.attempt("move the page", cx, |workspace| {
                // The sidebar counts without the page that moves, the workspace with it.
                let was = workspace
                    .children(parent)
                    .position(|node| node.row.id == id)
                    .unwrap_or(usize::MAX);
                let index = if index >= was { index + 1 } else { index };
                workspace.move_to(&id, parent, index)
            });
        }));
        sidebar.on_expand(cx.listener(|shell, change: &SidebarExpand, _, _| {
            let id = change.id.to_string();
            shell.settings.expanded.retain(|other| *other != id);
            if change.expanded {
                shell.settings.expanded.push(id);
            }
            shell.settings.save();
        }));
        // Something to measure, until it is filled below.
        sidebar.update(&[
            sidebar_item("tiles:row", ""),
            sidebar_group("tiles:group", "").child(sidebar_item("tiles:inner", "")),
        ]);
        self.install_tiles(&sidebar, window, cx);
        let shell = cx.weak_entity();
        let app = window.to_async(cx);
        nesting::install(PAGES, move |nested| {
            // AppKit is in the middle of the drop.
            let shell = shell.clone();
            app.spawn(async move |cx| {
                shell.update(cx, |shell, cx| shell.nest(&nested, cx)).ok();
            })
            .detach();
        });
        self.bin = self.install_bin(&sidebar, window, cx);
        self.sidebar = Some(sidebar);
        self.fill_sidebar(cx);
        if let Some(sidebar) = &self.sidebar {
            for id in ["group:favorites", PAGES] {
                sidebar.set_expanded(id, true);
            }
            for id in self.settings.expanded.clone() {
                sidebar.set_expanded(&id, true);
            }
        }
    }

    fn install_bin(
        &self,
        sidebar: &NativeSidebar,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<PinnedRow> {
        let (name, symbol) = Place::Trash.label()?;
        let shell = cx.weak_entity();
        let app = window.to_async(cx);
        let own = sidebar.window_frame_window()?;
        PinnedRow::install(&own, name, symbol, move || {
            let shell = shell.clone();
            // AppKit is in the middle of the click.
            app.spawn(async move |cx| {
                shell
                    .update_in(cx, |shell, window, cx| {
                        shell.follow(Place::Trash, window, cx);
                        // With ⌘ held, it is not what is shown, but AppKit has selected it.
                        shell.stale = true;
                        cx.notify();
                    })
                    .ok();
            })
            .detach();
        })
    }

    fn install_tiles(&self, sidebar: &NativeSidebar, window: &Window, cx: &Context<Self>) {
        let Some(own) = sidebar.window_frame_window() else {
            return;
        };
        let (favorites, databases) = (self.favorites.clone(), self.databases.clone());
        let tints = self.tints.clone();
        let menu = Rc::new(move |id: &str| {
            let colors = menu::colors(tints.borrow().get(id).copied(), Act::Color);
            if Place::of(id).label().is_some() {
                return Menu::new()
                    .item("Open in New Tab", "macwindow.badge.plus", Act::NewTab)
                    .separator()
                    .submenu("Colour", "paintpalette", colors);
            }
            let is_in = |ids: &RefCell<Vec<String>>| ids.borrow().iter().any(|other| other == id);
            page_menu(None, is_in(&databases), is_in(&favorites), false, false, false, colors)
        });
        let shell = cx.weak_entity();
        let app = window.to_async(cx);
        let entries = menu.clone();
        tiles::install(&own, move |id| entries(id).entries, move |id, event| {
            let (shell, id) = (shell.clone(), id.to_owned());
            let act = match event {
                TileEvent::Open => None,
                TileEvent::Picked(index) => match menu(&id).picks.get(index).cloned() {
                    Some(Some(act)) => Some(act),
                    _ => return,
                },
            };
            // AppKit is in the middle of the click.
            app.spawn(async move |cx| {
                cx.update(|window, cx| {
                    shell.update(cx, |shell, cx| match act {
                        Some(act) => shell.act(act, &id, window, cx),
                        None => match Place::of(&id) {
                            place @ Place::Page(_) => {
                                shell.follow_from(&format!("{FAVORITE}{id}"), place, window, cx);
                            }
                            place => shell.follow_from(&id, place, window, cx),
                        },
                    })
                })
                .ok();
            })
            .detach();
        });
    }

    /// The large buttons of the sidebar, by the row they are in.
    fn tiles(&self, workspace: &Workspace) -> Vec<(&'static str, Vec<Tile>)> {
        let here = self.tabs.here().place.id();
        // A page is also further down in the sidebar, and is selected there unless this was clicked.
        let picked = self.picked.borrow();
        let picked = picked.as_deref().and_then(|id| id.strip_prefix(FAVORITE));
        let tile = |id: &str, title: &str, icon, count, usual| Tile {
            id: id.to_owned(),
            title: title.to_owned(),
            icon,
            color: workspace.tile_color(id).unwrap_or(usual),
            count,
            open: here == Some(id),
        };
        let overview = |(place, overview, usual): (Place, Overview, Color)| {
            let (title, symbol) = place.label()?;
            let icon = match overview {
                Overview::Calendar => Icon::Chosen(format!("{}.calendar", self.day.get().day()), None),
                Overview::Tasks => Icon::Symbol(symbol),
            };
            let count = self.tiles.counts.then(|| agenda::count(workspace, overview));
            Some(tile(place.id()?, title, icon, count, usual))
        };
        let turns = tiles::turns(workspace.favorites().map(|node| node.row.id.as_str()));
        let favorite = |(node, turn): (&Node, Color)| {
            let id = &node.row.id;
            let icon = icon_of(node, workspace);
            let own = match icon {
                Icon::Chosen(_, color) => color,
                _ => None,
            };
            let usual = own.or(workspace.color(id)).unwrap_or(turn);
            // Those that are done do not count, where there is such a thing.
            let database = node.database.as_ref().filter(|_| self.tiles.counts);
            let count = database.map(|database| {
                workspace.rows(id).filter(|row| !database.is_done(row)).count()
            });
            let tile = tile(id, node.title(), icon, count, usual);
            Tile { open: tile.open && picked == Some(id.as_str()), ..tile }
        };
        let overviews = [
            (Place::Calendar, Overview::Calendar, Color::Red),
            (Place::Tasks, Overview::Tasks, Color::Blue),
        ];
        let mut rows = Vec::new();
        if self.tiles.overviews {
            rows.push((OVERVIEW_TILES, overviews.into_iter().filter_map(overview).collect()));
        }
        let favorites: Vec<Tile> = workspace.favorites().zip(turns).map(favorite).collect();
        if self.tiles.favorites && !favorites.is_empty() {
            rows.push((FAVORITE_TILES, favorites));
        }
        rows
    }

    /// Puts a page into another, and shows it there.
    fn nest(&mut self, nested: &Nested, cx: &mut Context<Self>) {
        let parent = Some(nested.parent.as_str()).filter(|parent| *parent != PAGES);
        let index = nested.index.unwrap_or(usize::MAX);
        let moved = self.attempt("move the page", cx, |workspace| {
            workspace.move_to(&nested.id, parent, index)?;
            // Those in it that were open close with it, and are opened again from the outermost.
            let inside = workspace.nodes().map(|node| node.row.id.clone());
            let mut inside: Vec<_> =
                inside.filter(|id| workspace.is_inside(id, &nested.id)).collect();
            inside.sort_by_key(|id| workspace.ancestors(id).len());
            Ok(inside)
        });
        self.fill_sidebar(cx);
        let (Some(moved), Some(sidebar)) = (moved, &self.sidebar) else {
            return cx.notify();
        };
        let expanded = &mut self.settings.expanded;
        if let Some(parent) = parent {
            sidebar.set_expanded(parent, true);
            if sidebar.is_expanded(parent) && !expanded.iter().any(|id| id == parent) {
                expanded.push(parent.to_owned());
                self.settings.save();
            }
        }
        for id in moved.iter().filter(|id| self.settings.expanded.contains(id)) {
            sidebar.set_expanded(id, true);
        }
        cx.notify();
    }

    fn fill_sidebar(&self, cx: &App) {
        fn row(node: &Node, prefix: &str) -> SidebarItem {
            let symbol = if node.is_database() {
                "tablecells"
            } else {
                "doc.text"
            };
            let id = format!("{prefix}{}", node.row.id);
            let item = sidebar_item(id, node.title().to_owned());
            let icon = node.look.icon.as_deref();
            if let Some(chosen) = icon.and_then(Symbol::parse) {
                return item.symbol(chosen.to_string());
            }
            match icon {
                Some(icon) if !icon.contains('/') => item.symbol(emblem::name(icon)),
                _ => item.symbol(symbol),
            }
        }
        fn inner<'a>(
            workspace: &'a Workspace,
            node: &'a Node,
        ) -> impl Iterator<Item = &'a Node> {
            // A database can have thousands of rows, which are better seen in it. Another database
            // is not seen there. It should not be in one, but its file can have been put there.
            let all = !node.is_database();
            workspace.children(Some(&node.row.id)).filter(move |child| all || child.is_database())
        }
        fn tree(workspace: &Workspace, node: &Node) -> SidebarItem {
            let inner = inner(workspace, node).map(|child| tree(workspace, child));
            row(node, "").children(inner.collect::<Vec<_>>())
        }
        fn nest(workspace: &Workspace, node: &Node) -> Row {
            let inner = inner(workspace, node).map(|child| nest(workspace, child));
            Row { database: node.is_database(), ..Row::new(&node.row.id, inner) }
        }
        let (Some(sidebar), Some(library)) = (&self.sidebar, &self.library) else {
            return;
        };
        let workspace = &library.read(cx).workspace;
        let favorites: Vec<&Node> = workspace.favorites().collect();
        let databases = workspace.nodes().filter(|node| node.is_database());
        *self.databases.borrow_mut() = databases.map(|node| node.row.id.clone()).collect();
        *self.favorites.borrow_mut() = favorites.iter().map(|node| node.row.id.clone()).collect();
        let place = |place: &Place| {
            let (name, symbol) = place.label()?;
            Some(sidebar_item(place.id()?.to_owned(), name).symbol(symbol))
        };
        self.day.set(Stamp::today().date);
        let here = self.tabs.here().place.id();
        // A favourite that was clicked stays the one that is selected, for as long as it is shown.
        self.picked.borrow_mut().take_if(|picked| {
            let own = picked.strip_prefix(FAVORITE);
            own.is_none() || own != here || !favorites.iter().any(|node| Some(node.row.id.as_str()) == own)
        });
        let tiles = self.tiles(workspace);
        let ids = tiles.iter().flat_map(|(_, tiles)| tiles).map(|tile| &tile.id);
        *self.tints.borrow_mut() =
            ids.filter_map(|id| Some((id.clone(), workspace.tile_color(id)?))).collect();
        tiles::fill(tiles);
        let overviews: &[Place] =
            if self.tiles.overviews { &[] } else { &[Place::Calendar, Place::Tasks] };
        let mut items: Vec<SidebarItem> = overviews.iter().filter_map(place).collect();
        if self.tiles.overviews {
            items.push(sidebar_item(OVERVIEW_TILES, "Calendar and Tasks"));
        }
        if !favorites.is_empty() {
            let group = sidebar_group("group:favorites", "Favourites");
            items.push(if self.tiles.favorites {
                group.child(sidebar_item(FAVORITE_TILES, "Favourites"))
            } else {
                group.children(favorites.into_iter().map(|node| row(node, FAVORITE)))
            });
        }
        let pages = workspace.children(None).map(|node| tree(workspace, node));
        items.push(sidebar_group(PAGES, "Pages").children(pages.collect::<Vec<_>>()));
        let pages = workspace.children(None).map(|node| nest(workspace, node));
        let mut rows = vec![Row::new(PAGES, pages)];
        if !self.favorites.borrow().is_empty() {
            rows.insert(0, Row::new("group:favorites", []));
        }
        let above = overviews.iter().filter_map(Place::id);
        let above = above.chain(self.tiles.overviews.then_some(OVERVIEW_TILES));
        rows.splice(0..0, above.map(|id| Row::new(id, [])));
        let was_bare = nesting::is_bare();
        if nesting::fill(rows) {
            reload(sidebar, self.bin.as_ref(), cx);
        }
        let had_favorites = sidebar.is_expanded("group:favorites");
        sidebar.update(&items);
        if !had_favorites {
            sidebar.set_expanded("group:favorites", true);
        }
        if was_bare {
            sidebar.set_expanded(PAGES, true);
        }
        if let Some(window) = sidebar.window_frame_window() {
            tiles::refresh(&window);
        }
        let picked = self.picked.borrow();
        sidebar.set_selected(match picked.as_deref() {
            // Large buttons are no rows, and show it themselves.
            Some(_) if self.tiles.favorites => None,
            Some(favorite) => Some(favorite),
            None => here,
        });
        if let Some(bin) = &self.bin {
            bin.select(self.tabs.here().place == Place::Trash);
        }
    }

    /// The toolbar's menu, for the page that is open.
    fn menu_here(&self, cx: &App) -> Menu<Act> {
        let id = self.active_id().unwrap_or_default();
        let workspace = self.library.as_ref().map(|library| &library.read(cx).workspace);
        let split = self.side.is_some();
        let node = workspace.and_then(|workspace| workspace.node(&id));
        let favorite = workspace.is_some_and(|workspace| workspace.is_favorite(&id));
        let template = workspace.is_some_and(|workspace| workspace.is_template(&id));
        page_menu(node, node.is_some_and(Node::is_database), favorite, template, true, split, Menu::new())
    }

    fn fill_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = cx.entity();
        let run = |act: fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
            let shell = shell.clone();
            move |window: &mut Window, cx: &mut App| {
                shell.update(cx, |shell, cx| act(shell, window, cx));
            }
        };
        let stepper = shell.clone();
        let menus = shell.clone();
        let picks = shell.clone();
        let build = move |cx: &App| menus.read(cx).menu_here(cx);
        let shown = build.clone();
        let has_page = self.active_id().is_some();
        let tab = self.tabs.here();
        let bar = self.tab_bar.clone();
        let back = ToolbarSegment::new("chevron.left", "Back").enabled(tab.at > 0);
        let onward = tab.at + 1 < tab.history.len();
        let mut steps = vec![back];
        // Made with both, and only then made to fit, so that its overflow menu has both too.
        let made = fit_steps(window, onward);
        if onward || !made {
            steps.push(ToolbarSegment::new("chevron.right", "Forward").enabled(onward));
        }
        // The system's own, which knows its picture, its place and what to do. Only its name counts.
        let (toggle, edge) = unsafe {
            (NSToolbarToggleSidebarItemIdentifier, NSToolbarSidebarTrackingSeparatorItemIdentifier)
        };
        let items = [
            ToolbarItem::flexible_space(),
            ToolbarItem::symbol(toggle.to_string(), "sidebar.leading", "Sidebar"),
            ToolbarItem::separator(edge.to_string(), 0),
            ToolbarItem::group(STEPS, "Back and Forward", steps, 0)
            .selection(ToolbarSelection::Momentary)
            .on_select(move |index, window, cx| {
                let by = if index == 0 { -1 } else { 1 };
                stepper.update(cx, |shell, cx| shell.step(by, window, cx));
            }),
            ToolbarItem::view(TABS, "Tabs", Default::default(), move |main| {
                bar.clone().map_or_else(|| NSView::new(main), Retained::into_super)
            }),
            ToolbarItem::symbol("tab", "plus", "New Tab")
                .tool_tip("New tab (⌘T)")
                .on_click(run(|shell, window, cx| shell.new_tab(window, cx))),
            ToolbarItem::symbol("search", "magnifyingglass", "Search")
                .tool_tip("Search all pages (⌘P)")
                .on_click(run(|shell, window, cx| {
                    shell.open_palette(Aim::Open, window, cx);
                })),
            ToolbarItem::symbol("new", "square.and.pencil", "New Page")
                .tool_tip("New page (⌘N)")
                .on_click(run(|shell, window, cx| {
                    shell.create(None, "", false, window, cx);
                })),
            // Never without rows, as AppKit then keeps the first that it gets for a title.
            ToolbarItem::menu("page", "ellipsis", "Page Options", self.menu_here(cx).entries)
                .tool_tip("Page options")
                .enabled(has_page)
                .entries_on_open(move |_, cx| shown(cx).entries)
                .on_select(move |index, window, cx| {
                    if let Some(Some(act)) = build(cx).picks.get(index).cloned() {
                        picks.update(cx, |shell, cx| shell.act_here(act, window, cx));
                    }
                }),
        ];
        set_toolbar(window, cx, Some(ToolbarStyle::Unified), &items);
        fit_steps(window, onward);
        adjust_toolbar(window);
    }

    // ------------------------------------------------------------ the rest of the window

    fn draw_trash(&mut self, top: Pixels, window: &Window, cx: &Context<Self>) -> AnyElement {
        let height = self.trash_scroll.bounds().size.height;
        let stretch = self.trash_bounce.stretch(height, window);
        let Some(library) = &self.library else {
            return div().into_any_element();
        };
        let trash = library.read(cx).workspace.trash();
        let rows = trash.iter().rev().enumerate().map(|(index, thrown)| {
            let (back, gone) = (thrown.id.clone(), thrown.id.clone());
            let title = if thrown.title.is_empty() {
                quire_core::store::UNTITLED
            } else {
                &thrown.title
            };
            let today = Stamp::today().date;
            let when = Stamp::parse(&thrown.when).map_or(thrown.when.clone(), |when| {
                let day = Stamp::day(when.date).label(today);
                let day = day.replace("Today", "today").replace("Yesterday", "yesterday");
                match when.time {
                    Some(time) => format!("{day} at {}", time.format("%H:%M")),
                    None => day,
                }
            });
            div()
                .flex()
                .items_center()
                .gap_3()
                .py_2()
                .border_b_1()
                .border_color(theme::separator())
                .child(theme::symbol(
                    "doc.text",
                    px(15.),
                    SystemColor::SecondaryLabel,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(title.to_owned()))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(theme::secondary())
                                .child(format!("Deleted {when}")),
                        ),
                )
                .child(
                    native_button(("restore", index), "Restore").on_click(cx.listener(
                        move |shell, _, window, cx| {
                            let done = shell.attempt("restore the page", cx, |workspace| {
                                workspace.restore(&back)
                            });
                            if done.is_some() {
                                shell.go(Place::Page(back.clone()), window, cx);
                            }
                        },
                    )),
                )
                .child(
                    native_button(("erase", index), "Delete…").on_click(cx.listener(
                        move |shell, _, _, cx| {
                            shell.erase(vec![gone.clone()], cx);
                        },
                    )),
                )
        });
        let rows: Vec<_> = rows.collect();
        let empty = rows.is_empty();
        div()
            .id("trash")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.trash_scroll)
            .on_scroll_wheel(cx.listener(|shell, event, _, cx| {
                if shell.trash_bounce.wheel(event, &shell.trash_scroll) {
                    cx.notify();
                }
            }))
            .pt(top)
            .child(
                div()
                    .relative()
                    .top(stretch)
                    .max_w(px(860.))
                    .mx_auto()
                    .px(px(72.))
                    .py_4()
                    .text_size(px(14.))
                    .text_color(theme::label())
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .pb_4()
                            .child(
                                div()
                                    .text_size(px(34.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("Bin"),
                            )
                            .when(!empty, |head| {
                                head.child(native_button("empty", "Empty Bin…").on_click(
                                    cx.listener(|shell, _, _, cx| {
                                        let all = shell.library.as_ref().map(|library| {
                                            let trash = library.read(cx).workspace.trash();
                                            trash.iter().map(|thrown| thrown.id.clone()).collect()
                                        });
                                        shell.erase(all.unwrap_or_default(), cx);
                                    }),
                                ))
                            }),
                    )
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .text_color(theme::secondary())
                                .child("Pages you move to the Bin stay here until you delete them."),
                        )
                    }),
            )
            .into_any_element()
    }

    fn erase(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some(library) = &self.library else {
            return;
        };
        let trash = library.read(cx).workspace.trash();
        let title = |id: &String| {
            let thrown = trash.iter().find(|thrown| thrown.id == *id)?;
            Some(thrown.title.clone()).filter(|title| !title.is_empty())
        };
        let what = match &ids[..] {
            [] => return,
            [id] => title(id).map_or("this page".to_owned(), |title| format!("“{title}”")),
            ids => format!("the {} pages in the Bin", ids.len()),
        };
        let message = format!("Are you sure you want to permanently delete {what}?");
        cx.spawn(async move |shell, cx| {
            if ask::destroys(message, "You can’t undo this action.", "Delete", cx).await {
                shell
                    .update(cx, |shell, cx| {
                        for id in ids {
                            shell.attempt("delete the page", cx, |workspace| workspace.erase(&id));
                        }
                    })
                    .ok();
            }
        })
        .detach();
    }

    fn draw_welcome(&self, cx: &Context<Self>) -> AnyElement {
        let choose = native_button("choose", "Choose Folder…").default_button(true).on_click(
            cx.listener(|shell, _, window, cx| shell.go_on(window, cx)),
        );
        let text = "Choose a folder for your notes and databases. They are kept there as ordinary \
                    Markdown files that you can read, sync and back up yourself.";
        greeting("book.fill", "Welcome to Quire", text)
            .children(self.trouble.clone().map(|trouble| {
                div().text_size(px(13.)).text_color(theme::alarm()).child(format!("{} {}", trouble.title, trouble.detail))
            }))
            .child(div().pt_3().child(choose))
            .into_any_element()
    }

    fn draw_permissions(&self, permissions: &Entity<Permissions>, cx: &Context<Self>) -> AnyElement {
        let go_on = native_button("continue", "Continue").default_button(true).on_click(
            cx.listener(|shell, _, window, cx| shell.go_on(window, cx)),
        );
        let text = "Quire can do more if macOS lets it. Both can wait: you will be asked when they are \
                    needed, and can change them in Settings.";
        let rows = settings_window::group(permissions::rows(permissions, cx));
        greeting("checkmark.shield.fill", "Permissions", text)
            .child(div().pt_3().w(px(460.)).text_size(px(13.)).child(rows))
            .child(div().pt_3().child(go_on))
            .into_any_element()
    }

    /// Tells what went wrong, one thing at a time.
    fn tell_trouble(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Before there is a library, the welcome screen says it.
        let Some(library) = self.library.clone().filter(|_| !self.telling) else {
            return;
        };
        let Some(own) = chrome_host(window).window() else {
            return;
        };
        let trouble = self.trouble.take();
        let trouble = trouble.or_else(|| library.update(cx, |library, _| library.trouble.take()));
        let Some(trouble) = trouble else {
            return;
        };
        self.telling = true;
        cx.spawn(async move |shell, cx| {
            ask::tell(trouble, &own, cx).await;
            shell
                .update(cx, |shell, cx| {
                    shell.telling = false;
                    // There may be more by now.
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    fn find(&mut self, step: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.active() {
            page.update(cx, |page, cx| page.find(step, window, cx));
        }
    }

    fn title(&self, cx: &App) -> String {
        let library = self.library.as_ref().map(|library| library.read(cx));
        match (&self.tabs.here().place, library) {
            (Place::Page(id), Some(library)) => library
                .workspace
                .node(id)
                .map_or("Quire", Node::title)
                .to_owned(),
            (place, _) => place.label().map_or("Quire", |(name, _)| name).into(),
        }
    }
}

macro_rules! page_actions {
    ($element:expr, $cx:expr, $($action:ident => $act:expr),* $(,)?) => {
        $element$(.on_action($cx.listener(|shell: &mut Shell, _: &$action, window, cx| {
            shell.act_here($act, window, cx);
        })))*
    };
}

/// Has the button to go forward only while there is somewhere to go, as in Safari. The item stays the
/// same one, as AppKit makes a show of putting in another. False if the toolbar is not there yet.
fn fit_steps(window: &Window, onward: bool) -> bool {
    let view = toolbar_item_view(window, STEPS);
    let Some(control) = view.and_then(|view| view.downcast::<NSSegmentedControl>().ok()) else {
        return false;
    };
    let count = if onward { 2 } else { 1 };
    if control.segmentCount() == count {
        return true;
    }
    control.setSegmentCount(count);
    if onward {
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("chevron.right"),
            Some(&NSString::from_str("Forward")),
        );
        control.setImage_forSegment(image.as_deref(), 1);
    }
    control.invalidateIntrinsicContentSize();
    control.sizeToFit();
    true
}

/// NativeGPUI puts an arrow beside every menu in the toolbar, which three dots do without, and AppKit
/// puts glass behind every item, which the tabs do without.
fn adjust_toolbar(window: &Window) {
    let toolbar = chrome_host(window).window().and_then(|window| window.toolbar());
    for item in toolbar.iter().flat_map(|toolbar| toolbar.items()) {
        if let Some(menu) = item.downcast_ref::<NSMenuToolbarItem>() {
            menu.setShowsIndicator(false);
        }
        if item.itemIdentifier().to_string() == TABS {
            item.setBordered(false);
        }
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tell_menus(cx);
        if window.focused(cx).is_none() {
            // Menu commands go to what has the focus, so something always must.
            window.focus(&self.focus, cx);
        }
        if self.library.is_some() && self.sidebar.is_none() {
            self.install_sidebar(window, cx);
        }
        let colors = prefs::get().colors;
        if self.colors != colors {
            self.colors = colors;
            if let Some(sidebar) = &self.sidebar {
                reload(sidebar, self.bin.as_ref(), cx);
            }
            if let Some(tabs) = &self.tab_bar {
                tabs.setNeedsDisplay(true);
            }
        }
        let tiles = prefs::get().tiles;
        self.stale |= std::mem::replace(&mut self.tiles, tiles) != tiles;
        // Not the app's, which are those of whichever window has moved its sidebar last.
        let metrics = self.sidebar.as_ref().map(NativeSidebar::metrics).unwrap_or_default();
        let (left, top) = if self.library.is_some() {
            (metrics.left, metrics.top.max(px(52.)))
        } else {
            (px(0.), px(0.))
        };
        // A tab with nothing in it always asks what to open.
        if self.tabs.here().place == Place::Nothing {
            if self.palette.is_none() {
                self.open_palette(Aim::Open, window, cx);
            }
        }
        // While the field is still there, or the window would keep the keys to itself.
        if self.palette.is_none() && std::mem::take(&mut self.asked) && is_writing_natively() {
            focus_gpui(window);
        }
        self.asked |= self.palette.is_some();
        let hidden = self.sidebar.as_ref().is_some_and(NativeSidebar::is_collapsed);
        if self.sidebar.is_some() && self.settings.hidden != hidden {
            self.settings.hidden = hidden;
            self.settings.save();
        }
        let stale = std::mem::take(&mut self.stale);
        if let Some(library) = self.library.clone() {
            if stale {
                let workspace = &library.read(cx).workspace;
                self.tabs.prune(|id| workspace.node(id).is_some());
            }
            // Also when the window or the sidebar is made wider, for its place in the middle.
            self.fill_tab_bar(left, window, cx);
        }
        if stale && self.library.is_some() {
            self.fill_sidebar(cx);
            self.fill_toolbar(window, cx);
            window.set_window_title(&self.title(cx));
        }
        let content = match (&self.library, &self.tabs.here().place, &self.page) {
            (None, _, _) => match &self.setup {
                Some((_, permissions)) => self.draw_permissions(permissions, cx),
                None => self.draw_welcome(cx),
            },
            (_, Place::Trash, _) => self.draw_trash(top, window, cx),
            (_, Place::Calendar | Place::Tasks, _) => match &self.agenda {
                Some(agenda) => {
                    agenda.update(cx, |agenda, _| agenda.top = top);
                    agenda.clone().into_any_element()
                }
                None => div().into_any_element(),
            },
            (_, Place::Page(_), Some(page)) => {
                page.update(cx, |page, _| {
                    page.top = top;
                    page.narrow = false;
                });
                page.clone().into_any_element()
            }
            _ => div().into_any_element(),
        };
        let palette = self.draw_palette(window, cx);
        self.tell_trouble(window, cx);
        let hint = self.draw_hint(left, top, cx);
        let root = div()
            .relative()
            .size_full()
            .key_context("Shell")
            .track_focus(&self.focus)
            // The keys go to GPUI, so AppKit does not press the button for Return.
            .when(self.library.is_none(), |root| {
                root.on_key_down(cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "enter" && !event.is_held {
                        shell.go_on(window, cx);
                    }
                }))
            })
            .font_family(prefs::font(crate::line::Face::System))
            .on_action(cx.listener(|shell, _: &NewPage, window, cx| {
                shell.create(None, "", false, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NewFromTemplate, window, cx| {
                shell.open_palette(Aim::Template, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NewSubpage, window, cx| {
                let here = shell.active_id();
                shell.create(here, "", false, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NewDatabase, window, cx| {
                shell.create(None, "", true, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &OpenFolder, window, cx| {
                shell.ask_for_folder(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Import, window, cx| shell.import(window, cx)))
            .on_action(cx.listener(|shell, _: &QuickOpen, window, cx| {
                shell.open_palette(Aim::Open, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Back, window, cx| shell.step_active(-1, window, cx)))
            .on_action(cx.listener(|shell, _: &Forward, window, cx| {
                shell.step_active(1, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ToggleSplit, window, cx| {
                shell.toggle_split(window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ShowCalendar, window, cx| {
                shell.go(Place::Calendar, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ShowTasks, window, cx| {
                shell.go(Place::Tasks, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ShowTrash, window, cx| {
                shell.go(Place::Trash, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Undo, window, cx| shell.undo(true, window, cx)))
            .on_action(cx.listener(|shell, _: &Redo, window, cx| shell.undo(false, window, cx)))
            .on_action(cx.listener(|shell, _: &FindInPage, window, cx| {
                shell.find(None, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FindNext, window, cx| {
                shell.find(Some(true), window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FindPrevious, window, cx| {
                shell.find(Some(false), window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NextMisspelt, window, cx| {
                if let Some(page) = shell.active() {
                    page.update(cx, |page, cx| page.next_misspelt(window, cx));
                }
            }))
            .on_action(cx.listener(|shell, _: &NewTab, window, cx| shell.new_tab(window, cx)))
            .on_action(cx.listener(|shell, _: &NextTab, window, cx| {
                shell.show_tab(shell.tabs.beside(1), window, cx);
            }))
            .on_action(cx.listener(|shell, _: &PreviousTab, window, cx| {
                shell.show_tab(shell.tabs.beside(-1), window, cx);
            }))
            .on_action(cx.listener(|shell, tab: &ShowTab, window, cx| {
                let last = shell.tabs.len() - 1;
                let index = if tab.0 == 9 { last } else { tab.0 - 1 };
                shell.show_tab(index, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &CloseTab, window, cx| {
                if shell.tabs.len() > 1 {
                    shell.close_tab(shell.tabs.shown(), window, cx);
                } else {
                    shell.flush(cx);
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|shell, _: &CloseWindow, window, cx| {
                shell.flush(cx);
                window.remove_window();
            }));
        let root = page_actions!(root, cx,
            ToggleFavorite => Act::Favorite,
            DuplicatePage => Act::Duplicate,
            MovePage => Act::Move,
            CopyPageLink => Act::CopyLink,
            MoveToTrash => Act::Trash,
            RevealInFinder => Act::Reveal,
            ToggleFullWidth => Act::FullWidth,
            ToggleSmallText => Act::SmallText,
            FontSystem => Act::Font(Typeface::System),
            FontSerif => Act::Font(Typeface::Serif),
            FontMono => Act::Font(Typeface::Mono),
            EditIcon => Act::Icon,
            ExportMarkdown => Act::Markdown,
            ExportHtml => Act::Html,
            ExportPdf => Act::Pdf,
            ToggleTemplate => Act::Template,
        );
        let split = self.side.as_ref().filter(|_| self.library.is_some());
        let content = match split {
            Some(side) => self.draw_split(content, side, left, top, window, cx),
            None => content,
        };
        // Two pages have one each.
        let bar = (self.library.is_some() && split.is_none()).then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(top)
                .child(top_bar(0, self.is_text_under(cx)))
        });
        let shown = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .left(left)
            .overflow_hidden()
            .child(content)
            .children(bar)
            .children(palette)
            .children(hint);
        with_views(root.child(shown).into_any_element(), window, cx)
    }
}
