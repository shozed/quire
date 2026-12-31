//! The window: the sidebar with all pages, the tabs, and the page that is open.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::Duration;

use coffee::pasteboard::{self, Item};
use coffee::*;
use quire_core::keybinds::System;
use quire_core::session::Session;
use quire_core::statistics::Statistics;
use quire_core::store::{Look as PageLook, Overview as Kind, Typeface, Workspace};
use quire_core::tabs::{Place, Tab, Tabs};
use quire_core::{trade, welcome};

use crate::ask::{self, Asks, Choice, Picked};
use crate::finder::Finder;
use crate::library::Library;
use crate::look::{self, Look};
use crate::overview::{self, Overview};
use crate::page::Page;
use crate::prefs::{self, Memory};
use crate::{export, menus, settings, typing};

const ROW: f32 = 28.;
const PANE: f32 = 240.;
/// What the toolbar takes up at the top.
pub const TOP: f32 = 52.;
const TABS: f32 = 38.;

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

/// A line of the sidebar.
#[derive(Clone)]
enum Line {
    Search,
    Space,
    Head(&'static str),
    Place(Place, Option<usize>),
    Page { id: String, title: String, icon: Option<String>, database: bool, depth: usize, folds: Option<bool>, own: bool },
}

/// Where a page that is dragged would go.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Above,
    Inside,
    Below,
}

struct Moving {
    id: String,
    at: Point,
    to: Option<(String, Part)>,
}

pub struct Shell {
    pub library: Option<Entity<Library>>,
    pub memory: Memory,
    pub state: State,
    tabs: Tabs,
    content: Content,
    lines: Vec<Line>,
    root: PathBuf,
    look: Option<Look>,
    moving: Option<Moving>,
    finder: Option<Entity<Finder>>,
    pub window: Option<WindowId>,
    /// How wide the sidebar was when its edge was pressed.
    from: f32,
    minute: Option<Timer>,
}

thread_local! {
    static SHELL: Cell<Option<Entity<Shell>>> = const { Cell::new(None) };
    static DOOR: Cell<Option<Entity<Doorkeeper>>> = const { Cell::new(None) };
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

pub fn focus_title() {
    later(|_, cx| cx.focus("title"));
}

/// Opens the window.
/// Stays when the window is closed, and opens the next one.
pub struct Doorkeeper;

pub fn start(cx: &mut Cx) {
    prefs::load();
    look::dress();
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
        lines: Vec::new(),
        root: PathBuf::new(),
        look: None,
        moving: None,
        finder: None,
        window: None,
        from: PANE,
        minute: None,
    });
    SHELL.set(Some(shell));
    let window = Window::new("Quire")
        .size(1180., 780.)
        .min_size(620., 420.)
        .transparent_titlebar()
        .vibrancy(Material::Sidebar);
    let window = cx.window(window, shell);
    shell.update(cx, |this, cx| {
        this.window = Some(window);
        if let Some(folder) = this.memory.folder.clone().filter(|folder| folder.is_dir()) {
            this.open_folder(&folder, cx);
        }
    });
    menus::install(&shell, cx);
    bar(window, &shell, cx);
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
        SHELL.set(None);
        if let Some(door) = DOOR.get() {
            menus::install_closed(&door, cx);
        }
    });
}

