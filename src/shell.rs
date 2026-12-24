//! The window: the sidebar with all pages, the toolbar, and the page that is open.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, CursorStyle, Entity, FocusHandle, Focusable, FontWeight, Pixels,
    PromptLevel, Render, ScrollHandle, SharedString, Window, div, prelude::*, px,
};
use native_gpui::sidebar::{
    NativeSidebar, SidebarExpand, SidebarItem, SidebarMetrics, SidebarMove, SidebarOptions,
    sidebar_group, sidebar_item,
};
use native_gpui::tokens::SystemColor;
use native_gpui::{
    MenuEntry, ToolbarItem, ToolbarSegment, ToolbarSelection, ToolbarStyle,
    chrome_host, native_button, native_root, set_toolbar,
    toolbar_item_view,
};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSEvent, NSEventModifierFlags, NSImage, NSMenuToolbarItem, NSSegmentedControl,
    NSToolbarSidebarTrackingSeparatorItemIdentifier, NSToolbarToggleSidebarItemIdentifier, NSView,
};
use objc2_foundation::NSString;
use quire_core::date::Stamp;
use quire_core::store::{Node, Typeface, Workspace};

use crate::bounce::Bounce;
use crate::editor::{matches, panel};
use crate::emblem;
use crate::field::{Field, FieldEvent};
use crate::keys::*;
use crate::library::Library;
use crate::line::Look;
use crate::menu::Menu;
use crate::nesting::{self, Nested, Row};
use crate::page::{PageEvent, PageView, small_icon};
use crate::settings::Settings;
use crate::tab_bar::{Face, Icon, Shown, TabBar, TabEvent};
use crate::tabs::{Place, Tab, Tabs};
use crate::theme;
use crate::top_bar::top_bar;
use crate::trade;

const FAVORITE: &str = "favorite:";
const PAGES: &str = "group:pages";
const TRASH: &str = "place:trash";
/// The toolbar item to go back and forward.
const STEPS: &str = "steps";
/// The toolbar item with the tabs.
const TABS: &str = "tabs";

/// How long the pointer rests on a tab before it says more about its page.
const HINT_AFTER: Duration = Duration::from_millis(700);

/// What a page's menu can do, in the sidebar and in the toolbar.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    NewTab,
    NewPage,
    NewDatabase,
    Favorite,
    Duplicate,
    Move,
    CopyLink,
    Reveal,
    Trash,
    Icon,
    FullWidth,
    SmallText,
    Font(Typeface),
    Markdown,
    Html,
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
    field: Entity<Field>,
    index: usize,
    /// The page to move to what is picked, rather than opening that.
    moving: Option<String>,
    scroll: ScrollHandle,
    _events: gpui::Subscription,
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
    sidebar: Option<NativeSidebar>,
    /// Ids of the favourites, where the sidebar's menus can see them.
    favorites: Rc<RefCell<Vec<String>>>,
    /// And those of databases.
    databases: Rc<RefCell<Vec<String>>>,
    page: Option<Entity<PageView>>,
    trash_scroll: ScrollHandle,
    trash_bounce: Bounce,
    tabs: Tabs,
    tab_bar: Option<Retained<TabBar>>,
    hint: Option<Hint>,
    palette: Option<Palette>,
    focus: FocusHandle,
    /// The sidebar or toolbar no longer shows what is there.
    stale: bool,
    trouble: Option<String>,
    subscriptions: Vec<gpui::Subscription>,
    page_events: Option<gpui::Subscription>,
    watch: Option<gpui::Task<()>>,
}

