//! The window: the sidebar with all pages, the toolbar with the tabs, and the page that is open.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use coffee::pasteboard;
use coffee::*;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSScreen;
use quire_core::Color as Ink;
use quire_core::date::Stamp;
use quire_core::icon::Symbol;
use quire_core::keybinds::System;
use quire_core::session::Session;
use quire_core::statistics::Statistics;
use quire_core::store::{Look as PageLook, Node as Item, Overview as Kind, Typeface, Workspace};
use quire_core::tabs::{Place, Tab, Tabs};
use quire_core::{trade, welcome};

use crate::finder::{self, Aim, Finder};
use crate::ink::{Icon, icon_of};
use crate::library::{Library, Watch};
use crate::look::{self, Look};
use crate::overview::Overview;
use crate::page::Page;
use crate::nesting::{self, Nested, Row};
use crate::pinned_row::PinnedRow;
use crate::prefs::{self, Memory, TileStyle, Tiles};
use crate::pull_down::Rows;
use crate::sidebar::{self, Insets, Sidebar, Told};
use crate::tab_bar::{Face, Shown, TabBar, TabEvent};
use crate::tiles::{self, Tile};
use crate::toolbar::Bar;
use crate::{agenda, ask, colors, emblem, export, menus, reminders, settings, top_bar, typing};

/// The rows of the sidebar that have large buttons in them.
const OVERVIEW_TILES: &str = "tiles:overviews";
const FAVORITE_TILES: &str = "tiles:favorites";
/// The group with all pages, and the one with the favourites.
const PAGES: &str = "group:pages";
const FAVORITES: &str = "group:favorites";
/// A favourite is in the sidebar twice, and has this before its id where it is one.
const FAVORITE: &str = "favorite:";
/// How long the pointer rests on a tab before it says what that is.
const HINT_AFTER: Duration = Duration::from_millis(700);
/// The least that the toolbar takes up at the top. Pages go on under it.
const TOP: f32 = 52.;

/// What the menus need to know of the page that is open.
#[derive(Clone, Default)]
pub struct State {
    pub page: bool,
    pub text: bool,
    pub favorite: bool,
    pub template: bool,
    pub look: PageLook,
}

#[derive(Clone, Copy, Default)]
enum Content {
    #[default]
    Nothing,
    Page(Entity<Page>),
    Overview(Entity<Overview>),
}

/// What a tab says under the pointer.
struct Hint {
    tab: usize,
    /// Its middle, in the window.
    x: f32,
    ready: bool,
    _wait: Timer,
}

/// The parts of the window that are the system's own. Tests have none of them.
struct Chrome {
    bar: Bar,
    bin: Option<PinnedRow>,
    tabs: Retained<TabBar>,
    sidebar: Sidebar,
}

pub struct Shell {
    pub library: Option<Entity<Library>>,
    pub memory: Memory,
    pub state: State,
    tabs: Tabs,
    content: Content,
    chrome: Option<Chrome>,
    /// The rows of the sidebar.
    rows: Vec<sidebar::Item>,
    finder: Option<Entity<Finder>>,
    pub window: Option<WindowId>,
    /// What was clicked last in the sidebar. A favourite is there twice, once as a row or a large button.
    picked: Option<String>,
    /// What the sidebar leaves to the page.
    insets: Insets,
    hint: Option<Hint>,
    /// The colours that the sidebar and the tabs are drawn in, which Coffee does not draw again.
    colors: [[Option<String>; Ink::ALL.len()]; 2],
    /// The day that the sidebar was filled on, which the calendar's icon shows.
    day: NaiveDate,
    /// Whether the text of the page is under the toolbar.
    under: bool,
    minute: Option<Timer>,
}

thread_local! {
    static SHELL: Cell<Option<Entity<Shell>>> = const { Cell::new(None) };
    static DOOR: Cell<Option<Entity<Doorkeeper>>> = const { Cell::new(None) };
    static ROOM: Cell<(f32, f32)> = const { Cell::new((0., TOP)) };
}

/// How far down the toolbar goes, which pages keep free at their start.
pub fn top() -> f32 {
    ROOM.get().1
}

/// How far in from the left the page begins, beside the sidebar.
pub fn left() -> f32 {
    ROOM.get().0
}

/// Asks the shell something at once, for a menu of AppKit's that is about to open.
pub fn ask_now<T: 'static>(ask: impl FnOnce(&mut Shell, &mut Cx) -> T + 'static) -> Option<T> {
    let answer = Rc::new(Cell::new(None));
    let given = answer.clone();
    later(move |shell, cx| given.set(Some(ask(shell, cx))));
    answer.take()
}

pub fn here() -> Option<Entity<Shell>> {
    SHELL.get()
}

/// Has the shell do something once what is being done now is over.
pub fn later(act: impl FnOnce(&mut Shell, &mut Cx) + 'static) {
    coffee::on_main(move |cx| {
        if let Some(shell) = here() {
            shell.update(cx, act);
        }
    });
}

/// Opens a page; with ⌘ held, in a tab behind this one.
pub fn open(id: String) {
    later(move |shell, cx| shell.follow(Place::Page(id), cx));
}

/// Told by what is open whenever it was scrolled. Beyond `end`, its text is under the toolbar.
pub fn scrolled(end: f32, cx: &mut Cx) {
    let under = cx.scroll_offset("page").y > end;
    if let Some(shell) = here() {
        coffee::on_main(move |cx| {
            shell.update_if(cx, |shell, _| std::mem::replace(&mut shell.under, under) != under);
        });
    }
}

pub fn focus_title() {
    later(|_, cx| cx.focus("title"));
}

/// Opens the window.
/// Stays when the window is closed, and opens the next one.
pub struct Doorkeeper;

pub fn start(cx: &mut Cx) {
    prefs::load();
    look::dress();
    colors::watch();
    reminders::listen();
    cx.stay_open_without_windows();
    let doorkeeper = cx.new(Doorkeeper);
    DOOR.set(Some(doorkeeper));
    cx.on_reopen(&doorkeeper, |_: &mut Doorkeeper, cx| {
        if here().is_none() {
            open_window(cx);
        }
    });
    open_window(cx);
}

