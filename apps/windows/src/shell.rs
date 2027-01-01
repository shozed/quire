//! The window: the tabs and the menus, the pane with all pages, and the page that is open.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use chrono::NaiveDate;
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, Focusable,
    FontWeight, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Render, ScrollHandle,
    SharedString, Subscription, Window, WindowBounds, canvas, div, prelude::*, px,
};
use gpui_winui::{TitleBar, TitleBarContentAlignment};
use quire_core::Color;
use quire_core::date::Stamp;
use quire_core::session::Session;
use quire_core::store::{Node, Typeface, Workspace, file_name};
use quire_core::tabs::{Place, Tab, Tabs};
use quire_core::trade;
use quire_core::watch::{Change, Sight};
use quire_core::welcome;

use crate::agenda::{self, Agenda, AgendaEvent, Counting};
use crate::ask::{self, Trouble};
use crate::controls::{button, pane_button, scroll_bar, tool};
use crate::editor::matches;
use crate::field::{Field, FieldEvent};
use crate::float::{Layer, SurfaceAnchor, anchor, card, measure, plate};
use crate::ink::{Icon, icon_of};
use crate::keys::*;
use crate::library::Library;
use crate::line::Look;
use crate::menu::{self, Menu, MenuEntry};
use crate::menus;
use crate::page::{PageEvent, PageView};
use crate::pane::{Pane, PaneEvent};
use crate::pdf;
use crate::permissions::{self, Access, Permission, Permissions};
use crate::pick_list::{self, Dress, List, ListEvent, pick_list};
use crate::prefs::{self, Opening};
use crate::settings_window;
use crate::sheet;
use crate::tab_bar::{Face, TabEvent, tab_bar};
use crate::tex;
use crate::theme::{self, SystemColor};
use crate::tiles;
use crate::updates;

#[path = "../../shared/shell.rs"]
mod alike;
use alike::*;

#[path = "../../shared/windows-linux/shell.rs"]
mod paired;

/// Up to where the tabs go, and the row below them with the menus.
const TITLE: Pixels = px(48.);
const BAR: Pixels = px(48.);

const SPLIT: &str = "rectangle.split.2x1";
/// The least that is left of each of two pages, and how wide one is that has less room at its sides.
const LEAST: Pixels = px(240.);
const NARROW: Pixels = px(620.);

/// How long the pointer rests on a tab before it says more about its page.
const HINT_AFTER: Duration = Duration::from_millis(700);

/// What a page's menu can do, in the pane and above the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    NewTab,
    /// Shows it beside what is shown.
    Beside,
    CloseBeside,
    NewPage,
    NewDatabase,
    Favorite,
    /// The colour of its large button in the pane.
    Color(Option<Color>),
    /// The view whose rows are counted for the number beside it there.
    Count(Option<String>),
    Duplicate,
    Move,
    CopyLink,
    Reveal,
    Trash,
    Icon,
    FullWidth,
    Statistics,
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
    _events: Subscription,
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
    aim: Aim,
    _typed: Subscription,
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
    settings: Session,
    library: Option<Entity<Library>>,
    /// The folder that was chosen at first, while the person is asked for permissions.
    setup: Option<(PathBuf, Entity<Permissions>)>,
    pane: Option<Entity<Pane>>,
    page: Option<Entity<PageView>>,
    side: Option<Side>,
    /// Whether the line between the two is being dragged.
    parting: bool,
    /// Where they are, as of when the window was drawn last.
    room: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The calendar or the tasks, if that is what is shown.
    agenda: Option<Entity<Agenda>>,
    trash_scroll: ScrollHandle,
    tabs: Tabs,
    hint: Option<Hint>,
    palette: Option<Palette>,
    /// The button with the menu of the page.
    menu_place: SurfaceAnchor,
    focus: FocusHandle,
    /// Around the page, to tell what has the keys there from what has them elsewhere.
    inside: FocusHandle,
    /// What had them there last.
    last: Option<FocusHandle>,
    /// What the pane has large buttons for, and the day it was filled on, which they show.
    tiles: prefs::Tiles,
    day: NaiveDate,
    /// The pane no longer shows what is there.
    stale: bool,
    /// Went wrong, and has yet to be told.
    trouble: Option<Trouble>,
    telling: bool,
    subscriptions: Vec<gpui::Subscription>,
    page_events: Option<gpui::Subscription>,
    _bounds: Subscription,
    watch: Option<gpui::Task<()>>,
    clock: Option<gpui::Task<()>>,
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
        .child(
            div()
                .text_size(px(30.))
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(px(14.))
                .text_color(theme::secondary())
                .child(text),
        )
}

