//! A database on screen: its views, and the editing of properties, options and values. It also
//! shows the properties of a single row, at the top of that row's page.

use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;

use chrono::{Datelike, Days, Months, NaiveDate, NaiveTime};
use gpui::{
    AnyElement, App, Bounds, Context, CursorStyle, Div, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, MouseButton, MouseMoveEvent, ObjectFit, Pixels, Render, ScrollHandle, SharedString,
    Stateful, Window, canvas, div, img, prelude::*, px,
};
use native_gpui::{ControlSize, MenuEntry, NativeButton, native_button};
use native_gpui::tokens::SystemColor;
use quire_core::Color;
use quire_core::database::{
    Calculation, Choice, Database, Filter, Group, Layout, NumberFormat, Property, PropertyKind,
    Row, Sort, Test, Value, View, plain_number, value_of,
};
use quire_core::date::{DateRange, Repeat, Stamp, month_grid};
use quire_core::history::Scope;
use quire_core::store::{Node, UNTITLED, Workspace};
use quire_core::{BlockKind, formula};

use crate::drop_down;
use crate::editor::{matches, panel};
use crate::field::{Field, FieldEvent};
use crate::keys::{Redo, Undo};
use crate::library::Library;
use crate::line::Look;
use crate::menu::{Menu, colors, menu_on};
use crate::month;
use crate::page::{below, icon};
use crate::pinned::Column;
use crate::theme;
use crate::timing::{self, Timing};

const TEXT: Pixels = px(13.);
/// Rows drawn before one asks for more.
const FIRST: usize = 100;
const DAY: f32 = 34.;
const TIMELINE_DAYS: i64 = 84;

pub enum RecordsEvent {
    Open(String),
    /// Another view was picked, by id.
    Viewed(String),
}

/// What a popover or a field in a cell belongs to.
#[derive(Clone, Debug, PartialEq)]
enum Spot {
    /// A row, a property, and which of a row's appearances in the groups of a view.
    Cell(String, String, usize),
    Property(String),
    Rule(usize),
    View(String),
}

#[derive(Clone, Debug, PartialEq)]
enum Task {
    /// Typed right in the cell.
    Text,
    Options,
    /// The month shown.
    Date(NaiveDate),
    Links,
    Files,
    RenameProperty,
    Formula,
    RenameChoice(String),
    NewChoice,
    RenameView,
    Operand,
}

struct Editing {
    spot: Spot,
    task: Task,
    field: Entity<Field>,
    index: usize,
    _events: gpui::Subscription,
}

#[derive(Clone)]
enum Act {
    New,
    FromTemplate(String),
    NewTemplate,
    /// Has a row be there to make others from, or be one itself again.
    Template(String),
    DropTemplate(String),
    Timing(String, Timing),
    Rename(String),
    EditFormula(String),
    Kind(String, PropertyKind),
    Format(String, NumberFormat),
    NewChoice(String),
    RenameChoice(String, String),
    ColorChoice(String, String, Option<Color>),
    RaiseChoice(String, String),
    DropChoice(String, String),
    Sort(String, bool),
    FlipSort(usize),
    DropSort(usize),
    Filter(String),
    Test(usize, Test),
    Operand(usize, String),
    EditOperand(usize),
    DropRule(usize),
    /// Lets go of one of the rules that hold for all views.
    DropBaseRule(usize),
    /// Whether any rule is enough.
    Join(bool),
    Group(Option<String>),
    DateBy(String),
    Show(String, bool),
    Shift(String, isize),
    Remove(String),
    Calculate(String, Option<Calculation>),
    Add(PropertyKind),
    Layout(Layout),
    AddView(Layout),
    /// Shows the view in Apple Calendar, or no longer.
    Calendar,
    RenameView(String),
    CopyView(String),
    DefaultView(String),
    DropView(String),
    Open(String),
    CopyRow(String),
    InsertBelow(String),
    LinkRow(String),
    TrashRow(String),
}

/// A row on its way to another group, day or place.
#[derive(Clone)]
pub struct DraggedRow {
    pub id: String,
    /// The group it came from, which it leaves if it is one of several.
    from: Option<Value>,
    title: SharedString,
}

impl DraggedRow {
    pub fn new(row: &Row, from: Option<Value>) -> Self {
        Self { id: row.id.clone(), from, title: title_of(row).to_owned().into() }
    }
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .max_w(px(260.))
            .rounded_md()
            .bg(theme::paper().opacity(0.94))
            .border_1()
            .border_color(theme::separator())
            .shadow_md()
            .text_size(TEXT)
            .text_color(theme::label())
            .truncate()
            .child(self.title.clone())
    }
}

pub struct Records {
    library: Entity<Library>,
    database: String,
    view: Option<String>,
    /// Set to show the properties of just this row.
    only: Option<String>,
    editing: Option<Editing>,
    focus: FocusHandle,
    limit: usize,
    /// The first day of the month a calendar shows, or where a timeline starts.
    month: NaiveDate,
    /// A column being resized: its property, where the pointer was, and its width then.
    resize: Option<(String, Pixels, f32)>,
    /// A width not written yet.
    width: Option<(String, f32)>,
    folded: HashSet<String>,
    across: ScrollHandle,
}

impl EventEmitter<RecordsEvent> for Records {}

impl Focusable for Records {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A choice as a small coloured label.
pub fn tag(name: &str, color: Option<Color>) -> Div {
    div()
        .flex_none()
        .max_w_full()
        .px(px(6.))
        .rounded(px(5.))
        .line_height(px(19.))
        .text_size(px(12.))
        .bg(color.map_or(theme::label().opacity(0.09), theme::wash))
        .truncate()
        .child(name.to_owned())
}

/// Reads what was typed into a cell. `None` if it means nothing there.
fn typed(kind: &PropertyKind, text: &str) -> Option<Value> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Value::Empty);
    }
    match kind {
        PropertyKind::Number { format } => {
            let digits: String = text
                .chars()
                .filter(|c| !matches!(c, ',' | ' ' | '€' | '$' | '£' | '%'))
                .collect();
            let number: f64 = digits.parse().ok().filter(|number: &f64| number.is_finite())?;
            Some(Value::Number(if *format == NumberFormat::Percent {
                number / 100.
            } else {
                number
            }))
        }
        PropertyKind::Date => date(text).map(Value::Date),
        _ => Some(Value::Text(text.to_owned())),
    }
}

fn date(text: &str) -> Option<DateRange> {
    let today = Stamp::today().date;
    let stamp = |text: &str| {
        Stamp::parse_relative(&text.trim().to_lowercase(), today)
            .or_else(|| Stamp::parse_typed(text))
    };
    if let Some(day) = stamp(text) {
        return Some(DateRange::on(day));
    }
    // A slash may also be within a day, so each is tried as what is between two.
    let (start, end) = ["→", " to ", "/"].into_iter().find_map(|between| {
        text.match_indices(between)
            .find_map(|(at, _)| Some((stamp(&text[..at])?, stamp(&text[at + between.len()..])?)))
    })?;
    (end >= start).then_some(DateRange {
        start,
        end: Some(end),
    })
}

fn as_typed(kind: &PropertyKind, value: &Value) -> String {
    match (kind, value) {
        (
            PropertyKind::Number {
                format: NumberFormat::Percent,
            },
            Value::Number(number),
        ) => plain_number(number * 100.),
        (_, Value::Date(range)) => match range.end {
            Some(end) => format!("{} → {}", stamp_as_typed(range.start), stamp_as_typed(end)),
            None => stamp_as_typed(range.start),
        },
        (_, value) => value.plain(),
    }
}

/// The way people write a day here, and not the way files have it.
fn stamp_as_typed(stamp: Stamp) -> String {
    let day = stamp.date.format("%d/%m/%Y");
    match stamp.time {
        Some(time) => format!("{day} {}", time.format("%H:%M")),
        None => day.to_string(),
    }
}

/// Gives both ends of a range a time, or takes it away from them if the first has one.
fn time_toggled(range: DateRange) -> DateRange {
    let time = match range.start.time {
        Some(_) => None,
        None => NaiveTime::from_hms_opt(9, 0, 0),
    };
    DateRange {
        start: Stamp {
            time,
            ..range.start
        },
        end: range.end.map(|end| Stamp { time, ..end }),
    }
}

pub fn title_of(row: &Row) -> &str {
    if row.title.is_empty() {
        UNTITLED
    } else {
        &row.title
    }
}

/// The rules of a filter that has no groups within it, as the bar shows them.
fn rules(filter: &Filter) -> &[Filter] {
    match filter {
        Filter::All(rules) | Filter::Any(rules) => rules,
        Filter::Rule { .. } | Filter::Expression(_) => std::slice::from_ref(filter),
    }
}

fn rules_mut(filter: &mut Filter) -> &mut Vec<Filter> {
    if let Filter::Rule { .. } | Filter::Expression(_) = filter {
        let rule = std::mem::take(filter);
        *filter = Filter::All(vec![rule]);
    }
    match filter {
        Filter::All(rules) | Filter::Any(rules) => rules,
        Filter::Rule { .. } | Filter::Expression(_) => unreachable!("it was just put in a list"),
    }
}

impl Records {
    pub fn new(
        library: Entity<Library>,
        database: &str,
        view: Option<String>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        Self {
            library,
            database: database.to_owned(),
            view,
            only: None,
            editing: None,
            focus: cx.focus_handle(),
            limit: FIRST,
            month: month::first_of(Stamp::today().date),
            resize: None,
            width: None,
            folded: HashSet::new(),
            across: ScrollHandle::new(),
        }
    }

    pub fn for_row(
        library: Entity<Library>,
        database: &str,
        row: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut records = Self::new(library, database, None, window, cx);
        records.only = Some(row.to_owned());
        records
    }

