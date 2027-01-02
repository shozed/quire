//! Several databases at once: their rows on one calendar, or what there is to do in them and in the
//! to-do lists of pages. Home has a little of both, and is in `home.rs`.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{Days, NaiveDate};
use gpui::{
    div, prelude::*, px, AnyElement, App, Context, CursorStyle, Div, Entity, EventEmitter,
    FontWeight, MouseButton, Pixels, Render, ScrollHandle, SharedString, Stateful, Window,
};
use quire_core::database::{value_of, Database, Property, PropertyKind, Row, Value, View};
use quire_core::date::{DateRange, Stamp};
use quire_core::history::Scope;
use quire_core::icon::Symbol;
use quire_core::store::{Node, Overview, PageQuery, Todo, Workspace};
use quire_core::system::MAC;
use quire_core::tabs::Place;
use quire_core::Color;

use crate::bounce::{on_wheel, Bounce};
use crate::controls::{new_button, scroll_bar_below};
use crate::library::{Library, Reloaded};
use crate::menu::{colors, menu_on, ContextMenu, Menu, MenuEntry};
use crate::month;
use crate::page::small_icon;
use crate::pictures;
use crate::prefs;
use crate::records::{tag, title_of, DraggedRow};
use crate::theme::{self, SystemColor};
use crate::timing::{self, Timing};

mod home;
pub use home::{next, Next};

const MINUTE: Duration = Duration::from_secs(60);

/// Rows drawn of each part of the list before one asks for more.
const FIRST: usize = 100;

/// Those of databases that have none of their own and none for an icon either, in turn.
const COLORS: [Color; 8] = [
    Color::Blue,
    Color::Orange,
    Color::Green,
    Color::Purple,
    Color::Pink,
    Color::Brown,
    Color::Yellow,
    Color::Red,
];

pub enum AgendaEvent {
    /// A page.
    Open(String),
    Show(Place),
}

#[derive(Clone)]
enum Act {
    Timing(String, Timing),
    /// Shows a database, or no longer.
    Choose(String, bool),
    /// The same for a page with a to-do list.
    ChooseList(String, bool),
    /// And for a query about tasks that is on a page.
    ChooseQuery(String, bool),
    /// Gives a database a colour, or leaves that to its icon and its place among the others.
    Color(String, Option<Color>),
    /// Puts the rows of a database on the calendar by another of its dates.
    ShowBy(String, String),
    /// Makes a row in a database, on a day if there is one to it.
    New(String, Option<NaiveDate>),
    Open(String),
    Done(String, bool),
    /// Ticks a line of a page off, or no longer.
    Tick(String, Todo, bool),
    Trash(String),
}

pub struct Agenda {
    library: Entity<Library>,
    /// What it shows all of, unless it is Home.
    overview: Option<Overview>,
    /// The pages that were open last, and when. Home shows them.
    pub visits: Vec<(String, i64)>,
    /// How far their cards are scrolled.
    recents: ScrollHandle,
    /// The first day of the month that is shown.
    month: NaiveDate,
    /// Whether what is done is listed too.
    unfolded: bool,
    limit: usize,
    pub scroll: ScrollHandle,
    bounce: Bounce,
    /// Room for the toolbar.
    pub top: Pixels,
    _changes: gpui::Subscription,
    /// Lets go of the pictures on it.
    _leaving: gpui::Subscription,
    /// Has Home drawn again now and then, as what it says depends on the time.
    _clock: Option<gpui::Task<()>>,
}

impl EventEmitter<AgendaEvent> for Agenda {}

/// A database, a page with a to-do list or a query about tasks, and the colour that tells what is in it
/// from the rest.
#[derive(Clone, Copy)]
struct Source<'a> {
    /// For a query, the page that it is on.
    node: &'a Node,
    query: Option<&'a PageQuery>,
    /// `None` for a page.
    data: Option<&'a Database>,
    /// What says when its rows are.
    day: Option<&'a Property>,
    color: Color,
    chosen: bool,
}

impl<'a> Source<'a> {
    fn id(&self) -> &'a str {
        self.query.map_or(&self.node.row.id, |query| &query.id)
    }

    fn name(&self) -> &'a str {
        self.query.map_or_else(|| self.node.title(), |query| &query.name)
    }

    /// Takes it in or out.
    fn choose(&self, on: bool) -> Act {
        let id = self.id().to_owned();
        match (self.query, self.data) {
            (Some(_), _) => Act::ChooseQuery(id, on),
            (None, Some(_)) => Act::Choose(id, on),
            (None, None) => Act::ChooseList(id, on),
        }
    }
}

/// When something is to be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Due {
    Overdue,
    Never,
    Today,
    Soon,
    Later,
    Done,
}

impl Due {
    const ALL: [Self; 6] = [
        Self::Overdue,
        Self::Never,
        Self::Today,
        Self::Soon,
        Self::Later,
        Self::Done,
    ];