/// What the number beside a favourite is that of, for its menu.
pub fn count_menu(counting: Option<&Counting>) -> Menu<Act> {
    let inner = counting.map(|counting| counting.menu(Act::Count));
    Menu::new().submenu("Count", "number", inner.unwrap_or_default())
}

/// `whole` for the menu above the page, which has what is about the page itself too. `own` is what is
/// only for where it was opened, such as the colour of a large button. `split` is whether there is a page beside another.
#[allow(clippy::too_many_arguments)]
pub fn page_menu(
    node: Option<&Node>,
    database: bool,
    favorite: bool,
    template: bool,
    whole: bool,
    split: bool,
    own: Menu<Act>,
) -> Menu<Act> {
    let look = node.map(|node| node.look.clone()).unwrap_or_default();
    // The keys are about the page that is open, and so are not for a menu on another.
    let keyed = |title: &str, symbol: &str, id: &str| {
        MenuEntry::item(title)
            .symbol(symbol)
            .key(if whole { shown(id) } else { String::new() })
    };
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
            menu.entry(keyed(menus::split(split), SPLIT, "ToggleSplit"), act)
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
        .then(own)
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
                MenuEntry::item("Use as Template")
                    .symbol("doc.on.doc")
                    .checked(template),
                Act::Template,
            )
            .separator()
            .when(!database, |menu| {
                menu.item("Page Statistics", "textformat.123", Act::Statistics)
                    .separator()
            })
        })
        .item("Duplicate", "plus.square.on.square", Act::Duplicate)
        .entry(
            keyed("Move To…", "arrow.turn.down.right", "MovePage"),
            Act::Move,
        )
        .entry(keyed("Copy Link", "link", "CopyPageLink"), Act::CopyLink)
        .entry(
            keyed("Show in File Explorer", "folder", "Reveal"),
            Act::Reveal,
        )
        .when(whole, |menu| {
            menu.submenu("Export", "square.and.arrow.up", export)
        })
        .separator()
        .item("Move to Bin", "trash", Act::Trash)
}