    fn workspace<'a>(&self, cx: &'a App) -> &'a Workspace {
        &self.library.read(cx).workspace
    }

    fn data<'a>(&self, cx: &'a App) -> Option<&'a Database> {
        self.workspace(cx).node(&self.database)?.database.as_ref()
    }

    fn property<'a>(&self, id: &str, cx: &'a App) -> Option<&'a Property> {
        self.data(cx)?.property(id)
    }

    fn current<'a>(&self, cx: &'a App) -> Option<&'a View> {
        self.data(cx)?.view_or_default(self.view.as_deref())
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Database)) {
        let id = self.database.clone();
        self.library.update(cx, |library, cx| {
            library.change(&id, "change the database", cx, |workspace| {
                workspace.update_database(&id, change)
            });
        });
    }

    fn change_view(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut View)) {
        let Some(id) = self.current(cx).map(|view| view.id.clone()) else {
            return;
        };
        self.change(cx, |database| {
            if let Some(view) = database.views.iter_mut().find(|view| view.id == id) {
                change(view);
            }
        });
    }

    fn set(&mut self, row: &str, property: &str, value: Value, cx: &mut Context<Self>) {
        let database = self.database.clone();
        self.library.update(cx, |library, cx| {
            library.change(&database, "save the value", cx, |workspace| {
                workspace.set_value(row, property, value)
            });
        });
    }

    fn value(&self, row: &str, property: &str, cx: &App) -> Value {
        let workspace = self.workspace(cx);
        let value = || {
            let data = self.data(cx)?;
            let row = &workspace.node(row)?.row;
            Some(value_of(workspace, data, row, data.property(property)?))
        };
        value().unwrap_or_default()
    }

    // ------------------------------------------------------------ editing

    fn start(
        &mut self,
        spot: Spot,
        task: Task,
        text: &str,
        hint: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let field = cx.new(|cx| {
            Field::new(text, Look::new(TEXT), window, cx)
                .single()
                .placeholder(hint)
        });
        field.update(cx, |field, cx| field.select_all(cx));
        let events = cx.subscribe_in(&field, window, Self::field_event);
        window.focus(&field.focus_handle(cx), cx);
        self.editing = Some(Editing {
            spot,
            task,
            field,
            index: 0,
            _events: events,
        });
        cx.notify();
    }

    fn edit_cell(
        &mut self,
        row: &str,
        property: &str,
        place: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = self.property(property, cx).map(|property| property.kind.clone()) else {
            return;
        };
        let value = self.value(row, property, cx);
        let spot = Spot::Cell(row.to_owned(), property.to_owned(), place);
        match kind {
            PropertyKind::Title => {
                let node = self.workspace(cx).node(row);
                let title = node.map(|node| node.row.title.clone()).unwrap_or_default();
                self.start(spot, Task::Text, &title, UNTITLED, window, cx);
            }
            PropertyKind::Text
            | PropertyKind::Number { .. }
            | PropertyKind::Url
            | PropertyKind::Email
            | PropertyKind::Phone => {
                let text = as_typed(&kind, &value);
                self.start(spot, Task::Text, &text, "Empty", window, cx);
            }
            PropertyKind::Checkbox => {
                self.commit(cx);
                let on = value == Value::Checked(true);
                self.set(row, property, Value::Checked(!on), cx);
            }
            PropertyKind::Select { .. }
            | PropertyKind::MultiSelect { .. }
            | PropertyKind::Status { .. } => {
                self.start(spot, Task::Options, "", "Find or make an option", window, cx);
            }
            PropertyKind::Date => {
                let shown = value.date().map_or(Stamp::today(), |date| date.start).date;
                let text = as_typed(&kind, &value);
                let task = Task::Date(month::first_of(shown));
                self.start(spot, task, &text, "31/01/2026, or “tomorrow”", window, cx);
            }
            PropertyKind::Relation { .. } => {
                self.start(spot, Task::Links, "", "Find or make a page", window, cx);
            }
            PropertyKind::Files => {
                self.start(spot, Task::Files, "", "Paste a link", window, cx);
            }
            PropertyKind::Rollup { .. }
            | PropertyKind::Formula { .. }
            | PropertyKind::Created
            | PropertyKind::Edited => {}
        }
    }

    /// Keeps what has been typed, and closes the field.
    pub fn commit(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = self.editing.take() else {
            return;
        };
        cx.notify();
        self.keep(editing, cx);
        // What ends the typing, such as a click on “New”, is a step of its own.
        self.library.update(cx, |library, _| library.settle());
    }

    fn keep(&mut self, editing: Editing, cx: &mut Context<Self>) {
        let text = editing.field.read(cx).text().to_owned();
        let trimmed = text.trim().to_owned();
        match (editing.spot, editing.task) {
            (Spot::Cell(row, property, _), Task::Text | Task::Date(_)) => {
                let Some(kind) = self.property(&property, cx).map(|property| property.kind.clone())
                else {
                    return;
                };
                if kind == PropertyKind::Title {
                    let database = self.database.clone();
                    self.library.update(cx, |library, cx| {
                        library.change(&database, "rename the page", cx, |workspace| {
                            workspace.rename(&row, &trimmed)
                        });
                        // The page around it may well link to it.
                        cx.emit(crate::library::Reloaded);
                    });
                } else if let Some(value) = typed(&kind, &text)
                    && value != self.value(&row, &property, cx)
                {
                    self.set(&row, &property, value, cx);
                }
            }
            (Spot::Property(id), Task::RenameProperty) if !trimmed.is_empty() => {
                let same = self
                    .property(&id, cx)
                    .is_none_or(|property| property.name == trimmed);
                if !same {
                    self.change(cx, |database| {
                        let name = database.free_name(&trimmed);
                        if let Some(property) = database.property_mut(&id) {
                            property.name = name;
                        }
                    });
                }
            }
            (Spot::Property(id), Task::Formula) => self.change(cx, |database| {
                if let Some(property) = database.property_mut(&id) {
                    property.kind = PropertyKind::Formula { expression: text };
                }
            }),
            (Spot::Property(id), Task::RenameChoice(from)) if !trimmed.is_empty() => {
                let database = self.database.clone();
                let options = self.property(&id, cx).and_then(|p| p.kind.options());
                let taken = options
                    .into_iter()
                    .flatten()
                    .any(|option| option.name == trimmed);
                if !taken {
                    self.library.update(cx, |library, cx| {
                        library.change(&database, "rename the option", cx, |workspace| {
                            workspace.rename_choice(&database, &id, &from, &trimmed)
                        });
                    });
                }
            }
            (Spot::Property(id), Task::NewChoice) if !trimmed.is_empty() => {
                self.add_choice(&id, &trimmed, cx);
            }
            (Spot::View(id), Task::RenameView) if !trimmed.is_empty() => {
                self.change(cx, |database| {
                    if let Some(view) = database.views.iter_mut().find(|view| view.id == id) {
                        view.name = trimmed;
                    }
                });
            }
            (Spot::Rule(index), Task::Operand) => self.set_operand(index, trimmed, cx),
            _ => {}
        }
    }

    fn set_operand(&mut self, index: usize, mut text: String, cx: &mut Context<Self>) {
        let property = self.current(cx).and_then(|view| match rules(&view.filter).get(index) {
            Some(Filter::Rule { property, .. }) => self.property(property, cx),
            _ => None,
        });
        let dated = property.is_some_and(|property| {
            matches!(
                property.kind,
                PropertyKind::Date | PropertyKind::Created | PropertyKind::Edited
            )
        });
        // However a day was typed, it is kept the way files have it.
        if dated && let Some(day) = Stamp::parse_typed(&text) {
            text = day.to_string();
        }
        self.change_view(cx, |view| {
            if let Some(Filter::Rule { operand, .. }) = rules_mut(&mut view.filter).get_mut(index) {
                *operand = text;
            }
        });
    }

    fn add_choice(&mut self, property: &str, name: &str, cx: &mut Context<Self>) {
        self.change(cx, |database| {
            let options = database
                .property_mut(property)
                .and_then(|property| property.kind.options_mut());
            if let Some(options) = options
                && !options.iter().any(|option| option.name == name)
            {
                let color = Color::ALL[options.len() % Color::ALL.len()];
                options.push(Choice::new(name, Some(color)));
            }
        });
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn field_event(
        &mut self,
        field: &Entity<Field>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editing) = self.editing.as_mut().filter(|editing| editing.field == *field) else {
            return;
        };
        let (spot, task, index) = (editing.spot.clone(), editing.task.clone(), editing.index);
        let picks = matches!(task, Task::Options | Task::Links);
        match event {
            FieldEvent::Changed => {
                editing.index = 0;
                if matches!(task, Task::Date(_))
                    && let Some(range) = date(field.read(cx).text())
                {
                    editing.task = Task::Date(month::first_of(range.start.date));
                }
                cx.notify();
            }
            FieldEvent::Left(down) if picks => {
                let count = self.picks(cx).len().max(1);
                if let Some(editing) = &mut self.editing {
                    editing.index = (index + if *down { 1 } else { count - 1 }) % count;
                }
                cx.notify();
            }
            FieldEvent::Submitted if picks => {
                if let Some(pick) = self.picks(cx).into_iter().nth(index) {
                    self.pick(pick, window, cx);
                }
            }
            FieldEvent::Submitted if task == Task::Files => {
                let link = field.read(cx).text().trim().to_owned();
                if let (Spot::Cell(row, property, _), false) = (spot, link.is_empty()) {
                    field.update(cx, |field, cx| field.set_text("", cx));
                    self.add_files(&row, &property, vec![link], cx);
                }
            }
            FieldEvent::Cancelled => self.close(window, cx),
            // A click in the field's own popover may take the focus for a moment.
            FieldEvent::Blurred if task == Task::Text => self.commit(cx),
            FieldEvent::Blurred => {}
            FieldEvent::Submitted | FieldEvent::Tabbed(_) | FieldEvent::Left(_) => {
                self.commit(cx);
                window.focus(&self.focus, cx);
                if let Spot::Cell(row, property, place) = spot {
                    let next = self.neighbour(&row, &property, event, cx);
                    if let Some((row, property)) = next {
                        self.edit_cell(&row, &property, place, window, cx);
                    }
                }
            }
        }
    }

    /// The cell that Tab, Return or an arrow leads to from another.
    fn neighbour(
        &self,
        row: &str,
        property: &str,
        event: &FieldEvent,
        cx: &App,
    ) -> Option<(String, String)> {
        let view = self.current(cx)?;
        let data = self.data(cx)?;
        let shown: Vec<&Property> = if self.only.is_some() {
            let own = data.properties.iter();
            own.filter(|property| property.kind != PropertyKind::Title).collect()
        } else {
            data.shown(view).collect()
        };
        let column = shown.iter().position(|other| other.id == property)?;
        match event {
            FieldEvent::Tabbed(forward) => {
                // Over what cannot be typed in, but never onto a box, which would tick it.
                let editable = |property: &&&Property| {
                    !property.kind.is_computed() && property.kind != PropertyKind::Checkbox
                };
                let next = if *forward {
                    shown.iter().skip(column + 1).find(editable)
                } else {
                    shown[..column].iter().rev().find(editable)
                };
                Some((row.to_owned(), next?.id.clone()))
            }
            _ if self.only.is_some() || view.layout != Layout::Table => None,
            FieldEvent::Submitted | FieldEvent::Left(_) => {
                let rows = self.arranged(cx);
                let at = rows.iter().position(|other| other.id == row)?;
                let at = if *event == FieldEvent::Left(false) {
                    at.checked_sub(1)?
                } else {
                    at + 1
                };
                Some((rows.get(at)?.id.clone(), property.to_owned()))
            }
            _ => None,
        }
    }

    /// What the popover open now offers: the value to toggle, its label and colour, and whether
    /// it is to be made first.
    fn picks(&self, cx: &App) -> Vec<Pick> {
        let Some(editing) = &self.editing else {
            return Vec::new();
        };
        let Spot::Cell(row, property, _) = &editing.spot else {
            return Vec::new();
        };
        let query = editing.field.read(cx).text().trim().to_owned();
        let Some(property) = self.property(property, cx) else {
            return Vec::new();
        };
        let value = self.value(row, &property.id, cx);
        let mut picks: Vec<(usize, Pick)> = Vec::new();
        let mut exact = false;
        let mut offer = |key: &str, title: &str, color, icon: Option<String>| {
            exact |= title.eq_ignore_ascii_case(&query);
            if let Some(score) = matches(title, &query) {
                let pick = Pick {
                    key: key.to_owned(),
                    title: title.to_owned(),
                    color,
                    icon,
                    on: value.items().iter().any(|item| item == key),
                    new: false,
                };
                picks.push((score, pick));
            }
        };
        if let PropertyKind::Relation { database } = &property.kind {
            for node in self.workspace(cx).children(Some(database)) {
                offer(&node.row.id, node.title(), None, node.look.icon.clone());
            }
        } else {
            for option in property.kind.options().into_iter().flatten() {
                offer(&option.name, &option.name, option.color, None);
            }
        }
        if !query.is_empty() {
            picks.sort_by_key(|(score, _)| *score);
        }
        picks.truncate(60);
        let mut picks: Vec<Pick> = picks.into_iter().map(|(_, pick)| pick).collect();
        if !query.is_empty() && !exact {
            picks.push(Pick {
                key: query.clone(),
                title: query,
                color: None,
                icon: None,
                on: false,
                new: true,
            });
        }
        picks
    }

    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let Spot::Cell(row, property, _) = editing.spot.clone() else {
            return;
        };
        let field = editing.field.clone();
        let Some(kind) = self.property(&property, cx).map(|property| property.kind.clone()) else {
            return;
        };
        let mut key = pick.key.clone();
        if pick.new {
            if let PropertyKind::Relation { database } = &kind {
                let made = self.library.update(cx, |library, cx| {
                    library.attempt("make a page", cx, |workspace| {
                        workspace.add_page(Some(database), &pick.title)
                    })
                });
                let Some(id) = made else {
                    return;
                };
                key = id;
            } else {
                self.add_choice(&property, &key, cx);
            }
        }
        let value = self.value(&row, &property, cx);
        let many = matches!(
            kind,
            PropertyKind::MultiSelect { .. } | PropertyKind::Relation { .. }
        );
        if !many {
            let value = if pick.on {
                Value::Empty
            } else {
                Value::Choice(key)
            };
            self.set(&row, &property, value, cx);
            return self.close(window, cx);
        }
        let mut items = value.items().to_vec();
        if pick.on {
            items.retain(|item| *item != key);
        } else {
            items.push(key);
        }
        let value = match (&kind, items.is_empty()) {
            (_, true) => Value::Empty,
            (PropertyKind::Relation { .. }, _) => Value::Links(items),
            _ => Value::Choices(items),
        };
        self.set(&row, &property, value, cx);
        field.update(cx, |field, cx| field.set_text("", cx));
        window.focus(&field.focus_handle(cx), cx);
    }

    fn add_files(&mut self, row: &str, property: &str, new: Vec<String>, cx: &mut Context<Self>) {
        let mut files = self.value(row, property, cx).items().to_vec();
        files.extend(new);
        self.set(row, property, Value::Files(files), cx);
    }

    fn ask_for_files(&mut self, row: String, property: String, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Add".into()),
        });
        cx.spawn(async move |records, cx| {
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            records
                .update(cx, |records, cx| {
                    let mut kept = Vec::new();
                    for path in paths {
                        kept.extend(records.library.update(cx, |library, cx| {
                            library.attempt("copy the file", cx, |workspace| {
                                workspace.attach(&path)
                            })
                        }));
                    }
                    records.add_files(&row, &property, kept, cx);
                })
                .ok();
        })
        .detach();
    }

    /// Takes back the last step that is to be seen here, or does it again.
    pub fn undo(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A field that this was asked from has nothing typed in it, and may be in a row that goes.
        if self.editing.is_some() {
            self.close(window, cx);
        }
        let database = self.database.clone();
        let only = self.only.clone();
        let scope = match &only {
            Some(row) => Scope::Row { database: &database, row },
            None => Scope::Database(&database),
        };
        self.library.update(cx, |library, cx| library.undo(scope, back, cx));
    }

    // ------------------------------------------------------------ rows

    fn arranged<'a>(&self, cx: &'a App) -> Vec<&'a Row> {
        let workspace = self.workspace(cx);
        let (Some(data), Some(view)) = (self.data(cx), self.current(cx)) else {
            return Vec::new();
        };
        let rows = workspace.rows(&self.database);
        data.arrange(workspace, view, rows, Stamp::today().date)
    }

    fn is_table(&self, cx: &App) -> bool {
        self.current(cx).is_some_and(|view| view.layout == Layout::Table)
    }

    /// The values that a row needs for the view to show it, as far as its filter says so.
    fn asked_for(&self, cx: &App) -> Vec<(String, Value)> {
        let mut values = Vec::new();
        if let (Some(data), Some(view)) = (self.data(cx), self.current(cx))
            && let Filter::All(rules) = &view.filter
        {
            for rule in rules {
                let Filter::Rule {
                    property,
                    test: Test::Is | Test::Contains,
                    operand,
                } = rule
                else {
                    continue;
                };
                let kind = data.property(property).map(|property| &property.kind);
                let value = match kind {
                    _ if operand.is_empty() => continue,
                    Some(PropertyKind::Select { .. } | PropertyKind::Status { .. }) => {
                        Value::Choice(operand.clone())
                    }
                    Some(PropertyKind::MultiSelect { .. }) => Value::Choices(vec![operand.clone()]),
                    Some(PropertyKind::Checkbox) => Value::Checked(operand == "true"),
                    _ => continue,
                };
                values.push((property.clone(), value));
            }
        }
        values
    }

    /// Makes a row like a template.
    fn add_like(&mut self, template: &str, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.asked_for(cx);
        let database = self.database.clone();
        let made = self.library.update(cx, |library, cx| {
            library.change(&database, "make a page", cx, |workspace| {
                let id = workspace.make_from(template)?;
                if !values.is_empty() {
                    workspace.update(&id, |node| node.row.values.extend(values))?;
                }
                Ok(id)
            })
        });
        if let Some(id) = made {
            self.begin(id, !self.is_table(cx), window, cx);
        }
    }

    /// Makes a row that the view will show: with the group's value, and what its filter asks for.
    fn add_row(
        &mut self,
        with: Vec<(String, Value)>,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        let mut values = self.asked_for(cx);
        values.extend(with);
        let database = self.database.clone();
        let made = self.library.update(cx, |library, cx| {
            library.change(&database, "make a page", cx, |workspace| {
                let id = workspace.add_page(Some(&database), "")?;
                if !values.is_empty() {
                    workspace.update(&id, |node| node.row.values.extend(values))?;
                }
                Ok(id)
            })
        });
        if let Some(id) = made {
            self.begin(id, open, window, cx);
        }
    }

    /// Goes on with a new row: on its page, or with its title where it is.
    fn begin(&mut self, id: String, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.limit = self.limit.max(self.arranged(cx).len());
        let title = self
            .data(cx)
            .and_then(Database::title)
            .map(|title| title.id.clone());
        match title {
            Some(title) if !open => self.edit_cell(&id, &title, 0, window, cx),
            _ => cx.emit(RecordsEvent::Open(id)),
        }
    }

    fn drop_in_group(
        &mut self,
        dragged: &DraggedRow,
        property: &str,
        value: &Value,
        cx: &mut Context<Self>,
    ) {
        let Some(kind) = self.property(property, cx).map(|property| property.kind.clone()) else {
            return;
        };
        if kind.is_computed() || dragged.from.as_ref() == Some(value) {
            return;
        }
        let mut value = value.clone();
        if let PropertyKind::MultiSelect { .. } = kind {
            // Leaves the group it was dragged from, and stays in the others.
            let mut names = self.value(&dragged.id, property, cx).items().to_vec();
            if let Some(from) = &dragged.from {
                names.retain(|name| !from.items().contains(name));
            }
            for name in value.items() {
                if !names.contains(name) {
                    names.push(name.clone());
                }
            }
            value = if names.is_empty() {
                Value::Empty
            } else {
                Value::Choices(names)
            };
        }
        self.set(&dragged.id, property, value, cx);
    }

    fn drop_on_day(
        &mut self,
        dragged: &DraggedRow,
        property: &str,
        day: NaiveDate,
        cx: &mut Context<Self>,
    ) {
        if self
            .property(property, cx)
            .is_none_or(|property| property.kind != PropertyKind::Date)
        {
            return;
        }
        let range = self
            .value(&dragged.id, property, cx)
            .date()
            .map_or(DateRange::on(Stamp::day(day)), |range| range.moved_to(day));
        self.set(&dragged.id, property, Value::Date(range), cx);
    }

    fn drop_before(&mut self, dragged: &DraggedRow, before: &str, cx: &mut Context<Self>) {
        let database = self.database.clone();
        let index = self
            .workspace(cx)
            .all_rows(&database)
            .position(|row| row.id == before);
        if let Some(index) = index {
            self.library.update(cx, |library, cx| {
                library.change(&database, "move the row", cx, |workspace| {
                    workspace.move_to(&dragged.id, Some(&database), index)
                });
            });
        }
    }

    // ------------------------------------------------------------ what the menus do

    fn act(&mut self, act: &Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Act::Timing(row, timing) = act {
            // The dates that this may have been picked beside stay open for more.
            let database = self.database.clone();
            self.library.update(cx, |library, cx| {
                library.change(&database, "save the page", cx, |workspace| timing.set(workspace, row));
            });
            return;
        }
        self.commit(cx);
        match act.clone() {
            Act::Rename(id) => {
                let name = self.property(&id, cx).map(|property| property.name.clone());
                let spot = Spot::Property(id);
                let name = name.unwrap_or_default();
                self.start(spot, Task::RenameProperty, &name, "Name", window, cx);
            }
            Act::EditFormula(id) => {
                let text = match self.property(&id, cx).map(|property| &property.kind) {
                    Some(PropertyKind::Formula { expression }) => expression.clone(),
                    _ => String::new(),
                };
                let hint = "prop(\"Price\") * 1.2";
                self.start(Spot::Property(id), Task::Formula, &text, hint, window, cx);
            }
            Act::Kind(id, kind) => self.set_kind(&id, kind, window, cx),
            Act::Format(id, format) => self.change(cx, |database| {
                if let Some(property) = database.property_mut(&id) {
                    property.kind = PropertyKind::Number { format };
                }
            }),
            Act::NewChoice(id) => {
                self.start(Spot::Property(id), Task::NewChoice, "", "New option", window, cx);
            }
            Act::RenameChoice(id, name) => {
                let task = Task::RenameChoice(name.clone());
                self.start(Spot::Property(id), task, &name, "Name", window, cx);
            }
            Act::ColorChoice(id, name, color) => self.change_choices(&id, cx, |options| {
                for option in options.iter_mut().filter(|option| option.name == name) {
                    option.color = color;
                }
            }),
            Act::RaiseChoice(id, name) => self.change_choices(&id, cx, |options| {
                if let Some(at) = options.iter().position(|option| option.name == name)
                    && at > 0
                {
                    options.swap(at, at - 1);
                }
            }),
            Act::DropChoice(id, name) => {
                self.change_choices(&id, cx, |options| options.retain(|option| option.name != name));
                self.clear_choice(&id, &name, cx);
            }
            Act::Sort(property, descending) => self.change_view(cx, |view| {
                view.sorts.retain(|sort| sort.property != property);
                view.sorts.push(Sort {
                    property,
                    descending,
                });
            }),
            Act::FlipSort(index) => self.change_view(cx, |view| {
                if let Some(sort) = view.sorts.get_mut(index) {
                    sort.descending = !sort.descending;
                }
            }),
            Act::DropSort(index) => self.change_view(cx, |view| {
                if index < view.sorts.len() {
                    view.sorts.remove(index);
                }
            }),
            Act::Filter(id) => {
                let kind = self.property(&id, cx).map(|property| property.kind.clone());
                let test = kind
                    .as_ref()
                    .and_then(|kind| Test::for_kind(kind).first().copied())
                    .unwrap_or(Test::Contains);
                let operand = match kind {
                    Some(PropertyKind::Checkbox) => "true",
                    _ => "",
                };
                // Options and days are picked from the rule's menu; anything else is typed.
                let typed = kind.as_ref().is_some_and(|kind| {
                    kind.options().is_none()
                        && !matches!(
                            kind,
                            PropertyKind::Checkbox
                                | PropertyKind::Date
                                | PropertyKind::Created
                                | PropertyKind::Edited
                        )
                });
                self.change_view(cx, |view| {
                    rules_mut(&mut view.filter).push(Filter::Rule {
                        property: id,
                        test,
                        operand: operand.into(),
                    });
                });
                let last = self.current(cx).map(|view| rules(&view.filter).len());
                if let (true, Some(count)) = (typed && test.needs_operand(), last) {
                    self.start(Spot::Rule(count - 1), Task::Operand, "", "Value", window, cx);
                }
            }
            Act::Test(index, new) => self.change_view(cx, |view| {
                if let Some(Filter::Rule { test, .. }) = rules_mut(&mut view.filter).get_mut(index) {
                    *test = new;
                }
            }),
            Act::Operand(index, text) => self.set_operand(index, text, cx),
            Act::EditOperand(index) => {
                let text = self
                    .current(cx)
                    .and_then(|view| match rules(&view.filter).get(index) {
                        Some(Filter::Rule { operand, .. }) => Some(operand.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                // Only a day can be read as one.
                let text = Stamp::parse(&text).map_or(text, stamp_as_typed);
                self.start(Spot::Rule(index), Task::Operand, &text, "Value", window, cx);
            }
            Act::DropRule(index) => self.change_view(cx, |view| {
                let rules = rules_mut(&mut view.filter);
                if index < rules.len() {
                    rules.remove(index);
                }
            }),
            Act::DropBaseRule(index) => self.change(cx, |database| {
                let rules = rules_mut(&mut database.filter);
                if index < rules.len() {
                    rules.remove(index);
                }
            }),
            Act::Join(any) => self.change_view(cx, |view| {
                let rules = std::mem::take(rules_mut(&mut view.filter));
                view.filter = if any {
                    Filter::Any(rules)
                } else {
                    Filter::All(rules)
                };
            }),
            Act::Group(property) => self.change_view(cx, |view| view.group_by = property),
            Act::DateBy(property) => self.change_view(cx, |view| view.date_by = Some(property)),
            Act::Show(property, on) => self.change_view(cx, |view| {
                view.hidden.retain(|hidden| *hidden != property);
                if !on {
                    view.hidden.push(property);
                }
            }),
            Act::Shift(id, by) => {
                // Past the hidden ones, which would make it seem that nothing happened.
                let shown: Vec<String> = match (self.data(cx), self.current(cx)) {
                    (Some(data), Some(view)) => data.shown(view).map(|p| p.id.clone()).collect(),
                    _ => return,
                };
                let to = shown
                    .iter()
                    .position(|other| *other == id)
                    .and_then(|at| shown.get(at.checked_add_signed(by)?).cloned());
                let view = self.current(cx).map(|view| view.id.clone());
                if let (Some(view), Some(to)) = (view, to) {
                    self.change(cx, |database| database.shift(&view, &id, &to));
                }
            }
            Act::Remove(id) => self.change(cx, |database| database.remove_property(&id)),
            Act::Calculate(id, calculation) => self.change_view(cx, |view| {
                match calculation {
                    Some(calculation) => view.calculations.insert(id, calculation),
                    None => view.calculations.remove(&id),
                };
            }),
            Act::Add(kind) => {
                let mut id = String::new();
                let name = kind.label();
                let formula = matches!(kind, PropertyKind::Formula { .. });
                self.change(cx, |database| id = database.add_property(name, kind));
                let act = if formula {
                    Act::EditFormula(id)
                } else {
                    Act::Rename(id)
                };
                self.act(&act, window, cx);
            }
            Act::Layout(layout) => {
                self.change_view(cx, |view| view.layout = layout);
                self.supply(layout, cx);
            }
            Act::Calendar => {
                if let Some(view) = self.current(cx).map(|view| view.id.clone()) {
                    let database = self.database.clone();
                    self.library.update(cx, |library, cx| {
                        library.toggle_calendar(&database, &view, cx);
                    });
                }
            }
            Act::AddView(layout) => {
                let view = View::new(layout.label(), layout);
                let id = view.id.clone();
                self.change(cx, |database| database.views.push(view));
                self.use_view(id, cx);
                self.supply(layout, cx);
            }
            Act::RenameView(id) => {
                let name = self
                    .data(cx)
                    .and_then(|data| data.view(&id))
                    .map(|view| view.name.clone())
                    .unwrap_or_default();
                self.start(Spot::View(id), Task::RenameView, &name, "Name", window, cx);
            }
            Act::CopyView(id) => {
                let copy = self.data(cx).and_then(|data| data.view(&id)).map(|view| View {
                    id: quire_core::fresh_id(),
                    name: format!("{} copy", view.name),
                    ..view.clone()
                });
                if let Some(copy) = copy {
                    let id = copy.id.clone();
                    self.change(cx, |database| database.views.push(copy));
                    self.use_view(id, cx);
                }
            }
            Act::DefaultView(id) => {
                // What is on screen stays there.
                self.view = self.current(cx).map(|view| view.id.clone());
                self.change(cx, |database| database.default_view = Some(id));
            }
            Act::DropView(id) => self.change(cx, |database| {
                if database.views.len() > 1 {
                    database.views.retain(|view| view.id != id);
                    if database.default_view.as_ref() == Some(&id) {
                        database.default_view = None;
                    }
                }
            }),
            Act::Open(id) => cx.emit(RecordsEvent::Open(id)),
            Act::CopyRow(id) => {
                let database = self.database.clone();
                self.library.update(cx, |library, cx| {
                    library.change(&database, "copy the page", cx, |workspace| workspace.duplicate(&id));
                });
            }
            Act::InsertBelow(id) => {
                let database = self.database.clone();
                let made = self.library.update(cx, |library, cx| {
                    library.change(&database, "make a page", cx, |workspace| {
                        let new = workspace.add_page(Some(&database), "")?;
                        let at = workspace.all_rows(&database).position(|row| row.id == id);
                        workspace.move_to(&new, Some(&database), at.map_or(0, |at| at + 1))?;
                        Ok(new)
                    })
                });
                let title = self.data(cx).and_then(Database::title).map(|p| p.id.clone());
                if let (Some(new), Some(title)) = (made, title) {
                    self.edit_cell(&new, &title, 0, window, cx);
                }
            }
            Act::New => self.add_row(Vec::new(), !self.is_table(cx), window, cx),
            Act::FromTemplate(id) => self.add_like(&id, window, cx),
            Act::NewTemplate => {
                let database = self.database.clone();
                let made = self.library.update(cx, |library, cx| {
                    library.attempt("make a template", cx, |workspace| {
                        let id = workspace.add_page(Some(&database), "")?;
                        workspace.set_template(&id, true)?;
                        Ok(id)
                    })
                });
                if let Some(id) = made {
                    cx.emit(RecordsEvent::Open(id));
                }
            }
            Act::Template(id) | Act::DropTemplate(id) => {
                let on = !self.workspace(cx).is_template(&id);
                self.library.update(cx, |library, cx| {
                    library.attempt("remember the template", cx, |workspace| {
                        workspace.set_template(&id, on)
                    });
                });
            }
            Act::Timing(..) => {}
            Act::LinkRow(id) => {
                if let Some(node) = self.workspace(cx).node(&id) {
                    let link = format!("[{}](page:{id})", node.title());
                    let link = self.workspace(cx).markdown_of(None, &link);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                }
            }
            Act::TrashRow(id) => {
                let database = self.database.clone();
                self.library.update(cx, |library, cx| {
                    library.change(&database, "move the page to the bin", cx, |workspace| {
                        workspace.move_to_trash(&id)
                    });
                });
            }
        }
    }

    /// A board needs something to stand its columns on, and a calendar a date.
    fn supply(&mut self, layout: Layout, cx: &mut Context<Self>) {
        let (Some(data), Some(view)) = (self.data(cx), self.current(cx)) else {
            return;
        };
        let missing = match layout {
            Layout::Board if data.group_property(view).is_none() => PropertyKind::new_status(),
            Layout::Calendar | Layout::Timeline if data.date_property(view).is_none() => {
                PropertyKind::Date
            }
            _ => return,
        };
        self.change(cx, |database| {
            database.add_property(missing.label(), missing);
        });
    }

    fn use_view(&mut self, id: String, cx: &mut Context<Self>) {
        self.commit(cx);
        self.view = Some(id.clone());
        self.limit = FIRST;
        self.across.set_offset(Default::default());
        cx.emit(RecordsEvent::Viewed(id));
        cx.notify();
    }

    fn change_choices(
        &mut self,
        property: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Vec<Choice>),
    ) {
        self.change(cx, |database| {
            if let Some(options) = database
                .property_mut(property)
                .and_then(|property| property.kind.options_mut())
            {
                change(options);
            }
        });
    }

    /// Takes a choice that is gone out of the rows that have it.
    fn clear_choice(&mut self, property: &str, name: &str, cx: &mut Context<Self>) {
        let holders: Vec<(String, Value)> = self
            .workspace(cx)
            .rows(&self.database)
            .filter_map(|row| match row.values.get(property)? {
                Value::Choice(own) if own == name => Some((row.id.clone(), Value::Empty)),
                Value::Choices(own) if own.iter().any(|own| own == name) => {
                    let rest: Vec<String> =
                        own.iter().filter(|own| *own != name).cloned().collect();
                    let value = if rest.is_empty() {
                        Value::Empty
                    } else {
                        Value::Choices(rest)
                    };
                    Some((row.id.clone(), value))
                }
                _ => None,
            })
            .collect();
        for (row, value) in holders {
            self.set(&row, property, value, cx);
        }
    }

    fn set_kind(
        &mut self,
        id: &str,
        mut kind: PropertyKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Text that turns into choices brings its options along.
        let mut names: Vec<String> = Vec::new();
        if kind.options().is_some() {
            for row in self.workspace(cx).rows(&self.database) {
                if let Some(value) = row.values.get(id) {
                    names.extend(value.items().iter().cloned());
                    if let Value::Text(text) = value {
                        names.push(text.clone());
                    }
                }
            }
        }
        let old = self.property(id, cx).and_then(|property| property.kind.options().cloned());
        if let Some(options) = kind.options_mut() {
            for choice in old.into_iter().flatten() {
                if !options.iter().any(|option| option.name == choice.name) {
                    options.push(choice);
                }
            }
            for name in names {
                if !name.is_empty() && !options.iter().any(|option| option.name == name) {
                    let color = Color::ALL[options.len() % Color::ALL.len()];
                    options.push(Choice::new(name, Some(color)));
                }
            }
        }
        let formula = matches!(kind, PropertyKind::Formula { .. });
        self.change(cx, |database| {
            if let Some(property) = database.property_mut(id) {
                property.kind = kind;
            }
        });
        if formula {
            self.act(&Act::EditFormula(id.to_owned()), window, cx);
        }
    }

    // ------------------------------------------------------------ menus

    fn kinds(&self, cx: &App, act: impl Fn(PropertyKind) -> Act + Clone) -> Menu<Act> {
        let workspace = self.workspace(cx);
        let options = Vec::new;
        let simple = [
            PropertyKind::Text,
            PropertyKind::Number {
                format: NumberFormat::default(),
            },
            PropertyKind::Select { options: options() },
            PropertyKind::MultiSelect { options: options() },
            PropertyKind::new_status(),
            PropertyKind::Date,
            PropertyKind::Checkbox,
            PropertyKind::Url,
            PropertyKind::Email,
            PropertyKind::Phone,
            PropertyKind::Files,
        ];
        let add = |menu: Menu<Act>, kind: PropertyKind| {
            menu.item(kind.label(), kind.symbol(), act(kind.clone()))
        };
        let mut databases: Vec<&Node> = workspace.nodes().filter(|node| node.is_database()).collect();
        databases.sort_by_key(|node| node.title().to_lowercase());
        let relations = Menu::new().each(databases, |menu, node| {
            let database = node.row.id.clone();
            menu.item(
                node.title(),
                "tablecells",
                act(PropertyKind::Relation { database }),
            )
        });
        let own = self.data(cx).map(|data| data.properties.as_slice());
        let rollups = own.unwrap_or_default().iter().fold(Menu::new(), |menu, relation| {
            let PropertyKind::Relation { database } = &relation.kind else {
                return menu;
            };
            let there = workspace.node(database).and_then(|node| node.database.as_ref());
            let there = there.map(|data| data.properties.as_slice()).unwrap_or_default();
            let inner = there.iter().fold(Menu::new(), |menu, property| {
                let ways = Menu::new().each(Calculation::ALL, |menu, calculation| {
                    let kind = PropertyKind::Rollup {
                        relation: relation.id.clone(),
                        property: property.id.clone(),
                        calculation,
                    };
                    menu.item(calculation.label(), "", act(kind))
                });
                menu.submenu(&property.name, property.kind.symbol(), ways)
            });
            menu.submenu(&relation.name, "arrow.up.right", inner)
        });
        let rest = [
            PropertyKind::Formula {
                expression: String::new(),
            },
            PropertyKind::Created,
            PropertyKind::Edited,
        ];
        let menu = Menu::new()
            .each(simple, add)
            .separator()
            .submenu("Relation", "arrow.up.right", relations);
        let menu = if rollups.entries.is_empty() {
            menu.note("Rollup (needs a relation)")
        } else {
            menu.submenu("Rollup", "magnifyingglass", rollups)
        };
        menu.each(rest, add)
    }

    /// What can be done with one of the options of a property.
    fn choice_menu(property: &str, option: &Choice) -> Menu<Act> {
        let own = || (property.to_owned(), option.name.clone());
        let act = |act: fn(String, String) -> Act| {
            let (property, name) = own();
            act(property, name)
        };
        let colors = colors(option.color, |color| {
            let (property, name) = own();
            Act::ColorChoice(property, name, color)
        });
        Menu::new()
            .submenu("Colour", "paintpalette", colors)
            .item("Rename…", "pencil", act(Act::RenameChoice))
            .item("Move Up", "arrow.up", act(Act::RaiseChoice))
            .separator()
            .item("Delete", "trash", act(Act::DropChoice))
    }

    fn property_menu(&self, id: &str, cx: &App) -> Menu<Act> {
        let (Some(property), Some(data), Some(view)) =
            (self.property(id, cx), self.data(cx), self.current(cx))
        else {
            return Menu::new();
        };
        let own = || id.to_owned();
        let title = property.kind == PropertyKind::Title;
        let single = self.only.is_some();
        let formats = [
            ("Plain", NumberFormat::Plain),
            ("With Commas", NumberFormat::Commas),
            ("Percentage", NumberFormat::Percent),
            ("Euro", NumberFormat::Euro),
            ("Dollar", NumberFormat::Dollar),
            ("Pound", NumberFormat::Pound),
        ];
        let mut menu = Menu::new().item("Rename…", "pencil", Act::Rename(own()));
        if let PropertyKind::Formula { .. } = property.kind {
            menu = menu.item("Edit Formula…", "function", Act::EditFormula(own()));
        }
        if !title {
            let at = own();
            let kinds = self.kinds(cx, move |kind| Act::Kind(at.clone(), kind));
            menu = menu.submenu("Type", property.kind.symbol(), kinds);
        }
        if let PropertyKind::Number { format } = property.kind {
            let list = Menu::new().each(formats, |menu, (name, other)| {
                let entry = MenuEntry::item(name).checked(format == other);
                menu.entry(entry, Act::Format(own(), other))
            });
            menu = menu.submenu("Format", "textformat.123", list);
        }
        if let Some(options) = property.kind.options() {
            let list = options.iter().fold(Menu::new(), |menu, option| {
                menu.submenu(&option.name, "", Self::choice_menu(id, option))
            });
            let list = list
                .separator()
                .item("New Option…", "plus", Act::NewChoice(own()));
            menu = menu.submenu("Options", "list.bullet", list);
        }
        if !single {
            menu = menu
                .separator()
                .item("Sort Ascending", "arrow.up", Act::Sort(own(), false))
                .item("Sort Descending", "arrow.down", Act::Sort(own(), true))
                .item("Filter", "line.3.horizontal.decrease", Act::Filter(own()))
                .item("Group", "rectangle.3.group", Act::Group(Some(own())));
            let now = view.calculations.get(id).copied();
            let none = MenuEntry::item("None").checked(now.is_none());
            let ways = Calculation::ALL.into_iter().skip(1);
            let ways = Menu::new()
                .entry(none, Act::Calculate(own(), None))
                .each(ways, |menu, way| {
                    let entry = MenuEntry::item(way.label()).checked(now == Some(way));
                    menu.entry(entry, Act::Calculate(own(), Some(way)))
                });
            menu = menu
                .submenu("Calculate", "sum", ways)
                .separator()
                .item("Move Left", "arrow.left", Act::Shift(own(), -1))
                .item("Move Right", "arrow.right", Act::Shift(own(), 1));
            if !title {
                menu = menu.item("Hide", "eye.slash", Act::Show(own(), false));
            }
        }
        if !title && data.properties.len() > 1 {
            menu = menu
                .separator()
                .item("Delete Property", "trash", Act::Remove(own()));
        }
        menu
    }

    fn view_menu(&self, id: &str, cx: &App) -> Menu<Act> {
        let data = self.data(cx);
        let several = data.is_some_and(|data| data.views.len() > 1);
        let default = data.and_then(|data| data.view_or_default(None));
        let default = MenuEntry::item("Default View")
            .symbol("star")
            .checked(default.is_some_and(|view| view.id == id));
        Menu::new()
            .item("Rename…", "pencil", Act::RenameView(id.to_owned()))
            .item("Duplicate", "plus.square.on.square", Act::CopyView(id.to_owned()))
            .when(several, |menu| {
                menu.entry(default, Act::DefaultView(id.to_owned()))
                    .separator()
                    .item("Delete View", "trash", Act::DropView(id.to_owned()))
            })
    }

    fn options_menu(&self, cx: &App) -> Menu<Act> {
        let (Some(data), Some(view)) = (self.data(cx), self.current(cx)) else {
            return Menu::new();
        };
        let layouts = Menu::new().each(Layout::ALL, |menu, layout| {
            let entry = MenuEntry::item(layout.label())
                .symbol(layout.symbol())
                .checked(view.layout == layout);
            menu.entry(entry, Act::Layout(layout))
        });
        let list = |act: &dyn Fn(&Property) -> Option<(bool, Act)>| {
            data.properties.iter().fold(Menu::new(), |menu, property| {
                let Some((on, act)) = act(property) else {
                    return menu;
                };
                let entry = MenuEntry::item(property.name.clone())
                    .symbol(property.kind.symbol())
                    .checked(on);
                menu.entry(entry, act)
            })
        };
        let shown = list(&|property| {
            let on = !view.hidden.contains(&property.id);
            let title = property.kind == PropertyKind::Title;
            (!title).then(|| (on, Act::Show(property.id.clone(), !on)))
        });
        let group = data.group_property(view).map(|property| property.id.clone());
        let mut groups = list(&|property| {
            let on = group.as_ref() == Some(&property.id);
            Some((on, Act::Group(Some(property.id.clone()))))
        });
        if view.layout != Layout::Board {
            groups = groups.separator().item("None", "", Act::Group(None));
        }
        let by = data.date_property(view).map(|property| property.id.clone());
        let dates = list(&|property| {
            let dated = matches!(
                property.kind,
                PropertyKind::Date | PropertyKind::Created | PropertyKind::Edited
            );
            let on = by.as_ref() == Some(&property.id);
            dated.then(|| (on, Act::DateBy(property.id.clone())))
        });
        let sorts = data.properties.iter().fold(Menu::new(), |menu, property| {
            let ways = Menu::new()
                .item("Ascending", "arrow.up", Act::Sort(property.id.clone(), false))
                .item("Descending", "arrow.down", Act::Sort(property.id.clone(), true));
            menu.submenu(&property.name, property.kind.symbol(), ways)
        });
        let filters = list(&|property| Some((false, Act::Filter(property.id.clone()))));
        let dated = matches!(view.layout, Layout::Calendar | Layout::Timeline);
        let shared = self.library.read(cx).calendars.shows(&self.database, &view.id);
        let grouped = matches!(view.layout, Layout::Table | Layout::Board | Layout::List);
        Menu::new()
            .submenu("Layout", view.layout.symbol(), layouts)
            .submenu("Properties", "eye", shown)
            .when(grouped, |menu| {
                menu.submenu("Group By", "rectangle.3.group", groups)
            })
            .when(dated, |menu| menu.submenu("Show By", "calendar", dates))
            // Also in another layout, so that it can always be turned off.
            .when(view.layout == Layout::Calendar || shared, |menu| {
                let entry = MenuEntry::item("Show in Apple Calendar")
                    .symbol("calendar.badge.plus")
                    .checked(shared);
                menu.entry(entry, Act::Calendar)
            })
            .separator()
            .submenu("Add Filter", "line.3.horizontal.decrease", filters)
            .submenu("Add Sort", "arrow.up.arrow.down", sorts)
            .separator()
            .submenu(
                "New Property",
                "plus",
                self.kinds(cx, Act::Add),
            )
    }

    fn row_menu(&self, id: &str, cx: &App) -> Menu<Act> {
        let table = self
            .current(cx)
            .is_some_and(|view| view.layout == Layout::Table && view.sorts.is_empty());
        let menu = Menu::new()
            .item("Open", "arrow.up.left.and.arrow.down.right", Act::Open(id.to_owned()))
            .when(table, |menu| {
                menu.item("Insert Below", "arrow.down.to.line", Act::InsertBelow(id.to_owned()))
            })
            .item("Duplicate", "plus.square.on.square", Act::CopyRow(id.to_owned()))
            .item("Copy Link", "link", Act::LinkRow(id.to_owned()))
            .item("Use as Template", "doc.on.doc", Act::Template(id.to_owned()));
        timing::submenus(menu, self.workspace(cx), id, |timing| Act::Timing(id.to_owned(), timing))
            .separator()
            .item("Move to Bin", "trash", Act::TrashRow(id.to_owned()))
    }

    /// What there is to make a row from.
    fn template_menu(&self, cx: &App) -> Menu<Act> {
        let templates = || self.workspace(cx).templates(Some(&self.database)).into_iter();
        let edit = Menu::new().each(templates(), |menu, node| {
            menu.item(node.title(), "", Act::Open(node.row.id.clone()))
        });
        let drop = Menu::new().each(templates(), |menu, node| {
            menu.item(node.title(), "", Act::DropTemplate(node.row.id.clone()))
        });
        Menu::new()
            .item("Empty Page", "doc", Act::New)
            .each(templates(), |menu, node| {
                menu.item(node.title(), "doc.on.doc", Act::FromTemplate(node.row.id.clone()))
            })
            .separator()
            .item("New Template", "plus", Act::NewTemplate)
            .submenu("Edit Template", "pencil", edit)
            .submenu("Make an Ordinary Page", "arrow.uturn.backward", drop)
    }

    fn rule_menu(&self, index: usize, cx: &App) -> Menu<Act> {
        let Some(view) = self.current(cx) else {
            return Menu::new();
        };
        let list = rules(&view.filter);
        let any = matches!(view.filter, Filter::Any(_));
        let mut menu = Menu::new();
        if let Some(Filter::Rule {
            property,
            test,
            operand,
        }) = list.get(index)
            && let Some(property) = self.property(property, cx)
        {
            for other in Test::for_kind(&property.kind) {
                let entry = MenuEntry::item(other.label(&property.kind)).checked(other == test);
                menu = menu.entry(entry, Act::Test(index, *other));
            }
            menu = menu.separator();
            if test.needs_operand() {
                let mut pick = |title: &str, value: &str| {
                    let entry = MenuEntry::item(title.to_owned()).checked(operand == value);
                    menu = std::mem::take(&mut menu).entry(entry, Act::Operand(index, value.into()));
                };
                match &property.kind {
                    PropertyKind::Checkbox => {
                        pick("Checked", "true");
                        pick("Unchecked", "false");
                    }
                    PropertyKind::Relation { database } => {
                        for row in self.workspace(cx).rows(database).take(60) {
                            pick(title_of(row), &row.id);
                        }
                    }
                    PropertyKind::Date | PropertyKind::Created | PropertyKind::Edited => {
                        for (title, value) in [
                            ("Today", "today"),
                            ("Tomorrow", "tomorrow"),
                            ("Yesterday", "yesterday"),
                            ("One Week Ago", "one week ago"),
                            ("One Week from Now", "one week from now"),
                            ("One Month Ago", "one month ago"),
                            ("One Month from Now", "one month from now"),
                        ] {
                            pick(title, value);
                        }
                        menu = menu.item("Another Day…", "", Act::EditOperand(index));
                    }
                    kind => match kind.options() {
                        Some(options) => {
                            for option in options {
                                pick(&option.name, &option.name);
                            }
                        }
                        None => menu = menu.item("Value…", "", Act::EditOperand(index)),
                    },
                }
                menu = menu.separator();
            }
        }
        menu.when(list.len() > 1, |menu| {
            menu.entry(
                MenuEntry::item("Match All Filters").checked(!any),
                Act::Join(false),
            )
            .entry(
                MenuEntry::item("Match Any Filter").checked(any),
                Act::Join(true),
            )
            .separator()
        })
        .item("Remove Filter", "trash", Act::DropRule(index))
    }

    fn menu(
        &self,
        id: impl Into<SharedString>,
        child: impl IntoElement,
        build: impl Fn(&Self, &App) -> Menu<Act> + 'static,
        cx: &Context<Self>,
    ) -> native_gpui::NativeContextMenu {
        let entity = cx.entity();
        menu_on(
            id.into(),
            child,
            move |cx| build(entity.read(cx), cx),
            cx.listener(|records, act: &Act, window, cx| records.act(act, window, cx)),
        )
    }

    // ------------------------------------------------------------ drawing values

    fn show(&self, property: &Property, value: &Value, wrap: bool, cx: &App) -> AnyElement {
        let today = Stamp::today().date;
        let text = |text: String| {
            let line = div().min_w_0();
            let line = if wrap { line } else { line.truncate() };
            line.child(text).into_any_element()
        };
        let row = || {
            let row = div().flex().gap_1().min_w_0().overflow_hidden();
            if wrap { row.flex_wrap() } else { row }
        };
        match value {
            Value::Empty => div().into_any_element(),
            // In a column of them they are in the middle, and elsewhere where the text starts.
            Value::Checked(on) => div()
                .flex()
                .when(!wrap, |cell| cell.justify_center())
                .child(theme::tick("square", px(15.), *on))
                .into_any_element(),
            Value::Choice(_) | Value::Choices(_) => {
                // A rollup shows the choices of another database, whose colours it has not got.
                let options = property.kind.options();
                let color = |name: &str| {
                    let mut options = options.into_iter().flatten();
                    options.find(|option| option.name == name)?.color
                };
                row()
                    .children(value.items().iter().map(|name| tag(name, color(name))))
                    .into_any_element()
            }
            Value::Links(ids) => {
                let workspace = self.workspace(cx);
                row()
                    .children(ids.iter().filter_map(|id| {
                        let Some(node) = workspace.node(id) else {
                            let name = quire_core::links::dangling(id)?.to_owned();
                            return Some(div().text_color(theme::secondary()).child(name));
                        };
                        let shown = div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(crate::page::small_icon(node, workspace.root(), px(13.)))
                            .child(
                                div()
                                    .underline()
                                    .text_decoration_color(theme::label().opacity(0.3))
                                    .child(node.title().to_owned()),
                            );
                        Some(shown)
                    }))
                    .into_any_element()
            }
            Value::Files(files) => row()
                .children(files.iter().map(|file| {
                    tag(file.rsplit('/').next().unwrap_or(file), None)
                }))
                .into_any_element(),
            Value::Date(range) => text(range.label(today)),
            Value::Number(number) => text(match property.kind {
                PropertyKind::Number { format } => format.show(*number),
                _ => plain_number(*number),
            }),
            // A link from Obsidian to a page, which may or may not be there.
            Value::Text(words) if quire_core::links::dangling(words).is_some() => {
                text(quire_core::links::dangling(words).unwrap_or_default().to_owned())
            }
            Value::Text(words) => match property.kind {
                PropertyKind::Url | PropertyKind::Email | PropertyKind::Phone => div()
                    .min_w_0()
                    .truncate()
                    .text_color(theme::accent())
                    .child(words.clone())
                    .into_any_element(),
                _ => text(words.clone()),
            },
        }
    }

    /// Where a link in a cell leads, if it is one that is safe to open.
    fn address(property: &Property, value: &Value) -> Option<String> {
        let Value::Text(text) = value else {
            return None;
        };
        match property.kind {
            PropertyKind::Url if text.starts_with("https://") || text.starts_with("http://") => {
                Some(text.clone())
            }
            PropertyKind::Url if !text.contains(':') => Some(format!("https://{text}")),
            PropertyKind::Email => Some(format!("mailto:{text}")),
            PropertyKind::Phone => Some(format!("tel:{text}")),
            _ => None,
        }
    }

    fn cell(
        &self,
        row: &Row,
        property: &Property,
        place: usize,
        wrap: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let workspace = self.workspace(cx);
        let data = self.data(cx);
        let value = data.map(|data| value_of(workspace, data, row, property));
        let value = value.unwrap_or_default();
        let key = format!("{place}-{}-{}", row.id, property.id);
        let spot = Spot::Cell(row.id.clone(), property.id.clone(), place);
        let editing = self.editing.as_ref().filter(|editing| editing.spot == spot);
        let inline = editing.filter(|editing| editing.task == Task::Text);
        let content = match inline {
            Some(editing) => editing.field.clone().into_any_element(),
            None => self.show(property, &value, wrap, cx),
        };
        let address = Self::address(property, &value);
        let is_day = data.and_then(Database::day_property).is_some_and(|day| day.id == property.id);
        let (id, column) = (row.id.clone(), property.id.clone());
        div()
            .id(SharedString::from(format!("value-{key}")))
            .group(SharedString::from(key.clone()))
            .relative()
            .flex()
            .items_center()
            .size_full()
            .min_h(px(32.))
            .px_2()
            .when(inline.is_some(), |cell| {
                cell.bg(theme::paper())
                    .border_1()
                    .border_color(theme::accent())
                    .rounded_sm()
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(
                        matches!(property.kind, PropertyKind::Number { .. }) && !wrap,
                        |value| value.flex().justify_end(),
                    )
                    .when(is_day, |value| value.flex().items_center().gap(px(6.)))
                    .child(content)
                    .when(is_day, |value| value.children(timing::signs(row))),
            )
            .when_some(address, |cell, address| {
                cell.child(
                    div()
                        .id(SharedString::from(format!("go-{key}")))
                        .invisible()
                        .group_hover(SharedString::from(key), |style| style.visible())
                        .cursor(CursorStyle::PointingHand)
                        .child(theme::symbol(
                            "arrow.up.right.square",
                            px(14.),
                            SystemColor::ControlAccent,
                        ))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            cx.open_url(&address);
                        }),
                )
            })
            .when_some(
                editing.filter(|editing| editing.task != Task::Text),
                |cell, editing| cell.child(self.draw_popover(editing, &value, cx)),
            )
            .on_click(cx.listener(move |records, _, window, cx| {
                let open = records.editing.as_ref().is_some_and(|editing| editing.spot == spot);
                if !open {
                    records.edit_cell(&id, &column, place, window, cx);
                }
            }))
    }

    /// A small button of the system's, for what comes up over a cell.
    fn button(id: &'static str, title: &'static str) -> NativeButton {
        native_button(id, title).control_size(ControlSize::Small)
    }

    fn draw_popover(&self, editing: &Editing, value: &Value, cx: &Context<Self>) -> AnyElement {
        let field = div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(theme::inset())
            .child(editing.field.clone());
        // Dates have three buttons side by side.
        let dated = matches!(editing.task, Task::Date(_));
        let content = panel()
            .p_2()
            .w(px(if dated { 296. } else { 272. }))
            .cursor(CursorStyle::Arrow)
            // The menu of the row below is not that of what is in here.
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|records, _, _, cx| records.commit(cx)));
        let content = match &editing.task {
            Task::Options | Task::Links => {
                let picks = self.picks(cx);
                let empty = picks.is_empty();
                content.child(field).child(
                    div()
                        .id("picks")
                        .pt_1()
                        .max_h(px(280.))
                        .overflow_y_scroll()
                        .children(picks.into_iter().enumerate().map(|(index, pick)| {
                            let chosen = index == editing.index;
                            let picked = pick.clone();
                            let links = editing.task == Task::Links;
                            let name = pick.key.clone();
                            let property = match &editing.spot {
                                Spot::Cell(_, property, _) => property.clone(),
                                _ => String::new(),
                            };
                            let line = div()
                                .id(("pick", index))
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py(px(4.))
                                .rounded_md()
                                .cursor(CursorStyle::PointingHand)
                                .when(chosen, |row| row.bg(theme::hover()))
                                .hover(|style| style.bg(theme::hover()))
                                .when(pick.new, |row| {
                                    row.child(
                                        div().text_color(theme::secondary()).child("Create"),
                                    )
                                })
                                .children(pick.icon.as_deref().map(|own| {
                                    icon(own, self.workspace(cx).root(), px(14.))
                                }))
                                .child(if links {
                                    div().min_w_0().truncate().child(pick.title.clone())
                                } else {
                                    tag(&pick.title, pick.color)
                                })
                                .child(div().flex_1())
                                .when(pick.on, |row| {
                                    row.child(theme::symbol(
                                        "checkmark",
                                        px(12.),
                                        SystemColor::ControlAccent,
                                    ))
                                })
                                .on_click(cx.listener(move |records, _, window, cx| {
                                    cx.stop_propagation();
                                    records.pick(picked.clone(), window, cx);
                                }));
                            // Pages, and an option yet to be made, have nothing to change here.
                            let build = move |records: &Self, cx: &App| {
                                let kind = records.property(&property, cx).map(|p| &p.kind);
                                let mut options = kind.and_then(|kind| kind.options()).into_iter().flatten();
                                options
                                    .find(|option| option.name == name)
                                    .map(|option| Self::choice_menu(&property, option))
                                    .unwrap_or_default()
                            };
                            self.menu(format!("pick-menu-{index}"), line, build, cx)
                        }))
                        .when(empty, |list| {
                            list.child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .text_color(theme::secondary())
                                    .child("Type to make the first one"),
                            )
                        }),
                )
            }
            Task::Date(month) => content.child(field).child(self.draw_dates(editing, *month, cx)),
            Task::Files => {
                let Spot::Cell(row, property, _) = editing.spot.clone() else {
                    return div().into_any_element();
                };
                let root = self.workspace(cx).root().to_owned();
                let files = value.items().iter().enumerate().map(|(index, file)| {
                    let web = file.contains("://");
                    let open = file.clone();
                    let path = root.join(file);
                    let gone = file.clone();
                    let (row, property) = (row.clone(), property.clone());
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .py(px(3.))
                        .child(
                            div()
                                .id(("file", index))
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .cursor(CursorStyle::PointingHand)
                                .text_color(theme::accent())
                                .child(file.rsplit('/').next().unwrap_or(file).to_owned())
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    let safe =
                                        open.starts_with("https://") || open.starts_with("http://");
                                    if safe {
                                        cx.open_url(&open);
                                    } else if !web {
                                        cx.reveal_path(&path);
                                    }
                                }),
                        )
                        .child(
                            div()
                                .id(("unfile", index))
                                .cursor(CursorStyle::PointingHand)
                                .child(theme::symbol(
                                    "xmark.circle.fill",
                                    px(13.),
                                    SystemColor::TertiaryLabel,
                                ))
                                .on_click(cx.listener(move |records, _, _, cx| {
                                    cx.stop_propagation();
                                    let mut files =
                                        records.value(&row, &property, cx).items().to_vec();
                                    files.retain(|file| *file != gone);
                                    let value = if files.is_empty() {
                                        Value::Empty
                                    } else {
                                        Value::Files(files)
                                    };
                                    records.set(&row, &property, value, cx);
                                })),
                        )
                });
                let files: Vec<_> = files.collect();
                content.children(files).child(field).child(div().flex().pt_2().child(
                    Self::button("add-file", "Choose File…").on_click(cx.listener(
                        move |records, _, _, cx| {
                            cx.stop_propagation();
                            records.ask_for_files(row.clone(), property.clone(), cx);
                        },
                    )),
                ))
            }
            Task::Formula => {
                let text = editing.field.read(cx).text().to_owned();
                let Spot::Property(own) = &editing.spot else {
                    return div().into_any_element();
                };
                content.w(px(420.)).child(field).child(self.try_formula(own, &text, cx)).child(
                    div().flex().justify_end().pt_1().child(
                        Self::button("done", "Done").on_click(cx.listener(|records, _, _, cx| {
                            cx.stop_propagation();
                            records.commit(cx);
                        })),
                    ),
                )
            }
            _ => content.child(field),
        };
        below(content.into_any_element())
    }

    /// What the formula being typed gives for the row that is open, or else the first, or what is wrong with it.
    fn try_formula(&self, own: &str, source: &str, cx: &App) -> Div {
        let workspace = self.workspace(cx);
        let open = |row: &&Row| self.only.as_ref().is_none_or(|only| row.id == *only);
        let row = workspace.all_rows(&self.database).find(open);
        let line = div().px_2().pt_2().text_size(px(12.));
        let (Some(data), Some(row)) = (self.data(cx), row) else {
            return line;
        };
        let look_up = |name: &str| {
            let property = data.properties.iter().find(|property| property.name == name)?;
            if property.id == own {
                // It cannot be made of itself.
                return None;
            }
            Some(value_of(workspace, data, row, property))
        };
        match formula::evaluate(source, &look_up) {
            Ok(value) => line.text_color(theme::secondary()).child(format!(
                "{}: {}",
                title_of(row),
                formula::show(&value, Stamp::today().date)
            )),
            Err(error) => line
                .text_color(theme::alarm())
                .child(error.to_string()),
        }
    }

    fn draw_dates(&self, editing: &Editing, month: NaiveDate, cx: &Context<Self>) -> AnyElement {
        let range = date(editing.field.read(cx).text());
        let today = Stamp::today().date;
        let arrow = |id: &'static str, symbol: &'static str, forward: bool| {
            div()
                .id(id)
                .p_1()
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .child(theme::symbol(symbol, px(11.), SystemColor::SecondaryLabel))
                .on_click(cx.listener(move |records, _, _, cx| {
                    cx.stop_propagation();
                    let to = if forward {
                        month.checked_add_months(Months::new(1))
                    } else {
                        month.checked_sub_months(Months::new(1))
                    };
                    if let (Some(editing), Some(to)) = (&mut records.editing, to) {
                        editing.task = Task::Date(to);
                    }
                    cx.notify();
                }))
        };
        let weeks = month_grid(month.year(), month.month());
        let days = weeks.into_iter().enumerate().map(|(index, week)| {
            div().flex().children(week.into_iter().map(|day| {
                let start = range.is_some_and(|range| range.start.date == day);
                let end = range.is_some_and(|range| range.last_day() == day);
                let within = range.is_some_and(|range| range.covers(day));
                div()
                    .id(SharedString::from(format!("day-{index}-{day}")))
                    .flex_1()
                    .h(px(28.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .rounded_md()
                    .hover(|style| style.bg(theme::hover()))
                    .when(day.month() != month.month(), |cell| {
                        cell.text_color(theme::tertiary())
                    })
                    .when(day == today, |cell| {
                        cell.text_color(theme::accent())
                            .font_weight(FontWeight::BOLD)
                    })
                    .when(within, |cell| cell.bg(theme::accent().opacity(0.2)))
                    .when(start || end, |cell| {
                        cell.bg(theme::accent()).text_color(gpui::white())
                    })
                    .child(day.day().to_string())
                    .on_click(cx.listener(move |records, _: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        records.pick_day(day, window, cx);
                    }))
            }))
        });
        let ranged = range.is_some_and(|range| range.end.is_some());
        let timed = range.is_some_and(|range| range.start.time.is_some());
        div()
            .pt_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .px_1()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(month.format("%B %Y").to_string()),
                    )
                    .child(arrow("earlier", "chevron.left", false))
                    .child(arrow("later", "chevron.right", true)),
            )
            .child(
                div()
                    .flex()
                    .py_1()
                    .text_size(px(10.))
                    .text_color(theme::secondary())
                    .children(["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].map(|day| {
                        div().flex_1().flex().justify_center().child(day)
                    })),
            )
            .children(days)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pt_1()
                    .child(
                        Self::button(
                            "range",
                            if ranged {
                                "Remove End Date"
                            } else {
                                "Add End Date"
                            },
                        )
                        .on_click(cx.listener(|records, _, _, cx| {
                            cx.stop_propagation();
                            records.toggle_end(cx);
                        })),
                    )
                    .child(
                        Self::button("time", if timed { "Remove Time" } else { "Add Time" })
                            .on_click(cx.listener(|records, _, window, cx| {
                                cx.stop_propagation();
                                records.toggle_time(window, cx);
                            })),
                    )
                    .child(Self::button("clear", "Clear").on_click(cx.listener(
                        |records, _, window, cx| {
                            cx.stop_propagation();
                            if let Some(editing) = &records.editing {
                                let field = editing.field.clone();
                                field.update(cx, |field, cx| field.set_text("", cx));
                            }
                            records.commit(cx);
                            window.focus(&records.focus, cx);
                        },
                    ))),
            )
            .children(self.draw_timing(editing, timed, cx))
            .into_any_element()
    }

    /// What else there is to say about the day a row is due by.
    fn draw_timing(&self, editing: &Editing, timed: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let Spot::Cell(id, property, _) = &editing.spot else {
            return None;
        };
        let workspace = self.workspace(cx);
        let row = &workspace.node(id)?.row;
        if self.data(cx)?.day_property()?.id != *property {
            return None;
        }
        let (_, doable) = timing::fits(workspace, id);
        // A menu that opens as that of a right click has AutoFill in it, as the keys go to the date.
        let line = |key: &'static str, symbol: &'static str, name: &'static str, now: String, menu: Menu<Timing>| {
            let menu = Rc::new(menu);
            let id = id.clone();
            let place = Rc::new(Cell::new(Bounds::default()));
            let placed = place.clone();
            div()
                .id(key)
                .flex()
                .items_center()
                .gap(px(7.))
                .px(px(6.))
                .h(px(28.))
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .child(div().w(px(16.)).child(theme::symbol(symbol, px(12.), SystemColor::SecondaryLabel)))
                .child(div().flex_1().child(name))
                .child(
                    div()
                        .relative()
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(canvas(move |bounds, _, _| placed.set(bounds), |_, _, _, _| ()).absolute().size_full())
                        .child(div().text_color(theme::secondary()).child(now))
                        .child(theme::symbol("chevron.up.chevron.down", px(9.), SystemColor::SecondaryLabel)),
                )
                .on_click(cx.listener(move |_, _, window, cx| {
                    let (menu, id, place) = (menu.clone(), id.clone(), place.get());
                    cx.spawn_in(window, async move |records, cx| {
                        let picked = drop_down::ask(&menu.entries, place);
                        let Some(Some(timing)) = picked.and_then(|row| menu.picks.get(row)) else {
                            return;
                        };
                        let act = Act::Timing(id, *timing);
                        records.update_in(cx, |records, window, cx| records.act(&act, window, cx)).ok();
                    })
                    .detach();
                }))
        };
        let (remind, repeat) = (row.remind, row.repeat);
        let never = || "Never".to_owned();
        let remind = line(
            "remind",
            "bell",
            "Remind Me",
            remind.map_or_else(never, |own| own.label(timed)),
            timing::remind_menu(remind, timed, |timing| timing),
        );
        let repeat = doable.then(|| {
            let menu = timing::repeat_menu(repeat, |timing| timing);
            line("repeat", "repeat", "Repeat", repeat.map_or_else(never, Repeat::label), menu)
        });
        let lines = div()
            .mt_2()
            .pt_1()
            .border_t_1()
            .border_color(theme::separator())
            .child(remind)
            .children(repeat);
        Some(lines.into_any_element())
    }

    fn pick_day(&mut self, day: NaiveDate, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let field = editing.field.clone();
        let old = date(field.read(cx).text());
        let range = match old {
            // With an end, a click later than the start moves that; any other starts afresh.
            Some(DateRange {
                start,
                end: Some(end),
            }) if day >= start.date => DateRange {
                start,
                end: Some(Stamp {
                    date: day,
                    time: end.time,
                }),
            },
            Some(DateRange { start, end }) => DateRange {
                start: Stamp {
                    date: day,
                    time: start.time,
                },
                end,
            },
            None => DateRange::on(Stamp::day(day)),
        };
        let text = as_typed(&PropertyKind::Date, &Value::Date(range));
        field.update(cx, |field, cx| field.set_text(&text, cx));
        if range.end.is_none() {
            self.commit(cx);
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn toggle_end(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let field = editing.field.clone();
        let range = date(field.read(cx).text()).unwrap_or(DateRange::on(Stamp::today()));
        let end = match range.end {
            Some(_) => None,
            None => Some(Stamp {
                date: range.start.date + Days::new(1),
                time: range.start.time,
            }),
        };
        let range = DateRange {
            start: range.start,
            end,
        };
        let text = as_typed(&PropertyKind::Date, &Value::Date(range));
        field.update(cx, |field, cx| field.set_text(&text, cx));
        cx.notify();
    }

    fn toggle_time(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let field = editing.field.clone();
        let old = date(field.read(cx).text()).unwrap_or(DateRange::on(Stamp::today()));
        let range = time_toggled(old);
        let text = as_typed(&PropertyKind::Date, &Value::Date(range));
        let start = stamp_as_typed(range.start).len();
        field.update(cx, |field, cx| {
            field.set_text(&text, cx);
            // The time is only a first guess, so it is selected for another to be typed over it.
            if range.start.time.is_some() {
                field.select(stamp_as_typed(Stamp::day(range.start.date)).len() + 1..start, cx);
            }
        });
        window.focus(&field.focus_handle(cx), cx);
        cx.notify();
    }

    // ------------------------------------------------------------ drawing views

    /// The popover of a property, a rule or a view, if that is what is being edited.
    fn popover_at(&self, spot: &Spot, cx: &Context<Self>) -> Option<AnyElement> {
        let editing = self.editing.as_ref()?;
        (editing.spot == *spot).then(|| self.draw_popover(editing, &Value::Empty, cx))
    }

    fn draw_bar(&self, data: &Database, view: &View, cx: &Context<Self>) -> AnyElement {
        let tabs = data.views.iter().map(|other| {
            let on = other.id == view.id;
            let id = other.id.clone();
            let menu = other.id.clone();
            let color = if on {
                SystemColor::Label
            } else {
                SystemColor::SecondaryLabel
            };
            let tab = div()
                .id(SharedString::from(format!("tab-{id}")))
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(9.))
                .py(px(4.))
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .when(on, |tab| {
                    tab.bg(theme::label().opacity(0.08))
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!on, |tab| {
                    tab.text_color(theme::secondary())
                        .hover(|style| style.bg(theme::hover()))
                })
                .child(theme::symbol(other.layout.symbol(), px(12.), color))
                .child(other.name.clone())
                .on_click(cx.listener(move |records, _, _, cx| {
                    records.use_view(id.clone(), cx);
                }));
            div()
                .relative()
                .child(self.menu(
                    format!("tab-menu-{menu}"),
                    tab,
                    {
                        let menu = menu.clone();
                        move |records, cx| records.view_menu(&menu, cx)
                    },
                    cx,
                ))
                .children(self.popover_at(&Spot::View(menu), cx))
        });
        let tool = |symbol: &'static str| {
            div()
                .p(px(5.))
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .child(theme::symbol(symbol, px(14.), SystemColor::SecondaryLabel))
        };
        let more = self
            .menu(
                "add-view",
                tool("plus"),
                |_, _| {
                    Menu::new().each(Layout::ALL, |menu, layout| {
                        menu.item(layout.label(), layout.symbol(), Act::AddView(layout))
                    })
                },
                cx,
            )
            .opens_on_click();
        let options = self
            .menu(
                "view-options",
                tool("slider.horizontal.3"),
                |records, cx| records.options_menu(cx),
                cx,
            )
            .opens_on_click();
        let table = view.layout == Layout::Table;
        let half = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .py(px(4.))
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(gpui::white().opacity(0.14)))
        };
        div()
            .flex()
            .items_center()
            .gap_1()
            .pb_1()
            // More views than fit scroll sideways, and what is right of them stays.
            .child(
                div()
                    .id("tabs")
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap_1()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .children(tabs.map(|tab| tab.flex_none().whitespace_nowrap())),
            )
            .child(div().flex_none().child(more))
            .child(div().flex_1())
            .child(options)
            .child(
                div()
                    .ml_1()
                    .flex()
                    .flex_none()
                    .overflow_hidden()
                    .rounded_full()
                    .bg(theme::accent())
                    .text_color(gpui::white())
                    .font_weight(FontWeight::MEDIUM)
                    .child(
                        half("new-row")
                            .pl(px(12.))
                            .pr(px(7.))
                            .child("New")
                            .on_click(cx.listener(move |records, _, window, cx| {
                                records.add_row(Vec::new(), !table, window, cx);
                            })),
                    )
                    .child(div().w(px(1.)).my(px(6.)).bg(gpui::white().opacity(0.35)))
                    .child(
                        self.menu(
                            "new-from",
                            half("new-from-half")
                                .h_full()
                                .pl(px(6.))
                                .pr(px(9.))
                                .child(theme::symbol_white("chevron.down", px(9.))),
                            |records, cx| records.template_menu(cx),
                            cx,
                        )
                        .opens_on_click(),
                    ),
            )
            .into_any_element()
    }

    fn draw_rules(&self, data: &Database, view: &View, cx: &Context<Self>) -> Option<AnyElement> {
        let list = rules(&view.filter);
        let base = rules(&data.filter);
        if list.is_empty() && base.is_empty() && view.sorts.is_empty() {
            return None;
        }
        let workspace = self.workspace(cx);
        let chip = |symbol: &'static str, text: String| {
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(9.))
                .py(px(3.))
                .rounded_full()
                .bg(theme::accent().opacity(0.13))
                .text_size(px(12.))
                .cursor(CursorStyle::PointingHand)
                .child(theme::symbol(symbol, px(10.), SystemColor::ControlAccent))
                .child(text)
        };
        let sorts = view.sorts.iter().enumerate().filter_map(|(index, sort)| {
            let property = data.property(&sort.property)?;
            let symbol = if sort.descending {
                "arrow.down"
            } else {
                "arrow.up"
            };
            Some(
                self.menu(
                    format!("sort-{index}"),
                    chip(symbol, property.name.clone()),
                    move |_, _| {
                        Menu::new()
                            .item("Reverse Order", "arrow.up.arrow.down", Act::FlipSort(index))
                            .item("Remove Sort", "trash", Act::DropSort(index))
                    },
                    cx,
                )
                .opens_on_click()
                .into_any_element(),
            )
        });
        let words = |rule: &Filter| -> String {
            let text = match rule {
                Filter::Rule {
                    property,
                    test,
                    operand,
                } => match data.property(property) {
                    Some(property) => {
                        let shown = match &property.kind {
                            _ if !test.needs_operand() => String::new(),
                            _ if operand.is_empty() => "…".into(),
                            PropertyKind::Checkbox if operand == "true" => "checked".into(),
                            PropertyKind::Checkbox => "unchecked".into(),
                            PropertyKind::Relation { .. } => workspace
                                .node(operand)
                                .map_or("…", Node::title)
                                .to_owned(),
                            _ => operand.clone(),
                        };
                        format!("{} {} {shown}", property.name, test.label(&property.kind))
                    }
                    None => "A property that is gone".into(),
                },
                Filter::All(inner) | Filter::Any(inner) => format!("{} rules", inner.len()),
                Filter::Expression(source) => source.replace('\n', " "),
            };
            text.trim().to_owned()
        };
        // Obsidian has filters for a whole base, which cannot be made here, only removed.
        let base = base.iter().enumerate().map(|(index, rule)| {
            self.menu(
                format!("base-rule-{index}"),
                chip("line.3.horizontal.decrease.circle", format!("All views: {}", words(rule))),
                move |_, _| Menu::new().item("Remove Filter", "trash", Act::DropBaseRule(index)),
                cx,
            )
            .opens_on_click()
            .into_any_element()
        });
        let rules = list.iter().enumerate().map(|(index, rule)| {
            div()
                .relative()
                .child(
                    self.menu(
                        format!("rule-{index}"),
                        chip("line.3.horizontal.decrease", words(rule)),
                        move |records, cx| records.rule_menu(index, cx),
                        cx,
                    )
                    .opens_on_click(),
                )
                .children(self.popover_at(&Spot::Rule(index), cx))
                .into_any_element()
        });
        let any = matches!(view.filter, Filter::Any(_)) && list.len() > 1;
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .pb_2()
                .children(sorts)
                .children(base)
                .when(any, |bar| {
                    bar.child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::secondary())
                            .child("Any of"),
                    )
                })
                .children(rules)
                .into_any_element(),
        )
    }

    fn width(&self, view: &View, property: &Property) -> Pixels {
        let usual = if property.kind == PropertyKind::Title {
            280.
        } else {
            170.
        };
        let own = match &self.width {
            Some((id, width)) if *id == property.id => Some(*width),
            _ => view.widths.get(&property.id).copied(),
        };
        px(own.unwrap_or(usual).clamp(60., 1200.))
    }

    fn open_button(&self, key: String, row: &str, cx: &Context<Self>) -> Stateful<Div> {
        let id = row.to_owned();
        div()
            .id(SharedString::from(key))
            .flex()
            .items_center()
            .gap_1()
            .px(px(6.))
            .py(px(2.))
            .rounded_md()
            .bg(theme::paper())
            .border_1()
            .border_color(theme::separator())
            .shadow_sm()
            .text_size(px(11.))
            .text_color(theme::secondary())
            .cursor(CursorStyle::PointingHand)
            .child("Open")
            .on_click(cx.listener(move |records, _, _, cx| {
                cx.stop_propagation();
                records.commit(cx);
                cx.emit(RecordsEvent::Open(id.clone()));
            }))
    }

    fn draw_table(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        group: Option<(&str, &Value)>,
        place: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let workspace = self.workspace(cx);
        let shown: Vec<&Property> = data.shown(view).collect();
        let line = theme::separator();
        let is_title = |property: &&Property| property.kind == PropertyKind::Title;
        // The names stay in sight. Without them, nothing does.
        let before = shown.iter().take_while(|property| !is_title(property));
        let left = before.fold(px(0.), |sum, property| sum + self.width(view, property));
        let title = shown.iter().copied().find(is_title);
        let names = Column {
            scroll: self.across.clone(),
            left,
            width: title.map_or(px(0.), |property| self.width(view, property)),
        };
        let place_cell = |property: &&Property, cell: Div| {
            if is_title(property) { names.hold(cell) } else { names.beside(cell) }
        };
        let head = shown.iter().map(|property| {
            let id = property.id.clone();
            let grip = property.id.clone();
            let width = self.width(view, property);
            let label = div()
                .flex()
                .items_center()
                .gap(px(6.))
                .w_full()
                .h(px(31.))
                .px_2()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .child(theme::symbol(
                    property.kind.symbol(),
                    px(12.),
                    SystemColor::SecondaryLabel,
                ))
                .child(div().min_w_0().truncate().child(property.name.clone()));
            let cell = div()
                .relative()
                .flex_none()
                .w(width)
                .border_r_1()
                .border_color(line)
                .child(
                    self.menu(
                        format!("head-{place}-{id}"),
                        label,
                        {
                            let id = id.clone();
                            move |records, cx| records.property_menu(&id, cx)
                        },
                        cx,
                    )
                    .opens_on_click(),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("grip-{place}-{grip}")))
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(-4.))
                        .w(px(8.))
                        .occlude()
                        .cursor(CursorStyle::ResizeLeftRight)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |records, event: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                records.resize =
                                    Some((grip.clone(), event.position.x, f32::from(width)));
                            }),
                        ),
                )
                .children(
                    (place == 0)
                        .then(|| self.popover_at(&Spot::Property(id), cx))
                        .flatten(),
                );
            place_cell(property, cell)
        });
        let add = self
            .menu(
                format!("add-property-{place}"),
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size_full()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(theme::hover()))
                    .child(theme::symbol("plus", px(12.), SystemColor::SecondaryLabel)),
                |records, cx| records.kinds(cx, Act::Add),
                cx,
            )
            .opens_on_click();
        let sorted = !view.sorts.is_empty();
        let from = group.map(|(_, value)| value.clone());
        let lines = rows.iter().take(self.limit).map(|row| {
            let key = format!("row-{place}-{}", row.id);
            let own = workspace.node(&row.id).and_then(|node| node.look.icon.clone());
            let menu = row.id.clone();
            let before = row.id.clone();
            let body = workspace.node(&row.id).is_some_and(|node| !node.body.trim().is_empty());
            let cells = shown.iter().map(|property| {
                let title = property.kind == PropertyKind::Title;
                let cell = self.cell(row, property, place, false, cx);
                let cell = div()
                    .relative()
                    .flex()
                    .items_center()
                    .flex_none()
                    .w(self.width(view, property))
                    .border_r_1()
                    .border_color(line)
                    .when(title, |cell| {
                        let shown = match &own {
                            Some(own) => icon(own, workspace.root(), px(15.)),
                            // A sheet with lines on it, if there is something on the page.
                            None => theme::symbol(
                                if body { "doc.text" } else { "doc" },
                                px(13.),
                                SystemColor::TertiaryLabel,
                            ),
                        };
                        cell.pl_2()
                            .font_weight(FontWeight::MEDIUM)
                            .child(shown)
                    })
                    .child(cell.flex_1().min_w_0())
                    .when(title, |cell| {
                        cell.child(
                            div()
                                .absolute()
                                .right_1()
                                .invisible()
                                .group_hover(SharedString::from(key.clone()), |s| s.visible())
                                .child(self.open_button(format!("open-{key}"), &row.id, cx)),
                        )
                    });
                place_cell(property, cell)
            });
            let cells: Vec<_> = cells.collect();
            let line = div()
                .id(SharedString::from(key.clone()))
                .group(SharedString::from(key.clone()))
                .flex()
                .border_b_1()
                .border_color(line)
                .hover(|style| style.bg(theme::label().opacity(0.025)))
                .children(cells)
                .on_drag(DraggedRow::new(row, from.clone()), |dragged, _, _, cx| {
                    cx.new(|_| dragged.clone())
                })
                .when(!sorted && group.is_none(), |line| {
                    line.drag_over::<DraggedRow>(|style, _, _, _| {
                        style.border_t_2().border_color(theme::accent())
                    })
                    .on_drop(cx.listener(move |records, dragged: &DraggedRow, _, cx| {
                        records.drop_before(dragged, &before, cx);
                    }))
                });
            self.menu(
                format!("menu-{key}"),
                line,
                move |records, cx| records.row_menu(&menu, cx),
                cx,
            )
        });
        let lines: Vec<_> = lines.collect();
        let more = rows.len().saturating_sub(self.limit);
        let with: Vec<(String, Value)> = group
            .into_iter()
            .map(|(property, value)| (property.to_owned(), value.clone()))
            .collect();
        let foot = shown.iter().map(|property| {
            let id = property.id.clone();
            let calculation = view.calculations.get(&property.id).copied();
            let result = calculation.map(|calculation| {
                let values: Vec<Value> = rows
                    .iter()
                    .map(|row| value_of(workspace, data, row, property))
                    .collect();
                let result = calculation.over(&values);
                let sums = matches!(
                    calculation,
                    Calculation::Sum
                        | Calculation::Average
                        | Calculation::Median
                        | Calculation::Min
                        | Calculation::Max
                        | Calculation::Range
                );
                let text = match (&result, &property.kind) {
                    (Value::Number(number), PropertyKind::Number { format }) if sums => {
                        format.show(*number)
                    }
                    (Value::Number(number), _) if calculation == Calculation::PercentFilled => {
                        NumberFormat::Percent.show((number * 1000.).round() / 1000.)
                    }
                    _ => formula::show(&result, Stamp::today().date),
                };
                (calculation.label(), text)
            });
            let label = div()
                .flex()
                .justify_end()
                .items_baseline()
                .gap(px(5.))
                .w_full()
                .h(px(28.))
                .px_2()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .text_size(px(11.))
                .text_color(theme::secondary());
            let label = match result {
                Some((name, text)) => label.child(name).child(
                    div()
                        .text_size(TEXT)
                        .text_color(theme::label())
                        .child(text),
                ),
                None => label
                    .invisible()
                    .group_hover(SharedString::from(format!("foot-{place}")), |s| s.visible())
                    .child("Calculate"),
            };
            let cell = div().flex_none().w(self.width(view, property)).child(
                self.menu(
                    format!("foot-{place}-{id}"),
                    label,
                    move |records, cx| {
                        let Some(view) = records.current(cx) else {
                            return Menu::new();
                        };
                        let now = view.calculations.get(&id).copied();
                        let none = MenuEntry::item("None").checked(now.is_none());
                        Menu::new()
                            .entry(none, Act::Calculate(id.clone(), None))
                            .each(Calculation::ALL.into_iter().skip(1), |menu, way| {
                                let entry = MenuEntry::item(way.label()).checked(now == Some(way));
                                menu.entry(entry, Act::Calculate(id.clone(), Some(way)))
                            })
                    },
                    cx,
                )
                .opens_on_click(),
            );
            place_cell(property, cell)
        });
        let foot: Vec<_> = foot.collect();
        div()
            .id(SharedString::from(format!("table-{place}")))
            .w_full()
            .overflow_x_scroll()
            // Scrolling down is for the page around it, and is not to move this sideways.
            .restrict_scroll_to_axis()
            // The groups of a view go together.
            .track_scroll(&self.across)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_full()
                    .w(shown
                        .iter()
                        .fold(px(40.), |sum, property| sum + self.width(view, property)))
                    .child(
                        div()
                            .flex()
                            .border_t_1()
                            .border_b_1()
                            .border_color(line)
                            .text_size(px(12.))
                            .text_color(theme::secondary())
                            .children(head)
                            .child(names.beside(div().w(px(38.)).h(px(31.)).child(add))),
                    )
                    .children(lines)
                    .when(more > 0, |table| {
                        table.child(
                            native_button(SharedString::from(format!("more-{place}")), "Show More").on_click(
                                cx.listener(|records, _, _, cx| {
                                    records.limit += FIRST * 5;
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("new-{place}")))
                            .flex()
                            .items_center()
                            .h(px(32.))
                            .px_2()
                            .cursor(CursorStyle::PointingHand)
                            .hover(|style| style.bg(theme::hover()))
                            .text_color(theme::secondary())
                            .child(
                                Column { left: px(0.), ..names.clone() }.hold(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(theme::symbol("plus", px(11.), SystemColor::SecondaryLabel))
                                        .child("New"),
                                ),
                            )
                            .on_click(cx.listener(move |records, _, window, cx| {
                                records.add_row(with.clone(), false, window, cx);
                            })),
                    )
                    .child(
                        div()
                            .group(SharedString::from(format!("foot-{place}")))
                            .flex()
                            .children(foot),
                    ),
            )
            .into_any_element()
    }

    /// The properties under the title of a card: those that are shown and not empty.
    fn facts(
        &self,
        data: &Database,
        view: &View,
        row: &Row,
        except: Option<&str>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let workspace = self.workspace(cx);
        data.shown(view)
            .filter(|property| property.kind != PropertyKind::Title)
            .filter(|property| except != Some(property.id.as_str()))
            .filter_map(|property| {
                let value = value_of(workspace, data, row, property);
                let bare = value == Value::Checked(false) || value.is_empty();
                (!bare).then(|| self.show(property, &value, true, cx))
            })
            .collect()
    }

    fn card(
        &self,
        data: &Database,
        view: &View,
        row: &Row,
        group: Option<(&str, &Value)>,
        place: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let workspace = self.workspace(cx);
        let node = workspace.node(&row.id);
        let key = format!("card-{place}-{}", row.id);
        let own = node.and_then(|node| node.look.icon.clone());
        let picture = (view.layout == Layout::Gallery).then(|| self.preview(node, cx));
        let facts = self.facts(data, view, row, group.map(|(id, _)| id), cx);
        let (open, menu) = (row.id.clone(), row.id.clone());
        let card = div()
            .id(SharedString::from(key.clone()))
            .rounded_lg()
            .overflow_hidden()
            .bg(theme::label().opacity(0.035))
            .border_1()
            .border_color(theme::separator())
            .hover(|style| style.bg(theme::label().opacity(0.065)))
            .cursor(CursorStyle::PointingHand)
            .children(picture)
            .child(
                div()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .font_weight(FontWeight::MEDIUM)
                            .children(own.map(|own| icon(&own, workspace.root(), px(16.))))
                            .child(
                                div()
                                    .min_w_0()
                                    .when(row.title.is_empty(), |title| {
                                        title.text_color(theme::tertiary())
                                    })
                                    .child(title_of(row).to_owned()),
                            ),
                    )
                    .when(!facts.is_empty(), |card| {
                        card.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.))
                                .text_size(px(12.))
                                .text_color(theme::secondary())
                                .children(facts),
                        )
                    }),
            )
            .on_drag(
                DraggedRow::new(row, group.map(|(_, value)| value.clone())),
                |dragged, _, _, cx| cx.new(|_| dragged.clone()),
            )
            .on_click(cx.listener(move |records, _, _, cx| {
                records.commit(cx);
                cx.emit(RecordsEvent::Open(open.clone()));
            }));
        self.menu(
            format!("menu-{key}"),
            card,
            move |records, cx| records.row_menu(&menu, cx),
            cx,
        )
        .into_any_element()
    }

    /// The top of a gallery's card: the cover, the first picture, or the first words.
    fn preview(&self, node: Option<&Node>, cx: &App) -> AnyElement {
        let root = self.workspace(cx).root();
        let frame = div()
            .w_full()
            .h(px(128.))
            .overflow_hidden()
            .bg(theme::inset())
            .border_b_1()
            .border_color(theme::separator());
        let Some(node) = node else {
            return frame.into_any_element();
        };
        let picture = |path: &str| {
            let shown = if path.contains("://") {
                img(SharedString::from(path.to_owned()))
            } else {
                img(root.join(path))
            };
            shown.size_full().object_fit(ObjectFit::Cover)
        };
        if let Some(cover) = &node.look.cover {
            return match cover.strip_prefix("color:").and_then(Color::parse) {
                Some(color) => frame.bg(theme::ink(color).opacity(0.5)),
                None => frame.child(picture(cover)),
            }
            .into_any_element();
        }
        // Reading only the start keeps long pages from slowing the gallery down.
        let start: String = node.body.lines().take(12).collect::<Vec<_>>().join("\n");
        let blocks = quire_core::markdown::read(&start);
        let first = blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Image { source, .. } => Some(source.clone()),
            _ => None,
        });
        if let Some(source) = first {
            return frame.child(picture(&source)).into_any_element();
        }
        let words = blocks
            .iter()
            .map(|block| block.text.as_str())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        frame
            .p(px(10.))
            .text_size(px(10.))
            .line_height(px(15.))
            .text_color(theme::secondary())
            .child(words)
            .into_any_element()
    }

    fn group_title(&self, group: &Group, property: &Property, cx: &App) -> AnyElement {
        match &group.value {
            Value::Links(_) => self.show(property, &group.value, false, cx),
            Value::Date(range) => div()
                .child(range.start.label(Stamp::today().date))
                .into_any_element(),
            Value::Empty => div()
                .text_color(theme::secondary())
                .child(group.title.clone())
                .into_any_element(),
            _ => tag(&group.title, group.color).into_any_element(),
        }
    }

    fn draw_board(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(property) = data.group_property(view) else {
            return self.hint("Choose a property to group by in the view's options.");
        };
        let groups = data.group(self.workspace(cx), property, rows);
        let columns = groups.iter().enumerate().map(|(place, group)| {
            let with = vec![(property.id.clone(), group.value.clone())];
            let new = with.clone();
            let (id, value) = (property.id.clone(), group.value.clone());
            let cards = group.rows.iter().take(self.limit).map(|index| {
                let at = Some((property.id.as_str(), &group.value));
                self.card(data, view, rows[*index], at, place, cx)
            });
            let plus = |key: String| {
                div()
                    .id(SharedString::from(key))
                    .cursor(CursorStyle::PointingHand)
                    .rounded_md()
                    .hover(|style| style.bg(theme::hover()))
            };
            div()
                .id(SharedString::from(format!("column-{place}")))
                .flex_none()
                .w(px(252.))
                .flex()
                .flex_col()
                .gap(px(7.))
                .p(px(7.))
                .rounded_xl()
                .bg(group
                    .color
                    .map_or(theme::label().opacity(0.025), |color| {
                        theme::ink(color).opacity(0.07)
                    }))
                .drag_over::<DraggedRow>(|style, _, _, _| style.bg(theme::accent().opacity(0.14)))
                .on_drop(cx.listener(move |records, dragged: &DraggedRow, _, cx| {
                    records.drop_in_group(dragged, &id, &value, cx);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .child(self.group_title(group, property, cx))
                        .child(
                            div()
                                .text_color(theme::secondary())
                                .child(group.rows.len().to_string()),
                        )
                        .child(div().flex_1())
                        .child(
                            plus(format!("plus-{place}"))
                                .p_1()
                                .child(theme::symbol(
                                    "plus",
                                    px(11.),
                                    SystemColor::SecondaryLabel,
                                ))
                                .on_click(cx.listener(move |records, _, window, cx| {
                                    records.add_row(with.clone(), true, window, cx);
                                })),
                        ),
                )
                .children(cards)
                .child(
                    plus(format!("new-{place}"))
                        .px_2()
                        .py_1()
                        .text_color(theme::secondary())
                        .child("+ New")
                        .on_click(cx.listener(move |records, _, window, cx| {
                            records.add_row(new.clone(), true, window, cx);
                        })),
                )
        });
        div()
            .id("board")
            .w_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&self.across)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .children(columns.collect::<Vec<_>>()),
            )
            .into_any_element()
    }

    fn draw_list(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        group: Option<(&str, &Value)>,
        place: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let workspace = self.workspace(cx);
        let lines = rows.iter().take(self.limit).map(|row| {
            let node = workspace.node(&row.id);
            let key = format!("item-{place}-{}", row.id);
            let (open, menu) = (row.id.clone(), row.id.clone());
            let line = div()
                .id(SharedString::from(key.clone()))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(6.))
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .children(node.map(|node| crate::page::small_icon(node, workspace.root(), px(15.))))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title_of(row).to_owned()),
                )
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_3()
                        .text_size(px(12.))
                        .text_color(theme::secondary())
                        .children(self.facts(data, view, row, group.map(|(id, _)| id), cx)),
                )
                .on_click(cx.listener(move |records, _, _, cx| {
                    records.commit(cx);
                    cx.emit(RecordsEvent::Open(open.clone()));
                }));
            self.menu(
                format!("menu-{key}"),
                line,
                move |records, cx| records.row_menu(&menu, cx),
                cx,
            )
        });
        let with: Vec<(String, Value)> = group
            .into_iter()
            .map(|(property, value)| (property.to_owned(), value.clone()))
            .collect();
        div()
            .flex()
            .flex_col()
            .children(lines.collect::<Vec<_>>())
            .child(
                div()
                    .id(SharedString::from(format!("new-{place}")))
                    .px_2()
                    .py(px(6.))
                    .rounded_md()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(theme::hover()))
                    .text_color(theme::secondary())
                    .child("+ New")
                    .on_click(cx.listener(move |records, _, window, cx| {
                        records.add_row(with.clone(), true, window, cx);
                    })),
            )
            .into_any_element()
    }

    /// A table or a list, whole or once for each group.
    fn draw_grouped(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let draw = |rows: &[&Row], group: Option<(&str, &Value)>, place| {
            if view.layout == Layout::Table {
                self.draw_table(data, view, rows, group, place, cx)
            } else {
                self.draw_list(data, view, rows, group, place, cx)
            }
        };
        let Some(property) = data.group_property(view) else {
            return draw(rows, None, 0);
        };
        let groups = data.group(self.workspace(cx), property, rows);
        let sections = groups.iter().enumerate().map(|(place, group)| {
            let key = group.title.clone();
            let folded = self.folded.contains(&key);
            let inner: Vec<&Row> = group.rows.iter().map(|index| rows[*index]).collect();
            div()
                .pb_3()
                .child(
                    div()
                        .id(SharedString::from(format!("group-{place}")))
                        .flex()
                        .items_center()
                        .gap_2()
                        .py_1()
                        .cursor(CursorStyle::PointingHand)
                        .child(theme::symbol(
                            if folded { "chevron.right" } else { "chevron.down" },
                            px(10.),
                            SystemColor::SecondaryLabel,
                        ))
                        .child(self.group_title(group, property, cx))
                        .child(
                            div()
                                .text_color(theme::secondary())
                                .child(group.rows.len().to_string()),
                        )
                        .on_click(cx.listener(move |records, _, _, cx| {
                            if !records.folded.remove(&key) {
                                records.folded.insert(key.clone());
                            }
                            cx.notify();
                        })),
                )
                .when(!folded, |section| {
                    let at = Some((property.id.as_str(), &group.value));
                    section.child(draw(&inner, at, place))
                })
        });
        div().children(sections.collect::<Vec<_>>()).into_any_element()
    }

    fn draw_gallery(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let cards = rows.iter().take(self.limit).map(|row| {
            div()
                .w(px(220.))
                .child(self.card(data, view, row, None, 0, cx))
        });
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap_3()
            .pt_1()
            .children(cards.collect::<Vec<_>>())
            .into_any_element()
    }

    fn draw_calendar(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(property) = data.date_property(view) else {
            return self.hint("Add a date property to see rows on a calendar.");
        };
        let workspace = self.workspace(cx);
        let dated: Vec<(&Row, DateRange)> = rows
            .iter()
            .filter_map(|row| Some((*row, value_of(workspace, data, row, property).date()?)))
            .collect();
        let editable = property.kind == PropertyKind::Date;
        let grid = month::grid(self.month, |day| {
            let mut here: Vec<&(&Row, DateRange)> =
                dated.iter().filter(|(_, range)| range.covers(day)).collect();
            here.sort_by_key(|(_, range)| *range);
            let id = property.id.clone();
            let new = property.id.clone();
            let items = here.into_iter().map(|(row, range)| {
                let (open, menu) = (row.id.clone(), row.id.clone());
                let card = month::entry(day, row, *range, theme::accent())
                    .on_click(cx.listener(move |records, _, _, cx| {
                        cx.stop_propagation();
                        records.commit(cx);
                        cx.emit(RecordsEvent::Open(open.clone()));
                    }));
                self.menu(
                    format!("entry-menu-{day}-{}", row.id),
                    card,
                    move |records, cx| records.row_menu(&menu, cx),
                    cx,
                )
            });
            let items: Vec<_> = items.collect();
            let add = move |records: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                let value = Value::Date(DateRange::on(Stamp::day(day)));
                records.add_row(vec![(new.clone(), value)], true, window, cx);
            };
            let again = add.clone();
            let plus = editable.then(|| {
                month::plus(day).on_click(cx.listener(move |records, _, window, cx| {
                    cx.stop_propagation();
                    add(records, window, cx);
                }))
            });
            month::day(day, self.month, plus.map(IntoElement::into_any_element))
                .children(items)
                .when(editable, |cell| {
                    cell.on_click(cx.listener(move |records, event, window, cx| {
                        if month::adds(event) {
                            again(records, window, cx);
                        }
                    }))
                })
                .on_drop(cx.listener(move |records, dragged: &DraggedRow, _, cx| {
                    records.drop_on_day(dragged, &id, day, cx);
                }))
        });
        div().child(self.month_bar(self.month.format("%B %Y").to_string(), cx)).child(grid).into_any_element()
    }

    fn month_bar(&self, title: String, cx: &Context<Self>) -> Div {
        let step = cx.listener(|records, step: &month::Step, _, cx| {
            records.month = step.from(records.month);
            cx.notify();
        });
        month::bar(title, step)
    }

    fn draw_timeline(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let Some(property) = data.date_property(view) else {
            return self.hint("Add a date property to see rows on a timeline.");
        };
        let workspace = self.workspace(cx);
        let today = Stamp::today().date;
        // The month with today in it opens at today, not where the month began.
        let from = match (today.year(), today.month()) == (self.month.year(), self.month.month()) {
            true => today,
            false => self.month,
        };
        let start = from - Days::new(7);
        let days: Vec<NaiveDate> = start.iter_days().take(TIMELINE_DAYS as usize).collect();
        let line = theme::separator();
        let head = days.iter().map(|day| {
            let first = day.day() == 1 || *day == start;
            div()
                .relative()
                .flex_none()
                .w(px(DAY))
                .h(px(40.))
                .pt(px(20.))
                .flex()
                .justify_center()
                .text_size(px(11.))
                .text_color(if *day == today {
                    theme::alarm()
                } else {
                    theme::secondary()
                })
                .when(first, |cell| {
                    cell.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(px(6.))
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::label())
                            .child(day.format("%B %Y").to_string()),
                    )
                })
                .child(day.day().to_string())
        });
        let lines = rows.iter().take(self.limit).map(|row| {
            let range = value_of(workspace, data, row, property).date();
            let cells = days.iter().map(|day| {
                let id = property.id.clone();
                let day = *day;
                let weekend = day.weekday().number_from_monday() > 5;
                div()
                    .id(SharedString::from(format!("slot-{}-{day}", row.id)))
                    .flex_none()
                    .w(px(DAY))
                    .h_full()
                    .border_r_1()
                    .border_color(line.opacity(0.4))
                    .when(weekend, |cell| cell.bg(theme::label().opacity(0.025)))
                    .when(day == today, |cell| cell.bg(theme::alarm().opacity(0.1)))
                    .drag_over::<DraggedRow>(|style, _, _, _| {
                        style.bg(theme::accent().opacity(0.25))
                    })
                    .on_drop(cx.listener(move |records, dragged: &DraggedRow, _, cx| {
                        records.drop_on_day(dragged, &id, day, cx);
                    }))
            });
            let bar = range.and_then(|range| {
                let from = (range.start.date - start).num_days();
                let to = (range.last_day() - start).num_days() + 1;
                let (left, right) = (from.max(0), to.min(TIMELINE_DAYS));
                (right > left).then(|| {
                    let wide = (right - left) as f32 * DAY - 4.;
                    // About as wide as its letters: a title that does not fit goes after the bar.
                    let fits = title_of(row).chars().count() as f32 * 7. + 16. <= wide;
                    let (open, menu) = (row.id.clone(), row.id.clone());
                    let bar = div()
                        .id(SharedString::from(format!("bar-{}", row.id)))
                        .size_full()
                        .flex()
                        .items_center()
                        .px_2()
                        .rounded_md()
                        .bg(theme::accent().opacity(0.85))
                        .hover(|style| style.bg(theme::accent()))
                        .cursor(CursorStyle::PointingHand)
                        .text_size(px(12.))
                        .text_color(gpui::white())
                        .whitespace_nowrap()
                        .when(fits, |bar| bar.child(title_of(row).to_owned()))
                        .on_drag(DraggedRow::new(row, None), |dragged, _, _, cx| {
                            cx.new(|_| dragged.clone())
                        })
                        .on_click(cx.listener(move |records, _, _, cx| {
                            records.commit(cx);
                            cx.emit(RecordsEvent::Open(open.clone()));
                        }));
                    div()
                        .absolute()
                        .top(px(4.))
                        .h(px(24.))
                        .left(px(left as f32 * DAY + 2.))
                        .w(px(wide))
                        .when(!fits, |place| {
                            place.child(
                                div()
                                    .absolute()
                                    .top(px(3.))
                                    .left(px(wide + 6.))
                                    .text_size(px(12.))
                                    .whitespace_nowrap()
                                    .child(title_of(row).to_owned()),
                            )
                        })
                        .child(self.menu(
                            format!("bar-menu-{}", row.id),
                            bar,
                            move |records, cx| records.row_menu(&menu, cx),
                            cx,
                        ))
                })
            });
            let undated = range.is_none().then(|| {
                let open = row.id.clone();
                div()
                    .id(SharedString::from(format!("undated-{}", row.id)))
                    .absolute()
                    .top(px(7.))
                    .left(px(8.))
                    .cursor(CursorStyle::PointingHand)
                    .text_size(px(12.))
                    .text_color(theme::secondary())
                    .whitespace_nowrap()
                    .child(format!("{} (no date)", title_of(row)))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(RecordsEvent::Open(open.clone()));
                    }))
            });
            div()
                .relative()
                .flex()
                .h(px(32.))
                .border_b_1()
                .border_color(line.opacity(0.4))
                .children(cells.collect::<Vec<_>>())
                .children(bar)
                .children(undated)
        });
        let last = days.last().copied().unwrap_or(start);
        let title = format!("{} – {}", start.format("%-d %b"), last.format("%-d %b %Y"));
        div()
            .child(self.month_bar(title, cx))
            .child(
                div()
                    .id("timeline")
                    .w_full()
                    .overflow_x_scroll()
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.across)
                    .border_t_1()
                    .border_color(line)
                    .child(
                        div()
                            .w(px(DAY * TIMELINE_DAYS as f32))
                            .child(
                                div()
                                    .flex()
                                    .border_b_1()
                                    .border_color(line)
                                    .children(head.collect::<Vec<_>>()),
                            )
                            .children(lines.collect::<Vec<_>>()),
                    ),
            )
            .into_any_element()
    }

    fn hint(&self, text: &'static str) -> AnyElement {
        div()
            .py_4()
            .text_color(theme::secondary())
            .child(text)
            .into_any_element()
    }

    /// The properties of one row, at the top of its page.
    fn draw_only(&self, row: &str, cx: &Context<Self>) -> AnyElement {
        let workspace = self.workspace(cx);
        let (Some(data), Some(node)) = (self.data(cx), workspace.node(row)) else {
            return div().into_any_element();
        };
        let lines = data
            .properties
            .iter()
            .filter(|property| property.kind != PropertyKind::Title)
            .map(|property| {
                let id = property.id.clone();
                let label = div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .w(px(168.))
                    .h(px(32.))
                    .px(px(6.))
                    .rounded_md()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(theme::hover()))
                    .text_color(theme::secondary())
                    .child(theme::symbol(
                        property.kind.symbol(),
                        px(13.),
                        SystemColor::SecondaryLabel,
                    ))
                    .child(div().min_w_0().truncate().child(property.name.clone()));
                let value = value_of(workspace, data, &node.row, property);
                let bare = value.is_empty()
                    && property.kind != PropertyKind::Checkbox
                    && self.editing.is_none();
                div()
                    .relative()
                    .flex()
                    .child(
                        self.menu(
                            format!("name-{id}"),
                            label,
                            {
                                let id = id.clone();
                                move |records, cx| records.property_menu(&id, cx)
                            },
                            cx,
                        )
                        .opens_on_click(),
                    )
                    .children(self.popover_at(&Spot::Property(id), cx))
                    .child(
                        self.cell(&node.row, property, 0, true, cx)
                            .flex_1()
                            .rounded_md()
                            .hover(|style| style.bg(theme::hover()))
                            .when(bare, |cell| {
                                cell.child(
                                    div()
                                        .absolute()
                                        .left_2()
                                        .text_color(theme::tertiary())
                                        .child("Empty"),
                                )
                            }),
                    )
            });
        let add = self
            .menu(
                "add-property",
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(6.))
                    .h(px(30.))
                    .rounded_md()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(theme::hover()))
                    .text_color(theme::tertiary())
                    .child(theme::symbol("plus", px(12.), SystemColor::TertiaryLabel))
                    .child("Add a Property"),
                |records, cx| records.kinds(cx, Act::Add),
                cx,
            )
            .opens_on_click();
        div()
            .ml(px(-6.))
            .pb_3()
            .mb_1()
            .border_b_1()
            .border_color(theme::separator())
            .children(lines.collect::<Vec<_>>())
            .child(div().flex().child(add))
            .into_any_element()
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((id, from, width)) = self.resize.clone() else {
            return;
        };
        if event.pressed_button == Some(MouseButton::Left) {
            let width = (width + f32::from(event.position.x - from)).clamp(60., 1200.);
            self.width = Some((id, width.round()));
            cx.notify();
        } else {
            self.finish_resize(cx);
        }
    }

    fn finish_resize(&mut self, cx: &mut Context<Self>) {
        self.resize = None;
        if let Some((id, width)) = self.width.take() {
            self.change_view(cx, |view| {
                view.widths.insert(id, width);
            });
        }
    }
}