    fn of(date: Option<DateRange>, done: bool, today: NaiveDate) -> Self {
        match date {
            _ if done => Self::Done,
            None => Self::Never,
            Some(date) if date.last_day() < today => Self::Overdue,
            Some(date) if date.start.date <= today => Self::Today,
            Some(date) if date.start.date <= today + Days::new(7) => Self::Soon,
            Some(_) => Self::Later,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Overdue => "Overdue",
            Self::Today => "Today",
            Self::Soon => "Next 7 Days",
            Self::Later => "Later",
            Self::Never => "No Date",
            Self::Done => "Done",
        }
    }
}

struct Item<'a> {
    source: Source<'a>,
    row: &'a Row,
    date: Option<DateRange>,
}

impl Item<'_> {
    fn is_done(&self) -> bool {
        self.source.data.is_some_and(|data| data.is_done(self.row))
    }
}

/// One line of the list.
enum Task<'a> {
    Row(Item<'a>),
    /// On a page, without a date.
    Line(Line<'a>),
}

/// A line of a page, and which of those of its source it is.
struct Line<'a> {
    source: Source<'a>,
    page: &'a Node,
    todo: Todo,
    index: usize,
}

impl Task<'_> {
    fn due(&self, today: NaiveDate) -> Due {
        match self {
            Self::Row(item) => Due::of(item.date, item.is_done(), today),
            Self::Line(line) => Due::of(None, line.todo.done, today),
        }
    }

    /// Rows by their date and title, and then the lines of each page or query in the order they have there.
    fn order(&self) -> (bool, Option<DateRange>, String, usize) {
        match self {
            Self::Row(item) => (false, item.date, title_of(item.row).to_lowercase(), 0),
            Self::Line(Line { source, index, .. }) => (
                true,
                None,
                format!("{}\n{}", source.name().to_lowercase(), source.id()),
                *index,
            ),
        }
    }
}

/// What says when the rows of a database are, among those of others.
fn day_of<'a>(workspace: &'a Workspace, overview: Overview, node: &'a Node) -> Option<&'a Property> {
    match overview {
        Overview::Calendar => workspace.calendar_day(&node.row.id),
        Overview::Tasks => node.database.as_ref()?.day_property(),
    }
}

/// All databases that fit, by title, and then the pages with something to do and the queries about that.
fn sources(workspace: &Workspace, overview: Overview) -> Vec<Source<'_>> {
    let (lists, chosen_lists) = match overview {
        Overview::Calendar => Default::default(),
        Overview::Tasks => (workspace.lists(), workspace.chosen_lists()),
    };
    let chosen = workspace.chosen(overview).into_iter().chain(chosen_lists);
    let chosen: Vec<&str> = chosen.map(|node| node.row.id.as_str()).collect();
    let queries = match overview {
        Overview::Calendar => &[],
        Overview::Tasks => workspace.task_queries(),
    };
    let queries = queries.iter().filter_map(|query| Some((workspace.node(&query.page)?, Some(query))));
    let fitting = workspace
        .fitting(overview)
        .into_iter()
        .chain(lists)
        .map(|node| (node, None))
        .chain(queries)
        .enumerate();
    let sources = fitting.map(|(index, (node, query))| {
        let icon = node.look.icon.as_deref().and_then(Symbol::parse);
        let id = query.map_or(&node.row.id, |query: &PageQuery| &query.id);
        let own = workspace
            .color(id)
            .or(icon.and_then(|symbol| symbol.color));
        Source {
            node,
            query,
            data: node.database.as_ref(),
            day: day_of(workspace, overview, node),
            color: own.unwrap_or(COLORS[index % COLORS.len()]),
            chosen: match query {
                Some(query) => workspace.is_query_chosen(&query.id),
                None => chosen.contains(&node.row.id.as_str()),
            },
        }
    });
    sources.collect()
}

/// The rows of a database, but for those that none of its views show, and when they are.
fn items<'a>(workspace: &'a Workspace, source: Source<'a>, today: NaiveDate) -> Vec<Item<'a>> {
    let Source {
        node,
        data: Some(data),
        day,
        ..
    } = source
    else {
        return Vec::new();
    };
    let rows = data.arrange(
        workspace,
        &View::default(),
        workspace.rows(&node.row.id),
        today,
    );
    let items = rows.into_iter().map(|row| {
        let date = day.and_then(|day| value_of(workspace, data, row, day).date());
        Item { source, row, date }
    });
    items.collect()
}

/// All that there is to do, and has been done, in what was chosen.
fn tasks<'a>(workspace: &'a Workspace, sources: &[Source<'a>], today: NaiveDate) -> Vec<Task<'a>> {
    let chosen = sources.iter().filter(|source| source.chosen);
    // A line that is in several of them is there once.
    let mut seen: HashSet<(&str, usize)> = HashSet::new();
    let all = chosen.flat_map(|source| -> Vec<Task> {
        if source.data.is_some() {
            return items(workspace, *source, today)
                .into_iter()
                .map(Task::Row)
                .collect();
        }
        let lines: Vec<(&Node, Todo)> = match source.query {
            Some(query) => {
                let found = workspace.found_by(query).iter().flat_map(|group| &group.tasks);
                // Those that say nothing yet are left out here, as they are of pages.
                let found = found.filter(|task| task.found && !task.todo.shown.is_empty());
                let found = found.filter_map(|task| Some((workspace.node(&task.page)?, task.todo.clone())));
                found.collect()
            }
            None => {
                let todos = workspace.todos(&source.node.row.id).into_iter();
                todos.map(|todo| (source.node, todo)).collect()
            }
        };
        let lines = lines.into_iter().enumerate();
        let lines = lines.filter(|(_, (page, todo))| seen.insert((&page.row.id, todo.index)));
        let lines = lines.map(|(index, (page, todo))| Line { source: *source, page, todo, index });
        lines.map(Task::Line).collect()
    });
    all.collect()
}

/// What a plain row of the sidebar has at its end.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Count(usize),
    Next(Next),
}

