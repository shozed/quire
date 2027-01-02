//! A database on screen: its views, and the editing of properties, options and values. It also
//! shows the properties of a single row, at the top of that row's page.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use chrono::{Datelike, Days, NaiveDate};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, CursorStyle, Div, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, Pixels, Point, Render, ScrollHandle,
    SharedString, Stateful, Window, canvas, div, img, prelude::*, px,
};
use quire_core::Color;
use quire_core::database::{
    Calculation, Choice, Database, Filter, Group, Layout, Library as _, NumberFormat, Property,
    PropertyKind, Row, Sort, Test, Value, View, file_parts, operands, plain_number,
    toggled, value_of,
};
use quire_core::date::{DateRange, Stamp};
use quire_core::facts::FileField;
use quire_core::history::Scope;
use quire_core::links::dangling;
use quire_core::store::{Here, Node, UNTITLED, Workspace, file_name, file_of};
use quire_core::{BlockKind, formula};

/// Segoe UI leaves more room above its letters than below them, so small boxes have them a little higher.
const LIFT: Pixels = px(if cfg!(windows) { 2. } else { 0. });
use crate::controls::{self, new_arrow, new_frame, new_half, new_line, small_button};
use crate::cover;
use crate::dates::{self, DateEvent, DatePicker, Due};
use crate::editor::{matches, panel};
use crate::field::{Field, FieldEvent};
use crate::float::{self, SurfaceAnchor, anchor};
use crate::follow::follow;
use crate::keys::{Backspace, Delete, Escape, Redo, Undo};
use crate::library::Library;
use crate::line::Look;
use crate::icon_picker::{self, IconEvent, IconPicker, Kinds};
use crate::ink::icon_of;
use crate::menu::{ContextMenu, Menu, MenuEntry, colors, menu_on};
use crate::month;
use crate::option_list::{self, Mark, Offer, OptionEvent, OptionList};
use crate::page::{below, icon};
use crate::pictures;
use crate::pinned::Column;
use crate::system;
use crate::theme::{self, SystemColor};
use crate::timing::{self, Timing};

const TEXT: Pixels = px(13.);
/// Rows drawn before one asks for more.
const FIRST: usize = 100;
/// And those that are measured for the width of a column, which takes a moment for each.
const MEASURED: usize = 1000;
/// How wide a column can be.
const NARROWEST: f32 = 60.;
const WIDEST: f32 = 1200.;
const DAY: f32 = 34.;
const TIMELINE_DAYS: i64 = 84;
/// How wide a column of a board is, and how far apart two are.
const COLUMN: f32 = 252.;
const GAP: f32 = 10.;

/// The days that a rule can name, whatever day it is.
const DAYS: [(&str, &str); 7] = [
    ("Today", "today"),
    ("Tomorrow", "tomorrow"),
    ("Yesterday", "yesterday"),
    ("One Week Ago", "one week ago"),
    ("One Week from Now", "one week from now"),
    ("One Month Ago", "one month ago"),
    ("One Month from Now", "one month from now"),
];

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
    Files,
    RenameProperty,
    Formula,
    RenameChoice(String),
    NewChoice,
    RenameView,
    Operand,
    /// One value more for a rule that has some.
    Another,
}

impl Task {
    /// Whether it is typed right where it is seen, and not in a popover.
    fn is_in_place(&self) -> bool {
        matches!(self, Self::Text | Self::RenameProperty | Self::RenameView)
    }
}

struct Editing {
    spot: Spot,
    task: Task,
    field: Entity<Field>,
    _events: gpui::Subscription,
}

/// A frame drawn with the pointer, which picks all entries that it touches. Where it begins and ends is
/// counted from the corner of the view, which may scroll meanwhile.
struct Band {
    from: Point<Pixels>,
    to: Point<Pixels>,
    /// What was picked before and stays so.
    kept: HashSet<String>,
    /// Whether the pointer has gone far enough for it to be more than a click.
    drawn: bool,
}

/// What the symbol of a column is picked from.
struct Heading {
    id: String,
    anchor: SurfaceAnchor,
    /// It opens once the head of the column was drawn, and with that is known to be somewhere.
    icons: Option<IconPicker>,
}

/// A popover of the system's over a cell, to pick its value from.
struct Over {
    row: String,
    property: String,
    /// Which of a row's appearances in the groups of a view.
    place: usize,
    anchor: SurfaceAnchor,
    /// It opens once the cell was drawn, and with that is known to be somewhere.
    popover: Option<Popover>,
}

enum Popover {
    Options(OptionList),
    Dates(DatePicker),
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
    Rename(String, usize),
    ChangeIcon(String, usize),
    EditFormula(String, usize),
    Kind(String, PropertyKind, usize),
    Format(String, NumberFormat),
    NewChoice(String, usize),
    RenameChoice(String, String),
    ColorChoice(String, String, Option<Color>),
    /// Moves an option up, or else down.
    MoveChoice(String, String, bool),
    DropChoice(String, String),
    Sort(String, bool),
    FlipSort(usize),
    DropSort(usize),
    Filter(String),
    Test(usize, Test),
    Operand(usize, String),
    /// Has a rule be about a value too, or no longer.
    Toggle(usize, String),
    EditOperand(usize),
    AddOperand(usize),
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
    /// Shows what the notes have under a key.
    AddKey(String),
    AddField(FileField),
    Layout(Layout),
    AddView(Layout),
    /// Shows the view in Apple Calendar, or keeps it in a calendar file, or no longer.
    Calendar,
    RenameView(String),
    CopyView(String),
    DefaultView(String),
    ShiftView(String, isize),
    DropView(String),
    Open(String),
    CopyRow(String),
    InsertBelow(String),
    LinkRow(String),
    TrashRow(String),
    PickRow(String, usize),
    /// Lets go of all rows that are picked. What follows here is done to each of those.
    Unpick,
    Fill(String, Value),
    /// Adds one of several values, or takes it away.
    Tick(String, String, bool),
    /// Opens the cell of a row, for what is set there to go to all of them.
    FillCell(String, String, usize),
    CopyPicked,
    TrashPicked,
    /// Shows the file of a row where the system shows files.
    Reveal(String),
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
        carried(self.title.clone())
    }
}

/// A view on its way to another place among those of its database.
#[derive(Clone)]
struct DraggedView {
    database: String,
    id: String,
    name: SharedString,
}

impl Render for DraggedView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        carried(self.name.clone())
    }
}

/// A column of a table on its way to another place in it.
#[derive(Clone)]
struct DraggedColumn {
    database: String,
    id: String,
    name: SharedString,
}

impl Render for DraggedColumn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        carried(self.name.clone())
    }
}

/// Where a column would go that is dragged over a table.
#[derive(Clone, PartialEq)]
struct Landing {
    /// Which of the tables that a view has, one for each group.
    place: usize,
    /// The column that it would stand in for, and how far from the left of the table it would then be seen.
    to: String,
    at: Pixels,
}

/// What hangs from the pointer while something is dragged.
fn carried(name: SharedString) -> Div {
    div()
        .px_3()
        .py_1()
        .max_w(px(260.))
        .rounded(theme::corner())
        .bg(theme::paper().opacity(0.94))
        .border_1()
        .border_color(theme::separator())
        .shadow_md()
        .text_size(TEXT)
        .text_color(theme::label())
        .truncate()
        .child(name)
}

pub struct Records {
    library: Entity<Library>,
    database: String,
    /// The page that this is on, or the database itself. Bases may ask for things of it.
    host: String,
    view: Option<String>,
    /// Set to show the properties of just this row.
    only: Option<String>,
    editing: Option<Editing>,
    over: Option<Over>,
    heading: Option<Heading>,
    /// Which of the tables of a view has what is open below the head of a column.
    head: usize,
    focus: FocusHandle,
    limit: usize,
    /// The first day of the month a calendar shows, or where a timeline starts.
    month: NaiveDate,
    /// A column being resized: its property, where the pointer was, and its width then.
    resize: Option<(String, Pixels, f32)>,
    /// The property whose column is to become as wide as what is in it, once that has been measured.
    fit: Option<String>,
    landing: Option<Landing>,
    /// Rows that are picked to be changed together.
    picked: HashSet<String>,
    /// The one that was picked last, from which on Shift picks more.
    last: Option<(usize, String)>,
    band: Option<Band>,
    /// Whether the last press was on something that is itself dragged or clicked.
    held: bool,
    /// Whether it became a frame, and so is no click on what it began on.
    framed: bool,
    /// Where all of this and each of its entries was drawn.
    own: Rc<Cell<Bounds<Pixels>>>,
    spots: Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>,
    /// Whether what is open over a cell is for all rows that are picked.
    together: bool,
    /// The cell under the last press: its row, its property and which appearance of the row that is.
    pressed: Option<(String, String, usize)>,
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
        // A little higher than in the middle, for what `theme::level` is for.
        .line_height(px(19.) - LIFT)
        .pb(LIFT)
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
        PropertyKind::Date => dates::read(text).map(Value::Date),
        _ => Some(Value::Text(text.to_owned())),
    }
}

fn as_typed(kind: &PropertyKind, value: &Value) -> String {
    match (kind, value) {
        (
            PropertyKind::Number {
                format: NumberFormat::Percent,
            },
            Value::Number(number),
        ) => plain_number(number * 100.),
        (_, Value::Date(range)) => range.as_typed(),
        (_, value) => value.plain(),
    }
}

/// The value of a property that can have several.
fn several(kind: &PropertyKind, items: Vec<String>) -> Value {
    match kind {
        _ if items.is_empty() => Value::Empty,
        PropertyKind::Relation { .. } => Value::Links(items),
        _ => Value::Choices(items),
    }
}

/// What all of the values have in common: those of several that are in each, or else the one that they
/// all are. Without any, that is nothing.
fn common(kind: &PropertyKind, mut values: impl Iterator<Item = Value>) -> Value {
    let first = values.next().unwrap_or_default();
    if matches!(kind, PropertyKind::MultiSelect { .. } | PropertyKind::Relation { .. }) {
        let items = values.fold(first.items().to_vec(), |mut items, value| {
            items.retain(|item| value.items().contains(item));
            items
        });
        return several(kind, items);
    }
    if values.all(|value| value == first) { first } else { Value::Empty }
}

/// What a link that is written out says, or else the name of where it leads.
fn link_name(text: &str) -> Option<&str> {
    let says = dangling(text)?;
    let last = says.rsplit('/').next().unwrap_or(says);
    Some(last.strip_suffix(".md").unwrap_or(last))
}

/// The symbol for a file that is no page.
fn symbol_of(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default().to_lowercase().as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "svg" | "tiff" | "bmp" | "avif" => "photo",
        "pdf" => "doc.richtext",
        "mp3" | "m4a" | "wav" | "flac" | "ogg" => "waveform",
        "mp4" | "mov" | "mkv" | "webm" => "film",
        "base" => "tablecells",
        "canvas" => "rectangle.3.group",
        _ => "doc",
    }
}