#[derive(Clone, Debug)]
struct Pick {
    /// A choice's name, or a page's id.
    key: String,
    title: String,
    color: Option<Color>,
    icon: Option<String>,
    on: bool,
    /// It does not exist yet, and is made by picking it.
    new: bool,
}

impl Render for Records {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cx = &*cx;
        let content = match (&self.only, self.data(cx), self.current(cx)) {
            (Some(row), _, _) => self.draw_only(row, cx),
            (None, Some(data), Some(view)) => {
                let rows = self.arranged(cx);
                let body = match view.layout {
                    Layout::Table | Layout::List => self.draw_grouped(data, view, &rows, cx),
                    Layout::Board => self.draw_board(data, view, &rows, cx),
                    Layout::Gallery => self.draw_gallery(data, view, &rows, cx),
                    Layout::Calendar => self.draw_calendar(data, view, &rows, cx),
                    Layout::Timeline => self.draw_timeline(data, view, &rows, cx),
                };
                div()
                    .child(self.draw_bar(data, view, cx))
                    .children(self.draw_rules(data, view, cx))
                    .child(body)
                    .into_any_element()
            }
            _ => self.hint("This database is gone."),
        };
        div()
            .id("records")
            .w_full()
            .min_w_0()
            .track_focus(&self.focus)
            .cursor(CursorStyle::Arrow)
            .text_size(TEXT)
            .line_height(px(20.))
            .text_color(theme::label())
            // A page this is part of must not take clicks here for its own.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|records, _: &Undo, window, cx| records.undo(true, window, cx)))
            .on_action(cx.listener(|records, _: &Redo, window, cx| records.undo(false, window, cx)))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|records, _, _, cx| records.finish_resize(cx)))
            // The line that is dragged lies over the rest, and takes the click for itself.
            .on_mouse_up_out(MouseButton::Left, cx.listener(|records, _, _, cx| records.finish_resize(cx)))
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_read_what_people_type() {
        let number = |format| PropertyKind::Number { format };
        let read = |kind: PropertyKind, text: &str| typed(&kind, text);
        let euro = read(number(NumberFormat::Euro), "€1,250.50");
        assert_eq!(euro, Some(Value::Number(1250.5)));
        let half = read(number(NumberFormat::Percent), "50%");
        assert_eq!(half, Some(Value::Number(0.5)));
        assert_eq!(read(number(NumberFormat::Plain), "abc"), None);
        assert_eq!(read(PropertyKind::Text, "  "), Some(Value::Empty));
        assert_eq!(read(PropertyKind::Date, "someday"), None);
        let range = date("2026-03-01 → 2026-03-04").unwrap();
        assert_eq!(as_typed(&PropertyKind::Date, &Value::Date(range)), "01/03/2026 → 04/03/2026");
        assert!(date("2026-03-04 → 2026-03-01").is_none());
        for text in [
            "2026-03-01/2026-03-04",
            "20260301/20260304",
            "01/03/2026/04/03/2026",
            "1/3/2026 to 4/3/2026",
            "01032026 → 2026-03-04",
        ] {
            assert_eq!(date(text), Some(range), "{text}");
        }
        let day = date("01/03/2026").unwrap();
        assert_eq!(as_typed(&PropertyKind::Date, &Value::Date(day)), "01/03/2026");
    }

    #[test]
    fn a_time_is_added_to_both_ends_and_taken_from_both() {
        let shown = |range| as_typed(&PropertyKind::Date, &Value::Date(range));
        for (plain, timed) in [
            ("01/03/2026", "01/03/2026 09:00"),
            ("01/03/2026 → 04/03/2026", "01/03/2026 09:00 → 04/03/2026 09:00"),
        ] {
            let with = time_toggled(date(plain).unwrap());
            assert_eq!(shown(with), timed);
            // What the field shows is read back as the same.
            assert_eq!(date(timed), Some(with));
            assert_eq!(shown(time_toggled(with)), plain);
        }
    }

    #[test]
    fn moving_a_range_keeps_its_length() {
        let range = date("2026-02-27 → 2026-03-02").unwrap();
        let moved = range.moved_to(NaiveDate::from_ymd_opt(2026, 5, 10).unwrap());
        assert_eq!(moved.to_string(), "2026-05-10/2026-05-13");
    }
}