/// That of Home, the calendar or the tasks, if it is to have one.
pub fn note(workspace: &Workspace, place: &Place) -> Option<Note> {
    let tiles = prefs::get().tiles;
    if !tiles.details || tiles.overviews {
        return None;
    }
    let count = |overview| tiles.counts.then(|| Note::Count(count(workspace, overview)));
    match place {
        Place::Home if tiles.has_next() => next(workspace).map(Note::Next),
        Place::Calendar => count(Overview::Calendar),
        Place::Tasks => count(Overview::Tasks),
        _ => None,
    }
}

/// That of a favourite.
pub fn favorite_note(workspace: &Workspace, node: &Node) -> Option<Note> {
    let tiles = prefs::get().tiles;
    let shown = tiles.details && !tiles.favorites && tiles.counts;
    left(workspace, node).filter(|_| shown).map(Note::Count)
}

/// How many rows a database has, or a view of it, if one was chosen for this. Else those that are done do
/// not count, where there is such a thing.
pub fn left(workspace: &Workspace, node: &Node) -> Option<usize> {
    let database = node.database.as_ref()?;
    let rows = workspace.rows(&node.row.id);
    let Some(view) = workspace.counted_view(&node.row.id) else {
        return Some(rows.filter(|row| !database.is_done(row)).count());
    };
    // In which order they are makes no difference.
    let view = View { sorts: Vec::new(), ..view.clone() };
    Some(database.arrange(workspace, &view, rows, Stamp::today().date).len())
}

/// Which rows of a favourite can count, for its menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Counting {
    /// Whether some of its rows can be done.
    ends: bool,
    /// The ids and names of its views.
    views: Vec<(String, String)>,
    chosen: Option<String>,
}

impl Counting {
    /// `None` if no number is shown, or there is none.
    pub fn of(workspace: &Workspace, node: &Node) -> Option<Self> {
        let tiles = prefs::get().tiles;
        let database = node.database.as_ref()?;
        let views = database.views.iter();
        (tiles.counts && (tiles.favorites || tiles.details)).then(|| Self {
            ends: database.done_property().is_some(),
            views: views.map(|view| (view.id.clone(), view.name.clone())).collect(),
            chosen: workspace.counted_view(&node.row.id).map(|view| view.id.clone()),
        })
    }

    pub fn menu<T>(&self, act: impl Fn(Option<String>) -> T) -> Menu<T> {
        let all = if self.ends { "Everything Not Done" } else { "Everything" };
        let all = MenuEntry::item(all).checked(self.chosen.is_none());
        let menu = Menu::new().entry(all, act(None)).separator();
        menu.each(&self.views, |menu, (id, name)| {
            let entry = MenuEntry::item(name.clone()).checked(self.chosen.as_ref() == Some(id));
            menu.entry(entry, act(Some(id.clone())))
        })
    }
}

/// How many rows there are today, or how many there still are to do.
pub fn count(workspace: &Workspace, overview: Overview) -> usize {
    let today = Stamp::today().date;
    // This is asked after every change, so what is not chosen is not looked at.
    let (lists, queries) = match overview {
        Overview::Calendar => Default::default(),
        Overview::Tasks => (workspace.chosen_lists(), workspace.chosen_queries()),
    };
    let queries = queries.into_iter().filter_map(|query| Some((workspace.node(&query.page)?, Some(query))));
    let nodes = workspace.chosen(overview).into_iter().chain(lists).map(|node| (node, None));
    let sources = nodes.chain(queries).map(|(node, query)| Source {
        node,
        query,
        data: node.database.as_ref(),
        day: day_of(workspace, overview, node),
        color: COLORS[0],
        chosen: true,
    });
    let sources: Vec<Source> = sources.collect();
    let is_today = |date: DateRange| date.start.date <= today && today <= date.last_day();
    match overview {
        Overview::Calendar => {
            let items = sources.iter().flat_map(|source| items(workspace, *source, today));
            items.filter(|item| item.date.is_some_and(is_today)).count()
        }
        Overview::Tasks => {
            let all = tasks(workspace, &sources, today).into_iter();
            all.filter(|task| task.due(today) != Due::Done).count()
        }
    }
}

/// Whether a row can be moved to another day, or its day only follows from others.
fn editable(day: Option<&Property>) -> bool {
    day.is_some_and(|day| day.kind == PropertyKind::Date)
}

/// The property that a row on the calendar is moved to another day with.
fn moved_by(workspace: &Workspace, database: &str) -> Option<String> {
    let day = workspace.calendar_day(database);
    day.filter(|_| editable(day)).map(|day| day.id.clone())
}