pub fn open_window(cx: &mut Cx) {
    let memory = Memory::load();
    let shell = cx.new(Shell {
        library: None,
        memory,
        state: State::default(),
        tabs: Tabs::new([], 0),
        content: Content::Nothing,
        chrome: None,
        rows: Vec::new(),
        finder: None,
        window: None,
        picked: None,
        insets: Insets::default(),
        hint: None,
        colors: prefs::get().colors.clone(),
        day: Stamp::today().date,
        under: false,
        minute: None,
    });
    SHELL.set(Some(shell));
    let (width, height) = size_at_first(cx);
    let window = Window::new("Quire")
        .size(width, height)
        .min_size(620., 420.)
        .transparent_titlebar();
    let window = cx.window(window, shell);
    shell.update(cx, |this, cx| {
        this.window = Some(window);
        if let Some(folder) = this.memory.folder.clone().filter(|folder| folder.is_dir()) {
            this.open_folder(&folder, cx);
        }
    });
    menus::install(&shell, cx);
    // What is said about today has to change with it.
    let minute = cx.every(Duration::from_secs(60), &shell, |_: &mut Shell, cx| cx.refresh_windows());
    shell.update(cx, |this, _| this.minute = Some(minute));
    cx.on_quit(&shell, |this: &mut Shell, cx| {
        this.flush(cx);
        this.remember();
    });
    cx.on_deactivate(&shell, |this: &mut Shell, cx| this.flush(cx));
    cx.on_window_closed(window, &shell, |this: &mut Shell, cx| {
        this.flush(cx);
        this.remember();
        this.chrome = None;
        SHELL.set(None);
        if let Some(door) = DOOR.get() {
            menus::install_closed(&door, cx);
        }
    });
}

/// How large the window opens, which is no larger than the screen has room for. It would be kept within the screen
/// anyway at first, but after full screen it comes back at the size that was asked for here.
fn size_at_first(cx: &Cx) -> (f32, f32) {
    let (width, height) = (1180., 780.);
    let screen = MainThreadMarker::new().filter(|_| !cx.is_headless()).and_then(NSScreen::mainScreen);
    screen.map_or((width, height), |screen| {
        let room = screen.visibleFrame().size;
        (room.width.min(width.into()) as f32, room.height.min(height.into()) as f32)
    })
}

impl Shell {
    fn me(&self) -> Entity<Shell> {
        here().expect("there is a window")
    }

    pub fn has_font(&self, typeface: Typeface) -> bool {
        self.state.text && self.state.look.typeface == typeface
    }

    // ------------------------------------------------------------ folders

    pub fn open_folder(&mut self, folder: &Path, cx: &mut Cx) {
        let workspace = match Workspace::open(folder) {
            Ok(workspace) => workspace,
            Err(error) => return ask::tell("The folder could not be opened", &error.to_string(), cx),
        };
        self.flush(cx);
        let same = self.memory.folder.as_deref() == Some(folder);
        if let Some(old) = self.library.take() {
            self.clear(cx);
            cx.release(old);
        }
        let library = cx.new(Library::new(workspace));
        Watch::begin(library, cx);
        self.library = Some(library);
        if !same {
            self.memory = Memory { folder: Some(folder.to_owned()), pane: self.memory.pane, ..Memory::default() };
        }
        let workspace = &library.read(cx).workspace;
        let places = self.memory.tabs.iter().map(|id| Place::of(id));
        let places: Vec<Place> = places
            .filter(|place| match place {
                Place::Page(id) => workspace.node(id).is_some(),
                _ => true,
            })
            .collect();
        let first = workspace.children(None).next().map(|node| node.row.id.clone());
        self.tabs = Tabs::new(places, self.memory.tab);
        if prefs::get().opens_home {
            self.tabs = Tabs::new([Place::Home], 0);
        } else if self.tabs.here().place == Place::Nothing
            && let Some(first) = first
        {
            self.tabs = Tabs::new([Place::Page(first)], 0);
        }
        self.load(cx);
        self.install(cx);
        self.remember();
    }

    fn choose_folder(&mut self, cx: &mut Cx) {
        let panel = OpenPanel::folders();
        cx.open_panel(panel, &self.me(), |this: &mut Shell, e, cx| {
            let folder = PathBuf::from(&e.paths[0]);
            this.open_folder(&folder, cx);
        });
    }

    fn remember(&mut self) {
        let (tabs, tab) = self.tabs.places();
        (self.memory.tabs, self.memory.tab) = (tabs, tab);
        self.memory.save();
    }

    pub fn flush(&mut self, cx: &mut Cx) {
        if let Content::Page(page) = self.content {
            page.update(cx, Page::flush);
        }
    }

    // ------------------------------------------------------------ places

    fn follow(&mut self, place: Place, cx: &mut Cx) {
        if cx.mods().cmd {
            self.tabs.add(place);
            self.remember();
        } else {
            self.go(place, cx);
        }
    }

    /// Opens something in a tab behind this one.
    pub fn open_behind(&mut self, place: Place) {
        self.tabs.add(place);
        self.remember();
    }

    pub fn go(&mut self, place: Place, cx: &mut Cx) {
        self.close_finder(cx);
        if self.tabs.here().place == place {
            return;
        }
        self.leave(cx);
        let tab = self.tabs.here_mut();
        tab.note(&place);
        tab.place = place;
        tab.scroll = (0., 0.);
        self.load(cx);
        self.remember();
    }

    /// Writes what is open, and keeps where that was scrolled to.
    fn leave(&mut self, cx: &mut Cx) {
        self.flush(cx);
        let at = cx.scroll_offset("page");
        self.tabs.here_mut().scroll = (at.x, at.y);
    }

    fn clear(&mut self, cx: &mut Cx) {
        match std::mem::take(&mut self.content) {
            Content::Nothing => {}
            Content::Page(page) => {
                page.update(cx, Page::close);
                cx.release(page);
            }
            Content::Overview(overview) => cx.release(overview),
        }
    }

    /// Shows what the tab in front is about.
    fn load(&mut self, cx: &mut Cx) {
        self.clear(cx);
        let Some(library) = self.library else {
            return;
        };
        let place = self.tabs.here().place.clone();
        self.content = match &place {
            Place::Nothing => Content::Nothing,
            Place::Page(id) if library.read(cx).workspace.node(id).is_none() => Content::Nothing,
            Place::Page(id) => {
                self.memory.visit(id);
                Content::Page(Page::open(library, id, cx))
            }
            other => Content::Overview(Overview::open(library, other.clone(), self.memory.visits.clone(), cx)),
        };
        let (x, y) = self.tabs.here().scroll;
        cx.scroll_to("page", pt(x, y), false);
        self.under = y > 40.;
        self.look_again(cx);
    }

    /// A key was pressed in the title of a page that leads on to its text.
    pub fn leave_title(&mut self, start: fn(&mut crate::editor::Editor, &mut Cx), cx: &mut Cx) {
        if let Content::Page(page) = self.content {
            page.update(cx, |page, cx| page.leave_title(start, cx));
        }
    }

    pub fn page(&self) -> Option<String> {
        self.tabs.here().place.id().filter(|_| matches!(self.tabs.here().place, Place::Page(_))).map(str::to_owned)
    }

