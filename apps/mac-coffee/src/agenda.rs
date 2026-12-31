//! What the databases and the pages with something to do have for the calendar, for the tasks and for Home.
//!
//! This follows `apps/shared/agenda.rs`, which draws as well and so cannot be used here.

use std::collections::HashSet;

use chrono::{Days, NaiveDate};
use quire_core::Color;
use quire_core::database::{Database, Property, PropertyKind, Row, View, value_of};
use quire_core::date::{DateRange, Stamp};
use quire_core::home;
use quire_core::icon::Symbol;
use quire_core::store::{Node, Overview, PageQuery, Todo, Workspace};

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

pub fn title_of(row: &Row) -> &str {
    if row.title.is_empty() { "Untitled" } else { &row.title }
}

/// A database, a page with a to-do list or a query about tasks, and the colour that tells what is in it
/// from the rest.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    /// For a query, the page that it is on.
    pub node: &'a Node,
    pub query: Option<&'a PageQuery>,
    /// `None` for a page.
    pub data: Option<&'a Database>,
    /// What says when its rows are.
    pub day: Option<&'a Property>,
    pub color: Color,
    pub chosen: bool,
}

impl<'a> Source<'a> {
    pub fn id(&self) -> &'a str {
        self.query.map_or(&self.node.row.id, |query| &query.id)
    }

    pub fn name(&self) -> &'a str {
        self.query.map_or_else(|| self.node.title(), |query| &query.name)
    }
}

/// When something is to be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    Overdue,
    Never,
    Today,
    Soon,
    Later,
    Done,
}

impl Due {
    pub const ALL: [Self; 6] = [
        Self::Overdue,
        Self::Never,
        Self::Today,
        Self::Soon,
        Self::Later,
        Self::Done,
    ];

    pub fn of(date: Option<DateRange>, done: bool, today: NaiveDate) -> Self {
        match date {
            _ if done => Self::Done,
            None => Self::Never,
            Some(date) if date.last_day() < today => Self::Overdue,
            Some(date) if date.start.date <= today => Self::Today,
            Some(date) if date.start.date <= today + Days::new(7) => Self::Soon,
            Some(_) => Self::Later,
        }
    }

    pub fn label(self) -> &'static str {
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

pub struct Item<'a> {
    pub source: Source<'a>,
    pub row: &'a Row,
    pub date: Option<DateRange>,
}

impl Item<'_> {
    pub fn is_done(&self) -> bool {
        self.source.data.is_some_and(|data| data.is_done(self.row))
    }
}

/// One line of the list.
pub enum Task<'a> {
    Row(Item<'a>),
    /// On a page, without a date.
    Line(Line<'a>),
}

/// A line of a page, and which of those of its source it is.
pub struct Line<'a> {
    pub source: Source<'a>,
    pub page: &'a Node,
    pub todo: Todo,
    pub index: usize,
}

impl Task<'_> {
    pub fn due(&self, today: NaiveDate) -> Due {
        match self {
            Self::Row(item) => Due::of(item.date, item.is_done(), today),
            Self::Line(line) => Due::of(None, line.todo.done, today),
        }
    }

    /// Rows by their date and title, and then the lines of each page or query in the order they have there.
    pub fn order(&self) -> (bool, Option<DateRange>, String, usize) {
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
pub fn day_of<'a>(workspace: &'a Workspace, overview: Overview, node: &'a Node) -> Option<&'a Property> {
    match overview {
        Overview::Calendar => workspace.calendar_day(&node.row.id),
        Overview::Tasks => node.database.as_ref()?.day_property(),
    }
}

/// All databases that fit, by title, and then the pages with something to do and the queries about that.
pub fn sources(workspace: &Workspace, overview: Overview) -> Vec<Source<'_>> {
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
pub fn items<'a>(workspace: &'a Workspace, source: Source<'a>, today: NaiveDate) -> Vec<Item<'a>> {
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
pub fn tasks<'a>(workspace: &'a Workspace, sources: &[Source<'a>], today: NaiveDate) -> Vec<Task<'a>> {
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
pub fn editable(day: Option<&Property>) -> bool {
    day.is_some_and(|day| day.kind == PropertyKind::Date)
}

/// The property that a row on the calendar is moved to another day with.
pub fn moved_by(workspace: &Workspace, database: &str) -> Option<String> {
    let day = workspace.calendar_day(database);
    day.filter(|_| editable(day)).map(|day| day.id.clone())
}

/// What comes up in the databases that the calendar shows, from now on, and the day each is listed under.
pub fn coming<'a>(
    workspace: &'a Workspace,
    sources: &[Source<'a>],
    now: Stamp,
) -> Vec<(NaiveDate, DateRange, Item<'a>)> {
    let chosen = sources.iter().filter(|source| source.chosen);
    let mut coming: Vec<_> = chosen
        .flat_map(|source| items(workspace, *source, now.date))
        .filter(|item| !item.is_done())
        .filter_map(|item| {
            let date = item.date.filter(|date| !home::is_over(*date, now))?;
            Some((home::day_of(date, now.date), date, item))
        })
        .collect();
    coming.sort_by_cached_key(|(day, date, item)| {
        (*day, *date, title_of(item.row).to_lowercase())
    });
    coming
}