impl Focusable for Shell {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// `whole` for the toolbar's menu, which has what is about the page itself too.
fn page_menu(node: Option<&Node>, database: bool, favorite: bool, whole: bool) -> Menu<Act> {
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
        .item("HTML…", "globe", Act::Html);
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
                .separator()
        })
        .when(!whole, |menu| {
            menu.item("New Page Inside", "doc.badge.plus", Act::NewPage)
                .when(!database, |menu| {
                    menu.item("New Database Inside", "tablecells", Act::NewDatabase)
                })
                .separator()
        })
        .item(star.0, star.1, Act::Favorite)
        .when(whole, |menu| {
            menu.when(!database, |menu| {
                let small = MenuEntry::item("Small Text").checked(look.small_text);
                let wide = MenuEntry::item("Full Width").checked(look.full_width);
                menu.separator()
                    .submenu("Font", "textformat", fonts)
                    .entry(small, Act::SmallText)
                    .entry(wide, Act::FullWidth)
            })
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

impl Shell {
    pub fn new(settings: Settings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut shell = Self {
            library: None,
            sidebar: None,
            favorites: Rc::default(),
            databases: Rc::default(),
            page: None,
            trash_scroll: ScrollHandle::new(),
            trash_bounce: Bounce::default(),
            tabs: Tabs::new([], 0),
            tab_bar: None,
            hint: None,
            palette: None,
            focus: cx.focus_handle(),
            stale: true,
            trouble: None,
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
                shell.trouble = Some(format!("{} cannot be found.", folder.display()));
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
                self.trouble = Some(format!("Could not open {}: {error}", folder.display()));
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
                    self.trouble = Some(format!("Could not write to {}: {error}", folder.display()));
                    return cx.notify();
                }
            }
        }
        let library = cx.new(|cx| {
            let mut library = Library::new(workspace);
            library.calendars_soon(cx);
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
                }
            }),
        ];
        self.trouble = None;
        self.palette = None;
        self.page = None;
        self.hint = None;
        self.settings.folder = Some(folder.clone());
        self.settings.save();
        self.stale = true;
        let (pages, shown) = {
            let workspace = &library.read(cx).workspace;
            tabs.retain(|id| workspace.node(id).is_some());
            if tabs.is_empty() {
                let first = first
                    .clone()
                    .filter(|id| workspace.node(id).is_some())
                    .or_else(|| workspace.children(None).next().map(|node| node.row.id.clone()));
                tabs.extend(first);
            }
            let shown = tabs.iter().position(|id| Some(id) == first.as_ref());
            (tabs, shown.unwrap_or(0))
        };
        self.library = Some(library);
        self.tabs = Tabs::new(pages.into_iter().map(Place::Page), shown);
        self.load(window, cx);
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
        if gone {
            self.page = None;
            self.tabs.here_mut().place = Place::Nothing;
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
        if let Some(page) = &self.page {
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
                shell
                    .update_in(cx, |shell, window, cx| {
                        shell.settings.fleeting = false;
                        shell.open_folder(folder, window, cx);
                    })
                    .ok();
            }
        })
        .detach();
    }

    // ------------------------------------------------------------ going places

    fn go(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.here_mut();
        if tab.place != place {
            tab.history.truncate(tab.at + 1);
            tab.history.push(place.clone());
            tab.at = tab.history.len() - 1;
        }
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

    fn show(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.here().place == place {
            self.palette = None;
            self.stale = true;
            return cx.notify();
        }
        self.flush(cx);
        let tab = self.tabs.here_mut();
        tab.place = place;
        tab.scroll = Default::default();
        self.load(window, cx);
    }

    /// Makes the page of the tab that is shown. Those of the others are not kept, since a page that
    /// is open twice would write over itself.
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.hint = None;
        self.stale = true;
        self.page = None;
        self.page_events = None;
        let tab = self.tabs.here();
        if let (Place::Page(id), Some(library)) = (tab.place.clone(), &self.library) {
            if library.read(cx).workspace.node(&id).is_none() {
                self.trouble = Some("That page is no longer here.".into());
                self.tabs.here_mut().place = Place::Nothing;
                return cx.notify();
            }
            let page = cx.new(|cx| PageView::new(library.clone(), &id, window, cx));
            page.read(cx).scroll.set_offset(tab.scroll);
            let events = cx.subscribe_in(&page, window, |shell, _, event, window, cx| {
                let PageEvent::Open(id) = event;
                shell.follow(Place::Page(id.clone()), window, cx);
            });
            self.page_events = Some(events);
            self.page = Some(page);
            self.settings.page = Some(id);
        }
        self.remember_tabs();
        window.focus(&self.focus, cx);
        cx.notify();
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

    // ------------------------------------------------------------ tabs

    fn remember_tabs(&mut self) {
        (self.settings.tabs, self.settings.tab) = self.tabs.pages();
        self.settings.save();
    }

    /// To be called before another tab is shown.
    fn leave_tab(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        if let Some(page) = &self.page {
            self.tabs.here_mut().scroll = page.read(cx).scroll.offset();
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
            let icon = match (place, node) {
                (Place::Trash, _) => Icon::Symbol("trash"),
                (_, Some(node)) => match (&node.look.icon, workspace) {
                    (Some(icon), Some(workspace)) if icon.contains('/') => {
                        Icon::Picture(workspace.root().join(icon))
                    }
                    (Some(icon), _) => Icon::Emoji(icon.clone()),
                    _ if node.is_database() => Icon::Symbol("tablecells"),
                    _ => Icon::Symbol("doc.text"),
                },
                _ => Icon::Symbol("plus.square.dashed"),
            };
            let title = match place {
                Place::Trash => "Bin".to_owned(),
                _ => node.map_or("New Tab", Node::title).to_owned(),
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

    // ------------------------------------------------------------ what a page's menu does

    fn act(&mut self, act: Act, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // What was just typed belongs in a copy, an export, or the trash too.
        self.flush(cx);
        let Some(library) = self.library.clone() else {
            return;
        };
        match act {
            Act::NewTab => self.open_behind(Place::Page(id.to_owned()), cx),
            Act::NewPage => self.create(Some(id.to_owned()), "", false, window, cx),
            Act::NewDatabase => self.create(Some(id.to_owned()), "", true, window, cx),
            Act::Favorite => {
                let on = !library.read(cx).workspace.is_favorite(id);
                self.attempt("change the favourites", cx, |workspace| {
                    workspace.set_favorite(id, on)
                });
            }
            Act::Duplicate => {
                let copy = self.attempt("copy the page", cx, |workspace| workspace.duplicate(id));
                if let Some(copy) = copy {
                    self.go(Place::Page(copy), window, cx);
                }
            }
            Act::Move => self.open_palette(Some(id.to_owned()), window, cx),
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
                if let Some(page) = &self.page {
                    page.update(cx, |page, cx| page.open_icons(window, cx));
                }
            }
            Act::FullWidth => self.look(id, cx, |look| look.full_width = !look.full_width),
            Act::SmallText => self.look(id, cx, |look| look.small_text = !look.small_text),
            Act::Font(font) => self.look(id, cx, |look| look.typeface = font),
            Act::Markdown | Act::Html => self.export(id, act == Act::Html, cx),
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
        if let Some(id) = self.current() {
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
                        shell.trouble = Some(format!("Could not export: {error}"));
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
        moving: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.library.is_none() {
            return;
        }
        let hint = if moving.is_some() {
            "Move to…"
        } else {
            "Search or open a page…"
        };
        let field = cx.new(|cx| {
            Field::new("", Look::new(px(17.)), window, cx)
                .single()
                .placeholder(hint)
        });
        let events = cx.subscribe_in(&field, window, |shell, _, event, window, cx| {
            let found = shell.found(cx);
            let Some(palette) = &mut shell.palette else {
                return;
            };
            match event {
                FieldEvent::Changed => palette.index = 0,
                FieldEvent::Left(down) if !found.is_empty() => {
                    let step = if *down { 1 } else { found.len() - 1 };
                    palette.index = (palette.index + step) % found.len();
                    palette.scroll.scroll_to_item(palette.index);
                }
                FieldEvent::Submitted => {
                    if let Some(picked) = found.get(palette.index).cloned() {
                        shell.pick(picked, window, cx);
                    }
                }
                FieldEvent::Cancelled => {
                    // An empty tab gets a new one at once.
                    shell.palette = None;
                    window.focus(&shell.focus, cx);
                }
                _ => return,
            }
            cx.notify();
        });
        window.focus(&field.focus_handle(cx), cx);
        self.palette = Some(Palette {
            field,
            index: 0,
            moving,
            scroll: ScrollHandle::new(),
            _events: events,
        });
        cx.notify();
    }

    fn found(&self, cx: &App) -> Vec<Found> {
        let (Some(palette), Some(library)) = (&self.palette, &self.library) else {
            return Vec::new();
        };
        let workspace = &library.read(cx).workspace;
        let query = palette.field.read(cx).text().trim().to_owned();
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
        if let Some(moving) = &palette.moving {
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
        if query.is_empty() {
            let mut recent: Vec<&Node> = workspace.nodes().collect();
            recent.sort_by_key(|node| std::cmp::Reverse(node.row.edited));
            return recent
                .into_iter()
                .take(20)
                .map(|node| entry(&node.row.id, String::new()))
                .collect();
        }
        let hits = workspace.search(&query);
        hits.into_iter()
            .take(50)
            .map(|hit| entry(&hit.id, hit.excerpt))
            .chain([Found::Create(query)])
            .collect()
    }

    fn pick(&mut self, picked: Found, window: &mut Window, cx: &mut Context<Self>) {
        let moving = self.palette.take().and_then(|palette| palette.moving);
        let target = match (picked, moving) {
            (Found::Create(title), _) => return self.create(None, &title, false, window, cx),
            (Found::Page { id, .. }, None) => return self.go(Place::Page(id), window, cx),
            (Found::TopLevel, None) => return,
            (Found::Page { id, .. }, Some(moving)) => (Some(id), moving),
            (Found::TopLevel, Some(moving)) => (None, moving),
        };
        let (parent, moving) = target;
        self.attempt("move the page", cx, |workspace| {
            workspace.move_to(&moving, parent.as_deref(), usize::MAX)
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn draw_palette(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let palette = self.palette.as_ref()?;
        let library = self.library.as_ref()?;
        let workspace = &library.read(cx).workspace;
        let found = self.found(cx);
        let rows = found.into_iter().enumerate().map(|(index, found)| {
            let chosen = index == palette.index;
            let picked = found.clone();
            let (icon, title, path, excerpt) = match found {
                Found::Page { id, path, excerpt } => {
                    let node = workspace.node(&id);
                    (
                        node.map(|node| small_icon(node, workspace.root(), px(16.))),
                        node.map_or("", Node::title).to_owned(),
                        path,
                        excerpt,
                    )
                }
                Found::TopLevel => (
                    Some(theme::symbol("tray", px(15.), SystemColor::SecondaryLabel)),
                    "Top Level".into(),
                    "".into(),
                    "".into(),
                ),
                Found::Create(title) => (
                    Some(theme::symbol("plus", px(14.), SystemColor::SecondaryLabel)),
                    format!("New page “{title}”"),
                    "".into(),
                    "".into(),
                ),
            };
            div()
                .id(("found", index))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py(px(6.))
                .rounded_lg()
                .when(chosen, |row| row.bg(theme::accent().opacity(0.18)))
                .hover(|style| style.bg(theme::hover()))
                .cursor(CursorStyle::PointingHand)
                .child(div().w(px(18.)).flex_none().children(icon))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_baseline()
                                .gap_2()
                                .child(div().flex_none().max_w(px(380.)).truncate().child(title))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(theme::tertiary())
                                        .child(path),
                                ),
                        )
                        .when(!excerpt.is_empty(), |text| {
                            text.child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme::secondary())
                                    .child(excerpt),
                            )
                        }),
                )
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.pick(picked.clone(), window, cx);
                }))
        });
        let rows: Vec<_> = rows.collect();
        let none = rows.is_empty();
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(110.))
                .child(
                    panel()
                        .rounded_xl()
                        .w(px(600.))
                        .p_2()
                        .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                            let moving = shell.palette.as_ref().is_some_and(|it| it.moving.is_some());
                            if shell.tabs.here().place == Place::Nothing && !moving {
                                return;
                            }
                            shell.palette = None;
                            window.focus(&shell.focus, cx);
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .px_3()
                                .py_2()
                                .child(theme::symbol(
                                    if palette.moving.is_some() {
                                        "arrow.turn.down.right"
                                    } else {
                                        "magnifyingglass"
                                    },
                                    px(16.),
                                    SystemColor::SecondaryLabel,
                                ))
                                .child(palette.field.clone()),
                        )
                        .child(
                            div()
                                .id("results")
                                .pt_1()
                                .border_t_1()
                                .border_color(theme::separator())
                                .max_h(px(400.))
                                .overflow_y_scroll()
                                .track_scroll(&palette.scroll)
                                .children(rows)
                                .when(none, |list| {
                                    list.child(
                                        div()
                                            .p_3()
                                            .text_color(theme::secondary())
                                            .child(if workspace.nodes().next().is_none() {
                                                "No pages yet. Press ⌘N for a new one."
                                            } else {
                                                "Nothing found"
                                            }),
                                    )
                                }),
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
                Some(TRASH) => Place::Trash,
                Some(id) if id.starts_with("group:") => return,
                Some(id) => Place::Page(id.strip_prefix(FAVORITE).unwrap_or(id).to_owned()),
                None => return,
            };
            shell.follow(place, window, cx);
        }));
        let (favorites, databases) = (self.favorites.clone(), self.databases.clone());
        let menu = move |id: &str| {
            let id = id.strip_prefix(FAVORITE).unwrap_or(id);
            if id.contains(':') {
                return Menu::new();
            }
            let favorite = favorites.borrow().iter().any(|favorite| favorite == id);
            let database = databases.borrow().iter().any(|database| database == id);
            page_menu(None, database, favorite, false)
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
        self.sidebar = Some(sidebar);
        self.fill_sidebar(cx);
        if let Some(sidebar) = &self.sidebar {
            for id in ["group:favorites", PAGES, "group:more"] {
                sidebar.set_expanded(id, true);
            }
            for id in self.settings.expanded.clone() {
                sidebar.set_expanded(&id, true);
            }
        }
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
            match &node.look.icon {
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
        let mut items = Vec::new();
        if !favorites.is_empty() {
            items.push(
                sidebar_group("group:favorites", "Favourites")
                    .children(favorites.into_iter().map(|node| row(node, FAVORITE))),
            );
        }
        let pages = workspace.children(None).map(|node| tree(workspace, node));
        items.push(sidebar_group(PAGES, "Pages").children(pages.collect::<Vec<_>>()));
        let trash = sidebar_item(TRASH, "Bin").symbol("trash");
        items.push(sidebar_group("group:more", "More").child(trash));
        let pages = workspace.children(None).map(|node| nest(workspace, node));
        let mut rows = vec![Row::new(PAGES, pages), Row::new("group:more", [])];
        if !self.favorites.borrow().is_empty() {
            rows.insert(0, Row::new("group:favorites", []));
        }
        if nesting::fill(rows) {
            let sidebar = sidebar.clone();
            cx.spawn(async move |_| {
                let selected = sidebar.selected();
                if let Some(window) = sidebar.window_frame_window() {
                    nesting::reload(&window);
                }
                sidebar.set_selected(selected.as_deref());
            })
            .detach();
        }
        let had_favorites = sidebar.is_expanded("group:favorites");
        sidebar.update(&items);
        if !had_favorites {
            sidebar.set_expanded("group:favorites", true);
        }
        let selected = match &self.tabs.here().place {
            Place::Page(id) => Some(id.as_str()),
            Place::Trash => Some(TRASH),
            Place::Nothing => None,
        };
        sidebar.set_selected(selected);
    }

    /// The toolbar's menu, for the page that is open.
    fn menu_here(&self, cx: &App) -> Menu<Act> {
        let id = self.current().unwrap_or_default();
        let workspace = self.library.as_ref().map(|library| &library.read(cx).workspace);
        let node = workspace.and_then(|workspace| workspace.node(&id));
        let favorite = workspace.is_some_and(|workspace| workspace.is_favorite(&id));
        page_menu(node, node.is_some_and(Node::is_database), favorite, true)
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
        let has_page = self.current().is_some();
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
                    shell.open_palette(None, window, cx);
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
            let when = Stamp::parse(&thrown.when)
                .map_or(thrown.when.clone(), |when| when.label(today));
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
                                .child(format!("Thrown away: {when}")),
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
                        move |shell, _, window, cx| {
                            shell.erase(vec![gone.clone()], window, cx);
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
                                    cx.listener(|shell, _, window, cx| {
                                        let all = shell.library.as_ref().map(|library| {
                                            let trash = library.read(cx).workspace.trash();
                                            trash.iter().map(|thrown| thrown.id.clone()).collect()
                                        });
                                        shell.erase(all.unwrap_or_default(), window, cx);
                                    }),
                                ))
                            }),
                    )
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div()
                                .text_color(theme::secondary())
                                .child("Pages you throw away wait here until you delete them."),
                        )
                    }),
            )
            .into_any_element()
    }

    fn erase(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let what = match ids.len() {
            0 => return,
            1 => "Delete this page for good?".to_owned(),
            count => format!("Delete {count} pages for good?"),
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &what,
            Some("This cannot be undone."),
            &["Delete", "Cancel"],
            cx,
        );
        cx.spawn(async move |shell, cx| {
            if answer.await == Ok(0) {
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
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .bg(theme::paper())
            .text_color(theme::label())
            .child(theme::symbol(
                "book.fill",
                px(64.),
                SystemColor::ControlAccent,
            ))
            .child(
                div()
                    .text_size(px(30.))
                    .font_weight(FontWeight::BOLD)
                    .child("Welcome to Quire"),
            )
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_size(px(14.))
                    .text_color(theme::secondary())
                    .child(
                        "Choose a folder for your notes and databases. They are kept there as \
                         ordinary Markdown files that you can read, sync and back up yourself.",
                    ),
            )
            .children(self.trouble.clone().map(|trouble| {
                div()
                    .text_size(px(13.))
                    .text_color(theme::ink(quire_core::Color::Red))
                    .child(trouble)
            }))
            .child(
                div().pt_3().child(
                    native_button("choose", "Choose Folder…")
                        .on_click(cx.listener(|shell, _, window, cx| {
                            shell.ask_for_folder(window, cx);
                        })),
                ),
            )
            .into_any_element()
    }

    fn draw_trouble(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let library = self.library.as_ref()?;
        let trouble = self
            .trouble
            .clone()
            .or_else(|| library.read(cx).trouble.clone())?;
        let symbol = "exclamationmark.triangle.fill";
        Some(
            div()
                .absolute()
                .bottom(px(20.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    panel()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_4()
                        .py_2()
                        .max_w(px(560.))
                        .child(theme::symbol(symbol, px(16.), SystemColor::SystemOrange))
                        .child(div().flex_1().min_w_0().child(trouble))
                        .child(
                            div()
                                .id("dismiss")
                                .cursor(CursorStyle::PointingHand)
                                .text_color(theme::accent())
                                .child("OK")
                                .on_click(cx.listener(|shell, _, _, cx| {
                                    shell.trouble = None;
                                    if let Some(library) = &shell.library {
                                        library.update(cx, |library, _| library.trouble = None);
                                    }
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    fn find(&mut self, step: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = &self.page {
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
            (Place::Trash, _) => "Bin".into(),
            _ => "Quire".into(),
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
        if window.focused(cx).is_none() {
            // Menu commands go to what has the focus, so something always must.
            window.focus(&self.focus, cx);
        }
        if self.library.is_some() && self.sidebar.is_none() {
            self.install_sidebar(window, cx);
        }
        let metrics = cx
            .try_global::<SidebarMetrics>()
            .copied()
            .unwrap_or_default();
        let (left, top) = if self.library.is_some() {
            (metrics.left, metrics.top.max(px(52.)))
        } else {
            (px(0.), px(0.))
        };
        // A tab with nothing in it always asks what to open.
        if self.tabs.here().place == Place::Nothing {
            match &self.palette {
                None => self.open_palette(None, window, cx),
                // A click beside it gives the focus to the window, where typing goes nowhere.
                Some(palette) if self.focus.is_focused(window) => {
                    window.focus(&palette.field.focus_handle(cx), cx);
                }
                Some(_) => {}
            }
        }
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
            (None, _, _) => self.draw_welcome(cx),
            (_, Place::Trash, _) => self.draw_trash(top, window, cx),
            (_, Place::Page(_), Some(page)) => {
                page.update(cx, |page, _| page.top = top);
                page.clone().into_any_element()
            }
            _ => div().into_any_element(),
        };
        let palette = self.draw_palette(cx);
        let trouble = self.draw_trouble(cx);
        let hint = self.draw_hint(left, top, cx);
        let root = div()
            .relative()
            .size_full()
            .key_context("Shell")
            .track_focus(&self.focus)
            .font_family(native_gpui::tokens::system_font_family())
            .on_action(cx.listener(|shell, _: &NewPage, window, cx| {
                shell.create(None, "", false, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &NewSubpage, window, cx| {
                let here = shell.current();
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
                shell.open_palette(None, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Back, window, cx| shell.step(-1, window, cx)))
            .on_action(cx.listener(|shell, _: &Forward, window, cx| shell.step(1, window, cx)))
            .on_action(cx.listener(|shell, _: &ShowTrash, window, cx| {
                shell.go(Place::Trash, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FindInPage, window, cx| {
                shell.find(None, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FindNext, window, cx| {
                shell.find(Some(true), window, cx);
            }))
            .on_action(cx.listener(|shell, _: &FindPrevious, window, cx| {
                shell.find(Some(false), window, cx);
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
        );
        let text_under = match (&self.tabs.here().place, &self.page) {
            (Place::Page(_), Some(page)) => page.read(cx).is_text_under(cx),
            // The Bin has but a little room above its title.
            _ => self.trash_scroll.offset().y <= px(-16.),
        };
        let bar = self.library.is_some().then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(top)
                .child(top_bar(text_under))
        });
        native_root(
            root.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .left(left)
                    .overflow_hidden()
                    .child(content)
                    .children(bar)
                    .children(palette)
                    .children(hint)
                    .children(trouble),
            ),
        )
    }
}