    /// What the menus and the toolbar say about the page.
    fn look_again(&mut self, cx: &mut Cx) {
        let id = self.page();
        let state = self.library.zip(id).and_then(|(library, id)| {
            let workspace = &library.read(cx).workspace;
            let node = workspace.node(&id)?;
            Some(State {
                page: true,
                text: !node.is_database(),
                favorite: workspace.is_favorite(&id),
                template: workspace.is_template(&id),
                look: node.look.clone(),
            })
        });
        self.state = state.unwrap_or_default();
    }

    pub fn can_step(&self, by: isize) -> bool {
        let tab = self.tabs.here();
        tab.at.checked_add_signed(by).is_some_and(|at| at < tab.history.len())
    }

    fn step(&mut self, by: isize, cx: &mut Cx) {
        if !self.can_step(by) {
            return;
        }
        self.leave(cx);
        let tab = self.tabs.here_mut();
        tab.at = tab.at.saturating_add_signed(by);
        tab.place = tab.history[tab.at].clone();
        tab.scroll = (0., 0.);
        self.load(cx);
        self.remember();
    }

    fn show_tab(&mut self, index: usize, cx: &mut Cx) {
        if index != self.tabs.shown() && index < self.tabs.len() {
            self.leave(cx);
            self.tabs.show(index);
            self.load(cx);
            self.remember();
        }
    }

    pub fn close_tab(&mut self, index: usize, cx: &mut Cx) {
        if self.tabs.len() < 2 {
            if let Some(window) = self.window {
                cx.close_window(window);
            }
            return;
        }
        let shown = index == self.tabs.shown();
        if shown {
            self.leave(cx);
        }
        self.tabs.close(index);
        if shown {
            self.load(cx);
        }
        self.remember();
    }

    // ------------------------------------------------------------ what can be asked for

    fn attempt<T>(&mut self, what: &str, cx: &mut Cx, act: impl FnOnce(&mut Workspace) -> std::io::Result<T>) -> Option<T> {
        let library = self.library?;
        let done = library.update(cx, |library, _| library.attempt(what, act));
        self.look_again(cx);
        done
    }

    pub fn has_tab(&self, number: usize) -> bool {
        number == 9 || number <= self.tabs.len()
    }

    /// Shows a tab by its number, of which nine is the last one.
    pub fn show_numbered(&mut self, number: usize, cx: &mut Cx) {
        self.show_tab(if number == 9 { self.tabs.len().saturating_sub(1) } else { number - 1 }, cx);
    }

    pub fn act(&mut self, id: &'static str, cx: &mut Cx) {
        let page = self.page();
        match (id, page) {
            ("OpenSettings", _) => settings::show(None, cx),
            ("OpenAbout", _) => settings::show(Some("about"), cx),
            ("OpenHelp", _) => cx.open_url(menus::HELP),
            ("OpenFolder", _) => self.choose_folder(cx),
            ("Back", _) => self.step(-1, cx),
            ("Forward", _) => self.step(1, cx),
            ("NextTab", _) => self.show_tab(self.tabs.beside(1), cx),
            ("PreviousTab", _) => self.show_tab(self.tabs.beside(-1), cx),
            ("NewTab", _) => {
                self.leave(cx);
                let index = self.tabs.add(Place::Nothing);
                self.tabs.show(index);
                self.load(cx);
                self.find(Aim::Open, cx);
            }
            ("CloseTab", _) => {
                // The settings are a window like any other.
                match cx.key_window().filter(|key| Some(*key) != self.window) {
                    Some(other) => cx.close_window(other),
                    None => self.close_tab(self.tabs.shown(), cx),
                }
            }
            ("CloseWindow", _) => {
                if let Some(window) = cx.key_window().or(self.window) {
                    cx.close_window(window);
                }
            }
            ("TogglePane", _) => {
                if let Some(chrome) = &self.chrome {
                    // It moves the page along, which is told to this.
                    let sidebar = chrome.sidebar.clone();
                    coffee::run_loop_soon(move || sidebar.toggle());
                }
            }
            ("ToggleSpelling", _) => prefs::change(cx, |prefs| prefs.spelling = !prefs.spelling),
            _ if self.library.is_none() => {}
            ("QuickOpen", _) => self.find(Aim::Open, cx),
            ("ShowHome", _) => self.go(Place::Home, cx),
            ("ShowCalendar", _) => self.go(Place::Calendar, cx),
            ("ShowTasks", _) => self.go(Place::Tasks, cx),
            ("ShowTrash", _) => self.go(Place::Trash, cx),
            ("NewPage", _) => self.make(None, false, cx),
            ("NewDatabase", _) => self.make(None, true, cx),
            ("NewSubpage", Some(page)) => self.make(Some(&page), false, cx),
            ("NewFromTemplate", _) => self.find(Aim::Template, cx),
            ("AddGuide", _) => ask::whether(
                "Add the welcome guide?",
                "It comes as new pages in the sidebar. None of your own pages are changed.",
                "Add Guide",
                cx,
                |_| later(Self::add_guide),
            ),
            ("Import", _) => {
                let panel = OpenPanel::any().types(&["md", "markdown", "csv", "txt", "base", "zip"]);
                cx.open_panel(panel, &self.me(), |this: &mut Shell, e, cx| {
                    let from = PathBuf::from(&e.paths[0]);
                    if let Some(id) = this.attempt("import that", cx, |workspace| trade::import(workspace, &from)) {
                        this.go(Place::Page(id), cx);
                    }
                });
            }
            (_, Some(page)) => self.act_on(id, page, cx),
            _ => {}
        }
    }