impl Shell {
    pub fn new(settings: Session, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Where the window is to be the next time.
        let bounds = cx.observe_window_bounds(window, |shell, window, _| {
            let (bounds, whole) = match window.window_bounds() {
                WindowBounds::Windowed(bounds) => (bounds, false),
                WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => {
                    (bounds, true)
                }
            };
            let sides = [
                bounds.origin.x,
                bounds.origin.y,
                bounds.size.width,
                bounds.size.height,
            ];
            shell.settings.frame = Some((sides.map(f32::from), whole));
        });
        let mut shell = Self {
            library: None,
            setup: None,
            pane: None,
            page: None,
            side: None,
            parting: false,
            room: Rc::default(),
            agenda: None,
            trash_scroll: ScrollHandle::new(),
            tabs: Tabs::new([], 0),
            hint: None,
            palette: None,
            menu_place: SurfaceAnchor::new(),
            focus: cx.focus_handle(),
            inside: cx.focus_handle(),
            last: None,
            tiles: prefs::get().tiles,
            day: tiles::today(),
            stale: true,
            trouble: None,
            telling: false,
            subscriptions: Vec::new(),
            page_events: None,
            _bounds: bounds,
            watch: None,
            clock: None,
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
        if prefs::get().opening == Opening::Home {
            self.settings.go_home();
        }
        let mut tabs = self.settings.tabs.clone();
        let mut first = tabs
            .get(self.settings.tab)
            .cloned()
            .or(self.settings.page.clone());
        if workspace.nodes().next().is_none() {
            match welcome::fill(&mut workspace, menus::settings()) {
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
                    shell.refresh(None, cx);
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
        self.settings.enter(folder.clone());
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
                let first = first.clone().filter(exists).or_else(|| {
                    workspace
                        .children(None)
                        .next()
                        .map(|node| node.row.id.clone())
                });
                tabs.extend(first);
            }
            let shown = tabs.iter().position(|id| Some(id) == first.as_ref());
            (tabs, shown.unwrap_or(0))
        };
        let (unfolded, width) = (self.settings.expanded.clone(), self.settings.pane);
        let open = !self.settings.hidden;
        let pane = cx.new(|cx| Pane::new(unfolded, width, open, cx));
        self.subscriptions
            .push(cx.subscribe_in(&pane, window, Self::pane_event));
        self.pane = Some(pane);
        self.library = Some(library);
        self.tabs = Tabs::new(pages.iter().map(|id| Place::of(id)), shown);
        let beside = self.settings.beside.take();
        self.load(window, cx);
        if let Some(id) = beside.filter(|id| self.current().as_ref() != Some(id)) {
            self.fill_side(Tab::new(Place::Page(id)), window, cx);
        }
        self.keep_time(cx);
        // Other apps, and sync services, write to the folder too.
        self.watch = Some(cx.spawn(async move |shell, cx| {
            let mut before: Option<Sight> = None;
            loop {
                let (root, old) = (folder.clone(), before.take());
                let look = cx.background_executor().spawn(async move {
                    let now = Sight::of(&root);
                    let change = old.and_then(|old| now.since(&old, &root));
                    (now, change)
                });
                let (now, change) = look.await;
                if let Some(change) = change
                    && shell
                        .update(cx, |shell, cx| shell.refresh(Some(&change), cx))
                        .is_err()
                {
                    break;
                }
                before = Some(now);
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
        cx.notify();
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
                let first = shell
                    .read_with(cx, |shell, _| shell.library.is_none())
                    .unwrap_or(false);
                let asks = first
                    && Permission::ALL
                        .into_iter()
                        .any(|one| one.access() == Access::Refused);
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

    // ------------------------------------------------------------ going places

    /// What the menu bar shows about the page that is open.
    fn here(&self, cx: &App) -> menus::Here {
        let tab = self.tabs.here();
        let workspace = self
            .library
            .as_ref()
            .map(|library| &library.read(cx).workspace);
        let node = self.active_id().zip(workspace).and_then(|(id, workspace)| {
            Some((
                workspace.node(&id)?,
                workspace.is_favorite(&id),
                workspace.is_template(&id),
            ))
        });
        menus::Here {
            back: self
                .active_side()
                .map_or(tab.at > 0, |_| self.beside_at(-1, cx).is_some()),
            onward: self
                .active_side()
                .map_or(tab.at + 1 < tab.history.len(), |_| {
                    self.beside_at(1, cx).is_some()
                }),
            split: self.side.is_some(),
            shown: tab.place != Place::Nothing,
            open: workspace.is_some(),
            spelling: prefs::get().spelling,
            updates: updates::can_check(cx),
            page: node.is_some(),
            text: node.is_some_and(|(node, ..)| node.database.is_none()),
            favorite: node.is_some_and(|(_, favorite, _)| favorite),
            template: node.is_some_and(|(.., template)| template),
            pane: !self.settings.hidden,
            look: node.map(|(node, ..)| node.look.clone()).unwrap_or_default(),
            focus: self.last.clone(),
            root: Some(self.focus.clone()),
        }
    }

    // ------------------------------------------------------------ tabs

    /// The whole title of the tab under the pointer, and where its page is.
    fn draw_hint(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let hint = self.hint.as_ref().filter(|hint| hint.ready)?;
        let workspace = &self.library.as_ref()?.read(cx).workspace;
        let Place::Page(id) = &self.tabs.iter().nth(hint.tab)?.place else {
            return None;
        };
        let title = workspace.node(id)?.title().to_owned();
        let path: Vec<&str> = workspace
            .ancestors(id)
            .into_iter()
            .map(Node::title)
            .collect();
        let width = px(260.);
        let most = window.viewport_size().width - width - px(8.);
        Some(
            card()
                .absolute()
                .top(TITLE + px(4.))
                .left((hint.x - width / 2.).min(most).max(px(8.)))
                .w(width)
                .px(px(12.))
                .py(px(8.))
                .text_size(px(12.))
                .line_height(px(16.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .when(!path.is_empty(), |card| {
                    let path = path.join(" › ");
                    card.child(div().text_color(theme::secondary()).child(path))
                })
                .into_any_element(),
        )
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
                self.attempt("change the colour", cx, |workspace| {
                    workspace.set_tile_color(id, color)
                });
            }
            Act::Count(view) => {
                self.attempt("change the number", cx, |workspace| {
                    workspace.set_counted_view(id, view.as_deref())
                });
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
                                workspace
                                    .children(None)
                                    .next()
                                    .map(|node| node.row.id.clone())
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
            Act::Statistics => self.tell_statistics(id, cx),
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
            ("md", workspace.exported(id).unwrap_or_default())
        };
        let name = format!("{}.{extension}", file_name(node.title()));
        let folder = std::env::home_dir().unwrap_or_default().join("Downloads");
        let asked = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn(async move |shell, cx| {
            if let Ok(Ok(Some(path))) = asked.await
                && let Err(error) = std::fs::write(&path, text)
            {
                shell
                    .update(cx, |shell, cx| {
                        shell.trouble =
                            Some(Trouble::new("Quire could not export the page.", error));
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
        let title = library
            .read(cx)
            .workspace
            .node(id)
            .map(|node| node.title().to_owned());
        let Some(title) = title else {
            return;
        };
        let name = format!("{}.pdf", file_name(&title));
        let folder = std::env::home_dir().unwrap_or_default().join("Downloads");
        let equations = trade::equations(&library.read(cx).workspace, id);
        let id = id.to_owned();
        cx.spawn(async move |shell, cx| {
            let (path, sheet) = match sheet::ask(&name, folder, prefs::get().sheet) {
                Ok(Some(asked)) => asked,
                Ok(None) => return,
                Err(error) => {
                    shell
                        .update(cx, |shell, cx| {
                            shell.trouble =
                                Some(Trouble::new("Quire could not export the page.", error));
                            cx.notify();
                        })
                        .ok();
                    return;
                }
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
                trade::page_with(
                    &library.workspace,
                    &id,
                    sheet.scale(),
                    &|source, display| set.get(&(source.to_owned(), display)).cloned(),
                )
            });
            let done = pdf::write(&html, sheet, &path, cx).await;
            if let Err(error) = done {
                shell
                    .update(cx, |shell, cx| {
                        shell.trouble =
                            Some(Trouble::new("Quire could not export the page.", error));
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

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        let last = self
            .last
            .clone()
            .filter(|last| self.inside.contains(last, window));
        let back = last.unwrap_or_else(|| self.focus.clone());
        window.focus(&back, cx);
        cx.notify();
    }

    fn draw_palette(&self, window: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        const TOP: Pixels = px(32.);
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
        let symbol = match palette.aim {
            Aim::Open => "magnifyingglass",
            Aim::Move(_) => "arrow.turn.down.right",
            Aim::Template => "doc.on.doc",
            Aim::Beside => SPLIT,
        };
        let list = List {
            dress: Dress::Search { symbol },
            rows: rows.collect(),
            chosen: palette.index,
            none: if palette.aim == Aim::Template && workspace.templates(None).is_empty() {
                "No templates yet. Open a page and choose Page ▸ Use as Template.".into()
            } else if workspace.nodes().next().is_none() {
                match shown("NewPage") {
                    keys if keys.is_empty() => "No pages yet.".into(),
                    keys => format!("No pages yet. Press {keys} for a new one.").into(),
                }
            } else {
                "Nothing found".into()
            },
        };
        let room = window.viewport_size().height - TITLE - BAR - TOP - BOTTOM;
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
        let field = palette.field.clone();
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
                        .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                            let nowhere = shell.tabs.here().place == Place::Nothing;
                            match &shell.palette {
                                Some(palette) if nowhere && palette.aim == Aim::Open => {}
                                // What was clicked gets the keys, if it takes them.
                                Some(_) => shell.close_palette(window, cx),
                                None => {}
                            }
                        }))
                        .child(pick_list(list, told))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(pick_list::FIELD_LEFT))
                                .right(px(20.))
                                .h(px(pick_list::HEAD))
                                .flex()
                                .items_center()
                                .child(div().w_full().child(field)),
                        ),
                )
                .into_any_element(),
        )
    }

    // ------------------------------------------------------------ around the page

    /// The row between the tabs and the page.
    fn draw_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let here = self.here(cx);
        let shell = cx.entity();
        let run = |act: fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
            let shell = shell.clone();
            move |window: &mut Window, cx: &mut App| {
                shell.update(cx, |shell, cx| act(shell, window, cx));
            }
        };
        let options = tool(
            "page-options",
            "ellipsis",
            "Page options",
            self.active_id().is_some(),
            run(Shell::open_page_menu),
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .h(BAR)
            .px(px(8.))
            .bg(theme::bar())
            .border_b_1()
            .border_color(theme::separator())
            .child(pane_button(
                "toggle-pane",
                hint("Navigation pane", "TogglePane"),
                run(|shell, _, cx| shell.toggle_pane(cx)),
                window,
                cx,
            ))
            .child(tool(
                "back",
                "chevron.left",
                hint("Back", "Back"),
                here.back,
                run(|shell, window, cx| shell.step_active(-1, window, cx)),
            ))
            .child(tool(
                "forward",
                "chevron.right",
                hint("Forward", "Forward"),
                here.onward,
                run(|shell, window, cx| shell.step_active(1, window, cx)),
            ))
            .child(menus::bar(&here))
            .child(div().flex_1())
            .child(tool(
                "search",
                "magnifyingglass",
                hint("Search all pages", "QuickOpen"),
                true,
                run(|shell, window, cx| shell.open_palette(Aim::Open, window, cx)),
            ))
            .child(tool(
                "new-page",
                "square.and.pencil",
                hint("New page", "NewPage"),
                true,
                run(|shell, window, cx| shell.create(None, "", false, window, cx)),
            ))
            .child(anchor(&self.menu_place, options))
    }

    // ------------------------------------------------------------ the rest of the window

    fn draw_trash(&mut self, cx: &Context<Self>) -> AnyElement {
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
                let day = day
                    .replace("Today", "today")
                    .replace("Yesterday", "yesterday");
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
                    if thrown.attachments { "paperclip" } else { "doc.text" },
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
                .child(button(("restore", index), "Restore").on_click(cx.listener(
                    move |shell, _, window, cx| {
                        shell.restore(&back, window, cx);
                    },
                )))
                .child(button(("erase", index), "Delete…").on_click(cx.listener(
                    move |shell, _, _, cx| {
                        shell.erase(vec![gone.clone()], cx);
                    },
                )))
        });
        let rows: Vec<_> = rows.collect();
        let empty = rows.is_empty();
        let list = div()
            .id("trash")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.trash_scroll)
            .child(
                div()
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
                                head.child(button("empty", "Empty Bin…").on_click(cx.listener(
                                    |shell, _, _, cx| {
                                        let all = shell.library.as_ref().map(|library| {
                                            let trash = library.read(cx).workspace.trash();
                                            trash.iter().map(|thrown| thrown.id.clone()).collect()
                                        });
                                        shell.erase(all.unwrap_or_default(), cx);
                                    },
                                )))
                            }),
                    )
                    .children(rows)
                    .when(empty, |list| {
                        list.child(
                            div().text_color(theme::secondary()).child(
                                "Pages you move to the Bin stay here until you delete them.",
                            ),
                        )
                    }),
            );
        let bar = scroll_bar("trash-bar", &self.trash_scroll);
        div()
            .relative()
            .size_full()
            .child(list)
            .child(bar)
            .into_any_element()
    }

    fn draw_welcome(&self, cx: &Context<Self>) -> AnyElement {
        let choose = button("choose", "Choose Folder…")
            .accent()
            .on_click(cx.listener(|shell, _, window, cx| shell.go_on(window, cx)));
        let text = "Choose a folder for your notes and databases. They are kept there as ordinary \
                    Markdown files that you can read, sync and back up yourself.";
        greeting("book.fill", "Welcome to Quire", text)
            .children(self.trouble.clone().map(|trouble| {
                div()
                    .text_size(px(13.))
                    .text_color(theme::alarm())
                    .child(format!("{} {}", trouble.title, trouble.detail))
            }))
            .child(div().pt_3().child(choose))
            .into_any_element()
    }

    fn draw_permissions(
        &self,
        permissions: &Entity<Permissions>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let go_on = button("continue", "Continue")
            .accent()
            .on_click(cx.listener(|shell, _, window, cx| shell.go_on(window, cx)));
        let text = "Quire can remind you of what is due if Windows lets it. This can wait, and you can change \
                    it in Settings at any time.";
        let rows = settings_window::group(permissions::rows(permissions, cx));
        greeting("checkmark.shield.fill", "Permissions", text)
            .child(div().pt_3().w(px(460.)).text_size(px(13.)).child(rows))
            .child(div().pt_3().child(go_on))
            .into_any_element()
    }
}

macro_rules! page_actions {
    ($element:expr, $cx:expr, $($action:ident => $act:expr),* $(,)?) => {
        $element$(.on_action($cx.listener(|shell: &mut Shell, _: &$action, window, cx| {
            shell.act_here($act, window, cx);
        })))*
    };
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::refresh(cx);
        if window.focused(cx).is_none() {
            // Menu commands go to what has the focus, so something always must.
            window.focus(&self.focus, cx);
        }
        if self.inside.contains_focused(window, cx) {
            self.last = window.focused(cx);
        }
        // A tab with nothing in it always asks what to open.
        if self.tabs.here().place == Place::Nothing {
            if self.palette.is_none() {
                self.open_palette(Aim::Open, window, cx);
            }
        }
        let tiles = prefs::get().tiles;
        self.stale |= std::mem::replace(&mut self.tiles, tiles) != tiles;
        let stale = std::mem::take(&mut self.stale);
        if let Some(library) = self.library.clone() {
            if stale {
                let workspace = &library.read(cx).workspace;
                self.tabs.prune(|id| workspace.node(id).is_some());
            }
        }
        if stale && self.library.is_some() {
            self.day = tiles::today();
            self.fill_pane(cx);
            window.set_window_title(&self.title(cx));
        }
        let content = match (&self.library, &self.tabs.here().place, &self.page) {
            (None, _, _) => match &self.setup {
                Some((_, permissions)) => self.draw_permissions(permissions, cx),
                None => self.draw_welcome(cx),
            },
            (_, Place::Trash, _) => self.draw_trash(cx),
            (_, Place::Home | Place::Calendar | Place::Tasks, _) => match &self.agenda {
                Some(agenda) => agenda.clone().into_any_element(),
                None => div().into_any_element(),
            },
            (_, Place::Page(_), Some(page)) => {
                page.update(cx, |page, _| page.narrow = false);
                page.clone().into_any_element()
            }
            _ => div().into_any_element(),
        };
        let content = match self.side.as_ref().filter(|_| self.library.is_some()) {
            Some(side) => self.draw_split(content, side, cx),
            None => content,
        };
        let palette = self.draw_palette(window, cx);
        self.tell_trouble(window, cx);
        let hint = self.draw_hint(window, cx);
        let root = div()
            .relative()
            .size_full()
            .key_context("Shell")
            .track_focus(&self.focus)
            // Enter presses the button in the accent colour, wherever the keys are.
            .when(self.library.is_none(), |root| {
                root.on_key_down(
                    cx.listener(|shell, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "enter" && !event.is_held {
                            shell.go_on(window, cx);
                        }
                    }),
                )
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
            .on_action(cx.listener(|shell, _: &AddGuide, window, cx| shell.add_guide(window, cx)))
            .on_action(cx.listener(|shell, _: &QuickOpen, window, cx| {
                shell.open_palette(Aim::Open, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &Back, window, cx| shell.step_active(-1, window, cx)))
            .on_action(
                cx.listener(|shell, _: &Forward, window, cx| shell.step_active(1, window, cx)),
            )
            .on_action(
                cx.listener(|shell, _: &ToggleSplit, window, cx| shell.toggle_split(window, cx)),
            )
            .on_action(cx.listener(|shell, _: &ShowHome, window, cx| {
                shell.go(Place::Home, window, cx);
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
            .on_action(cx.listener(|shell, _: &TogglePane, _, cx| shell.toggle_pane(cx)))
            .on_action(cx.listener(|shell, _: &Undo, window, cx| shell.undo(true, window, cx)))
            .on_action(cx.listener(|shell, _: &Redo, window, cx| shell.undo(false, window, cx)))
            .on_action(cx.listener(|shell, _: &FindInPage, window, cx| {
                shell.find(None, window, cx);
            }))
            .on_action(cx.listener(|shell, _: &ReplaceInPage, window, cx| {
                if let Some(page) = shell.active() {
                    page.update(cx, |page, cx| page.replace(window, cx));
                }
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
                    shell.close(cx);
                    window.remove_window();
                }
            }))
            .on_action(cx.listener(|shell, _: &CloseWindow, window, cx| {
                shell.close(cx);
                window.remove_window();
            }));
        let root = page_actions!(root, cx,
            ToggleFavorite => Act::Favorite,
            DuplicatePage => Act::Duplicate,
            MovePage => Act::Move,
            CopyPageLink => Act::CopyLink,
            MoveToTrash => Act::Trash,
            Reveal => Act::Reveal,
            ToggleFullWidth => Act::FullWidth,
            PageStatistics => Act::Statistics,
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
        let title = TitleBar::new("title-bar").window_title_bar(true);
        let title = match self.library.is_some() {
            true => title
                .content_alignment(TitleBarContentAlignment::Stretch)
                .content_is_drag_region(true)
                .content(self.draw_tabs(window, cx)),
            false => title.title("Quire"),
        };
        let bar = self.library.is_some().then(|| self.draw_bar(window, cx));
        let pane = self.pane.clone().filter(|_| self.library.is_some());
        let content = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .track_focus(&self.inside)
            .bg(theme::paper())
            .when(pane.is_some(), |page| {
                page.border_l_1().border_color(theme::separator())
            })
            .child(measure(self.room.clone()))
            .child(content)
            .children(palette);
        root.flex()
            .flex_col()
            .child(title)
            .children(bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .children(pane)
                    .child(content),
            )
            .children(hint)
            .child(Layer::of(window, cx))
    }
}