fn bar(window: WindowId, shell: &Entity<Shell>, cx: &mut Cx) {
    let act = |id: &'static str| move |this: &mut Shell, _: &Event, cx: &mut Cx| this.act(id, cx);
    let bar = Toolbar::new()
        .item("pane", "sidebar.left", "Sidebar", shell, act("TogglePane"))
        .space()
        .item("back", "chevron.left", "Back", shell, act("Back"))
        .enabled(shell, |this: &Shell| this.can_step(-1))
        .item("forward", "chevron.right", "Forward", shell, act("Forward"))
        .enabled(shell, |this: &Shell| this.can_step(1))
        .flexible_space()
        .item("new", "square.and.pencil", "New Page", shell, act("NewPage"))
        .enabled(shell, |this: &Shell| this.library.is_some())
        .item("favourite", "star", "Favourite", shell, act("ToggleFavorite"))
        .symbol_when(shell, |this: &Shell| this.state.favorite, "star.fill")
        .enabled(shell, |this: &Shell| this.state.page)
        .item("more", "ellipsis", "More", shell, |this: &mut Shell, _, cx| this.more(cx))
        .opens_on_press()
        .enabled(shell, |this: &Shell| this.state.page);
    cx.toolbar(window, bar);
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
        Library::watch(library, cx);
        self.root = folder.to_owned();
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
        self.finder = None;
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
                self.unfold_to(id, cx);
                Content::Page(Page::open(library, id, cx))
            }
            other => Content::Overview(Overview::open(library, other.clone(), self.memory.visits.clone(), cx)),
        };
        let (x, y) = self.tabs.here().scroll;
        cx.scroll_to("page", pt(x, y), false);
        self.look_again(cx);
    }

    fn unfold_to(&mut self, id: &str, cx: &mut Cx) {
        let Some(library) = self.library else {
            return;
        };
        for above in library.read(cx).workspace.ancestors(id) {
            if !self.memory.expanded.contains(&above.row.id) {
                self.memory.expanded.push(above.row.id.clone());
            }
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

    fn close_tab(&mut self, index: usize, cx: &mut Cx) {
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

    /// Where a menu or a question about the page hangs.
    fn place(&self, cx: &mut Cx) -> Rect {
        let frame = self.window.and_then(|window| cx.toolbar_item_frame(window, "more"));
        frame.unwrap_or(Rect::new(cx.window_size().w / 2., 60., 1., 1.))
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
                self.find(cx);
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
                self.memory.hidden = !self.memory.hidden;
                self.remember();
            }
            ("ToggleSpelling", _) => prefs::change(cx, |prefs| prefs.spelling = !prefs.spelling),
            _ if self.library.is_none() => {}
            ("QuickOpen", _) => self.find(cx),
            ("ShowHome", _) => self.go(Place::Home, cx),
            ("ShowCalendar", _) => self.go(Place::Calendar, cx),
            ("ShowTasks", _) => self.go(Place::Tasks, cx),
            ("ShowTrash", _) => self.go(Place::Trash, cx),
            ("NewPage", _) => self.make(None, false, cx),
            ("NewDatabase", _) => self.make(None, true, cx),
            ("NewSubpage", Some(page)) => self.make(Some(&page), false, cx),
            ("NewFromTemplate", _) => self.from_template(cx),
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
                let on = !self.state.favorite;
                self.attempt("change the favourites", cx, |workspace| workspace.set_favorite(&page, on));
            }
            "ToggleTemplate" => {
                let on = !self.state.template;
                self.attempt("change the page", cx, |workspace| workspace.set_template(&page, on));
            }
            "MoveToTrash" => self.throw_away(&page, cx),
            "DuplicatePage" => {
                self.flush(cx);
                if let Some(copy) = self.attempt("duplicate the page", cx, |workspace| workspace.duplicate(&page)) {
                    self.go(Place::Page(copy), cx);
                }
            }
            "MovePage" => self.ask_where(page, self.place(cx), cx),
            "EditIcon" => {
                if let Content::Page(open) = self.content {
                    let place = self.place(cx);
                    open.update(cx, |open, cx| open.choose_icon(Some(place), cx));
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
        pasteboard::general().set(&[Item::Text(&text), Item::Data(crate::editor::OWN, link.as_bytes())]);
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
            self.go(Place::Page(id), cx);
            cx.focus("title");
        }
    }

    pub fn make_called(&mut self, title: &str, cx: &mut Cx) {
        if let Some(id) = self.attempt("make the page", cx, |workspace| workspace.add_page(None, title)) {
            self.go(Place::Page(id), cx);
        }
    }

    fn from_template(&mut self, cx: &mut Cx) {
        let (Some(library), place) = (self.library, self.place(cx)) else {
            return;
        };
        let find = move |typed: &str, cx: &mut Cx| {
            let workspace = &library.read(cx).workspace;
            let typed = typed.to_lowercase();
            let all = workspace.templates(None).into_iter();
            let all = all.filter(|node| node.title().to_lowercase().contains(&typed)).map(|node| Choice {
                id: node.row.id.clone(),
                title: node.title().to_owned(),
                sign: "doc.on.doc".into(),
                ..Choice::default()
            });
            all.collect()
        };
        let asks = Asks { hint: "Find a template", makes: None, several: false };
        ask::list(place, asks, cx, find, |picked, _| {
            if let Picked::One(id) = picked {
                later(move |this, cx| {
                    let made = this.attempt("make the page", cx, |workspace| workspace.make_from(&id));
                    if let Some(made) = made {
                        this.go(Place::Page(made), cx);
                    }
                });
            }
        });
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

    /// Asks which page another is to go into.
    fn ask_where(&mut self, page: String, place: Rect, cx: &mut Cx) {
        let Some(library) = self.library else {
            return;
        };
        let own = page.clone();
        let find = move |typed: &str, cx: &mut Cx| {
            let mut all = ask::pages(typed, library, cx);
            let workspace = &library.read(cx).workspace;
            all.retain(|choice| choice.id != own && !workspace.is_inside(&choice.id, &own));
            if "top level".contains(&typed.to_lowercase()) {
                let top = Choice { title: "Top Level".into(), sign: "sidebar.left".into(), ..Choice::default() };
                all.insert(0, top);
            }
            all
        };
        let asks = Asks { hint: "Move to…", makes: None, several: false };
        ask::list(place, asks, cx, find, move |picked, _| {
            if let Picked::One(to) = picked {
                let page = page.clone();
                later(move |this, cx| {
                    let to = Some(to.as_str()).filter(|to| !to.is_empty());
                    this.attempt("move the page", cx, |workspace| workspace.move_to(&page, to, usize::MAX));
                    this.unfold_to(&page, cx);
                });
            }
        });
    }

    fn find(&mut self, cx: &mut Cx) {
        if let (Some(library), None) = (self.library, self.finder) {
            self.finder = Some(Finder::open(library, self.memory.visits.clone(), cx));
            cx.focus("quick");
        }
    }

    pub fn close_finder(&mut self, cx: &mut Cx) {
        if let Some(finder) = self.finder.take() {
            cx.release(finder);
        }
    }

    /// The menu of the page that is open.
    fn more(&mut self, cx: &mut Cx) {
        let act = |id: &'static str| move |this: &mut Shell, _: &Event, cx: &mut Cx| this.act(id, cx);
        // The toolbar has no view of its own for the rows to run on, so each says whose it is.
        let shell = self.me();
        let text = self.state.text;
        let mark = |on: bool, other: &'static str| if on { "checkmark" } else { other };
        let mut menu = Menu::new("")
            .item(menus::star(self.state.favorite), "", &shell, act("ToggleFavorite"))
            .icon(if self.state.favorite { "star.slash" } else { "star" });
        if text {
            let font = Typeface::ALL.into_iter().zip([("System", "FontSystem"), ("Serif", "FontSerif"), ("Mono", "FontMono")]);
            let font = font.fold(Menu::new("Font"), |menu, (typeface, (title, id))| {
                menu.item(title, "", &shell, act(id)).icon(mark(self.has_font(typeface), "textformat"))
            });
            menu = menu
                .separator()
                .submenu(font)
                .item("Small Text", "", &shell, act("ToggleSmallText"))
                .icon(mark(self.state.look.small_text, "textformat.size.smaller"))
                .item("Full Width", "", &shell, act("ToggleFullWidth"))
                .icon(mark(self.state.look.full_width, "arrow.left.and.right"))
                .item("Find…", "", &shell, act("FindInPage"))
                .icon("magnifyingglass")
                .item("Page Statistics", "", &shell, act("PageStatistics"))
                .icon("number");
        }
        let export = Menu::new("Export")
            .item(if text { "Markdown…" } else { "CSV…" }, "", &shell, act("ExportMarkdown"))
            .item("HTML…", "", &shell, act("ExportHtml"))
            .item("PDF…", "", &shell, act("ExportPdf"));
        let menu = menu
            .separator()
            .item("Use as Template", "", &shell, act("ToggleTemplate"))
            .icon(mark(self.state.template, "doc.on.doc"))
            .item("Duplicate", "", &shell, act("DuplicatePage"))
            .icon("plus.square.on.square")
            .item("Move To…", "", &shell, act("MovePage"))
            .icon("arrow.turn.up.right")
            .item("Copy Link", "", &shell, act("CopyPageLink"))
            .icon("link")
            .item("Show in Finder", "", &shell, act("Reveal"))
            .icon("folder")
            .submenu(export)
            .separator()
            .item("Move to Bin", "", &shell, act("MoveToTrash"))
            .icon("trash");
        let place = self.place(cx);
        cx.pop_up_menu(menu, place, None);
    }

    // ------------------------------------------------------------ the sidebar

    fn list_lines(&mut self, cx: &mut Cx) {
        self.lines.clear();
        let Some(library) = self.library else {
            return;
        };
        let workspace = &library.read(cx).workspace;
        let prefs = prefs::get();
        let mut lines = vec![Line::Search];
        if prefs.home {
            lines.push(Line::Place(Place::Home, None));
        }
        if prefs.calendar {
            lines.push(Line::Place(Place::Calendar, Some(overview::count(workspace, Kind::Calendar))));
        }
        if prefs.tasks {
            lines.push(Line::Place(Place::Tasks, Some(overview::count(workspace, Kind::Tasks))));
        }
        let expanded = &self.memory.expanded;
        let page = |node: &quire_core::store::Node, depth: usize, own: bool| {
            let id = &node.row.id;
            let folds = own && !node.is_database() && workspace.children(Some(id)).next().is_some();
            Line::Page {
                id: id.clone(),
                title: node.title().to_owned(),
                icon: node.look.icon.clone(),
                database: node.is_database(),
                depth,
                folds: folds.then(|| expanded.contains(id)),
                own,
            }
        };
        let favorites: Vec<Line> = workspace.favorites().map(|node| page(node, 0, false)).collect();
        if !favorites.is_empty() {
            lines.extend([Line::Space, Line::Head("Favourites")]);
            lines.extend(favorites);
        }
        lines.extend([Line::Space, Line::Head("Pages")]);
        let mut open: Vec<(&quire_core::store::Node, usize)> = Vec::new();
        let below = |parent: Option<&str>, depth: usize| {
            let mut all: Vec<_> = workspace.children(parent).map(|node| (node, depth)).collect();
            all.reverse();
            all
        };
        open.extend(below(None, 0));
        while let Some((node, depth)) = open.pop() {
            let line = page(node, depth, true);
            if matches!(line, Line::Page { folds: Some(true), .. }) {
                open.extend(below(Some(&node.row.id), depth + 1));
            }
            lines.push(line);
        }
        lines.extend([Line::Space, Line::Place(Place::Trash, None)]);
        self.lines = lines;
    }

    fn draw_line(&self, index: usize) -> Node {
        let look = self.look.expect("it was looked at before this is drawn");
        let Some(line) = self.lines.get(index) else {
            return col();
        };
        let here = self.tabs.here().place.id();
        let base = |on: bool| {
            row()
                .h(ROW)
                .mx(10)
                .px(7)
                .gap(6)
                .rounded(8)
                .items_center()
                .when(on, |node| node.bg(look.pressed()))
                .when(!on, |node| node.hover(move |node| node.bg(look.hover())))
        };
        let label = |says: &str| text(says).size(13).color(look.label()).truncate();
        match line {
            Line::Space => col().h(ROW),
            Line::Head(title) => row()
                .h(ROW)
                .px(18)
                .items_center()
                .child(text(title).size(11.5).weight(600).color(look.secondary()))
                .child(spacer())
                .child((*title == "Pages").then(|| {
                    look::small_button("plus", "New Page", look)
                        .on_click(|this: &mut Shell, _, cx| this.act("NewPage", cx))
                })),
            Line::Search => base(false)
                .bg(look.inset())
                .child(look::sign("magnifyingglass", 15., look.secondary()))
                .child(text("Search").size(13).color(look.secondary()))
                .label("Search")
                .on_click(|this: &mut Shell, _, cx| this.find(cx)),
            Line::Place(place, count) => {
                let (name, sign) = place.label().unwrap_or_default();
                let to = place.clone();
                base(place.id() == here)
                    .child(col().w(12))
                    .child(look::sign(sign, 17., look.accent))
                    .child(label(name))
                    .child(spacer())
                    .child(count.filter(|count| *count > 0).map(|count| {
                        text(count).size(12).font(Font::TABULAR).color(look.secondary())
                    }))
                    .label(name)
                    .on_click(move |this: &mut Shell, _, cx| this.follow(to.clone(), cx))
            }
            Line::Page { id, title, icon, database, depth, folds, own } => {
                let sign = if *database { "tablecells" } else { "doc.text" };
                let sign = match icon {
                    Some(icon) => look::icon(icon, &self.root, 17., look),
                    None => look::sign(sign, 17., look.secondary()),
                };
                let (to, folded, drag, menu) = (id.clone(), id.clone(), id.clone(), id.clone());
                let arrow = folds.map(|open| {
                    button(symbol("chevron.right").size(9).weight(700).color(look.secondary()))
                        .size_full()
                        .items_center()
                        .justify_center()
                        .rotate(if open { 90. } else { 0. })
                        .label(if open { "Fold" } else { "Unfold" })
                        .on_click(move |this: &mut Shell, _, _| this.fold(&folded))
                });
                let target = self.moving.as_ref().and_then(|moving| moving.to.clone());
                let target = target.filter(|(to, _)| to == id && *own).map(|(_, part)| part);
                let line = col().absolute().left(20).right(8).h(2).rounded(1).bg(look.accent);
                stack()
                    .key(format!("{}{id}", if *own { "page-" } else { "favourite-" }))
                    .h(ROW)
                    .child(
                        base(here == Some(id))
                            .pl(7. + *depth as f32 * 14.)
                            .when(target == Some(Part::Inside), |node| node.border(2, look.accent))
                            .child(row().w(12).h(20).shrink(0.).child(arrow))
                            .child(sign)
                            .child(label(title)),
                    )
                    .child((target == Some(Part::Above)).then(|| line.top(-1.)))
                    .child((target == Some(Part::Below)).then(|| {
                        col().absolute().left(20).right(8).h(2).rounded(1).bg(look.accent).bottom(-1.)
                    }))
                    .label(title)
                    .on_click(move |this: &mut Shell, _, cx| this.follow(Place::Page(to.clone()), cx))
                    .on_right_click(move |this: &mut Shell, e, cx| {
                        let at = Rect::new(e.window_pos.x, e.window_pos.y, 1., 1.);
                        this.page_menu(menu.clone(), at, cx);
                    })
                    .when(*own, |node| node.on_drag(move |this: &mut Shell, e, cx| this.drag(&drag, e, cx)))
            }
        }
    }

    fn fold(&mut self, id: &str) {
        match self.memory.expanded.iter().position(|open| open == id) {
            Some(at) => drop(self.memory.expanded.remove(at)),
            None => self.memory.expanded.push(id.to_owned()),
        }
        self.remember();
    }

    fn page_menu(&mut self, id: String, at: Rect, cx: &mut Cx) {
        let Some(library) = self.library else {
            return;
        };
        let workspace = &library.read(cx).workspace;
        let (favorite, database) = (workspace.is_favorite(&id), workspace.node(&id).is_some_and(|node| node.is_database()));
        let on = |act: fn(&mut Shell, &str, &mut Cx)| {
            let id = id.clone();
            move |this: &mut Shell, _: &Event, cx: &mut Cx| act(this, &id, cx)
        };
        let whole = id.clone();
        let mut menu = Menu::new("")
            .action("Open in New Tab", on(|this, id, _| {
                this.tabs.add(Place::Page(id.to_owned()));
                this.remember();
            }))
            .icon("plus.rectangle.on.rectangle");
        if !database {
            menu = menu.action("New Page Inside", on(|this, id, cx| this.make(Some(id), false, cx))).icon("doc.badge.plus");
            menu = menu
                .action("New Database Inside", on(|this, id, cx| this.make(Some(id), true, cx)))
                .icon("tablecells.badge.ellipsis");
        }
        let name = id.clone();
        let menu = menu
            .separator()
            .action(menus::star(favorite), on(|this, id, cx| {
                this.attempt("change the favourites", cx, |workspace| {
                    let on = !workspace.is_favorite(id);
                    workspace.set_favorite(id, on)
                });
            }))
            .icon(if favorite { "star.slash" } else { "star" })
            .action("Rename…", move |this: &mut Shell, _, cx| this.ask_name(name.clone(), at, cx))
            .icon("pencil")
            .action("Duplicate", on(|this, id, cx| {
                this.attempt("duplicate the page", cx, |workspace| workspace.duplicate(id));
            }))
            .icon("plus.square.on.square")
            .action("Move To…", move |this: &mut Shell, _, cx| this.ask_where(whole.clone(), at, cx))
            .icon("arrow.turn.up.right")
            .action("Copy Link", on(|this, id, cx| this.copy_link(id, cx)))
            .icon("link")
            .separator()
            .action("Move to Bin", on(|this, id, cx| this.throw_away(id, cx)))
            .icon("trash");
        cx.context_menu(menu);
    }

    fn ask_name(&mut self, id: String, at: Rect, cx: &mut Cx) {
        let old = self.library.and_then(|library| Some(library.read(cx).workspace.node(&id)?.row.title.clone()));
        ask::text(at, "Name", &old.unwrap_or_default(), cx, move |name, _| {
            let id = id.clone();
            later(move |this, cx| {
                this.attempt("rename the page", cx, |workspace| workspace.rename(&id, name.trim()));
                if let (Content::Page(page), Some(open)) = (this.content, this.page())
                    && open == id
                {
                    page.update(cx, |page, _| page.title = name);
                }
            });
        });
    }

    fn drag(&mut self, id: &str, e: &Event, cx: &mut Cx) {
        match e.phase {
            Phase::Began => {}
            Phase::Changed => {
                let mut to = None;
                for line in &self.lines {
                    let Line::Page { id: other, own: true, .. } = line else {
                        continue;
                    };
                    let Some(place) = cx.anchor(&format!("page-{other}")) else {
                        continue;
                    };
                    let down = (e.window_pos.y - place.y) / place.h;
                    if (0. ..1.).contains(&down) && other != id {
                        let part = match down {
                            ..0.28 => Part::Above,
                            0.72.. => Part::Below,
                            _ => Part::Inside,
                        };
                        to = Some((other.clone(), part));
                    }
                }
                self.moving = Some(Moving { id: id.to_owned(), at: e.window_pos, to });
            }
            _ => {
                let Some(Moving { id, to: Some((target, part)), .. }) = self.moving.take() else {
                    return;
                };
                self.attempt("move the page", cx, |workspace| {
                    if part == Part::Inside {
                        return workspace.move_to(&id, Some(&target), usize::MAX);
                    }
                    let parent = workspace.node(&target).and_then(|node| node.parent.clone());
                    let at = workspace.children(parent.as_deref()).position(|node| node.row.id == target);
                    let at = at.unwrap_or(0) + usize::from(part == Part::Below);
                    workspace.move_to(&id, parent.as_deref(), at)
                });
            }
        }
    }

    // ------------------------------------------------------------ drawing

    fn draw_tabs(&self, look: Look, cx: &mut Cx) -> Option<Node> {
        if self.tabs.len() < 2 {
            return None;
        }
        let library = self.library?;
        let workspace = &library.read(cx).workspace;
        let mut strip = row().h(TABS).px(10).gap(4).items_center();
        for (index, tab) in self.tabs.iter().enumerate() {
            let Tab { key, place, .. } = tab;
            let node = place.id().and_then(|id| workspace.node(id));
            let (title, sign) = match (node, place.label()) {
                (Some(node), _) => (node.title().to_owned(), look::page_icon(node, &self.root, 15., look)),
                (None, Some((name, sign))) => (name.to_owned(), look::sign(sign, 15., look.secondary())),
                _ => ("New Tab".to_owned(), look::sign("doc", 15., look.secondary())),
            };
            let on = index == self.tabs.shown();
            strip = strip.child(
                row()
                    .key(format!("tab-{key}"))
                    .grow()
                    .min_w(40)
                    .h(28)
                    .px(5)
                    .gap(6)
                    .rounded_full()
                    .items_center()
                    .when(on, |node| node.bg(look.pressed()))
                    .when(!on, |node| node.hover(move |node| node.bg(look.hover())))
                    .child(
                        look::small_button("xmark", "Close Tab", look)
                            .on_click(move |this: &mut Shell, _, cx| this.close_tab(index, cx)),
                    )
                    .child(spacer())
                    .child(sign)
                    .child(text(title).size(12.5).weight(if on { 600 } else { 400 }).color(look.label()).truncate())
                    .child(spacer())
                    .child(col().w(20))
                    .on_press(move |this: &mut Shell, _, cx| this.show_tab(index, cx)),
            );
        }
        Some(strip.child(
            look::small_button("plus", "New Tab", look).on_click(|this: &mut Shell, _, cx| this.act("NewTab", cx)),
        ))
    }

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

/// Shows a file in the Finder.
pub fn reveal(file: &Path) {
    std::process::Command::new("/usr/bin/open").arg("-R").arg(file).spawn().ok();
}

impl View for Shell {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        self.look = Some(look);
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
        }
        self.look_again(cx);
        self.list_lines(cx);
        let size = cx.window_size();
        let hidden = self.memory.hidden || self.library.is_none();
        let pane = if hidden { 0. } else { self.memory.pane.unwrap_or(PANE).clamp(180., 420.) };
        let tabs = self.draw_tabs(look, cx);
        let top = TOP + if tabs.is_some() { TABS } else { 0. };
        let (width, height) = (size.w - pane, size.h - top);
        let content = match self.content {
            Content::Nothing if self.library.is_none() => self.draw_welcome(look),
            Content::Nothing => col().size_full().items_center().justify_center().child(
                text("Open a page from the sidebar, or press ⌘N for a new one.").size(14).color(look.secondary()),
            ),
            Content::Page(page) => {
                page.update_if(cx, |page, _| page.fit(width, height));
                view(&page)
            }
            Content::Overview(overview) => {
                overview.update_if(cx, |overview, _| overview.fit(width, height));
                view(&overview)
            }
        };
        let list = list(self.lines.len())
            .key("sidebar")
            .item_height(ROW)
            .indicators()
            .grow()
            .item(|this: &Shell, index| this.draw_line(index));
        let sidebar = (!hidden).then(|| {
            col().w(pane).h_full().shrink(0.).child(col().h(TOP).titlebar_drag()).child(list).child(col().h(8))
        });
        let edge = (!hidden).then(|| {
            col()
                .key("edge")
                .absolute()
                .left(pane - 4.)
                .top(TOP)
                .bottom(0)
                .w(8)
                .cursor(Cursor::ResizeX)
                .on_drag(move |this: &mut Shell, e, _| match e.phase {
                    Phase::Began => this.from = pane - e.window_pos.x,
                    Phase::Changed => this.memory.pane = Some((this.from + e.window_pos.x).clamp(180., 420.)),
                    _ => this.remember(),
                })
        });
        let ghost = self.moving.as_ref().and_then(|moving| {
            let title = self.lines.iter().find_map(|line| match line {
                Line::Page { id, title, .. } if *id == moving.id => Some(title.clone()),
                _ => None,
            })?;
            Some(
                row()
                    .absolute()
                    .left(moving.at.x + 10.)
                    .top(moving.at.y - 12.)
                    .h(24)
                    .px(9)
                    .rounded(7)
                    .bg(look.raised())
                    .shadow(Shadow::SMALL)
                    .items_center()
                    .passthrough()
                    .child(text(title).size(12.5).color(look.label()).lines(1)),
            )
        });
        let finder = self.finder.map(|finder| {
            stack()
                .absolute()
                .inset(0)
                .on_press(|this: &mut Shell, _, cx| this.close_finder(cx))
                .child(row().absolute().left(0).right(0).top(96).justify_center().child(view(&finder)))
        });
        stack()
            .size_full()
            .on_key("escape", |this: &mut Shell, _, cx| this.close_finder(cx))
            .on_key("cmd-z", |this: &mut Shell, _, cx| this.undo(true, cx))
            .on_key("shift-cmd-z", |this: &mut Shell, _, cx| this.undo(false, cx))
            .child(
                row().size_full().child(sidebar).child(
                    col()
                        .w(width)
                        .h_full()
                        .bg(look.paper())
                        .when(!hidden, |node| node.border_l(1, look.line()))
                        .child(col().h(TOP).w_full().shrink(0.).titlebar_drag())
                        .child(tabs)
                        .child(col().w_full().h(height).child(content)),
                ),
            )
            .child(edge)
            .child(typing::view())
            .child(ghost)
            .child(finder)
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