    fn act_on(&mut self, id: &'static str, page: String, cx: &mut Cx) {
        let look = |this: &mut Self, cx: &mut Cx, change: fn(&mut PageLook)| {
            this.attempt("change the page", cx, |workspace| workspace.update(&page, |node| change(&mut node.look)));
        };
        match id {
            "FontSystem" => look(self, cx, |look| look.typeface = Typeface::System),
            "FontSerif" => look(self, cx, |look| look.typeface = Typeface::Serif),
            "FontMono" => look(self, cx, |look| look.typeface = Typeface::Mono),
            "ToggleSmallText" => look(self, cx, |look| look.small_text = !look.small_text),
            "ToggleFullWidth" => look(self, cx, |look| look.full_width = !look.full_width),
            "ToggleFavorite" => {
                self.attempt("change the favourites", cx, |workspace| {
                    let on = !workspace.is_favorite(&page);
                    workspace.set_favorite(&page, on)
                });
            }
            "ToggleTemplate" => {
                self.attempt("remember the template", cx, |workspace| {
                    let on = !workspace.is_template(&page);
                    workspace.set_template(&page, on)
                });
            }
            "MoveToTrash" => self.throw_away(&page, cx),
            "DuplicatePage" => {
                self.flush(cx);
                if let Some(copy) = self.attempt("duplicate the page", cx, |workspace| workspace.duplicate(&page)) {
                    self.go(Place::Page(copy), cx);
                }
            }
            "MovePage" => self.find(Aim::Move(page), cx),
            "EditIcon" => {
                if let Content::Page(open) = self.content {
                    open.update(cx, |open, cx| open.choose_icon(None, cx));
                }
            }
            "CopyPageLink" => self.copy_link(&page, cx),
            "Reveal" => {
                let file = self.library.and_then(|library| library.read(cx).workspace.file(&page));
                if let Some(file) = file {
                    reveal(&file);
                }
            }
            "PageStatistics" => self.tell_statistics(&page, cx),
            "ExportMarkdown" | "ExportHtml" | "ExportPdf" => {
                self.flush(cx);
                if let Some(library) = self.library {
                    export::ask(id, page, library, self.me(), cx);
                }
            }
            _ => {
                if let Content::Page(open) = self.content {
                    open.update(cx, |open, cx| open.act(id, cx));
                }
            }
        }
    }

    fn add_guide(&mut self, cx: &mut Cx) {
        let made = self.attempt("add the guide", cx, |workspace| welcome::fill(workspace, "Settings"));
        if let Some(id) = made {
            self.go(Place::Page(id), cx);
        }
    }

    fn copy_link(&mut self, page: &str, cx: &mut Cx) {
        let title = self.library.and_then(|library| Some(library.read(cx).workspace.node(page)?.title().to_owned()));
        let link = format!("[{}](page:{page})", title.unwrap_or_default());
        let text = self.library.map(|library| library.read(cx).workspace.markdown_of(None, &link)).unwrap_or_default();
        pasteboard::general().set(&[pasteboard::Item::Text(&text), pasteboard::Item::Data(crate::editor::OWN, link.as_bytes())]);
    }

    fn tell_statistics(&mut self, page: &str, cx: &mut Cx) {
        self.flush(cx);
        let blocks = self.library.map(|library| library.read(cx).workspace.blocks(page)).unwrap_or_default();
        let Statistics { words, characters, without_spaces, paragraphs, .. } = Statistics::of(&blocks);
        let says = format!(
            "Words: {words}\nCharacters: {characters}\nCharacters without spaces: {without_spaces}\nParagraphs: {paragraphs}"
        );
        ask::tell("Page Statistics", &says, cx);
    }

    pub fn make(&mut self, parent: Option<&str>, database: bool, cx: &mut Cx) {
        let made = self.attempt("make the page", cx, |workspace| match database {
            true => workspace.add_database(parent, ""),
            false => workspace.add_page(parent, ""),
        });
        if let Some(id) = made {
            if let (Some(parent), Some(chrome)) = (parent, &self.chrome) {
                chrome.sidebar.expand(parent, true);
            }
            self.go(Place::Page(id), cx);
            cx.focus("title");
        }
    }

    pub fn make_called(&mut self, title: &str, cx: &mut Cx) {
        if let Some(id) = self.attempt("make the page", cx, |workspace| workspace.add_page(None, title)) {
            self.go(Place::Page(id), cx);
        }
    }

    pub fn make_from(&mut self, template: &str, cx: &mut Cx) {
        if let Some(made) = self.attempt("make the page", cx, |workspace| workspace.make_from(template)) {
            self.go(Place::Page(made), cx);
        }
    }

    /// Moves a page into another, or to the top level.
    pub fn move_into(&mut self, page: &str, to: Option<&str>, cx: &mut Cx) {
        self.attempt("move the page", cx, |workspace| workspace.move_to(page, to, usize::MAX));
    }

    fn throw_away(&mut self, id: &str, cx: &mut Cx) {
        self.flush(cx);
        let above = self.library.and_then(|library| library.read(cx).workspace.node(id)?.parent.clone());
        let was_open = self.page().is_some_and(|page| {
            self.library.is_some_and(|library| page == id || library.read(cx).workspace.is_inside(&page, id))
        });
        if self.attempt("move the page to the Bin", cx, |workspace| workspace.move_to_trash(id)).is_none() {
            return;
        }
        if was_open {
            self.clear(cx);
            let next = above.map_or(Place::Home, Place::Page);
            let tab = self.tabs.here_mut();
            tab.note(&next);
            tab.place = next;
            self.load(cx);
        }
        self.remember();
    }

    fn find(&mut self, aim: Aim, cx: &mut Cx) {
        self.close_finder(cx);
        if let Some(library) = self.library {
            self.finder = Some(Finder::open(library, aim, cx));
            cx.focus("quick");
        }
    }

    pub fn close_finder(&mut self, cx: &mut Cx) {
        if let Some(finder) = self.finder.take() {
            cx.release(finder);
        }
    }

    /// When it is clicked beside, or cancelled. An empty tab goes on asking what to open.
    pub fn leave_finder(&mut self, cancelled: bool, cx: &mut Cx) {
        let nowhere = self.tabs.here().place == Place::Nothing;
        match self.finder {
            Some(finder) if nowhere && finder.read(cx).aim == Aim::Open => {
                if cancelled {
                    finder.update(cx, |finder, _| finder.clear());
                }
                cx.focus("quick");
            }
            _ => self.close_finder(cx),
        }
    }

    // ------------------------------------------------------------ menus