impl Agenda {
    pub fn new(library: Entity<Library>, place: &Place, window: &Window, cx: &mut Context<Self>) -> Self {
        let shown_in = window.window_handle().window_id();
        let clock = (*place == Place::Home).then(|| {
            cx.spawn(async move |agenda, cx| {
                loop {
                    cx.background_executor().timer(MINUTE).await;
                    if agenda.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
        });
        Self {
            _changes: cx.observe(&library, |_, _, cx| cx.notify()),
            _leaving: cx.on_release(move |_, cx| pictures::leave(shown_in, cx)),
            library,
            overview: match place {
                Place::Calendar => Some(Overview::Calendar),
                Place::Tasks => Some(Overview::Tasks),
                _ => None,
            },
            visits: Vec::new(),
            recents: ScrollHandle::new(),
            _clock: clock,
            month: month::first_of(Stamp::today().date),
            unfolded: false,
            limit: FIRST,
            scroll: ScrollHandle::new(),
            bounce: Bounce::default(),
            top: px(if MAC { 52. } else { 0. }),
        }
    }

    fn attempt<T>(
        &self,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> std::io::Result<T>,
    ) -> Option<T> {
        self.library
            .update(cx, |library, cx| library.attempt(what, cx, act))
    }

    /// Does something to a row, or adds one, so that it can be undone.
    fn change<T>(
        &self,
        database: &str,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> std::io::Result<T>,
    ) -> Option<T> {
        self.library
            .update(cx, |library, cx| library.change(database, what, cx, act))
    }

    /// Takes back the last step in the databases that are shown, or does it again.
    pub fn undo(&mut self, back: bool, cx: &mut Context<Self>) {
        let workspace = &self.library.read(cx).workspace;
        let overviews = match self.overview {
            Some(overview) => vec![overview],
            None => vec![Overview::Calendar, Overview::Tasks],
        };
        let chosen = overviews
            .into_iter()
            .flat_map(|overview| workspace.chosen(overview));
        let shown: Vec<String> = chosen.map(|node| node.row.id.clone()).collect();
        self.library.update(cx, |library, cx| {
            library.undo(Scope::Rows(&shown), back, cx)
        });
    }

    fn act(&mut self, act: &Act, cx: &mut Context<Self>) {
        match act {
            Act::Choose(id, on) => {
                let Some(overview) = self.overview else {
                    return;
                };
                self.attempt("remember the databases", cx, |workspace| {
                    workspace.choose(overview, id, *on)
                });
            }
            Act::ChooseList(id, on) => {
                self.attempt("remember the pages", cx, |workspace| {
                    workspace.choose_list(id, *on)
                });
            }
            Act::ChooseQuery(id, on) => {
                self.attempt("remember the queries", cx, |workspace| {
                    workspace.choose_query(id, *on)
                });
            }
            Act::Tick(page, todo, done) => {
                self.attempt("save the page", cx, |workspace| {
                    workspace.tick(page, todo, *done)
                });
                // It may be open beside this.
                self.library.update(cx, |_, cx| cx.emit(Reloaded));
            }
            Act::Color(id, color) => {
                self.attempt("remember the colour", cx, |workspace| {
                    workspace.set_color(id, *color)
                });
            }
            Act::ShowBy(id, property) => {
                self.attempt("remember the date", cx, |workspace| {
                    workspace.set_calendar_day(id, property)
                });
            }
            Act::New(database, day) => {
                let made = self.change(database, "make a page", cx, |workspace| {
                    let property = moved_by(workspace, database);
                    let id = workspace.add_page(Some(database), "")?;
                    if let (Some(property), Some(day)) = (property, day) {
                        let value = Value::Date(DateRange::on(Stamp::day(*day)));
                        workspace.set_value(&id, &property, value)?;
                    }
                    Ok(id)
                });
                if let Some(id) = made {
                    cx.emit(AgendaEvent::Open(id));
                }
            }
            Act::Open(id) => cx.emit(AgendaEvent::Open(id.clone())),
            Act::Done(id, done) => {
                let workspace = &self.library.read(cx).workspace;
                let set = workspace.database_of(id).and_then(|(database, data)| {
                    Some((database.to_owned(), data.done_value(*done)?))
                });
                if let Some((database, (property, value))) = set {
                    self.change(&database, "save the page", cx, |workspace| {
                        workspace.set_value(id, &property, value)
                    });
                }
            }
            Act::Timing(id, timing) => {
                let of = self.library.read(cx).workspace.database_of(id);
                if let Some(database) = of.map(|(database, _)| database.to_owned()) {
                    self.change(&database, "save the page", cx, |workspace| {
                        timing.set(workspace, id)
                    });
                }
            }
            Act::Trash(id) => {
                let of = self.library.read(cx).workspace.database_of(id);
                if let Some(database) = of.map(|(database, _)| database.to_owned()) {
                    self.change(&database, "move the page to the bin", cx, |workspace| {
                        workspace.move_to_trash(id)
                    });
                }
            }
        }
    }

    fn drop_on_day(&mut self, row: &str, day: NaiveDate, cx: &mut Context<Self>) {
        let workspace = &self.library.read(cx).workspace;
        let Some(((database, _), node)) = workspace.database_of(row).zip(workspace.node(row))
        else {
            return;
        };
        let Some(property) = moved_by(workspace, database) else {
            return;
        };
        let database = database.to_owned();
        let range = node.row.values.get(&property).and_then(Value::date);
        let range = range.map_or(DateRange::on(Stamp::day(day)), |range| range.moved_to(day));
        self.change(&database, "save the page", cx, |workspace| {
            workspace.set_value(row, &property, Value::Date(range))
        });
    }

    fn menu<E: IntoElement>(
        &self,
        id: impl Into<SharedString>,
        child: E,
        build: impl Fn(&App) -> Menu<Act> + 'static,
        cx: &Context<Self>,
    ) -> ContextMenu {
        let act = cx.listener(|agenda, act: &Act, _, cx| agenda.act(act, cx));
        menu_on(id.into(), child, build, act)
    }

    /// Makes a button add a row: at once if there is one database that it can go into, or by a menu
    /// of them.
    fn adds(
        &self,
        button: Stateful<Div>,
        id: String,
        day: Option<NaiveDate>,
        sources: &[Source],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let fits = |source: &&Source| {
            source.chosen
                && source.data.is_some()
                && (day.is_none() || editable(source.day))
        };
        let into: Vec<(String, String, Color)> = sources
            .iter()
            .filter(fits)
            .map(|source| {
                let node = source.node;
                (node.row.id.clone(), node.title().to_owned(), source.color)
            })
            .collect();
        if let [(only, ..)] = &into[..] {
            let act = Act::New(only.clone(), day);
            let button = button.on_click(cx.listener(move |agenda, _, _, cx| agenda.act(&act, cx)));
            return Some(button.into_any_element());
        }
        if into.is_empty() {
            return None;
        }
        let build = move |_: &App| {
            into.iter().fold(
                Menu::new().note("New Page In"),
                |menu, (id, title, color)| {
                    let entry = MenuEntry::item(title.clone()).dot(theme::dot(*color));
                    menu.entry(entry, Act::New(id.clone(), day))
                },
            )
        };
        Some(
            self.menu(id, button, build, cx)
                .opens_on_click()
                .into_any_element(),
        )
    }

    fn title(&self) -> &'static str {
        match self.overview {
            None => "Home",
            Some(Overview::Calendar) => "Calendar",
            Some(Overview::Tasks) => "Tasks",
        }
    }

    fn draw_head(&self, sources: &[Source], cx: &Context<Self>) -> AnyElement {
        let new = new_button("new-row", "New");
        let day = (self.overview == Some(Overview::Calendar)).then(|| Stamp::today().date);
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                big_title(self.title()).flex_1(),
            )
            .children(self.adds(new, "new-menu".into(), day, sources, cx))
            .into_any_element()
    }

    /// The databases that are shown, each with its colour, and a button to add others. A click leads to
    /// one, and a right click to other colours, to its other dates and to taking it out again.
    fn draw_legend(&self, sources: &[Source], cx: &Context<Self>) -> AnyElement {
        let workspace = &self.library.read(cx).workspace;
        let (root, title) = (workspace.root(), self.title());
        let chip = |id: SharedString| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(8.))
                .py(px(2.))
                .rounded_full()
                .cursor(CursorStyle::PointingHand)
                .text_size(px(12.))
        };
        let chips = sources.iter().filter(|source| source.chosen).map(|source| {
            let (id, page) = (source.id().to_owned(), source.node.row.id.clone());
            let (own, name) = (workspace.color(&id), format!("source-menu-{id}"));
            let remove = source.choose(false);
            // With a single date there is nothing to choose.
            let dates = source.data.filter(|_| self.overview == Some(Overview::Calendar));
            let dates: Vec<(String, String, bool)> = dates
                .into_iter()
                .flat_map(|data| data.properties.iter().map(move |property| (data, property)))
                .filter(|(_, property)| property.kind.is_date())
                .map(|(data, property)| {
                    let on = source.day.is_some_and(|day| day.id == property.id);
                    (property.id.clone(), data.label(property).to_owned(), on)
                })
                .collect();
            let menu = {
                let (id, page) = (id.clone(), page.clone());
                move |_: &App| {
                    let by = Menu::new().each(&dates, |menu, (property, label, on)| {
                        let entry = MenuEntry::item(label.clone()).checked(*on);
                        menu.entry(entry, Act::ShowBy(id.clone(), property.clone()))
                    });
                    Menu::new()
                        .item(
                            "Open",
                            "arrow.up.left.and.arrow.down.right",
                            Act::Open(page.clone()),
                        )
                        .submenu(
                            "Colour",
                            "paintpalette",
                            colors(own, |color| Act::Color(id.clone(), color)),
                        )
                        .when(dates.len() > 1, |menu| {
                            menu.submenu("Show By", "calendar", by)
                        })
                        .separator()
                        .item(
                            format!("Remove from {title}"),
                            "minus.circle",
                            remove.clone(),
                        )
                }
            };
            let chip = chip(format!("source-{id}").into())
                .bg(theme::wash(source.color))
                .hover(|style| style.bg(theme::ink(source.color).opacity(0.28)))
                .child(match source.query {
                    Some(_) => theme::symbol("text.magnifyingglass", px(12.), SystemColor::SecondaryLabel),
                    None => small_icon(source.node, root, px(13.)),
                })
                .child(source.name().to_owned())
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(AgendaEvent::Open(page.clone()));
                }));
            self.menu(name, chip, menu, cx)
        });
        let chips: Vec<_> = chips.collect();
        let add = (!sources.is_empty()).then(|| {
            let button = chip("add-source".into())
                .bg(theme::label().opacity(0.06))
                .hover(|style| style.bg(theme::label().opacity(0.1)))
                .child(theme::symbol("plus", px(10.), SystemColor::Label))
                .child("Add");
            self.menu("add-source-menu", button, self.add_menu(sources), cx)
                .opens_on_click()
        });
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(chips)
            .children(add)
            .into_any_element()
    }

    /// The databases that could be shown too, the pages and the queries.
    fn add_menu(&self, sources: &[Source]) -> impl Fn(&App) -> Menu<Act> + 'static {
        let others = |fits: fn(&Source) -> bool| -> Vec<(String, Color, Act)> {
            let others = sources.iter().filter(|source| !source.chosen && fits(source));
            let others = others.map(|source| (source.name().to_owned(), source.color, source.choose(true)));
            others.collect()
        };
        let databases = others(|source| source.data.is_some());
        let below = [
            ("Pages with a To-do List", others(|source| source.data.is_none() && source.query.is_none())),
            ("Queries for Tasks", others(|source| source.query.is_some())),
        ];
        let none = match self.overview {
            Some(Overview::Calendar) => "No Other Databases with a Date",
            _ => "No Other Databases, Pages or Queries with Tasks",
        };
        move |_| {
            let rows = |others: &[(String, Color, Act)]| {
                Menu::new().each(others, |menu, (title, color, act)| {
                    let entry = MenuEntry::item(title.clone()).dot(theme::dot(*color));
                    menu.entry(entry, act.clone())
                })
            };
            let mut bare = databases.is_empty();
            let mut menu = Menu::new().then(rows(&databases));
            for (name, others) in below.iter().filter(|(_, others)| !others.is_empty()) {
                menu = menu.when(!bare, Menu::separator).note(*name).then(rows(others));
                bare = false;
            }
            menu.when(bare, |menu| menu.note(none))
        }
    }

    fn row_menu(
        library: &Entity<Library>,
        id: &str,
        done: Option<bool>,
    ) -> impl Fn(&App) -> Menu<Act> + 'static {
        let (id, library) = (id.to_owned(), library.clone());
        move |cx| {
            let menu = Menu::new().item(
                "Open",
                "arrow.up.left.and.arrow.down.right",
                Act::Open(id.clone()),
            );
            let menu = match done {
                Some(true) => menu.item("Mark as To Do", "circle", Act::Done(id.clone(), false)),
                Some(false) => menu.item(
                    "Mark as Done",
                    "checkmark.circle",
                    Act::Done(id.clone(), true),
                ),
                None => menu,
            };
            let workspace = &library.read(cx).workspace;
            timing::submenus(menu, workspace, &id, |timing| {
                Act::Timing(id.clone(), timing)
            })
            .separator()
            .item("Move to Bin", "trash", Act::Trash(id.clone()))
        }
    }

    fn draw_overview(&self, overview: Overview, cx: &Context<Self>) -> AnyElement {
        let sources = sources(&self.library.read(cx).workspace, overview);
        let chosen = sources.iter().any(|source| source.chosen);
        let body = match overview {
            Overview::Calendar if sources.is_empty() => {
                hint("Databases with a date property can be seen here, all on one calendar.")
            }
            Overview::Tasks if sources.is_empty() => hint(
                "Databases with a status or a checkbox, pages with a to-do list and queries for tasks can be seen here.",
            ),
            _ if !chosen => hint("Add what to see here with the button above."),
            Overview::Calendar => self.draw_calendar(&sources, cx),
            Overview::Tasks => self.draw_tasks(&sources, cx),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.draw_head(&sources, cx))
            .child(self.draw_legend(&sources, cx))
            .child(body)
            .into_any_element()
    }

    fn draw_calendar(&self, sources: &[Source], cx: &Context<Self>) -> AnyElement {
        let workspace = &self.library.read(cx).workspace;
        let today = Stamp::today().date;
        let chosen = sources.iter().filter(|source| source.chosen);
        let dated: Vec<(Item, DateRange)> = chosen
            .flat_map(|source| items(workspace, *source, today))
            .filter_map(|item| item.date.map(|date| (item, date)))
            .collect();
        let grid = month::grid(self.month, |day| {
            let mut here: Vec<_> = dated
                .iter()
                .filter(|(_, range)| range.covers(day))
                .collect();
            here.sort_by_key(|(_, range)| *range);
            let cards = here.into_iter().map(|(item, range)| {
                let id = item.row.id.clone();
                let card = month::entry(day, item.row, *range, theme::ink(item.source.color));
                let menu = Self::row_menu(&self.library, &id, None);
                let card = card.on_click(cx.listener(move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.emit(AgendaEvent::Open(id.clone()));
                }));
                self.menu(format!("entry-menu-{day}-{}", item.row.id), card, menu, cx)
            });
            let cards: Vec<_> = cards.collect();
            let plus = self.adds(
                month::plus(day),
                format!("add-{day}"),
                Some(day),
                sources,
                cx,
            );
            let into = sources
                .iter()
                .find(|source| source.chosen && editable(source.day))
                .map(|source| Act::New(source.node.row.id.clone(), Some(day)));
            month::day(day, self.month, plus)
                .children(cards)
                .on_click(cx.listener(move |agenda, event, _, cx| {
                    if let Some(act) = into.as_ref().filter(|_| month::adds(event)) {
                        agenda.act(act, cx);
                    }
                }))
                .on_drop(cx.listener(move |agenda, dragged: &DraggedRow, _, cx| {
                    agenda.drop_on_day(&dragged.id, day, cx);
                }))
        });
        let step = cx.listener(|agenda, step: &month::Step, _, cx| {
            agenda.month = step.from(agenda.month);
            cx.notify();
        });
        div()
            .child(month::bar(self.month.format("%B %Y").to_string(), step))
            .child(grid)
            .into_any_element()
    }

    fn draw_tasks(&self, sources: &[Source], cx: &Context<Self>) -> AnyElement {
        let workspace = &self.library.read(cx).workspace;
        let today = Stamp::today().date;
        let all = tasks(workspace, sources, today).into_iter();
        let all: Vec<(Due, Task)> = all.map(|task| (task.due(today), task)).collect();
        if all.is_empty() {
            return hint("Nothing here yet.");
        }
        let parts = Due::ALL.into_iter().filter_map(|due| {
            let mut here: Vec<&Task> = all
                .iter()
                .filter(|(when, _)| *when == due)
                .map(|(_, task)| task)
                .collect();
            if here.is_empty() {
                return None;
            }
            here.sort_by_cached_key(|task| task.order());
            // What is done is of less interest the longer ago it was.
            if due == Due::Done {
                here.reverse();
            }
            let folds = due == Due::Done;
            let open = !folds || self.unfolded;
            let more = here.len().saturating_sub(self.limit);
            let head = div()
                .id(due.label())
                .flex()
                .items_center()
                .gap(px(6.))
                .pt_4()
                .pb_1()
                .border_b_1()
                .border_color(theme::separator())
                .font_weight(FontWeight::SEMIBOLD)
                .when(due == Due::Overdue, |head| head.text_color(theme::alarm()))
                .when(folds, |head| {
                    let arrow = if open {
                        "chevron.down"
                    } else {
                        "chevron.right"
                    };
                    head.cursor(CursorStyle::PointingHand)
                        .child(theme::symbol(arrow, px(9.), SystemColor::SecondaryLabel))
                        .on_click(cx.listener(|agenda, _, _, cx| {
                            agenda.unfolded = !agenda.unfolded;
                            cx.notify();
                        }))
                })
                .child(due.label())
                .child(
                    div()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(theme::tertiary())
                        .child(here.len().to_string()),
                );
            let shown = here.iter().take(if open { self.limit } else { 0 });
            let rows: Vec<_> = shown
                .map(|task| self.draw_task(task, due, today, cx))
                .collect();
            let more = (open && more > 0).then(|| {
                div()
                    .id(SharedString::from(format!("more-{}", due.label())))
                    .py(px(6.))
                    .cursor(CursorStyle::PointingHand)
                    .text_color(theme::accent())
                    .child(format!("Show {more} More"))
                    .on_click(cx.listener(|agenda, _, _, cx| {
                        agenda.limit += 5 * FIRST;
                        cx.notify();
                    }))
            });
            Some(div().child(head).children(rows).children(more))
        });
        div().children(parts.collect::<Vec<_>>()).into_any_element()
    }

    fn draw_task(&self, task: &Task, due: Due, today: NaiveDate, cx: &Context<Self>) -> AnyElement {
        let done = due == Due::Done;
        let (source, id, open, tick, text) = match task {
            Task::Row(Item { source, row, .. }) => {
                let tick = Act::Done(row.id.clone(), !done);
                (
                    source,
                    row.id.clone(),
                    row.id.clone(),
                    tick,
                    title_of(row).to_owned(),
                )
            }
            Task::Line(Line { source, page, todo, .. }) => {
                let page = page.row.id.clone();
                let tick = Act::Tick(page.clone(), todo.clone(), !done);
                (
                    source,
                    format!("{page}-{}", todo.index),
                    page,
                    tick,
                    todo.shown.clone(),
                )
            }
        };
        let item = match task {
            Task::Row(item) => Some(item),
            Task::Line(_) => None,
        };
        // Where it is, as a query finds them all over.
        let from = match task {
            Task::Row(_) => source.node.title(),
            Task::Line(line) => line.page.title(),
        };
        let date = item.and_then(|item| item.date);
        // The stage it is at, which the circle does not say.
        let stage = item.filter(|_| !done).and_then(|item| {
            let property = source.data?.done_property()?;
            let Some(Value::Choice(name)) = item.row.values.get(&property.id) else {
                return None;
            };
            let options = property.kind.options()?;
            let option = options.iter().find(|option| option.name == *name)?;
            Some(tag(name, option.color))
        });
        let menu = {
            let (open, tick) = (open.clone(), tick.clone());
            let row = item.map(|_| Self::row_menu(&self.library, &open, Some(done)));
            move |cx: &App| match &row {
                Some(row) => row(cx),
                None => Menu::new()
                    .item(
                        "Open Page",
                        "arrow.up.left.and.arrow.down.right",
                        Act::Open(open.clone()),
                    )
                    .when(done, |menu| {
                        menu.item("Mark as To Do", "circle", tick.clone())
                    })
                    .when(!done, |menu| {
                        menu.item("Mark as Done", "checkmark.circle", tick.clone())
                    }),
            }
        };
        let line = div()
            .id(SharedString::from(format!("task-{id}")))
            .flex()
            .items_center()
            .gap_2()
            .px(px(6.))
            .mx(px(-6.))
            .min_h(px(34.))
            .rounded(theme::corner())
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(theme::hover()))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(AgendaEvent::Open(open.clone()))))
            .child(
                div()
                    .id(SharedString::from(format!("tick-{id}")))
                    .flex_none()
                    .p(px(3.))
                    .child(theme::task_tick(done, source.color))
                    .on_click(cx.listener(move |agenda, _, _, cx| {
                        cx.stop_propagation();
                        agenda.act(&tick, cx);
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(done, |title| {
                        title.text_color(theme::tertiary()).line_through()
                    })
                    .when(
                        item.is_some_and(|item| item.row.title.is_empty()),
                        |title| title.text_color(theme::tertiary()),
                    )
                    .child(text),
            )
            .children(stage)
            .children(
                item.filter(|_| !done && date.is_some())
                    .and_then(|item| timing::signs(item.row)),
            )
            .children(date.map(|date| {
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(match due {
                        Due::Overdue => theme::alarm(),
                        _ => theme::secondary(),
                    })
                    .child(date.label(today))
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(5.))
                    .max_w(px(150.))
                    .text_size(px(12.))
                    .text_color(theme::secondary())
                    .child(
                        div()
                            .flex_none()
                            .size(px(8.))
                            .rounded_full()
                            .bg(theme::ink(source.color)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(from.to_owned()),
                    ),
            );
        self.menu(format!("task-menu-{id}"), line, menu, cx)
            .into_any_element()
    }
}

fn big_title(text: &'static str) -> Div {
    div()
        .text_size(px(34.))
        .line_height(px(42.))
        .font_weight(FontWeight::BOLD)
        .child(text)
}

fn hint(text: &'static str) -> AnyElement {
    div()
        .py_4()
        .text_color(theme::secondary())
        .child(text)
        .into_any_element()
}

impl Render for Agenda {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stretch = self
            .bounce
            .stretch(self.scroll.bounds().size.height, window);
        let calendar = self.overview == Some(Overview::Calendar);
        let content = {
            let cx = &*cx;
            let column = match self.overview {
                Some(overview) => self.draw_overview(overview, cx),
                None => self.draw_home(cx),
            };
            div()
                .relative()
                .top(stretch)
                .w_full()
                .when(!calendar, |column| column.max_w(px(860.)))
                .mx_auto()
                .px(px(if calendar { 32. } else { 72. }))
                .pt_4()
                .pb_12()
                .text_size(px(13.))
                .line_height(px(20.))
                .text_color(theme::label())
                .child(column)
        };
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("agenda-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .pt(self.top)
                    .map(|agenda| {
                        on_wheel(
                            agenda,
                            cx.listener(|view, event, _, cx| {
                                if view.bounce.wheel(event, &view.scroll) {
                                    cx.notify();
                                }
                            }),
                        )
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(content),
            )
            .child(scroll_bar_below("agenda-bar", &self.scroll, self.top))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_are_due_by_their_last_day() {
        let day = |text: &str| DateRange::parse(text).unwrap();
        let today = day("2026-12-25").start.date;
        let due = |text: &str| Due::of(Some(day(text)), false, today);
        assert_eq!(due("2026-12-24"), Due::Overdue);
        assert_eq!(due("2026-12-25"), Due::Today);
        assert_eq!(due("2027-01-01"), Due::Soon);
        assert_eq!(due("2027-01-02"), Due::Later);
        let over = DateRange {
            end: Some(day("2026-12-26").start),
            ..day("2026-12-20")
        };
        assert_eq!(Due::of(Some(over), false, today), Due::Today);
        assert_eq!(Due::of(None, false, today), Due::Never);
        assert_eq!(Due::of(Some(day("2026-12-24")), true, today), Due::Done);
        // What has no date stands above what is for today.
        let place = |due: Due| Due::ALL.iter().position(|other| *other == due);
        assert!(place(Due::Overdue) < place(Due::Never) && place(Due::Never) < place(Due::Today));
    }
}