fn size_as_shown(bytes: f64) -> String {
    match bytes {
        bytes if bytes < 1000. => format!("{bytes} bytes"),
        bytes if bytes < 1e6 => format!("{:.0} KB", bytes / 1e3),
        bytes if bytes < 1e9 => format!("{:.1} MB", bytes / 1e6),
        bytes => format!("{:.2} GB", bytes / 1e9),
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
        host: &str,
        view: Option<String>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&library, |records, _, cx| {
            records.refresh_popover(cx);
            cx.notify();
        })
        .detach();
        Self {
            library,
            database: database.to_owned(),
            host: host.to_owned(),
            view,
            only: None,
            editing: None,
            over: None,
            heading: None,
            head: 0,
            focus: cx.focus_handle(),
            limit: FIRST,
            month: month::first_of(Stamp::today().date),
            resize: None,
            fit: None,
            landing: None,
            picked: HashSet::new(),
            band: None,
            held: false,
            framed: false,
            own: Rc::default(),
            spots: Rc::default(),
            last: None,
            together: false,
            pressed: None,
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
        let mut records = Self::new(library, database, row, None, window, cx);
        records.only = Some(row.to_owned());
        records
    }

    fn workspace<'a>(&self, cx: &'a App) -> &'a Workspace {
        &self.library.read(cx).workspace
    }

    fn data<'a>(&self, cx: &'a App) -> Option<&'a Database> {
        self.workspace(cx).node(&self.database)?.database.as_ref()
    }

    /// Everything, as it is from the page that this is on.
    fn seen<'a>(&'a self, cx: &'a App) -> Here<'a> {
        self.workspace(cx).seen_from(&self.host)
    }

    /// Whether the rows are notes from anywhere, which the database only finds.
    fn gathers(&self, cx: &App) -> bool {
        self.data(cx).is_some_and(|data| data.gathers)
    }

    /// Whether this is what a query says, and only its text can say something else.
    fn is_fixed(&self, cx: &App) -> bool {
        self.workspace(cx).is_fixed(&self.database)
    }

    /// Opens a row: a page here, and any other file in the app that it is for.
    fn open(&self, row: &str, cx: &mut Context<Self>) {
        match file_of(row) {
            Some(path) => {
                let path = self.workspace(cx).root().join(path);
                cx.open_with_system(&path);
            }
            None => cx.emit(RecordsEvent::Open(row.to_owned())),
        }
    }

    fn property<'a>(&self, id: &str, cx: &'a App) -> Option<&'a Property> {
        self.data(cx)?.property(id)
    }

    /// What a property is shown as.
    fn label(&self, id: &str, cx: &App) -> Option<String> {
        let data = self.data(cx)?;
        Some(data.label(data.property(id)?).to_owned())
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
        if self.together {
            return self.fill(property, value, cx);
        }
        let database = self.database.clone();
        self.library.update(cx, |library, cx| {
            library.change(&database, "save the value", cx, |workspace| {
                workspace.set_value_in(&database, row, property, value)
            });
        });
    }

    /// What a cell that is open has in it. If it is for several rows, that is what all of them have.
    fn value(&self, row: &str, property: &str, cx: &App) -> Value {
        if self.together { self.shared(property, cx) } else { self.own_value(row, property, cx) }
    }

    fn own_value(&self, row: &str, property: &str, cx: &App) -> Value {
        let value = || {
            let data = self.data(cx)?;
            let row = self.workspace(cx).row_in(&self.database, row)?;
            Some(value_of(&self.seen(cx), data, row, data.property(property)?))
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
        if file_of(row).is_some() {
            // Only notes have something to be typed.
            self.commit(cx);
            if kind == PropertyKind::Title {
                self.open(row, cx);
            }
            return;
        }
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
            | PropertyKind::Status { .. }
            | PropertyKind::Relation { .. }
            | PropertyKind::Date => {
                self.open_over(row, property, place, window, cx);
            }
            PropertyKind::Files => {
                self.start(spot, Task::Files, "", "Paste a link", window, cx);
            }
            PropertyKind::Rollup { .. }
            | PropertyKind::Formula { .. }
            | PropertyKind::File { .. }
            | PropertyKind::Created
            | PropertyKind::Edited => {}
        }
    }

    /// Keeps what has been typed, and closes the field.
    pub fn commit(&mut self, cx: &mut Context<Self>) {
        let (editing, over, heading) = (self.editing.take(), self.over.take(), self.heading.take());
        if editing.is_none() && over.is_none() && heading.is_none() {
            return;
        }
        cx.notify();
        if let Some(editing) = editing {
            self.keep(editing, cx);
        }
        if let Some(Over { row, property, popover: Some(Popover::Dates(dates)), .. }) = over {
            self.keep_typed(&row, &property, &dates.typed(cx), cx);
            let remind = dates.due(cx).map(|due| due.remind);
            if remind != self.due(&row, &property, cx).map(|due| due.remind)
                && let Some(remind) = remind
            {
                self.keep_timing(&row, Timing::Remind(remind), cx);
            }
        }
        self.together = false;
        // What ends the typing, such as a click on “New”, is a step of its own.
        self.library.update(cx, |library, _| library.settle());
    }

    fn keep(&mut self, editing: Editing, cx: &mut Context<Self>) {
        let text = editing.field.read(cx).text().to_owned();
        let trimmed = text.trim().to_owned();
        match (editing.spot, editing.task) {
            (Spot::Cell(row, property, _), Task::Text) => {
                let kind = self.property(&property, cx).map(|property| &property.kind);
                if kind == Some(&PropertyKind::Title) {
                    let database = self.database.clone();
                    self.library.update(cx, |library, cx| {
                        library.change(&database, "rename the page", cx, |workspace| {
                            workspace.rename(&row, &trimmed)
                        });
                        // The page around it may well link to it.
                        cx.emit(crate::library::Reloaded);
                    });
                } else {
                    self.keep_typed(&row, &property, &text, cx);
                }
            }
            (Spot::Property(id), Task::Formula) => self.change(cx, |database| {
                if let Some(property) = database.property_mut(&id) {
                    property.kind = PropertyKind::Formula { expression: text };
                }
            }),
            (Spot::Property(id), Task::RenameProperty) => self.rename_property(&id, &trimmed, cx),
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
            (Spot::Rule(index), Task::Operand) => self.set_operand(index, trimmed, false, cx),
            (Spot::Rule(index), Task::Another) if !trimmed.is_empty() => {
                self.set_operand(index, trimmed, true, cx);
            }
            _ => {}
        }
    }

    /// Sets a value from how it was typed, if that means something and something else.
    fn keep_typed(&mut self, row: &str, property: &str, text: &str, cx: &mut Context<Self>) {
        let kind = self.property(property, cx).map(|property| &property.kind);
        if let Some(value) = kind.and_then(|kind| typed(kind, text))
            && value != self.value(row, property, cx)
        {
            self.set(row, property, value, cx);
        }
    }

    fn keep_timing(&mut self, row: &str, timing: Timing, cx: &mut Context<Self>) {
        let database = self.database.clone();
        self.library.update(cx, |library, cx| {
            library.change(&database, "save the page", cx, |workspace| timing.set(workspace, row));
        });
    }

    /// Has a rule be about what was typed or, for `another`, about that as well.
    fn set_operand(&mut self, index: usize, mut text: String, another: bool, cx: &mut Context<Self>) {
        let property = self.current(cx).and_then(|view| match rules(&view.filter).get(index) {
            Some(Filter::Rule { property, .. }) => self.property(property, cx),
            _ => None,
        });
        let dated = property.is_some_and(|property| property.kind.is_date());
        // However a day was typed, it is kept the way files have it.
        if dated && let Some(day) = Stamp::parse_typed(&text) {
            text = day.to_string();
        }
        self.change_view(cx, |view| {
            if let Some(Filter::Rule { operand, .. }) = rules_mut(&mut view.filter).get_mut(index) {
                match another {
                    true if operands(operand).any(|one| one == text) => {}
                    true => *operand = toggled(operand, &text),
                    false => *operand = text,
                }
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
        self.over = None;
        self.heading = None;
        self.together = false;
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
        let Some(editing) = self.editing.as_ref().filter(|editing| editing.field == *field) else {
            return;
        };
        let (spot, task) = (editing.spot.clone(), editing.task.clone());
        match event {
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Submitted if task == Task::Files => {
                let link = field.read(cx).text().trim().to_owned();
                if let (Spot::Cell(row, property, _), false) = (spot, link.is_empty()) {
                    field.update(cx, |field, cx| field.set_text("", cx));
                    self.add_files(&row, &property, vec![link], cx);
                }
            }
            FieldEvent::Cancelled => self.close(window, cx),
            // A click in the field's own popover may take the focus for a moment.
            FieldEvent::Blurred if task.is_in_place() => self.commit(cx),
            FieldEvent::Blurred => {}
            FieldEvent::Submitted | FieldEvent::Tabbed(_) | FieldEvent::Left(_) => {
                let together = self.together;
                self.commit(cx);
                window.focus(&self.focus, cx);
                if let (Spot::Cell(row, property, place), false) = (spot, together) {
                    self.go_on(&row, &property, place, event, window, cx);
                }
            }
        }
    }

    fn go_on(
        &mut self,
        row: &str,
        property: &str,
        place: usize,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((row, property)) = self.neighbour(row, property, event, cx) {
            self.edit_cell(&row, &property, place, window, cx);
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

    // ------------------------------------------------------------ popovers over cells

    fn open_over(
        &mut self,
        row: &str,
        property: &str,
        place: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit(cx);
        window.focus(&self.focus, cx);
        self.over = Some(Over {
            row: row.to_owned(),
            property: property.to_owned(),
            place,
            anchor: SurfaceAnchor::new(),
            popover: None,
        });
        cx.notify();
    }

    fn present(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(over) = self.over.as_ref().filter(|over| over.popover.is_none()) else {
            return;
        };
        let anchor = over.anchor.clone();
        let (row, property) = (over.row.clone(), over.property.clone());
        let Some(kind) = self.property(&property, cx).map(|property| property.kind.clone()) else {
            return self.close(window, cx);
        };
        let records = cx.weak_entity();
        let popover = if kind == PropertyKind::Date {
            let range = self.value(&row, &property, cx).date();
            let due = self.due(&row, &property, cx);
            let tell = move |event, window: &mut Window, cx: &mut App| {
                records.update(cx, |records, cx| records.date_event(event, window, cx)).ok();
            };
            dates::open(&anchor, range, due, window, cx, tell).map(Popover::Dates)
        } else {
            let links = matches!(kind, PropertyKind::Relation { .. });
            let hint = if links { "Find or make a page" } else { "Find or make an option" };
            let offers = self.offers("", cx);
            let tell = move |event, window: &mut Window, cx: &mut App| {
                records.update(cx, |records, cx| records.option_event(event, window, cx)).ok();
            };
            option_list::open(&anchor, hint, offers, window, cx, tell).map(Popover::Options)
        };
        match (&mut self.over, popover) {
            (Some(over), Some(popover)) => over.popover = Some(popover),
            _ => self.close(window, cx),
        }
    }

    /// Has the popover show what has changed under it.
    fn refresh_popover(&self, cx: &mut Context<Self>) {
        let Some(over) = &self.over else {
            return;
        };
        match &over.popover {
            Some(Popover::Options(list)) => {
                let offers = self.offers(&list.typed(cx), cx);
                list.show(offers, cx);
            }
            Some(Popover::Dates(dates)) => {
                let due = self.due(&over.row, &over.property, cx);
                dates.show_due(due, cx);
            }
            None => {}
        }
    }

    /// What goes with a date, if it is the one that its row is due by.
    fn due(&self, row: &str, property: &str, cx: &App) -> Option<Due> {
        // Notes from elsewhere go by the dates of their own database, and several rows each by their own.
        if self.gathers(cx) || self.together {
            return None;
        }
        let workspace = self.workspace(cx);
        let own = &workspace.node(row)?.row;
        let day = self.data(cx)?.day_property()?;
        let (_, doable) = timing::fits(workspace, row);
        (day.id == property).then_some(Due { remind: own.remind, repeat: own.repeat, doable })
    }

    fn date_event(&mut self, event: DateEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Over { row, property, place, popover: Some(Popover::Dates(dates)), .. }) = &self.over
        else {
            return;
        };
        let (row, property, place) = (row.clone(), property.clone(), *place);
        match event {
            DateEvent::Picked => {
                let typed = dates.typed(cx);
                self.keep_typed(&row, &property, &typed, cx);
            }
            DateEvent::Timing(timing) => self.act(&Act::Timing(row, timing), window, cx),
            DateEvent::Cancelled => self.close(window, cx),
            DateEvent::Left => self.commit(cx),
            DateEvent::Entered | DateEvent::Tabbed(_) => {
                let together = self.together;
                self.commit(cx);
                if together {
                    return window.focus(&self.focus, cx);
                }
                let event = match event {
                    DateEvent::Tabbed(forward) => FieldEvent::Tabbed(forward),
                    _ => FieldEvent::Submitted,
                };
                self.go_on(&row, &property, place, &event, window, cx);
            }
        }
    }

    fn option_event(&mut self, event: OptionEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Over { row, property, place, popover: Some(Popover::Options(list)), .. }) = &self.over
        else {
            return;
        };
        let (row, property, place) = (row.clone(), property.clone(), *place);
        let typed = list.typed(cx);
        match event {
            OptionEvent::Typed => self.refresh_popover(cx),
            OptionEvent::Pick(index) => {
                if let Some(pick) = self.picks(&typed, cx).into_iter().nth(index) {
                    self.pick(pick, window, cx);
                }
            }
            OptionEvent::Menu(index) => {
                let pick = self.picks(&typed, cx).into_iter().nth(index);
                let options = self.property(&property, cx).and_then(|property| property.kind.options());
                let option = options.into_iter().flatten().find(|option| {
                    pick.as_ref().is_some_and(|pick| pick.key == option.name)
                });
                // Pages, and an option yet to be made, have nothing to change here.
                let Some(menu) = option.map(|option| Self::choice_menu(&property, option, !self.gathers(cx))) else {
                    return;
                };
                let records = cx.entity();
                menu.open(window.mouse_position(), window, cx, move |act, window, cx| {
                    records.update(cx, |records, cx| records.act(act, window, cx));
                });
            }
            OptionEvent::Closed => self.close(window, cx),
            OptionEvent::Left => self.commit(cx),
            OptionEvent::Tabbed(forward) => {
                let together = self.together;
                self.close(window, cx);
                if together {
                    return;
                }
                self.go_on(&row, &property, place, &FieldEvent::Tabbed(forward), window, cx);
            }
        }
    }

    /// The rows of the popover for what is typed there.
    fn offers(&self, query: &str, cx: &App) -> Vec<Offer> {
        let picks = self.picks(query, cx).into_iter();
        picks.map(|Pick { title, mark, on, .. }| Offer { title, mark, on }).collect()
    }

    /// What there is to pick for the cell with a popover.
    fn picks(&self, query: &str, cx: &App) -> Vec<Pick> {
        let Some(over) = &self.over else {
            return Vec::new();
        };
        let Some(property) = self.property(&over.property, cx) else {
            return Vec::new();
        };
        let value = self.value(&over.row, &property.id, cx);
        let mut picks: Vec<(usize, Pick)> = Vec::new();
        let mut exact = false;
        let mut offer = |key: &str, title: &str, mark: Mark| {
            exact |= title.eq_ignore_ascii_case(query);
            if let Some(score) = matches(title, query) {
                let pick = Pick {
                    key: key.to_owned(),
                    title: title.to_owned(),
                    mark,
                    on: value.items().iter().any(|item| item == key),
                };
                picks.push((score, pick));
            }
        };
        if let PropertyKind::Relation { database } = &property.kind {
            let workspace = self.workspace(cx);
            for node in workspace.children(Some(database)) {
                offer(&node.row.id, node.title(), Mark::Icon(icon_of(node, workspace)));
            }
        } else {
            for option in property.kind.options().into_iter().flatten() {
                offer(&option.name, &option.name, Mark::Dot(option.color));
            }
        }
        if !query.is_empty() {
            picks.sort_by_key(|(score, _)| *score);
        }
        picks.truncate(60);
        let mut picks: Vec<Pick> = picks.into_iter().map(|(_, pick)| pick).collect();
        if !query.is_empty() && !exact {
            let (key, title) = (query.to_owned(), query.to_owned());
            picks.push(Pick { key, title, mark: Mark::New, on: false });
        }
        picks
    }

    fn pick(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(over) = &self.over else {
            return;
        };
        let (row, property) = (over.row.clone(), over.property.clone());
        let Some(kind) = self.property(&property, cx).map(|property| property.kind.clone()) else {
            return;
        };
        let mut key = pick.key.clone();
        if pick.mark == Mark::New {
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
        if let Some(Over { popover: Some(Popover::Options(list)), .. }) = &self.over {
            list.clear(cx);
        }
        if self.together {
            return self.tick(&property, &key, !pick.on, cx);
        }
        let mut items = self.value(&row, &property, cx).items().to_vec();
        if pick.on {
            items.retain(|item| *item != key);
        } else {
            items.push(key);
        }
        self.set(&row, &property, several(&kind, items), cx);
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
            let Some(paths) = crate::system::picked(asked, cx).await else {
                return;
            };
            records
                .update(cx, |records, cx| {
                    let mut kept = Vec::new();
                    for path in paths {
                        let source = records.library.update(cx, |library, cx| {
                            library.attempt("copy the file", cx, |workspace| workspace.attach(&path, &row))
                        });
                        // It goes on being called what it was, though its file no longer is.
                        let name = path.file_name().unwrap_or_default().to_string_lossy();
                        kept.extend(source.map(|source| format!("{source}|{}", file_name(&name))));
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
        if self.editing.is_some() || self.over.is_some() || self.heading.is_some() {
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

    // ------------------------------------------------------------ several rows at once

    /// The rows of a table in the order they are seen in, each with the group that it is in there.
    fn drawn(&self, cx: &App) -> Vec<(usize, String)> {
        let rows = self.arranged(cx);
        let (Some(data), Some(view)) = (self.data(cx), self.current(cx)) else {
            return Vec::new();
        };
        let Some(property) = data.group_property(view) else {
            return rows.iter().take(self.limit).map(|row| (0, row.id.clone())).collect();
        };
        let groups = self.groups(data, view, property, &rows, cx);
        let open = groups.iter().enumerate().filter(|(_, group)| !self.folded.contains(&group.title));
        open.flat_map(|(place, group)| {
            let own = group.rows.iter().take(self.limit);
            own.map(|index| (place, rows[*index].id.clone())).collect::<Vec<_>>()
        })
        .collect()
    }

    /// Picks a row, or lets go of it. With `through`, picks all from the last one to this.
    fn pick_row(&mut self, id: &str, place: usize, through: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.commit(cx);
        window.focus(&self.focus, cx);
        cx.notify();
        let drawn = self.drawn(cx);
        let find = |at: &(usize, String)| drawn.iter().position(|other| other == at);
        let own = (place, id.to_owned());
        let from = self.last.as_ref().filter(|_| through).and_then(find);
        if let (Some(from), Some(to)) = (from, find(&own)) {
            let passed = drawn[from.min(to)..=from.max(to)].iter().map(|(_, id)| id.clone());
            // Only notes have something to be changed.
            self.picked.extend(passed.filter(|id| file_of(id).is_none()));
            return;
        }
        if file_of(id).is_none() && !self.picked.remove(id) {
            self.picked.insert(id.to_owned());
        }
        self.last = Some(own);
    }

    /// The pointer was pressed where nothing else is dragged, from where a frame may be drawn.
    pub fn press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        self.framed = false;
        if std::mem::take(&mut self.held) || self.only.is_some() || event.click_count > 1 {
            return;
        }
        let at = event.position - self.own.get().origin;
        let more = event.modifiers.shift || system::is_command(&event.modifiers, cx);
        let kept = if more { self.picked.clone() } else { HashSet::new() };
        self.band = Some(Band { from: at, to: at, kept, drawn: false });
        cx.notify();
    }

    /// The same beside all that is here, as on the margin of its page.
    pub fn press_beside(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.position.y >= self.own.get().top() {
            self.held = false;
            window.focus(&self.focus, cx);
            // Whatever is around would take the keys from it again.
            window.prevent_default();
            self.press(event, cx);
        }
    }

    fn frame_moved(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) {
            return self.frame_done(window, cx);
        }
        let own = self.own.get();
        let typing = self.editing.is_some() || self.over.is_some() || self.heading.is_some();
        let Some(band) = &mut self.band else {
            return;
        };
        band.to = event.position - own.origin;
        if !band.drawn {
            let far = band.to - band.from;
            if far.x.abs().max(far.y.abs()) < px(5.) {
                return;
            }
            if typing {
                // It selects what is being typed.
                self.band = None;
                return;
            }
            band.drawn = true;
            self.framed = true;
            // For the keys that do something with what is picked.
            window.focus(&self.focus, cx);
        }
        let area = Bounds::from_corners(band.from.min(&band.to), band.from.max(&band.to));
        let area = area + own.origin;
        let spots = self.spots.borrow();
        let met = spots.iter().filter(|(_, spot)| spot.intersects(&area)).map(|(id, _)| id.clone());
        let picked = band.kept.iter().cloned().chain(met).collect();
        drop(spots);
        self.picked = picked;
        self.last = None;
        cx.notify();
    }

    fn frame_done(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        // A click beside all entries lets go of them.
        if self.band.take().is_some_and(|band| !band.drawn && band.kept.is_empty()) {
            self.unpick(cx);
        }
        cx.notify();
    }

    fn draw_band(&self) -> Option<impl IntoElement + use<>> {
        let band = self.band.as_ref().filter(|band| band.drawn)?;
        let (from, to) = (band.from.min(&band.to), band.from.max(&band.to));
        let frame = div().absolute().left(from.x).top(from.y).w(to.x - from.x).h(to.y - from.y);
        Some(frame.bg(theme::accent().opacity(0.1)).border_1().border_color(theme::accent().opacity(0.5)))
    }

    /// Not while something is typed here.
    fn trash_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picked.is_empty() || !self.focus.is_focused(window) {
            return cx.propagate();
        }
        cx.stop_propagation();
        self.act(&Act::TrashPicked, window, cx);
    }

    /// Goes in what an entry is drawn as, to know where that is.
    fn spot(&self, id: &str) -> impl IntoElement + use<> {
        let (spots, id) = (self.spots.clone(), id.to_owned());
        // Only notes have something to be changed.
        let note = file_of(&id).is_none();
        canvas(
            move |bounds, _, _| {
                if note {
                    spots.borrow_mut().push((id, bounds));
                }
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0()
    }

    /// A press on what this is for begins no frame.
    fn hold(cx: &Context<Self>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + use<> {
        let records = cx.weak_entity();
        move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
            records.update(cx, |records, _| records.held = true).ok();
        }
    }

    /// Picks an entry with a click if Shift or the key for that is held. Says whether it did.
    fn click_picks(&mut self, id: &str, place: usize, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let keys = event.modifiers();
        if self.framed {
            return true;
        }
        // After a tap, which is over before anything is drawn again, this would still wait for the pointer
        // to be let go of, and then let go of what is picked.
        self.band = None;
        if keys.shift || system::is_command(&keys, cx) {
            self.pick_row(id, place, keys.shift, window, cx);
            return true;
        }
        self.unpick(cx);
        false
    }

    /// The menu of an entry, or of all that are picked if it is one of them.
    fn entry_menu(&self, id: &str, cx: &App) -> Menu<Act> {
        let several = self.picked.contains(id) && self.chosen(cx).len() > 1;
        if several { self.picked_menu(cx) } else { self.row_menu(id, cx) }
    }

    fn unpick(&mut self, cx: &mut Context<Self>) {
        self.picked.clear();
        self.last = None;
        cx.notify();
    }

    /// The rows that are picked and still in the view, so that nothing is done to one that is not.
    fn chosen(&self, cx: &App) -> Vec<String> {
        if self.picked.is_empty() {
            return Vec::new();
        }
        let rows = self.arranged(cx).into_iter();
        rows.filter(|row| self.picked.contains(&row.id)).map(|row| row.id.clone()).collect()
    }

    /// Those of them that have properties. A base may find other databases too, which have none.
    fn notes(&self, cx: &App) -> Vec<String> {
        let workspace = self.workspace(cx);
        let is_note = |id: &String| workspace.node(id).is_some_and(|node| !node.is_database());
        self.chosen(cx).into_iter().filter(is_note).collect()
    }

    /// What all rows that are picked have for a property.
    fn shared(&self, property: &str, cx: &App) -> Value {
        let Some(kind) = self.property(property, cx).map(|property| &property.kind) else {
            return Value::Empty;
        };
        common(kind, self.notes(cx).iter().map(|row| self.own_value(row, property, cx)))
    }

    /// Gives all rows that are picked the same value.
    fn fill(&mut self, property: &str, value: Value, cx: &mut Context<Self>) {
        let values = self.notes(cx).into_iter().map(|row| (row, value.clone())).collect();
        self.set_each(property, values, cx);
    }

    /// Adds one of several values to all rows that are picked, or takes it from them, and leaves the
    /// others that each has.
    fn tick(&mut self, property: &str, item: &str, on: bool, cx: &mut Context<Self>) {
        let Some(kind) = self.property(property, cx).map(|property| property.kind.clone()) else {
            return;
        };
        let values = self.notes(cx).into_iter().filter_map(|row| {
            let mut items = self.own_value(&row, property, cx).items().to_vec();
            if items.iter().any(|own| own == item) == on {
                return None;
            }
            if on {
                items.push(item.to_owned());
            } else {
                items.retain(|own| own != item);
            }
            Some((row, several(&kind, items)))
        });
        let values = values.collect();
        self.set_each(property, values, cx);
    }

    fn set_each(&mut self, property: &str, values: Vec<(String, Value)>, cx: &mut Context<Self>) {
        let database = self.database.clone();
        self.library.update(cx, |library, cx| {
            library.change(&database, "save the values", cx, |workspace| {
                values.into_iter().try_for_each(|(row, value)| {
                    workspace.set_value_in(&database, &row, property, value)
                })
            });
        });
    }

    // ------------------------------------------------------------ rows

    fn arranged<'a>(&self, cx: &'a App) -> Vec<&'a Row> {
        let workspace = self.workspace(cx);
        let (Some(data), Some(view)) = (self.data(cx), self.current(cx)) else {
            return Vec::new();
        };
        let rows = workspace.rows(&self.database);
        data.arrange(&self.seen(cx), view, rows, Stamp::today().date)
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
                    // Any of several would do, which is not for this to say.
                    _ if operand.is_empty() || operands(operand).count() > 1 => continue,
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
        values.extend(with.into_iter().filter(|(property, _)| {
            // Such as the folder that the rows of a group are in.
            self.property(property, cx).is_some_and(|property| !property.kind.is_computed())
        }));
        let gathers = self.gathers(cx);
        let view = self.current(cx).map(|view| view.id.clone());
        let database = self.database.clone();
        let made = self.library.update(cx, |library, cx| {
            library.change(&database, "make a page", cx, |workspace| {
                let id = workspace.add_row(&database, view.as_deref(), "")?;
                if gathers {
                    for (property, value) in values {
                        workspace.set_value_in(&database, &id, &property, value)?;
                    }
                } else if !values.is_empty() {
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
        let rows = self.arranged(cx);
        // A note that a base does not find for want of something can only be gone on with on its page.
        let open = open || (self.gathers(cx) && !rows.iter().any(|row| row.id == id));
        self.limit = self.limit.max(rows.len());
        let title = self
            .data(cx)
            .and_then(Database::title)
            .map(|title| title.id.clone());
        match title {
            Some(title) if !open => self.edit_cell(&id, &title, 0, window, cx),
            _ => self.open(&id, cx),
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
            self.keep_timing(row, *timing, cx);
            return;
        }
        // Nor does the list of options close for a change to one of them.
        let within = matches!(act, Act::ColorChoice(..) | Act::MoveChoice(..) | Act::DropChoice(..));
        if !within || self.over.is_none() {
            self.commit(cx);
        }
        self.head = match act {
            Act::Rename(_, place)
            | Act::ChangeIcon(_, place)
            | Act::EditFormula(_, place)
            | Act::Kind(_, _, place)
            | Act::NewChoice(_, place) => *place,
            _ => 0,
        };
        match act.clone() {
            Act::Rename(id, _) => {
                let name = self.label(&id, cx).unwrap_or_default();
                self.start(Spot::Property(id), Task::RenameProperty, &name, "Name", window, cx);
            }
            Act::ChangeIcon(id, _) => {
                window.focus(&self.focus, cx);
                self.heading = Some(Heading { id, anchor: SurfaceAnchor::new(), icons: None });
                cx.notify();
            }
            Act::EditFormula(id, _) => {
                let text = match self.property(&id, cx).map(|property| &property.kind) {
                    Some(PropertyKind::Formula { expression }) => expression.clone(),
                    _ => String::new(),
                };
                let hint = "prop(\"Price\") * 1.2";
                self.start(Spot::Property(id), Task::Formula, &text, hint, window, cx);
            }
            Act::Kind(id, kind, _) => self.set_kind(&id, kind, window, cx),
            Act::Format(id, format) => self.change(cx, |database| {
                if let Some(property) = database.property_mut(&id) {
                    property.kind = PropertyKind::Number { format };
                }
            }),
            Act::NewChoice(id, _) => {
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
            Act::MoveChoice(id, name, up) => self.change_choices(&id, cx, |options| {
                if let Some(at) = options.iter().position(|option| option.name == name)
                    && let Some(to) = at.checked_add_signed(if up { -1 } else { 1 })
                    && to < options.len()
                {
                    options.swap(at, to);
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
                        && !kind.is_date()
                        && !matches!(kind, PropertyKind::Checkbox)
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
                if let Some(Filter::Rule { test, operand, .. }) = rules_mut(&mut view.filter).get_mut(index) {
                    *test = new;
                    if !new.takes_several() {
                        let first = operands(operand).next().unwrap_or_default().to_owned();
                        *operand = first;
                    }
                }
            }),
            Act::Operand(index, text) => self.set_operand(index, text, false, cx),
            Act::Toggle(index, text) => self.change_view(cx, |view| {
                if let Some(Filter::Rule { operand, .. }) = rules_mut(&mut view.filter).get_mut(index) {
                    *operand = toggled(operand, &text);
                }
            }),
            Act::AddOperand(index) => {
                self.start(Spot::Rule(index), Task::Another, "", "Value", window, cx);
            }
            Act::EditOperand(index) => {
                let text = self
                    .current(cx)
                    .and_then(|view| match rules(&view.filter).get(index) {
                        Some(Filter::Rule { operand, .. }) => Some(operand.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                // Only a day can be read as one.
                let text = Stamp::parse(&text).map_or(text, Stamp::as_typed);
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
                self.show_new(cx, |database| {
                    id = database.add_property(name, kind);
                    id.clone()
                });
                let act = if formula {
                    Act::EditFormula(id, 0)
                } else {
                    Act::Rename(id, 0)
                };
                self.act(&act, window, cx);
            }
            Act::AddKey(key) => {
                if let Some(new) = self.workspace(cx).property_for(&self.database, &key) {
                    self.show_new(cx, |database| {
                        let id = new.id.clone();
                        database.properties.push(new);
                        id
                    });
                }
            }
            Act::AddField(field) => self.show_new(cx, |database| database.add_file_field(field)),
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
                let name = self.data(cx).map(|data| data.free_view_name(layout.label()));
                let view = View::new(&name.unwrap_or_default(), layout);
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
                let copy = self.data(cx).and_then(|data| {
                    let view = data.view(&id)?;
                    let name = data.free_view_name(&format!("{} copy", view.name));
                    Some(View { id: quire_core::fresh_id(), name, ..view.clone() })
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
            Act::ShiftView(id, by) => {
                let views = self.data(cx).map(|data| data.views.as_slice()).unwrap_or_default();
                let at = views.iter().position(|view| view.id == id);
                let to = at.and_then(|at| views.get(at.checked_add_signed(by)?));
                if let Some(to) = to.map(|view| view.id.clone()) {
                    self.move_view(&id, &to, cx);
                }
            }
            Act::DropView(id) => self.change(cx, |database| {
                if database.views.len() > 1 {
                    database.views.retain(|view| view.id != id);
                    if database.default_view.as_ref() == Some(&id) {
                        database.default_view = None;
                    }
                }
            }),
            Act::Open(id) => self.open(&id, cx),
            Act::Reveal(id) => {
                let workspace = self.workspace(cx);
                let file = file_of(&id).map(|path| workspace.root().join(path));
                if let Some(file) = file.or_else(|| workspace.file(&id)) {
                    cx.reveal_path(&file);
                }
            }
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
            Act::PickRow(id, place) => self.pick_row(&id, place, false, window, cx),
            Act::Unpick => self.unpick(cx),
            Act::Fill(property, value) => self.fill(&property, value, cx),
            Act::Tick(property, item, on) => self.tick(&property, &item, on, cx),
            Act::FillCell(row, property, place) => {
                self.together = true;
                self.edit_cell(&row, &property, place, window, cx);
            }
            Act::CopyPicked => {
                let (database, rows) = (self.database.clone(), self.chosen(cx));
                self.library.update(cx, |library, cx| {
                    library.change(&database, "copy the pages", cx, |workspace| {
                        rows.iter().try_for_each(|id| workspace.duplicate(id).map(|_| ()))
                    });
                });
            }
            Act::TrashPicked => {
                let (database, rows) = (self.database.clone(), self.chosen(cx));
                self.unpick(cx);
                self.library.update(cx, |library, cx| {
                    library.change(&database, "move the pages to the bin", cx, |workspace| {
                        rows.iter().try_for_each(|id| workspace.move_to_trash(id))
                    });
                });
            }
        }
    }

    /// Adds a property. One of a base from Obsidian is only for the view that it was asked for in.
    fn show_new(&mut self, cx: &mut Context<Self>, add: impl FnOnce(&mut Database) -> String) {
        let view = self.current(cx).map(|view| view.id.clone());
        self.change(cx, |database| {
            let known: Vec<String> = database.properties.iter().map(|one| one.id.clone()).collect();
            let id = add(database);
            let new = !known.contains(&id);
            for other in &mut database.views {
                if Some(&other.id) == view.as_ref() {
                    other.hidden.retain(|hidden| *hidden != id);
                } else if database.gathers && new {
                    other.hidden.push(id.clone());
                }
            }
        });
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
        self.unpick(cx);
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

    /// Puts a view where another is, which makes way for it.
    fn move_view(&mut self, id: &str, to: &str, cx: &mut Context<Self>) {
        // What is on screen stays there, also if it was only shown for being the first.
        self.view = self.current(cx).map(|view| view.id.clone());
        self.change(cx, |database| {
            let at = |id: &str| database.views.iter().position(|view| view.id == id);
            if let (Some(from), Some(to)) = (at(id), at(to)) {
                let view = database.views.remove(from);
                database.views.insert(to, view);
            }
        });
    }

    /// The menu of a column, once its name is let go of again: until then it could be dragged.
    fn open_head(
        &self,
        id: &str,
        place: usize,
        head: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Menu { entries, picks } = self.property_menu(id, place, cx);
        if entries.is_empty() {
            return;
        }
        let records = cx.entity();
        float::open_menu_below(entries, head, window, cx, move |row, window, cx| {
            if let Some(Some(act)) = picks.get(row) {
                records.update(cx, |records, cx| records.act(act, window, cx));
            }
        });
    }

    fn present_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(heading) = self.heading.as_ref().filter(|heading| heading.icons.is_none()) else {
            return;
        };
        let (id, anchor) = (heading.id.clone(), heading.anchor.clone());
        let current = self.property(&id, cx).and_then(|property| property.icon.clone());
        let records = cx.weak_entity();
        let tell = move |event: &IconEvent, window: &mut Window, cx: &mut App| {
            records.update(cx, |records, cx| records.heading_icon(event, window, cx)).ok();
        };
        let icons = icon_picker::open(&anchor, current, Kinds::Symbols, window, cx, tell);
        match &mut self.heading {
            Some(heading) if icons.is_some() => heading.icons = icons,
            _ => self.close(window, cx),
        }
    }

    fn heading_icon(&mut self, event: &IconEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.heading.as_ref().map(|heading| heading.id.clone()) else {
            return;
        };
        let icon = match event {
            IconEvent::Picked { icon, .. } => Some(Some(icon.clone())),
            IconEvent::Removed => Some(None),
            IconEvent::Picture | IconEvent::Closed | IconEvent::Left => None,
        };
        if let Some(icon) = icon {
            self.change(cx, |database| {
                if let Some(property) = database.property_mut(&id) {
                    property.icon = icon;
                }
            });
        }
        self.close(window, cx);
    }

    fn rename_property(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        if name.is_empty() || self.label(id, cx).is_none_or(|label| label == name) {
            return;
        }
        self.change(cx, |database| {
            let name = database.free_name(name);
            if let Some(property) = database.property_mut(id) {
                property.name = name;
            }
        });
    }

    /// Where the symbols to pick from point to, if they are for this column. They open as soon as this is drawn.
    fn draw_heading(&self, id: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let heading = self.heading.as_ref().filter(|heading| heading.id == id)?;
        let waiting = heading.icons.is_none();
        let records = cx.weak_entity();
        let place = canvas(
            move |_, window, cx| {
                if waiting {
                    window.defer(cx, move |window, cx| {
                        records.update(cx, |records, cx| records.present_icons(window, cx)).ok();
                    });
                }
            },
            |_, _, _, _| (),
        );
        let within = div().absolute().inset_0().max_w(px(180.));
        Some(within.child(anchor(&heading.anchor, place.size_full())).into_any_element())
    }

    /// Finds the column under the pointer while another is dragged. Anywhere on the table will do.
    fn hold_column(
        &mut self,
        place: usize,
        names: &Column,
        event: &gpui::DragMoveEvent<DraggedColumn>,
        cx: &mut Context<Self>,
    ) {
        /// This close to an edge, what is beyond it comes into view.
        const NEAR: Pixels = px(28.);
        const STEP: Pixels = px(12.);
        let dragged = event.drag(cx);
        let (own, id) = (dragged.database == self.database, dragged.id.clone());
        let (table, at) = (event.bounds, event.event.position);
        let landing = (own && table.contains(&at))
            .then(|| self.landing_at(place, names, &id, at.x - table.left(), cx))
            .flatten();
        if table.contains(&at) && own {
            let offset = names.scroll.offset();
            let least = -names.scroll.max_offset().x;
            let by = if at.x < table.left() + NEAR {
                STEP
            } else if at.x > table.right() - NEAR {
                -STEP
            } else {
                px(0.)
            };
            let x = (offset.x + by).clamp(least.min(px(0.)), px(0.));
            if x != offset.x {
                names.scroll.set_offset(gpui::point(x, offset.y));
                cx.notify();
            }
        }
        // Each table hears of this, and only answers for itself.
        let mine = self.landing.as_ref().is_some_and(|landing| landing.place == place);
        if landing != self.landing && (landing.is_some() || mine) {
            self.landing = landing;
            cx.notify();
        }
    }

    fn landing_at(&self, place: usize, names: &Column, dragged: &str, x: Pixels, cx: &App) -> Option<Landing> {
        let (data, view) = (self.data(cx)?, self.current(cx)?);
        let shown: Vec<&Property> = data.shown(view).collect();
        let shift = names.shift();
        let within = x - names.scroll.offset().x;
        let mut left = px(0.);
        let mut columns: Vec<(Pixels, Pixels)> = Vec::new();
        for property in &shown {
            let width = self.width(view, property);
            let moved = if property.kind == PropertyKind::Title { shift } else { px(0.) };
            columns.push((left + moved, left + moved + width));
            left += width;
        }
        // The names lie over what has gone under them. Nothing goes before them, so what is held there is to
        // come right after.
        let title = shown.iter().position(|property| property.kind == PropertyKind::Title);
        let is_over = |&index: &usize| (columns[index].0..columns[index].1).contains(&within);
        let from = shown.iter().position(|property| property.id == dragged)?;
        if let Some(title) = title.filter(is_over) {
            let to = shown.get(title + 1).filter(|to| to.id != dragged)?;
            return Some(Landing { place, to: to.id.clone(), at: columns[title].1 });
        }
        let over = (0..shown.len()).find(is_over)?;
        let at = match over.cmp(&from) {
            std::cmp::Ordering::Less => columns[over].0,
            std::cmp::Ordering::Equal => return None,
            std::cmp::Ordering::Greater => columns[over].1,
        };
        Some(Landing { place, to: shown[over].id.clone(), at })
    }

    fn drop_column(&mut self, dragged: &DraggedColumn, cx: &mut Context<Self>) {
        let Some(landing) = self.landing.take() else {
            return;
        };
        cx.notify();
        let view = self.current(cx).map(|view| view.id.clone());
        if let Some(view) = view.filter(|_| dragged.database == self.database) {
            self.change(cx, |database| database.shift(&view, &dragged.id, &landing.to));
        }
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
            self.act(&Act::EditFormula(id.to_owned(), self.head), window, cx);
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
        let mut databases: Vec<&Node> =
            workspace.nodes().filter(|node| node.is_database() && !node.gathers()).collect();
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
                menu.submenu(&property.name, property.symbol(), ways)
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
        let menu = Menu::new().each(simple, add).separator();
        if self.gathers(cx) {
            // What is of the file itself is among the properties already.
            return menu.each(rest.into_iter().take(1), add);
        }
        let menu = menu.submenu("Relation", "arrow.up.right", relations);
        let menu = if rollups.entries.is_empty() {
            menu.note("Rollup (needs a relation)")
        } else {
            menu.submenu("Rollup", "magnifyingglass", rollups)
        };
        menu.each(rest, add)
    }

    /// What there is to add as a property. A base finds notes that have some already.
    fn additions(&self, cx: &App) -> Menu<Act> {
        let kinds = self.kinds(cx, Act::Add);
        let Some(data) = self.data(cx).filter(|data| data.gathers) else {
            return kinds;
        };
        let keys = self.workspace(cx).further_keys(&self.database);
        let none = keys.is_empty();
        let keys = Menu::new().each(keys.into_iter().take(40), |menu, key| {
            menu.item(&key.clone(), "", Act::AddKey(key))
        });
        let shown = |field: &FileField| {
            let kind = PropertyKind::File { field: *field };
            data.properties.iter().any(|property| property.kind == kind)
        };
        let fields = FileField::ALL.into_iter().filter(|field| !shown(field));
        let fields = Menu::new().each(fields, |menu, field| {
            menu.item(field.label(), field.symbol(), Act::AddField(field))
        });
        Menu::new()
            .when(!none, |menu| menu.submenu("From the Notes", "doc.text", keys))
            .submenu("From the Files", "folder", fields)
            .separator()
            .submenu("New", "plus", kinds)
    }

    /// What can be done with one of the options of a property. Those of notes from elsewhere are
    /// there for as long as a note has them.
    fn choice_menu(property: &str, option: &Choice, ours: bool) -> Menu<Act> {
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
            .item("Move Up", "arrow.up", act(|property, name| Act::MoveChoice(property, name, true)))
            .item("Move Down", "arrow.down", act(|property, name| Act::MoveChoice(property, name, false)))
            .when(ours, |menu| menu.separator().item("Delete", "trash", act(Act::DropChoice)))
    }

    fn property_menu(&self, id: &str, place: usize, cx: &App) -> Menu<Act> {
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
        if self.is_fixed(cx) {
            return Menu::new().note("The query says what is shown here");
        }
        let mut menu = Menu::new()
            .item("Rename…", "pencil", Act::Rename(own(), place))
            .item("Change Icon…", "face.smiling", Act::ChangeIcon(own(), place));
        if let PropertyKind::Formula { .. } = property.kind {
            menu = menu.item("Edit Formula…", "function", Act::EditFormula(own(), place));
        }
        if !title && !matches!(property.kind, PropertyKind::File { .. }) {
            let at = own();
            let kinds = self.kinds(cx, move |kind| Act::Kind(at.clone(), kind, place));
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
                menu.submenu(&option.name, "", Self::choice_menu(id, option, !data.gathers))
            });
            let list = list
                .separator()
                .item("New Option…", "plus", Act::NewChoice(own(), place));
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
            menu = menu.submenu("Calculate", "sum", ways);
            // The names are always the first column.
            if !title {
                let shown: Vec<&Property> = data.shown(view).collect();
                let at = shown.iter().position(|other| other.id == id).unwrap_or_default();
                menu = menu
                    .separator()
                    .when(at > 1, |menu| menu.item("Move Left", "arrow.left", Act::Shift(own(), -1)))
                    .when(at + 1 < shown.len(), |menu| {
                        menu.item("Move Right", "arrow.right", Act::Shift(own(), 1))
                    })
                    .item("Hide", "eye.slash", Act::Show(own(), false));
            }
        }
        if !title && data.properties.len() > 1 {
            menu = menu
                .separator()
                .item(
                    // The notes keep theirs.
                    if data.gathers { "Remove from Database" } else { "Delete Property" },
                    "trash",
                    Act::Remove(own()),
                );
        }
        menu
    }

    fn view_menu(&self, id: &str, cx: &App) -> Menu<Act> {
        let data = self.data(cx);
        let views = data.map(|data| data.views.as_slice()).unwrap_or_default();
        let several = views.len() > 1;
        let first = views.first().is_some_and(|view| view.id == id);
        let last = views.last().is_some_and(|view| view.id == id);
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
                    .when(!first, |menu| {
                        menu.item("Move Left", "arrow.left", Act::ShiftView(id.to_owned(), -1))
                    })
                    .when(!last, |menu| {
                        menu.item("Move Right", "arrow.right", Act::ShiftView(id.to_owned(), 1))
                    })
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
                let entry = MenuEntry::item(data.label(property).to_owned())
                    .symbol(property.symbol())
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
            let dated = property.kind.is_date();
            let on = by.as_ref() == Some(&property.id);
            dated.then(|| (on, Act::DateBy(property.id.clone())))
        });
        let sorts = data.properties.iter().fold(Menu::new(), |menu, property| {
            let ways = Menu::new()
                .item("Ascending", "arrow.up", Act::Sort(property.id.clone(), false))
                .item("Descending", "arrow.down", Act::Sort(property.id.clone(), true));
            menu.submenu(data.label(property), property.symbol(), ways)
        });
        let filters = list(&|property| Some((false, Act::Filter(property.id.clone()))));
        let dated = matches!(view.layout, Layout::Calendar | Layout::Timeline);
        // One that is written in a page is only there while that is open.
        let inline = self.workspace(cx).inline_source(&self.database).is_some();
        let shared = self.library.read(cx).calendars.shows(&self.database, &view.id);
        let grouped = view.layout.is_grouped();
        Menu::new()
            .submenu("Layout", view.layout.symbol(), layouts)
            .submenu("Properties", "eye", shown)
            .when(grouped, |menu| {
                menu.submenu("Group By", "rectangle.3.group", groups)
            })
            .when(dated, |menu| menu.submenu("Show By", "calendar", dates))
            // Also in another layout, so that it can always be turned off.
            .when((view.layout == Layout::Calendar || shared) && !inline, |menu| {
                let entry = MenuEntry::item(crate::calendar::title(shared))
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
                self.additions(cx),
            )
    }

    /// What can be done to all rows that are picked, first of all to the property under the pointer.
    fn picked_menu(&self, cx: &App) -> Menu<Act> {
        let (rows, notes) = (self.chosen(cx), self.notes(cx));
        let count = |rows: &[String]| match rows.len() {
            1 => "1 Entry".to_owned(),
            count => format!("{count} Entries"),
        };
        let pressed = self.pressed.as_ref().filter(|_| !notes.is_empty());
        let menu = pressed.and_then(|(row, id, place)| {
            let property = self.property(id, cx)?;
            let own = || id.clone();
            let now = self.shared(id, cx);
            let menu = Menu::new().note(format!("{} of {}", self.label(id, cx)?, count(&notes)));
            let options = property.kind.options().into_iter().flatten();
            let entry = |option: &Choice, on: bool| {
                let entry = MenuEntry::item(option.name.clone()).checked(on);
                match option.color {
                    Some(color) => entry.dot(theme::dot(color)),
                    None => entry,
                }
            };
            let set = || Act::FillCell(row.clone(), own(), *place);
            let menu = match &property.kind {
                PropertyKind::Select { .. } | PropertyKind::Status { .. } => menu.each(options, |menu, option| {
                    let value = Value::Choice(option.name.clone());
                    menu.entry(entry(option, now == value), Act::Fill(own(), value))
                }),
                PropertyKind::MultiSelect { .. } => menu.each(options, |menu, option| {
                    let on = now.items().contains(&option.name);
                    menu.entry(entry(option, on), Act::Tick(own(), option.name.clone(), !on))
                }),
                PropertyKind::Checkbox => menu.each([("Ticked", true), ("Not Ticked", false)], |menu, (name, on)| {
                    let value = Value::Checked(on);
                    let entry = MenuEntry::item(name).checked(now == value);
                    menu.entry(entry, Act::Fill(own(), value))
                }),
                PropertyKind::Text
                | PropertyKind::Number { .. }
                | PropertyKind::Url
                | PropertyKind::Email
                | PropertyKind::Phone => menu.item("Set Value…", "pencil", set()),
                PropertyKind::Date => menu.item("Set Date…", "calendar", set()),
                PropertyKind::Relation { .. } => menu.item("Choose Pages…", "pencil", set()),
                PropertyKind::Files => menu,
                // The names are each their own, and what is worked out is not for anyone to set.
                _ => return None,
            };
            let clears = property.kind != PropertyKind::Checkbox;
            let clear = |menu: Menu<Act>| {
                menu.separator().item("Clear", "minus.circle", Act::Fill(own(), Value::Empty))
            };
            Some(menu.when(clears, clear).separator())
        });
        menu.unwrap_or_default()
            .item(format!("Duplicate {}", count(&rows)), "plus.square.on.square", Act::CopyPicked)
            .item("Deselect", "xmark", Act::Unpick)
            .separator()
            .item(format!("Move {} to Bin", count(&rows)), "trash", Act::TrashPicked)
    }

    fn row_menu(&self, id: &str, cx: &App) -> Menu<Act> {
        let gathers = self.gathers(cx);
        if file_of(id).is_some() {
            return Menu::new()
                .item("Open", "arrow.up.forward.app", Act::Open(id.to_owned()))
                .item(system::SHOW, "folder", Act::Reveal(id.to_owned()));
        }
        let table = self
            .current(cx)
            .is_some_and(|view| view.layout == Layout::Table && view.sorts.is_empty() && !gathers);
        let menu = Menu::new()
            .item("Open", "arrow.up.left.and.arrow.down.right", Act::Open(id.to_owned()))
            .when(table, |menu| {
                menu.item("Insert Below", "arrow.down.to.line", Act::InsertBelow(id.to_owned()))
            })
            .item("Duplicate", "plus.square.on.square", Act::CopyRow(id.to_owned()))
            .item("Copy Link", "link", Act::LinkRow(id.to_owned()))
            // Only a table shows which are picked.
            .when(self.is_table(cx), |menu| {
                let place = self.pressed.as_ref().filter(|(row, ..)| row == id).map_or(0, |pressed| pressed.2);
                menu.item(
                    if self.picked.contains(id) { "Deselect" } else { "Select" },
                    "checkmark.circle",
                    Act::PickRow(id.to_owned(), place),
                )
            })
            .when(!gathers, |menu| {
                menu.item("Use as Template", "doc.on.doc", Act::Template(id.to_owned()))
            })
            .when(gathers, |menu| menu.item(system::SHOW, "folder", Act::Reveal(id.to_owned())));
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
                // Several can be ticked, one after the other, where any of them may be meant.
                let several = test.takes_several() && property.kind != PropertyKind::Checkbox;
                let chosen: Vec<&str> = operands(operand).filter(|one| !one.is_empty()).collect();
                let mut pick = |title: &str, value: &str| {
                    let act = if several { Act::Toggle } else { Act::Operand };
                    let entry = MenuEntry::item(title.to_owned()).checked(chosen.contains(&value));
                    menu = std::mem::take(&mut menu).entry(entry, act(index, value.into()));
                };
                // What was typed is there to be taken out again.
                let typed = |known: &dyn Fn(&str) -> bool| -> Vec<(String, String)> {
                    let typed = chosen.iter().filter(|one| !known(one));
                    let title = |one: &str| Stamp::parse(one).map_or(one.to_owned(), Stamp::as_typed);
                    typed.map(|one| (title(one), (*one).to_owned())).collect()
                };
                let another = |menu: Menu<Act>, title: &str, more: &str| match several && !chosen.is_empty() {
                    true => menu.item(more, "", Act::AddOperand(index)),
                    false => menu.item(title, "", Act::EditOperand(index)),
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
                    kind if kind.is_date() => {
                        for (title, value) in DAYS {
                            pick(title, value);
                        }
                        for (title, value) in typed(&|one| DAYS.iter().any(|(_, value)| *value == one)) {
                            pick(&title, &value);
                        }
                        menu = another(menu, "Another Day…", "Another Day…");
                    }
                    kind => match kind.options() {
                        Some(options) => {
                            for option in options {
                                pick(&option.name, &option.name);
                            }
                            for (title, value) in typed(&|one| options.iter().any(|option| option.name == one)) {
                                pick(&title, &value);
                            }
                        }
                        None => {
                            for value in chosen.iter().filter(|_| several) {
                                pick(value, value);
                            }
                            menu = another(menu, "Value…", "Another Value…");
                        }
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
    ) -> ContextMenu {
        let entity = cx.entity();
        menu_on(
            id.into(),
            child,
            move |cx| build(entity.read(cx), cx),
            cx.listener(|records, act: &Act, window, cx| records.act(act, window, cx)),
        )
    }

    // ------------------------------------------------------------ drawing values

    /// The icon before the name of a row, or of what a link leads to.
    fn small_icon(&self, id: &str, size: Pixels, cx: &App) -> AnyElement {
        let workspace = self.workspace(cx);
        match workspace.node(id) {
            Some(node) => crate::page::small_icon(node, workspace.root(), size),
            None => {
                let symbol = symbol_of(file_of(id).unwrap_or_default());
                theme::symbol(symbol, size * 0.92, SystemColor::SecondaryLabel)
            }
        }
    }

    fn show(&self, property: &Property, value: &Value, wrap: bool, cx: &Context<Self>) -> AnyElement {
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
                .child(theme::tick_box(*on))
                .into_any_element(),
            Value::Choice(_) | Value::Choices(_) => {
                // A rollup shows the choices of another database, whose colours it has not got.
                let options = property.kind.options();
                let color = |name: &str| {
                    let mut options = options.into_iter().flatten();
                    options.find(|option| option.name == name)?.color
                };
                row()
                    .children(value.items().iter().map(|name| {
                        tag(link_name(name).unwrap_or(name), color(name))
                    }))
                    .into_any_element()
            }
            Value::Links(ids) => {
                let workspace = self.workspace(cx);
                // Those of a relation are picked in the cell, which is what a click there is for.
                let leads = property.kind.is_computed();
                row()
                    .children(ids.iter().enumerate().filter_map(|(index, id)| {
                        let Some(found) = workspace.row(id) else {
                            let name = link_name(id)?.to_owned();
                            return Some(
                                div().text_color(theme::secondary()).child(name).into_any_element(),
                            );
                        };
                        let shown = div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(self.small_icon(id, px(13.), cx))
                            .child(
                                div()
                                    .underline()
                                    .text_decoration_color(theme::label().opacity(0.3))
                                    .child(title_of(found).to_owned()),
                            );
                        if !leads {
                            return Some(shown.into_any_element());
                        }
                        let id = id.clone();
                        let place = SharedString::from(format!("link-{}-{index}", property.id));
                        let shown = shown.id(place).cursor(CursorStyle::PointingHand);
                        let shown = shown.on_click(cx.listener(move |records, _, _, cx| {
                            cx.stop_propagation();
                            records.open(&id, cx);
                        }));
                        Some(shown.into_any_element())
                    }))
                    .into_any_element()
            }
            Value::Files(files) => row()
                .children(files.iter().map(|file| {
                    tag(file_parts(file).1, None)
                }))
                .into_any_element(),
            Value::Date(range) => text(range.label(today)),
            Value::Number(number) => text(match property.kind {
                PropertyKind::Number { format } => format.show(*number),
                PropertyKind::File { field: FileField::Size } => size_as_shown(*number),
                _ => plain_number(*number),
            }),
            // A link from Obsidian to a page, which may or may not be there.
            Value::Text(words) if dangling(words).is_some() => {
                text(link_name(words).unwrap_or_default().to_owned())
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
        let data = self.data(cx);
        let value = data.map(|data| value_of(&self.seen(cx), data, row, property));
        let value = value.unwrap_or_default();
        let key = format!("{place}-{}-{}", row.id, property.id);
        let spot = Spot::Cell(row.id.clone(), property.id.clone(), place);
        let editing = self.editing.as_ref().filter(|editing| editing.spot == spot);
        let over = self.over.as_ref().filter(|over| {
            over.row == row.id && over.property == property.id && over.place == place
        });
        let inline = editing.filter(|editing| editing.task == Task::Text);
        let content = match inline {
            Some(editing) => editing.field.clone().into_any_element(),
            None => self.show(property, &value, wrap, cx),
        };
        let address = Self::address(property, &value);
        // Without a day, there is nothing to be told of.
        let is_day = !value.is_empty()
            && data.and_then(Database::day_property).is_some_and(|day| day.id == property.id);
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
                    .rounded(px(2.))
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
            .children(over.map(|over| self.anchor(over, cx)))
            .on_click(cx.listener(move |records, event: &ClickEvent, window, cx| {
                let open = records.editing.as_ref().is_some_and(|editing| editing.spot == spot);
                // A click on the cell that a popover belongs to has closed that already.
                let over = records.over.as_ref().is_some_and(|over| {
                    over.row == id && over.property == column && over.place == place
                });
                if open || over {
                    return;
                }
                if records.only.is_none() && records.click_picks(&id, place, event, window, cx) {
                    return;
                }
                records.edit_cell(&id, &column, place, window, cx);
            }))
    }

    /// The icon of a row in a table. A box to pick the row takes its place under the pointer, and in all
    /// rows once one of them is picked.
    #[allow(clippy::too_many_arguments)]
    fn row_mark(
        &self,
        key: &str,
        row: &Row,
        place: usize,
        picked: bool,
        picking: bool,
        icon: AnyElement,
        cx: &Context<Self>,
    ) -> AnyElement {
        let slot = div().relative().flex().flex_none().items_center().justify_center().w(px(15.)).h(px(20.));
        if file_of(&row.id).is_some() {
            return slot.child(icon).into_any_element();
        }
        let group = SharedString::from(format!("pick-{key}"));
        let id = row.id.clone();
        let tick = div().absolute().inset_0().flex().items_center().justify_center();
        let tick = tick.child(theme::tick_box(picked));
        let slot = slot.id(group.clone()).group(group.clone()).cursor(CursorStyle::PointingHand);
        let slot = slot.on_mouse_down(MouseButton::Left, Self::hold(cx));
        let slot = slot.on_click(cx.listener(move |records, event: &ClickEvent, window, cx| {
            cx.stop_propagation();
            records.pick_row(&id, place, event.modifiers().shift, window, cx);
        }));
        if picking {
            return slot.child(tick).into_any_element();
        }
        slot.child(div().group_hover(group.clone(), |style| style.invisible()).child(icon))
            .child(tick.invisible().group_hover(group, |style| style.visible()))
            .into_any_element()
    }

    /// Where a popover points to. It opens as soon as this is drawn.
    fn anchor(&self, over: &Over, cx: &Context<Self>) -> Div {
        let waiting = over.popover.is_none();
        let records = cx.weak_entity();
        let place = canvas(
            move |_, window, cx| {
                if waiting {
                    window.defer(cx, move |window, cx| {
                        records.update(cx, |records, cx| records.present(window, cx)).ok();
                    });
                }
            },
            |_, _, _, _| (),
        );
        // At the top of a page a cell is much wider than what is in it, which is what it is to point to.
        let within = div().absolute().inset_0().max_w(px(180.));
        within.child(anchor(&over.anchor, place.size_full()))
    }

    fn draw_popover(&self, editing: &Editing, value: &Value, cx: &Context<Self>) -> AnyElement {
        let field = div()
            .px_2()
            .py_1()
            .rounded(theme::corner())
            .bg(theme::inset())
            .child(editing.field.clone());
        let content = panel()
            .p_2()
            .w(px(272.))
            .cursor(CursorStyle::Arrow)
            // The menu of the row below is not that of what is in here.
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|records, _, _, cx| records.commit(cx)));
        let content = match &editing.task {
            Task::Files => {
                let Spot::Cell(row, property, _) = editing.spot.clone() else {
                    return div().into_any_element();
                };
                let root = self.workspace(cx).root().to_owned();
                let files = value.items().iter().enumerate().map(|(index, file)| {
                    let web = file.contains("://");
                    let open = file.clone();
                    let path = root.join(file_parts(file).0);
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
                                .child(file_parts(file).1.to_owned())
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
                    small_button("add-file", "Choose File…").on_click(cx.listener(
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
                        small_button("done", "Done").on_click(cx.listener(|records, _, _, cx| {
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
            Some(value_of(&self.seen(cx), data, row, property))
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

    // ------------------------------------------------------------ drawing views

    /// The popover of a property, a rule or a view, if that is what is being edited.
    fn popover_at(&self, spot: &Spot, cx: &Context<Self>) -> Option<AnyElement> {
        let editing = self.editing.as_ref().filter(|editing| !editing.task.is_in_place())?;
        (editing.spot == *spot).then(|| self.draw_popover(editing, &Value::Empty, cx))
    }

    /// Where the name of a column or a view is typed, if that is what is being edited. It stands in for the
    /// name, with what is typed three points in.
    fn name_box(&self, spot: &Spot, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let editing = self.editing.as_ref().filter(|editing| editing.task.is_in_place())?;
        let field = (editing.spot == *spot).then(|| editing.field.clone())?;
        let shape = theme::name_box()
            .id("name-box")
            .occlude()
            // What is around it can be clicked and dragged.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|records, _, _, cx| records.commit(cx)))
            .child(div().flex_1().min_w_0().child(field));
        Some(shape)
    }

    /// The same for a property, next to its symbol.
    fn name_of_property(&self, id: &str, symbol: AnyElement, cx: &Context<Self>) -> Option<Div> {
        /// For less than that, it goes over what is beside it.
        const LEAST: Pixels = px(110.);
        let shape = self.name_box(&Spot::Property(id.to_owned()), cx)?;
        let shape = gpui::deferred(shape.flex_1().min_w(LEAST));
        Some(div().flex().items_center().pr(px(5.)).child(symbol).child(shape))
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
                .rounded(theme::corner())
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
                .map(|tab| match self.name_box(&Spot::View(other.id.clone()), cx) {
                    // As wide as what is typed.
                    Some(shape) => {
                        let typed = self.editing.as_ref().map(|editing| editing.field.read(cx).text().to_owned());
                        let room = div().invisible().h_0().px(px(6.)).child(typed.unwrap_or_default());
                        tab.child(div().flex().flex_col().my(px(-2.)).ml(px(-3.)).min_w(px(48.)).child(shape).child(room))
                    }
                    None => tab.child(theme::level(other.name.clone())),
                })
                .on_click(cx.listener(move |records, _, _, cx| {
                    records.use_view(id.clone(), cx);
                }))
                .when(!self.is_fixed(cx), |tab| {
                    let dragged = DraggedView {
                        database: self.database.clone(),
                        id: other.id.clone(),
                        name: other.name.clone().into(),
                    };
                    let (own, to) = (self.database.clone(), other.id.clone());
                    tab.on_drag(dragged, |dragged, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| dragged.clone())
                    })
                    .drag_over::<DraggedView>(move |style, dragged, _, _| {
                        if dragged.database == own {
                            style.bg(theme::accent().opacity(0.14))
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |records, dragged: &DraggedView, _, cx| {
                        if dragged.database == records.database {
                            records.move_view(&dragged.id, &to, cx);
                        }
                    }))
                });
            div()
                .relative()
                .child(self.menu(
                    format!("tab-menu-{menu}"),
                    tab,
                    {
                        let menu = menu.clone();
                        move |records, cx| match records.is_fixed(cx) {
                            true => Menu::new(),
                            false => records.view_menu(&menu, cx),
                        }
                    },
                    cx,
                ))
                .children(self.popover_at(&Spot::View(menu), cx))
        });
        // Only what has an id is drawn again when the pointer comes over it.
        let tool = |symbol: &'static str| {
            div()
                .id(symbol)
                .p(px(5.))
                .rounded(theme::corner())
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
        let fixed = self.is_fixed(cx);
        let gathers = data.gathers;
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
            .when(!fixed, |bar| bar.child(div().flex_none().child(more)))
            .child(div().flex_1())
            .when(!fixed, |bar| bar.child(options))
            .child(
                new_frame()
                    .ml_1()
                    .child(
                        new_half("new-row", true, gathers)
                            .pl(px(12.))
                            .pr(px(if gathers { 12. } else { 7. }))
                            .child(theme::level("New"))
                            .on_click(cx.listener(move |records, _, window, cx| {
                                records.add_row(Vec::new(), !table, window, cx);
                            })),
                    )
                    // Templates are of a database with pages of its own.
                    .when(!gathers, |new| {
                        new.child(new_line()).child(
                            self.menu(
                                "new-from",
                                new_half("new-from-half", false, true).child(new_arrow()),
                                |records, cx| records.template_menu(cx),
                                cx,
                            )
                            .opens_on_click(),
                        )
                    }),
            )
            .into_any_element()
    }

    /// What a filter says, as the bar has it.
    fn words(&self, data: &Database, rule: &Filter, cx: &App) -> String {
        let workspace = self.workspace(cx);
        let text = match rule {
            Filter::Rule { property, test, operand } => match data.property(property) {
                Some(property) => {
                    let show = |one: &str| match &property.kind {
                        PropertyKind::Checkbox if one == "true" => "checked".to_owned(),
                        PropertyKind::Checkbox => "unchecked".into(),
                        PropertyKind::Relation { .. } => {
                            workspace.node(one).map_or("…", Node::title).to_owned()
                        }
                        kind if kind.is_date() => {
                            Stamp::parse(one).map_or(one.to_owned(), Stamp::as_typed)
                        }
                        _ => link_name(one).unwrap_or(one).to_owned(),
                    };
                    let shown: Vec<String> = match test.needs_operand() {
                        true if operand.is_empty() => vec!["…".into()],
                        true => operands(operand).map(show).collect(),
                        false => Vec::new(),
                    };
                    let says = match test {
                        Test::Is if shown.len() > 1 => "is any of",
                        Test::IsNot if shown.len() > 1 => "is none of",
                        Test::Contains if shown.len() > 1 => "contains any of",
                        Test::DoesNotContain if shown.len() > 1 => "contains none of",
                        _ => test.label(&property.kind),
                    };
                    format!("{} {says} {}", data.label(property), shown.join(", "))
                }
                None => "A property that is gone".into(),
            },
            Filter::All(inner) | Filter::Any(inner) => {
                let all: Vec<String> = inner
                    .iter()
                    .enumerate()
                    .map(|(at, rule)| match (rule, self.words(data, rule, cx)) {
                        (Filter::Expression(source), _) if at > 0 => Filter::in_words_within(source),
                        (Filter::All(list) | Filter::Any(list), words) if list.len() > 1 => format!("({words})"),
                        (_, words) => words,
                    })
                    .collect();
                let between = if matches!(rule, Filter::All(_)) { " and " } else { " or " };
                match all.join(between) {
                    whole if whole.chars().count() > 70 => format!("{} filters", inner.len()),
                    whole => whole,
                }
            }
            Filter::Expression(source) => Filter::in_words(source),
        };
        text.trim().to_owned()
    }

    fn draw_rules(&self, data: &Database, view: &View, cx: &Context<Self>) -> Option<AnyElement> {
        if self.is_fixed(cx) {
            // It is all in the text of the query.
            return None;
        }
        let list = rules(&view.filter);
        let base = rules(&data.filter);
        if list.is_empty() && base.is_empty() && view.sorts.is_empty() {
            return None;
        }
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
                .child(theme::level(text))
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
                    chip(symbol, data.label(property).to_owned()),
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
        let within = match data.filter {
            Filter::Any(_) if base.len() > 1 => "All views, any of",
            _ => "All views",
        };
        // Obsidian has filters for a whole base, which cannot be made here, only removed.
        let base = base.iter().enumerate().map(|(index, rule)| {
            self.menu(
                format!("base-rule-{index}"),
                chip("line.3.horizontal.decrease.circle", format!("{within}: {}", self.words(data, rule, cx))),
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
                        chip("line.3.horizontal.decrease", self.words(data, rule, cx)),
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
        px(own.unwrap_or(usual).clamp(NARROWEST, WIDEST))
    }

    /// What is said below a column.
    fn calculated(
        &self,
        data: &Database,
        property: &Property,
        calculation: Calculation,
        rows: &[&Row],
        cx: &App,
    ) -> String {
        let values: Vec<Value> = rows
            .iter()
            .map(|row| value_of(&self.seen(cx), data, row, property))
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
        match (&result, &property.kind) {
            (Value::Number(number), PropertyKind::Number { format }) if sums => format.show(*number),
            (Value::Number(number), _) if calculation == Calculation::PercentFilled => {
                NumberFormat::Percent.show((number * 1000.).round() / 1000.)
            }
            _ => formula::show(&result, Stamp::today().date),
        }
    }

    /// All that is in the column that is to be as wide as that, laid out where nobody sees it. How wide it
    /// comes out is then the width of the column.
    fn draw_fit(
        &self,
        id: &str,
        data: &Database,
        view: &View,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let property = data.shown(view).find(|property| property.id == id)?;
        let is_title = property.kind == PropertyKind::Title;
        let is_day = data.day_property().is_some_and(|day| day.id == property.id);
        let line = || div().flex().flex_none().items_center().px_2();
        let head = line()
            .gap(px(6.))
            .text_size(px(12.))
            .child(theme::symbol(property.symbol(), px(12.), SystemColor::SecondaryLabel))
            .child(theme::level(data.label(property).to_owned()));
        let foot = view.calculations.get(&property.id).map(|calculation| {
            line()
                .gap(px(5.))
                .child(div().text_size(px(11.)).child(calculation.label()))
                .child(self.calculated(data, property, *calculation, rows, cx))
        });
        let cells = rows.iter().take(MEASURED).map(|row| {
            let value = value_of(&self.seen(cx), data, row, property);
            let signs = (is_day && !value.is_empty()).then(|| timing::signs(row)).flatten();
            line()
                .gap(px(6.))
                // The icon before a name, and what is around that.
                .when(is_title, |cell| cell.pl(px(31.)).font_weight(FontWeight::MEDIUM))
                .child(self.show(property, &value, false, cx))
                .children(signs)
                // The button that opens a link.
                .when(Self::address(property, &value).is_some(), |cell| {
                    cell.child(div().flex_none().w(px(8.)))
                })
        });
        let widest = Rc::new(Cell::new(0_f32));
        let measured = [head].into_iter().chain(foot).chain(cells).enumerate();
        let measured = measured.map(|(index, line)| {
            let widest = widest.clone();
            let measure = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| {
                widest.set(widest.get().max(f32::from(bounds.size.width)));
            };
            line.id(("fit", index))
                .relative()
                .child(canvas(measure, |_, _, _, _| ()).absolute().inset_0())
        });
        let measured: Vec<_> = measured.collect();
        let records = cx.weak_entity();
        // Comes after all of them.
        let done = canvas(
            move |_, window, cx| {
                // With the line beside it, and so that nothing is cut off for a part of a point.
                let width = (widest.get().ceil() + 2.).clamp(NARROWEST, WIDEST);
                window.defer(cx, move |_, cx| {
                    records.update(cx, |records, cx| records.finish_fit(width, cx)).ok();
                });
            },
            |_, _, _, _| (),
        );
        Some(
            div()
                .id("fit")
                .absolute()
                .top_0()
                .left_0()
                .w(px(WIDEST))
                .h_0()
                .overflow_hidden()
                .invisible()
                .flex()
                .flex_col()
                .items_start()
                .children(measured)
                .child(done)
                .into_any_element(),
        )
    }

    fn finish_fit(&mut self, width: f32, cx: &mut Context<Self>) {
        if let Some(id) = self.fit.take() {
            self.change_view(cx, |view| {
                view.widths.insert(id, width);
            });
            cx.notify();
        }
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
            .rounded(theme::corner())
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
                records.open(&id, cx);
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
        let fixed = self.is_fixed(cx);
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
            let name = data.label(property).to_owned();
            let dragged = DraggedColumn {
                database: self.database.clone(),
                id: property.id.clone(),
                name: name.clone().into(),
            };
            let (head, clicked) = (Rc::new(Cell::new(Bounds::default())), property.id.clone());
            let seen = head.clone();
            let label = div()
                .id(SharedString::from(format!("name-{place}-{id}")))
                .relative()
                .flex()
                .items_center()
                .gap(px(6.))
                .w_full()
                .h(px(31.))
                .px_2()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .child(theme::symbol(
                    property.symbol(),
                    px(12.),
                    SystemColor::SecondaryLabel,
                ))
                .child(theme::level(name).min_w_0().truncate())
                .child(canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| ()).absolute().inset_0())
                .on_mouse_down(MouseButton::Left, Self::hold(cx))
                .on_click(cx.listener(move |records, _, window, cx| {
                    records.open_head(&clicked, place, head.get(), window, cx);
                }))
                // The names stay where they are.
                .when(!fixed && !is_title(property), |label| {
                    label.on_drag(dragged, |dragged, _, _, cx| {
                        cx.stop_propagation();
                        cx.new(|_| dragged.clone())
                    })
                });
            let typing = (place == self.head).then(|| {
                let symbol = theme::symbol(property.symbol(), px(12.), SystemColor::SecondaryLabel);
                self.name_of_property(&id, symbol.into_any_element(), cx)
            });
            let typing = typing.flatten();
            let cell = div()
                .relative()
                .flex_none()
                .w(width)
                .border_r_1()
                .border_color(line)
                .child(match typing {
                    Some(typing) => typing.h(px(31.)).pl_2().gap(px(3.)).into_any_element(),
                    None => self
                        .menu(
                            format!("head-{place}-{id}"),
                            label,
                            {
                                let id = id.clone();
                                move |records, cx| records.property_menu(&id, place, cx)
                            },
                            cx,
                        )
                        .into_any_element(),
                })
                .when(!fixed, |cell| cell.child(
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
                                if event.click_count == 2 {
                                    records.resize = None;
                                    records.fit = Some(grip.clone());
                                    return cx.notify();
                                }
                                records.resize =
                                    Some((grip.clone(), event.position.x, f32::from(width)));
                            }),
                        ),
                ))
                .children(
                    (place == self.head)
                        .then(|| self.popover_at(&Spot::Property(id.clone()), cx))
                        .flatten(),
                )
                .children((place == self.head).then(|| self.draw_heading(&id, cx)).flatten());
            place_cell(property, cell)
        });
        let add = self
            .menu(
                format!("add-property-{place}"),
                div()
                    .id(SharedString::from(format!("add-property-button-{place}")))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size_full()
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(theme::hover()))
                    .child(theme::symbol("plus", px(12.), SystemColor::SecondaryLabel)),
                |records, cx| records.additions(cx),
                cx,
            )
            .opens_on_click();
        // Files that are no notes, and other databases, which a base may find as well.
        let is_other = |id: &str| workspace.node(id).is_none_or(Node::is_database);
        // Notes from elsewhere have no order of their own here.
        let sorted = !view.sorts.is_empty() || data.gathers;
        let from = group.map(|(_, value)| value.clone());
        let picking = rows.iter().any(|row| self.picked.contains(&row.id));
        let lines = rows.iter().take(self.limit).map(|row| {
            let key = format!("row-{place}-{}", row.id);
            let own = workspace.node(&row.id).and_then(|node| node.look.icon.clone());
            let menu = row.id.clone();
            let before = row.id.clone();
            let picked = self.picked.contains(&row.id);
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
                            None if is_other(&row.id) => self.small_icon(&row.id, px(14.), cx),
                            None => theme::symbol(
                                if body { "doc.text" } else { "doc" },
                                px(13.),
                                SystemColor::TertiaryLabel,
                            ),
                        };
                        cell.pl_2()
                            .font_weight(FontWeight::MEDIUM)
                            .child(self.row_mark(&key, row, place, picked, picking, shown, cx))
                    })
                    .child(cell.flex_1().min_w_0().when(title, |cell| {
                        // The rest of a row is for picking several.
                        cell.on_mouse_down(MouseButton::Left, Self::hold(cx)).on_drag(
                            DraggedRow::new(row, from.clone()),
                            |dragged, _, _, cx| cx.new(|_| dragged.clone()),
                        )
                    }))
                    .capture_any_mouse_down({
                        let pressed = (row.id.clone(), property.id.clone(), place);
                        cx.listener(move |records, _, _, _| records.pressed = Some(pressed.clone()))
                    })
                    .when(title, |cell| {
                        cell.child(
                            div()
                                .id(SharedString::from(format!("beside-{key}")))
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
                .when(picked, |line| {
                    let fill = theme::accent().opacity(0.14);
                    line.bg(fill).hover(move |style| style.bg(fill))
                })
                // Beside its cells. Each of those hears of this after it.
                .capture_any_mouse_down(cx.listener(|records, _, _, _| records.pressed = None))
                .children(cells)
                .relative()
                .child(self.spot(&row.id))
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
                move |records, cx| records.entry_menu(&menu, cx),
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
                (calculation.label(), self.calculated(data, property, calculation, rows, cx))
            });
            let label = div()
                .id(SharedString::from(format!("sum-{place}-{id}")))
                .flex()
                .justify_end()
                .items_baseline()
                .gap(px(5.))
                .w_full()
                .h(px(28.))
                // A line of text is 20 high, and on a common baseline it would be at the top.
                .pt(px(4.))
                .px_2()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .text_size(px(11.))
                .text_color(theme::secondary());
            let group = SharedString::from(format!("foot-{place}-{id}"));
            let label = match result {
                // In a narrow column it is what it is called that gives way, and not the result.
                Some((name, text)) => label.child(div().min_w_0().truncate().child(name)).child(
                    div()
                        .flex_none()
                        .text_size(TEXT)
                        .text_color(theme::label())
                        .child(text),
                ),
                None => label
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .child("Calculate"),
            };
            let cell = div().group(group.clone()).flex_none().w(self.width(view, property)).child(
                self.menu(
                    group,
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
        let landing = self.landing.as_ref().filter(|landing| landing.place == place && cx.has_active_drag());
        let landing = landing.map(|landing| {
            let line = div().absolute().top_0().bottom_0().w(px(2.)).bg(theme::accent());
            line.left((landing.at - px(1.)).max(px(0.)))
        });
        let over = names.clone();
        div()
            .id(SharedString::from(format!("table-{place}")))
            .w_full()
            .overflow_x_scroll()
            // Scrolling down is for the page around it, and is not to move this sideways.
            .restrict_scroll_to_axis()
            // The groups of a view go together.
            .track_scroll(&self.across)
            .on_drag_move::<DraggedColumn>(cx.listener(move |records, event, _, cx| {
                records.hold_column(place, &over, event, cx);
            }))
            .on_drop(cx.listener(|records, dragged: &DraggedColumn, _, cx| records.drop_column(dragged, cx)))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .min_w_full()
                    .w(shown
                        .iter()
                        .fold(px(40.), |sum, property| sum + self.width(view, property)))
                    .child(
                        // What is held is let go between columns, not between what is under them.
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .border_t_1()
                                    .border_b_1()
                                    .border_color(line)
                                    .text_size(px(12.))
                                    .text_color(theme::secondary())
                                    .children(head)
                                    .when(!fixed, |head| {
                                        head.child(names.beside(div().w(px(38.)).h(px(31.)).child(add)))
                                    }),
                            )
                            .children(lines)
                            .children(landing),
                    )
                    .when(more > 0, |table| {
                        table.child(
                            controls::button(SharedString::from(format!("more-{place}")), "Show More").on_click(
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
                                        .child(theme::level("New")),
                                ),
                            )
                            .on_click(cx.listener(move |records, _, window, cx| {
                                records.add_row(with.clone(), false, window, cx);
                            })),
                    )
                    .when(!fixed, |table| {
                        table.child(
                            div().flex().children(foot),
                        )
                    }),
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
        data.shown(view)
            .filter(|property| property.kind != PropertyKind::Title)
            .filter(|property| except != Some(property.id.as_str()))
            .filter_map(|property| {
                let value = value_of(&self.seen(cx), data, row, property);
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
        let picture = (view.layout == Layout::Gallery).then(|| self.preview(data, view, row, cx));
        let facts = self.facts(data, view, row, group.map(|(id, _)| id), cx);
        let (open, menu) = (row.id.clone(), row.id.clone());
        let card = div()
            .id(SharedString::from(key.clone()))
            .rounded(theme::block_corner())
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
            .relative()
            .child(self.spot(&row.id))
            .when(self.picked.contains(&row.id), |card| {
                let fill = theme::accent().opacity(0.14);
                card.bg(fill).border_color(theme::accent()).hover(move |style| style.bg(fill))
            })
            .on_mouse_down(MouseButton::Left, Self::hold(cx))
            .on_drag(
                DraggedRow::new(row, group.map(|(_, value)| value.clone())),
                |dragged, _, _, cx| cx.new(|_| dragged.clone()),
            )
            .on_click(cx.listener(move |records, event, window, cx| {
                if records.click_picks(&open, place, event, window, cx) {
                    return;
                }
                records.commit(cx);
                records.open(&open, cx);
            }));
        self.menu(
            format!("menu-{key}"),
            card,
            move |records, cx| records.entry_menu(&menu, cx),
            cx,
        )
        .into_any_element()
    }

    /// The top of a gallery's card: what the view says, the cover, the first picture, or the first words.
    fn preview(&self, data: &Database, view: &View, row: &Row, cx: &App) -> AnyElement {
        let workspace = self.workspace(cx);
        let root = workspace.root();
        // The card does not cut off what is in its corners. This is inside of its border.
        let round = px(7.);
        let frame = div()
            .w_full()
            .h(px(128.))
            .rounded_t(round)
            .overflow_hidden()
            .bg(theme::inset())
            .border_b_1()
            .border_color(theme::separator());
        let picture = |path: &str| {
            let shown = if path.contains("://") {
                img(SharedString::from(path.to_owned()))
            } else {
                pictures::picture(root.join(path))
            };
            shown.size_full().rounded_t(round).object_fit(ObjectFit::Cover)
        };
        if let Some(says) = data.picture(&self.seen(cx), view, row) {
            if says.contains("://") {
                return frame.child(picture(&says)).into_any_element();
            }
            let color = says.strip_prefix('#').filter(|hex| hex.len() == 6);
            if let Some(color) = color.and_then(|hex| u32::from_str_radix(hex, 16).ok()) {
                return frame.bg(gpui::rgb(color)).into_any_element();
            }
            let file = workspace.follow_link(&row.id, &says);
            if let Some(path) = file.as_deref().and_then(file_of) {
                return frame.child(picture(path)).into_any_element();
            }
        }
        let Some(node) = workspace.node(&row.id) else {
            let path = file_of(&row.id).unwrap_or_default();
            return match symbol_of(path) {
                "photo" => frame.child(picture(path)),
                symbol => frame
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(theme::symbol(symbol, px(34.), SystemColor::TertiaryLabel)),
            }
            .into_any_element();
        };
        if let Some(cover) = &node.look.cover {
            let corners = gpui::Corners {
                top_left: round,
                top_right: round,
                ..Default::default()
            };
            return cover::on_card(frame, cover, node.look.cover_at, root, corners)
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

    fn group_title(&self, group: &Group, property: &Property, cx: &Context<Self>) -> AnyElement {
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
        let groups = data.group(&self.seen(cx), view, property, rows);
        let wide = (COLUMN + GAP) * groups.len() as f32 - GAP;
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
                    .rounded(theme::corner())
                    .hover(|style| style.bg(theme::hover()))
            };
            div()
                .id(SharedString::from(format!("column-{place}")))
                .flex_none()
                .w(px(COLUMN))
                .flex()
                .flex_col()
                .gap(px(7.))
                .p(px(7.))
                .rounded(theme::overlay_corner())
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
                    // It scrolls as far as this is wide, and not as what is in there.
                    .w(px(wide))
                    .flex()
                    .items_start()
                    .gap(px(GAP))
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
        let lines = rows.iter().take(self.limit).map(|row| {
            let key = format!("item-{place}-{}", row.id);
            let (open, menu) = (row.id.clone(), row.id.clone());
            let line = div()
                .id(SharedString::from(key.clone()))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py(px(6.))
                .rounded(theme::corner())
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .child(self.small_icon(&row.id, px(15.), cx))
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
                .relative()
                .child(self.spot(&row.id))
                .when(self.picked.contains(&row.id), |line| {
                    let fill = theme::accent().opacity(0.14);
                    line.bg(fill).hover(move |style| style.bg(fill))
                })
                .on_click(cx.listener(move |records, event, window, cx| {
                    if records.click_picks(&open, place, event, window, cx) {
                        return;
                    }
                    records.commit(cx);
                    records.open(&open, cx);
                }));
            self.menu(
                format!("menu-{key}"),
                line,
                move |records, cx| records.entry_menu(&menu, cx),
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
                    .rounded(theme::corner())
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

    /// A table, a list or a gallery, whole or once for each group.
    fn groups(&self, data: &Database, view: &View, property: &Property, rows: &[&Row], cx: &App) -> Vec<Group> {
        let mut groups = data.group(&self.seen(cx), view, property, rows);
        if data.gathers {
            // What no note has is of no interest here, where none can be dropped into it.
            groups.retain(|group| !group.rows.is_empty());
        }
        groups
    }

    fn draw_grouped(
        &self,
        data: &Database,
        view: &View,
        rows: &[&Row],
        cx: &Context<Self>,
    ) -> AnyElement {
        let draw = |rows: &[&Row], group: Option<(&str, &Value)>, place| {
            match view.layout {
                Layout::Table => self.draw_table(data, view, rows, group, place, cx),
                Layout::Gallery => self.draw_gallery(data, view, rows, group, place, cx),
                _ => self.draw_list(data, view, rows, group, place, cx),
            }
        };
        let Some(property) = data.group_property(view) else {
            return draw(rows, None, 0);
        };
        let groups = self.groups(data, view, property, rows, cx);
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
        group: Option<(&str, &Value)>,
        place: usize,
        cx: &Context<Self>,
    ) -> AnyElement {
        let cards = rows.iter().take(self.limit).map(|row| {
            div()
                .w(px(220.))
                .child(self.card(data, view, row, group, place, cx))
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
        let dated: Vec<(&Row, DateRange)> = rows
            .iter()
            .filter_map(|row| Some((*row, value_of(&self.seen(cx), data, row, property).date()?)))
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
                    .relative()
                    .child(self.spot(&row.id))
                    .when(self.picked.contains(&row.id), |card| {
                        let fill = theme::accent().opacity(0.5);
                        card.bg(fill).hover(move |style| style.bg(fill))
                    })
                    .on_mouse_down(MouseButton::Left, Self::hold(cx))
                    .on_click(cx.listener(move |records, event, window, cx| {
                        cx.stop_propagation();
                        if records.click_picks(&open, 0, event, window, cx) {
                            return;
                        }
                        records.commit(cx);
                        records.open(&open, cx);
                    }));
                self.menu(
                    format!("entry-menu-{day}-{}", row.id),
                    card,
                    move |records, cx| records.entry_menu(&menu, cx),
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
                        if month::adds(event) && !records.framed {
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
            let range = value_of(&self.seen(cx), data, row, property).date();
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
                        .rounded(theme::corner())
                        .bg(theme::accent().opacity(0.85))
                        .hover(|style| style.bg(theme::accent()))
                        .cursor(CursorStyle::PointingHand)
                        .text_size(px(12.))
                        .text_color(theme::on_accent())
                        .whitespace_nowrap()
                        .when(fits, |bar| bar.child(title_of(row).to_owned()))
                        .relative()
                        .child(self.spot(&row.id))
                        .when(self.picked.contains(&row.id), |bar| bar.border_2().border_color(theme::label()))
                        .on_mouse_down(MouseButton::Left, Self::hold(cx))
                        .on_drag(DraggedRow::new(row, None), |dragged, _, _, cx| {
                            cx.new(|_| dragged.clone())
                        })
                        .on_click(cx.listener(move |records, event, window, cx| {
                            if records.click_picks(&open, 0, event, window, cx) {
                                return;
                            }
                            records.commit(cx);
                            records.open(&open, cx);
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
                            move |records, cx| records.entry_menu(&menu, cx),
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
                    .on_click(cx.listener(move |records, _, _, cx| {
                        records.open(&open, cx);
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
        let title = quire_core::date::written_span(start, last);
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
                    .id(SharedString::from(format!("label-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .w(px(168.))
                    .h(px(32.))
                    .px(px(6.))
                    .rounded(theme::corner())
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(theme::hover()))
                    .text_color(theme::secondary())
                    .child(theme::symbol(
                        property.symbol(),
                        px(13.),
                        SystemColor::SecondaryLabel,
                    ))
                    .child(div().min_w_0().truncate().child(data.label(property).to_owned()));
                let symbol = theme::symbol(property.symbol(), px(13.), SystemColor::SecondaryLabel);
                let typing = self.name_of_property(&id, symbol.into_any_element(), cx);
                let value = value_of(&self.seen(cx), data, &node.row, property);
                let bare = value.is_empty()
                    && property.kind != PropertyKind::Checkbox
                    && self.editing.is_none();
                div()
                    .relative()
                    .flex()
                    .child(match typing {
                        Some(typing) => {
                            typing.w(px(168.)).h(px(32.)).pl(px(6.)).gap(px(4.)).into_any_element()
                        }
                        None => self
                            .menu(
                                format!("name-{id}"),
                                label,
                                {
                                    let id = id.clone();
                                    move |records, cx| records.property_menu(&id, 0, cx)
                                },
                                cx,
                            )
                            .opens_on_click()
                            .into_any_element(),
                    })
                    .children(self.popover_at(&Spot::Property(id.clone()), cx))
                    .children(self.draw_heading(&id, cx))
                    .child(
                        self.cell(&node.row, property, 0, true, cx)
                            .flex_1()
                            .rounded(theme::corner())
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
                    .id("add-property-button")
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .px(px(6.))
                    .h(px(30.))
                    .rounded(theme::corner())
                    .cursor(CursorStyle::PointingHand)
                    .hover(|style| style.bg(theme::hover()))
                    .text_color(theme::tertiary())
                    .child(theme::symbol("plus", px(12.), SystemColor::TertiaryLabel))
                    .child(theme::level("Add a Property")),
                |records, cx| records.additions(cx),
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
            let width = (width + f32::from(event.position.x - from)).clamp(NARROWEST, WIDEST);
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
    mark: Mark,
    on: bool,
}

impl Render for Records {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cx = &*cx;
        self.spots.borrow_mut().clear();
        let own = self.own.clone();
        let content = match (&self.only, self.data(cx), self.current(cx)) {
            (Some(row), _, _) => self.draw_only(row, cx),
            (None, Some(data), Some(view)) => {
                let rows = self.arranged(cx);
                let body = match view.layout {
                    Layout::Table | Layout::List | Layout::Gallery => {
                        self.draw_grouped(data, view, &rows, cx)
                    }
                    Layout::Board => self.draw_board(data, view, &rows, cx),
                    Layout::Calendar => self.draw_calendar(data, view, &rows, cx),
                    Layout::Timeline => self.draw_timeline(data, view, &rows, cx),
                };
                div()
                    .child(
                        div()
                            .on_mouse_down(MouseButton::Left, Self::hold(cx))
                            .child(self.draw_bar(data, view, cx))
                            .children(self.draw_rules(data, view, cx)),
                    )
                    .child(body)
                    .children(self.fit.as_ref().and_then(|id| self.draw_fit(id, data, view, &rows, cx)))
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
            .capture_any_mouse_down(cx.listener(|records, _, _, _| records.held = false))
            .on_mouse_down(MouseButton::Left, cx.listener(|records, event, window, cx| {
                cx.stop_propagation();
                // A field that was pressed has taken the keys.
                if !window.default_prevented() {
                    records.press(event, cx);
                }
            }))
            .on_action(cx.listener(|records, _: &Undo, window, cx| records.undo(true, window, cx)))
            .on_action(cx.listener(|records, _: &Redo, window, cx| records.undo(false, window, cx)))
            // Within a page these are commands of that, and elsewhere just keys.
            .on_action(cx.listener(|records, _: &Backspace, window, cx| records.trash_picked(window, cx)))
            .on_action(cx.listener(|records, _: &Delete, window, cx| records.trash_picked(window, cx)))
            .on_action(cx.listener(|records, _: &Escape, _, cx| {
                if records.picked.is_empty() {
                    return cx.propagate();
                }
                records.unpick(cx);
            }))
            .on_key_down(cx.listener(|records, event: &KeyDownEvent, window, cx| {
                let trash = matches!(event.keystroke.key.as_str(), "backspace" | "delete");
                if trash {
                    records.trash_picked(window, cx);
                }
                if event.keystroke.key == "escape" && !records.picked.is_empty() {
                    cx.stop_propagation();
                    records.unpick(cx);
                }
            }))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(|records, _, _, cx| records.finish_resize(cx)))
            // The line that is dragged lies over the rest, and takes the click for itself.
            .on_mouse_up_out(MouseButton::Left, cx.listener(|records, _, _, cx| records.finish_resize(cx)))
            .relative()
            .child(canvas(move |bounds, _, _| own.set(bounds), |_, _, _, _| ()).absolute().inset_0())
            .child(content)
            .children(self.draw_band())
            .when(self.band.is_some(), |all| all.child(follow(cx, Self::frame_moved, Self::frame_done)))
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
        let day = read(PropertyKind::Date, "1/3/2026 18:00").unwrap();
        assert_eq!(as_typed(&PropertyKind::Date, &day), "01/03/2026 18:00");
    }

    #[test]
    fn several_rows_share_what_each_of_them_has() {
        let choices = |names: &[&str]| Value::Choices(names.iter().map(|name| name.to_string()).collect());
        let tags = PropertyKind::MultiSelect { options: Vec::new() };
        let both = common(&tags, [choices(&["a", "b"]), choices(&["b", "c"])].into_iter());
        assert_eq!(both, choices(&["b"]));
        assert_eq!(common(&tags, [choices(&["a"]), Value::Empty].into_iter()), Value::Empty);
        let texts = |texts: [&str; 2]| texts.map(|text| Value::Text(text.into())).into_iter();
        assert_eq!(common(&PropertyKind::Text, texts(["x", "x"])), Value::Text("x".into()));
        assert_eq!(common(&PropertyKind::Text, texts(["x", "y"])), Value::Empty);
        assert_eq!(common(&PropertyKind::Text, std::iter::empty()), Value::Empty);
    }

    #[test]
    fn moving_a_range_keeps_its_length() {
        let range = dates::read("2026-02-27 → 2026-03-02").unwrap();
        let moved = range.moved_to(NaiveDate::from_ymd_opt(2026, 5, 10).unwrap());
        assert_eq!(moved.to_string(), "2026-05-10/2026-05-13");
    }
}