    /// The menu of a page: in the sidebar, or with all there is to it for the one that is open.
    fn page_menu(&self, id: &str, whole: bool, colors: Option<Rows>, cx: &mut Cx) -> Option<Rows> {
        let workspace = &self.library?.read(cx).workspace;
        let node = workspace.node(id)?;
        let (database, look) = (node.is_database(), node.look.clone());
        let star = if workspace.is_favorite(id) {
            ("Remove from Favourites", "star.slash")
        } else {
            ("Add to Favourites", "star")
        };
        let act = |command: &'static str| {
            let id = id.to_owned();
            move |shell: &mut Shell, cx: &mut Cx| shell.act_on(command, id.clone(), cx)
        };
        let inside = |database: bool| {
            let id = id.to_owned();
            move |shell: &mut Shell, cx: &mut Cx| shell.make(Some(&id), database, cx)
        };
        let own = id.to_owned();
        let menu = Rows::new()
            .when(!whole, |menu| {
                menu.item("Open in New Tab", "macwindow.badge.plus", move |shell, _| shell.open_behind(Place::of(&own)))
                    .line()
                    .item("New Page Inside", "doc.badge.plus", inside(false))
                    .when(!database, |menu| menu.item("New Database Inside", "tablecells", inside(true)))
                    .line()
            })
            .item(star.0, star.1, act("ToggleFavorite"));
        let menu = match colors {
            Some(colors) => menu.inside("Colour", "paintpalette", colors),
            None => menu,
        };
        let fonts = [
            ("System", Typeface::System, "FontSystem"),
            ("Serif", Typeface::Serif, "FontSerif"),
            ("Mono", Typeface::Mono, "FontMono"),
        ];
        let fonts = fonts.into_iter().fold(Rows::new(), |menu, (name, font, command)| {
            menu.pictured(name, None, act(command)).ticked(look.typeface == font)
        });
        let export = Rows::new()
            .item(if database { "CSV…" } else { "Markdown…" }, "doc.plaintext", act("ExportMarkdown"))
            .item("HTML…", "globe", act("ExportHtml"))
            .item("PDF…", "doc.richtext", act("ExportPdf"));
        let menu = menu
            .when(whole && !database, |menu| {
                menu.line()
                    .inside("Font", "textformat", fonts)
                    .item("Small Text", "textformat.size.smaller", act("ToggleSmallText"))
                    .ticked(look.small_text)
                    .item("Full Width", "arrow.left.and.right", act("ToggleFullWidth"))
                    .ticked(look.full_width)
            })
            .line()
            .when(whole, |menu| {
                menu.item("Use as Template", "doc.on.doc", act("ToggleTemplate")).ticked(workspace.is_template(id)).line()
            })
            .when(whole && !database, |menu| {
                menu.item("Page Statistics", "textformat.123", act("PageStatistics")).line()
            })
            .item("Duplicate", "plus.square.on.square", act("DuplicatePage"))
            .item("Move To…", "arrow.turn.down.right", act("MovePage"))
            .item("Copy Link", "link", act("CopyPageLink"))
            .item("Show in Finder", "folder", act("Reveal"))
            .when(whole, |menu| menu.inside("Export", "square.and.arrow.up", export))
            .line()
            .item("Move to Bin", "trash", act("MoveToTrash"));
        Some(menu)
    }

    /// The toolbar's menu, for the page that is open.
    pub fn menu_here(&mut self, cx: &mut Cx) -> Option<Rows> {
        self.page_menu(&self.page()?, true, None, cx)
    }

    /// What a right click on a row of the sidebar brings up.
    pub fn row_menu(&mut self, id: &str, cx: &mut Cx) -> Option<Rows> {
        let id = id.strip_prefix(FAVORITE).unwrap_or(id);
        if id.contains(':') { None } else { self.page_menu(id, false, None, cx) }
    }

    /// The same for a large button, whose colour can be chosen.
    fn tile_menu(&mut self, id: &str, cx: &mut Cx) -> Option<Rows> {
        let now = self.library?.read(cx).workspace.tile_color(id);
        let give = |color: Option<Ink>| {
            let id = id.to_owned();
            move |shell: &mut Shell, cx: &mut Cx| {
                shell.attempt("change the colour", cx, |workspace| workspace.set_tile_color(&id, color));
            }
        };
        let none = Rows::new().pictured("Default", None, give(None)).ticked(now.is_none());
        let colors = Ink::ALL.into_iter().fold(none, |menu, color| {
            menu.pictured(color.label(), emblem::dot(color), give(Some(color))).ticked(now == Some(color))
        });
        let place = Place::of(id);
        if place.label().is_none() {
            return self.page_menu(id, false, Some(colors), cx);
        }
        let menu = Rows::new()
            .item("Open in New Tab", "macwindow.badge.plus", move |shell, _| shell.open_behind(place.clone()))
            .line()
            .inside("Colour", "paintpalette", colors);
        Some(menu)
    }

    // ------------------------------------------------------------ sidebar and toolbar

    /// Gives the window its sidebar and its toolbar, which are the system's.
    fn install(&mut self, cx: &mut Cx) {
        let Some(window) = self.window.filter(|_| self.chrome.is_none()) else {
            return;
        };
        let (window, view) = (cx.ns_window(window), cx.ns_view(window));
        let wide = self.memory.pane.map_or(sidebar::WIDTH, f64::from);
        let menu = |id: &str| {
            let id = id.to_owned();
            ask_now(move |shell, cx| shell.row_menu(&id, cx)).flatten()
        };
        let told = |what| later(move |shell, cx| shell.hear(what, cx));
        let Some(sidebar) = Sidebar::install(window, view, wide, self.memory.hidden, told, menu) else {
            return;
        };
        // Something to measure, until it is filled below.
        sidebar.update(&[
            sidebar::Item::new("tiles:row", ""),
            sidebar::Item::group("tiles:group", "", [sidebar::Item::new("tiles:inner", "")]),
        ]);
        let menu = |id: &str| {
            let id = id.to_owned();
            ask_now(move |shell, cx| shell.tile_menu(&id, cx)).flatten()
        };
        tiles::install(sidebar.window(), menu, |id| {
            let id = id.to_owned();
            // AppKit is in the middle of the click.
            coffee::run_loop_soon(move || {
                later(move |shell, cx| match Place::of(&id) {
                    place @ Place::Page(_) => shell.follow_from(format!("{FAVORITE}{id}"), place, cx),
                    place => shell.follow_from(id, place, cx),
                });
            });
        });
        nesting::install(PAGES, |nested| {
            // AppKit is in the middle of the drop.
            coffee::run_loop_soon(move || later(move |shell, cx| shell.nest(&nested, cx)));
        });
        let bin = Place::Trash.label().and_then(|(name, symbol)| {
            PinnedRow::install(sidebar.window(), name, symbol, || {
                coffee::run_loop_soon(|| later(|shell, cx| shell.follow(Place::Trash, cx)));
            })
        });
        let main = MainThreadMarker::new().expect("windows are made on the main thread");
        let tabs = TabBar::new(main, |event| {
            // AppKit may be in the middle of something that the app started.
            coffee::run_loop_soon(move || later(move |shell, cx| shell.tab_event(event, cx)));
        });
        let menu = || ask_now(|shell, cx| shell.menu_here(cx)).flatten();
        let bar = Bar::install(sidebar.window(), tabs.clone(), menu);
        self.chrome = Some(Chrome { bar, bin, tabs, sidebar });
        self.fill(cx);
        if let Some(Chrome { sidebar, .. }) = &self.chrome {
            for id in [FAVORITES, PAGES].into_iter().chain(self.memory.expanded.iter().map(String::as_str)) {
                sidebar.expand(id, true);
            }
        }
    }

    /// Something was done in the sidebar.
    pub fn hear(&mut self, what: Told, cx: &mut Cx) {
        match what {
            Told::Picked(id) if id.starts_with("group:") => {}
            Told::Picked(id) => {
                let place = Place::of(id.strip_prefix(FAVORITE).unwrap_or(&id));
                self.follow_from(id, place, cx);
            }
            Told::Unfolded(id, on) => {
                self.memory.expanded.retain(|other| *other != id);
                if on {
                    self.memory.expanded.push(id);
                }
                self.remember();
            }
            Told::Moved { id, .. } if id.contains(':') => {}
            Told::Moved { id, parent, index } => {
                let parent = parent.as_deref().filter(|parent| *parent != PAGES);
                self.attempt("move the page", cx, |workspace| {
                    // The sidebar counts without the page that moves, the workspace with it.
                    let was = workspace.children(parent).position(|node| node.row.id == id).unwrap_or(usize::MAX);
                    workspace.move_to(&id, parent, if index >= was { index + 1 } else { index })
                });
            }
            Told::Laid(insets) => {
                let hidden = insets.hidden;
                self.insets = insets;
                if let Some(chrome) = self.chrome.as_ref().filter(|_| !hidden) {
                    self.memory.pane = Some(chrome.sidebar.width() as f32);
                }
                if std::mem::replace(&mut self.memory.hidden, hidden) != hidden {
                    self.remember();
                }
            }
        }
    }

    /// As `follow`, from the sidebar, where `picked` was clicked.
    fn follow_from(&mut self, picked: String, place: Place, cx: &mut Cx) {
        // With ⌘ it opens behind this one, which stays the one that is selected.
        if !cx.mods().cmd {
            self.picked = Some(picked);
        }
        self.follow(place, cx);
    }

    /// Puts a page into another, and shows it there.
    fn nest(&mut self, nested: &Nested, cx: &mut Cx) {
        let parent = Some(nested.parent.as_str()).filter(|parent| *parent != PAGES);
        let index = nested.index.unwrap_or(usize::MAX);
        let moved = self.attempt("move the page", cx, |workspace| {
            workspace.move_to(&nested.id, parent, index)?;
            // Those in it that were open close with it, and are opened again from the outermost.
            let inside = workspace.nodes().map(|node| node.row.id.clone());
            let mut inside: Vec<_> = inside.filter(|id| workspace.is_inside(id, &nested.id)).collect();
            inside.sort_by_key(|id| workspace.ancestors(id).len());
            Ok(inside)
        });
        self.fill(cx);
        let (Some(moved), Some(Chrome { sidebar, .. })) = (moved, &self.chrome) else {
            return;
        };
        let expanded = &mut self.memory.expanded;
        if let Some(parent) = parent {
            sidebar.expand(parent, true);
            if sidebar.is_expanded(parent) && !expanded.iter().any(|id| id == parent) {
                expanded.push(parent.to_owned());
                self.memory.save();
            }
        }
        for id in moved.iter().filter(|id| self.memory.expanded.contains(id)) {
            sidebar.expand(id, true);
        }
    }

    /// The large buttons of the sidebar, by the row they are in.
    fn tiles(&self, workspace: &Workspace, shown: Tiles) -> Vec<(&'static str, Vec<Tile>)> {
        let here = self.tabs.here().place.id();
        // A page is also further down in the sidebar, and is selected there unless this was clicked.
        let picked = self.picked.as_deref().and_then(|id| id.strip_prefix(FAVORITE));
        let tile = |id: &str, title: &str, icon, count, usual| Tile {
            id: id.to_owned(),
            title: title.to_owned(),
            icon,
            color: workspace.tile_color(id).unwrap_or(usual),
            count,
            open: here == Some(id),
            wide: false,
            next: None,
            card: shown.style == TileStyle::Cards,
        };
        let overview = |(place, overview, usual): (Place, Option<Kind>, Ink)| {
            let (title, symbol) = place.label()?;
            let icon = match overview {
                Some(Kind::Calendar) => Icon::Chosen(format!("{}.calendar", self.day.day()), None),
                _ => Icon::Symbol(symbol),
            };
            let count = overview.filter(|_| shown.counts).map(|overview| agenda::count(workspace, overview));
            let next = match place {
                Place::Home if shown.has_next() => agenda::next(workspace),
                _ => None,
            };
            Some(Tile { wide: place == Place::Home, next, ..tile(place.id()?, title, icon, count, usual) })
        };
        let turns = tiles::turns(workspace.favorites().map(|node| node.row.id.as_str()));
        let favorite = |(node, turn): (&Item, Ink)| {
            let id = &node.row.id;
            let icon = icon_of(node, workspace);
            let own = match icon {
                Icon::Chosen(_, color) => color,
                _ => None,
            };
            let usual = own.or(workspace.color(id)).unwrap_or(turn);
            // Those that are done do not count, where there is such a thing.
            let database = node.database.as_ref().filter(|_| shown.counts);
            let count = database.map(|database| workspace.rows(id).filter(|row| !database.is_done(row)).count());
            let tile = tile(id, node.title(), icon, count, usual);
            Tile { open: tile.open && picked == Some(id.as_str()), ..tile }
        };
        let mut rows = Vec::new();
        if shown.has_large() {
            let overviews = [
                (Place::Home, None, Ink::Orange),
                (Place::Calendar, Some(Kind::Calendar), Ink::Red),
                (Place::Tasks, Some(Kind::Tasks), Ink::Blue),
            ];
            let overviews = overviews.into_iter().filter(|(place, ..)| shown.has(place));
            rows.push((OVERVIEW_TILES, overviews.filter_map(overview).collect()));
        }
        let favorites: Vec<Tile> = workspace.favorites().zip(turns).map(favorite).collect();
        if shown.favorites && !favorites.is_empty() {
            rows.push((FAVORITE_TILES, favorites));
        }
        rows
    }

    /// Has the sidebar show what there is.
    fn fill(&mut self, cx: &mut Cx) {
        fn row(node: &Item, prefix: &str) -> sidebar::Item {
            let item = sidebar::Item::new(format!("{prefix}{}", node.row.id), node.title());
            let icon = node.look.icon.as_deref();
            if let Some(chosen) = icon.and_then(Symbol::parse) {
                return item.symbol(chosen.to_string());
            }
            match icon {
                Some(icon) if !icon.contains('/') => item.symbol(emblem::name(icon)),
                _ => item.symbol(if node.is_database() { "tablecells" } else { "doc.text" }),
            }
        }
        fn inner<'a>(workspace: &'a Workspace, node: &'a Item) -> impl Iterator<Item = &'a Item> {
            // A database can have thousands of rows, which are better seen in it. Another database
            // is not seen there. It should not be in one, but its file can have been put there.
            let all = !node.is_database();
            workspace.children(Some(&node.row.id)).filter(move |child| all || child.is_database())
        }
        fn tree(workspace: &Workspace, node: &Item) -> sidebar::Item {
            let children = inner(workspace, node).map(|child| tree(workspace, child)).collect();
            sidebar::Item { children, ..row(node, "") }
        }
        fn nest(workspace: &Workspace, node: &Item) -> Row {
            let inner = inner(workspace, node).map(|child| nest(workspace, child));
            Row { database: node.is_database(), ..Row::new(&node.row.id, inner) }
        }
        let Some(library) = self.library else {
            return;
        };
        self.day = Stamp::today().date;
        let shown = prefs::get().tiles;
        let workspace = &library.read(cx).workspace;
        let favorites: Vec<&Item> = workspace.favorites().collect();
        let here = self.tabs.here().place.id();
        // A favourite that was clicked stays the one that is selected, for as long as it is shown.
        self.picked.take_if(|picked| {
            let own = picked.strip_prefix(FAVORITE);
            own.is_none() || own != here || !favorites.iter().any(|node| Some(node.row.id.as_str()) == own)
        });
        let mut overviews = vec![Place::Home, Place::Calendar, Place::Tasks];
        overviews.retain(|place| shown.has(place) && !shown.overviews);
        let place = |place: &Place| {
            let (name, symbol) = place.label()?;
            Some(sidebar::Item::new(place.id()?, name).symbol(symbol))
        };
        let mut rows: Vec<sidebar::Item> = overviews.iter().filter_map(place).collect();
        if shown.has_large() {
            rows.push(sidebar::Item::new(OVERVIEW_TILES, "Home, Calendar and Tasks"));
        }
        if !favorites.is_empty() {
            let inside = if shown.favorites {
                vec![sidebar::Item::new(FAVORITE_TILES, "Favourites")]
            } else {
                favorites.iter().map(|node| row(node, FAVORITE)).collect()
            };
            rows.push(sidebar::Item::group(FAVORITES, "Favourites", inside));
        }
        let pages = workspace.children(None).map(|node| tree(workspace, node));
        rows.push(sidebar::Item::group(PAGES, "Pages", pages));
        self.rows = rows;
        let Some(Chrome { sidebar, bin, .. }) = &self.chrome else {
            return;
        };
        tiles::fill(self.tiles(workspace, shown));
        let pages = workspace.children(None).map(|node| nest(workspace, node));
        let mut nested = vec![Row::new(PAGES, pages)];
        if !favorites.is_empty() {
            nested.insert(0, Row::new(FAVORITES, []));
        }
        let above = overviews.iter().filter_map(Place::id);
        let above = above.chain(shown.has_large().then_some(OVERVIEW_TILES));
        nested.splice(0..0, above.map(|id| Row::new(id, [])));
        let was_bare = nesting::is_bare();
        if nesting::fill(nested) {
            reload(sidebar, bin.as_ref());
        }
        let had_favorites = sidebar.is_expanded(FAVORITES);
        sidebar.update(&self.rows);
        if !had_favorites {
            sidebar.expand(FAVORITES, true);
        }
        if was_bare {
            sidebar.expand(PAGES, true);
        }
        tiles::refresh(sidebar.window());
        sidebar.select(match self.picked.as_deref() {
            // Large buttons are no rows, and show it themselves.
            Some(_) if shown.favorites => None,
            Some(favorite) => Some(favorite),
            None => here,
        });
        if let Some(bin) = bin {
            bin.select(self.tabs.here().place == Place::Trash);
        }
    }

    /// The rows of the sidebar, with those in others after them: their ids and their names.
    pub fn listed(&self) -> Vec<(String, String)> {
        fn list(rows: &[sidebar::Item], all: &mut Vec<(String, String)>) {
            for row in rows {
                all.push((row.id.clone(), row.title.clone()));
                list(&row.children, all);
            }
        }
        let mut all = Vec::new();
        list(&self.rows, &mut all);
        all
    }

    // ------------------------------------------------------------ tabs

    fn tab_event(&mut self, event: TabEvent, cx: &mut Cx) {
        match event {
            TabEvent::Show(index) => self.show_tab(index, cx),
            TabEvent::Close(index) if self.tabs.len() > 1 => self.close_tab(index, cx),
            TabEvent::Close(_) => {}
            TabEvent::CloseOthers(index) => {
                self.show_tab(index, cx);
                for other in (0..self.tabs.len()).rev() {
                    if other != self.tabs.shown() {
                        self.tabs.close(other);
                    }
                }
                self.remember();
            }
            TabEvent::Move(from, to) => {
                self.hint = None;
                self.tabs.shift(from, to);
                self.remember();
            }
            TabEvent::Hover(over) => {
                let ready = self.hint.as_ref().is_some_and(|hint| hint.ready);
                let me = self.me();
                self.hint = over.map(|(tab, x)| Hint {
                    tab,
                    x,
                    ready,
                    _wait: cx.after(HINT_AFTER, &me, |shell: &mut Shell, _| {
                        if let Some(hint) = &mut shell.hint {
                            hint.ready = true;
                        }
                    }),
                });
            }
        }
    }

    /// Also when the window or the sidebar is made wider, for the tabs' place in the middle.
    fn fill_tabs(&self, width: f32, active: bool, cx: &mut Cx) {
        let (Some(Chrome { bar, tabs, sidebar, .. }), Some(library)) = (&self.chrome, self.library) else {
            return;
        };
        let workspace = &library.read(cx).workspace;
        let face = |tab: &Tab| {
            let place = &tab.place;
            let node = place.id().filter(|_| matches!(place, Place::Page(_))).and_then(|id| workspace.node(id));
            Face {
                key: tab.key,
                icon: match node {
                    Some(node) => icon_of(node, workspace),
                    None => Icon::Symbol(place.label().map_or("plus.square.dashed", |(_, symbol)| symbol)),
                },
                title: match place.label() {
                    Some((name, _)) => name.to_owned(),
                    None => node.map_or("New Tab", Item::title).to_owned(),
                },
            }
        };
        let faces: Vec<Face> = self.tabs.iter().map(face).collect();
        let title = faces.get(self.tabs.shown()).map(|face| face.title.clone()).unwrap_or_default();
        sidebar.name(&title);
        tabs.show(Shown { faces, open: self.tabs.shown(), middle: f64::from((left() + width) / 2.), active });
        bar.show(self.can_step(-1), self.can_step(1), self.state.page);
    }

    /// The whole title of the tab under the pointer, and where its page is.
    fn draw_hint(&self, look: Look, cx: &mut Cx) -> Option<Node> {
        const WIDTH: f32 = 260.;
        let hint = self.hint.as_ref().filter(|hint| hint.ready)?;
        let workspace = &self.library?.read(cx).workspace;
        let Place::Page(id) = &self.tabs.iter().nth(hint.tab)?.place else {
            return None;
        };
        let title = workspace.node(id)?.title().to_owned();
        let path: Vec<&str> = workspace.ancestors(id).into_iter().map(Item::title).collect();
        let path = path.join(" › ");
        let room = WIDTH - 24.;
        let mut height = text_size(&title, 13., room - 6., Font::SYSTEM).h + 16.;
        if !path.is_empty() {
            height += text_size(&path, 13., room, Font::SYSTEM).h;
        }
        let words = col()
            .px(12)
            .py(8)
            .child(text(&title).size(13).weight(600).color(look.label()))
            .child((!path.is_empty()).then(|| text(&path).size(13).color(look.secondary())));
        let from = (hint.x - left() - WIDTH / 2.).max(8.);
        Some(look::floating(12., WIDTH, height, words).absolute().left(from).top(top()))
    }

    // ------------------------------------------------------------ drawing

    fn draw_welcome(&self, look: Look) -> Node {
        let known = Session::load().folder.filter(|folder| folder.is_dir());
        let choice = |sign: &str, title: &str, says: &str| {
            row()
                .w(420)
                .p(14)
                .gap(12)
                .rounded(12)
                .bg(look.inset())
                .hover(move |node| node.bg(look.pressed()))
                .items_center()
                .cursor(Cursor::Pointer)
                .child(look::sign(sign, 30., look.accent))
                .child(
                    col()
                        .grow()
                        .gap(2)
                        .child(text(title).size(14).weight(600).color(look.label()))
                        .child(text(says).size(12.5).color(look.secondary()).truncate()),
                )
        };
        col()
            .size_full()
            .items_center()
            .justify_center()
            .gap(12)
            .child(look::sign("book.closed.fill", 64., look.accent))
            .child(text("Quire").size(30).weight(700).color(look.label()))
            .child(text("Choose the folder that your notes are in, or an empty one to begin.").size(14).color(look.secondary()).mb(12))
            .child(known.map(|folder| {
                choice("folder.fill", "Open Your Quire Folder", &folder.to_string_lossy())
                    .on_click(move |this: &mut Shell, _, cx| this.open_folder(&folder, cx))
            }))
            .child(
                choice("folder.badge.plus", "Choose a Folder…", "Everything in it stays plain Markdown.")
                    .on_click(|this: &mut Shell, _, cx| this.choose_folder(cx)),
            )
    }
}

/// Loads all rows of the sidebar again once AppKit is done with those it has.
fn reload(sidebar: &Sidebar, bin: Option<&PinnedRow>) {
    let (sidebar, bin) = (sidebar.clone(), bin.cloned());
    coffee::run_loop_soon(move || {
        let selected = sidebar.selected();
        nesting::reload(sidebar.window());
        sidebar.select(selected.as_deref());
        if let Some(bin) = bin {
            bin.align();
        }
    });
}

/// Shows a file in the Finder.
pub fn reveal(file: &Path) {
    std::process::Command::new("/usr/bin/open").arg("-R").arg(file).spawn().ok();
}

impl View for Shell {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        if let Some(library) = self.library {
            // Nothing that failed may pass unnoticed.
            if library.read(cx).trouble.is_some() {
                later(|this, cx| {
                    let trouble = this.library.and_then(|library| library.update(cx, |library, _| library.trouble.take()));
                    if let Some(trouble) = trouble {
                        ask::tell("Something went wrong", &trouble, cx);
                    }
                });
            }
            let workspace = &library.read(cx).workspace;
            self.tabs.prune(|id| workspace.node(id).is_some());
            // A tab with nothing in it always asks what to open.
            if self.tabs.here().place == Place::Nothing && self.finder.is_none() {
                later(|this, cx| {
                    if this.finder.is_none() && this.tabs.here().place == Place::Nothing {
                        this.find(Aim::Open, cx);
                    }
                });
            }
        }
        let size = cx.window_size();
        let (from, top) = match (&self.chrome, self.library) {
            (Some(_), _) => (self.insets.left as f32, (self.insets.top as f32).max(TOP)),
            (None, Some(_)) => (0., TOP),
            (None, None) => (0., 0.),
        };
        ROOM.set((from, top));
        self.look_again(cx);
        let colors = &prefs::get().colors;
        if self.colors != *colors {
            self.colors = colors.clone();
            if let Some(Chrome { sidebar, bin, tabs, .. }) = &self.chrome {
                reload(sidebar, bin.as_ref());
                tabs.setNeedsDisplay(true);
            }
        }
        self.fill(cx);
        self.fill_tabs(size.w, look.key, cx);
        let (width, height) = (size.w - from, size.h);
        let content = match self.content {
            Content::Nothing if self.library.is_none() => self.draw_welcome(look),
            Content::Nothing => col(),
            Content::Page(page) => {
                page.update_if(cx, |page, _| page.fit(width, height));
                view(&page)
            }
            Content::Overview(overview) => {
                overview.update_if(cx, |overview, _| overview.fit(width, height - top));
                view(&overview)
            }
        };
        let hint = self.draw_hint(look, cx);
        let finder = self.finder.map(|finder| {
            stack()
                .absolute()
                .inset(0)
                .on_press(|this: &mut Shell, _, cx| this.leave_finder(false, cx))
                .child(row().absolute().left(0).right(0).top(finder::TOP).justify_center().child(view(&finder)))
        });
        stack()
            .size_full()
            .bg(look.paper())
            .on_key("escape", |this: &mut Shell, _, cx| this.leave_finder(true, cx))
            .on_key("cmd-z", |this: &mut Shell, _, cx| this.undo(true, cx))
            .on_key("shift-cmd-z", |this: &mut Shell, _, cx| this.undo(false, cx))
            .child(
                stack()
                    .absolute()
                    .left(from)
                    .top(0)
                    .w(width)
                    .h(height)
                    .child(col().w(width).h(height).child(content))
                    .child(col().absolute().left(0).right(0).top(0).h(TOP).titlebar_drag())
                    .child(self.library.map(|_| {
                        top_bar::top_bar(look, self.under).absolute().left(0).top(0).w(width).h(top)
                    }))
                    .child(finder)
                    .child(hint),
            )
            .child(typing::view())
    }
}

impl Shell {
    /// Undoes the last step in the database that is open. The text of a page has its own.
    fn undo(&mut self, back: bool, cx: &mut Cx) {
        match self.content {
            Content::Page(page) => page.update(cx, |page, cx| page.undo(back, cx)),
            Content::Overview(overview) => overview.update(cx, |overview, cx| overview.undo(back, cx)),
            Content::Nothing => {}
        }
    }
}

/// The system that the core is to go by.
pub const SYSTEM: System = System::HERE;
