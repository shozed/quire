//! What is not a page: Home, the calendar and the tasks of all databases, and the Bin.

use std::path::Path;

use chrono::{NaiveDate, Timelike};
use coffee::*;
use quire_core::Color as Ink;
use quire_core::database::{Library as _, Value};
use quire_core::date::{DateRange, Stamp};
use quire_core::home;
use quire_core::store::{Node as Shelved, Overview as Kind, Todo, Workspace};
use quire_core::tabs::Place;

use crate::agenda::{self, Due, Source, Task, title_of};
use crate::ask::{self, Asks, Choice, Picked};
use crate::library::Library;
use crate::look::{self, Look};
use crate::menus::Ticked as _;
use crate::month::{self, Act, Entry};
use crate::{scroll_bar, shell};


/// How many of each there are on Home. The rest is a click away.
const RECENTS: usize = 12;
const EVENTS: usize = 6;
const TASKS: usize = 8;
const WIDTH: f32 = 860.;
const LINE: f32 = 34.;
/// How many lines a group of tasks has before one has to ask for more.
const FIRST: usize = 100;

pub struct Overview {
    library: Entity<Library>,
    place: Place,
    visits: Vec<(String, i64)>,
    room: (f32, f32),
    month: NaiveDate,
    over: Option<NaiveDate>,
    /// Whether what is done is listed too.
    unfolded: bool,
    limit: usize,
}

/// One that is shown, with what is needed of it once the notes are out of reach.
struct Known {
    id: String,
    page: String,
    name: String,
    color: Ink,
    query: bool,
    data: bool,
    chosen: bool,
}

impl Known {
    fn of(source: &Source) -> Self {
        Self {
            id: source.id().to_owned(),
            page: source.node.row.id.clone(),
            name: source.name().to_owned(),
            color: source.color,
            query: source.query.is_some(),
            data: source.data.is_some(),
            chosen: source.chosen,
        }
    }
}

fn dot(color: Ink, look: Look) -> Node {
    col().w(8).h(8).shrink(0.).rounded_full().bg(look.ink(color))
}

impl Known {
    fn sign(&self) -> &'static str {
        match (self.query, self.data) {
            (true, _) => "text.magnifyingglass",
            (_, true) => "tablecells",
            _ => "doc.text",
        }
    }
}

fn circle(done: bool, look: Look) -> Node {
    let (name, color) = if done { ("checkmark.circle.fill", look.accent) } else { ("circle", look.tertiary()) };
    symbol(name).size(16.5).color(color)
}

fn head(says: &str, look: Look) -> Node {
    text(says).size(12.5).weight(600).color(look.secondary())
}

fn card(look: Look) -> Node {
    col().p(6).rounded(12).bg(look.raised()).border(1, look.line())
}

fn hint(says: &str, look: Look) -> Node {
    row().h(44).px(10).items_center().child(text(says).size(13).color(look.secondary()))
}

impl Overview {
    pub fn open(library: Entity<Library>, place: Place, visits: Vec<(String, i64)>, cx: &mut Cx) -> Entity<Overview> {
        cx.new(Overview {
            library,
            place,
            visits,
            room: (0., 0.),
            month: month::first_of(chrono::Local::now().date_naive()),
            over: None,
            unfolded: false,
            limit: FIRST,
        })
    }

    pub fn fit(&mut self, width: f32, height: f32) -> bool {
        std::mem::replace(&mut self.room, (width, height)) != (width, height)
    }

    /// Steps are undone where they were done, which is in the databases.
    pub fn undo(&mut self, _: bool, _: &mut Cx) {}

    fn kind(&self) -> Kind {
        if self.place == Place::Tasks { Kind::Tasks } else { Kind::Calendar }
    }

    fn attempt<T>(
        &self,
        what: &str,
        cx: &mut Cx,
        act: impl FnOnce(&mut Workspace) -> std::io::Result<T>,
    ) -> Option<T> {
        self.library.update(cx, |library, _| {
            let done = library.attempt(what, act);
            library.round += 1;
            done
        })
    }

    fn known(&self, cx: &mut Cx) -> Vec<Known> {
        let workspace = &self.library.read(cx).workspace;
        agenda::sources(workspace, self.kind()).iter().map(Known::of).collect()
    }

    // ------------------------------------------------------------ changing it

    fn choose(&self, one: &Known, on: bool, cx: &mut Cx) {
        let kind = self.kind();
        self.attempt("change what is shown", cx, |workspace| match (one.query, one.data) {
            (true, _) => workspace.choose_query(&one.id, on),
            (_, true) => workspace.choose(kind, &one.id, on),
            _ => workspace.choose_list(&one.id, on),
        });
    }

    fn add_source(&mut self, cx: &mut Cx) {
        let place = cx.anchor("add-source").unwrap_or(Rect::new(300., 200., 1., 1.));
        let (library, kind, me): (_, _, Entity<Overview>) = (self.library, self.kind(), cx.entity());
        let find = move |typed: &str, cx: &mut Cx| {
            let typed = typed.to_lowercase();
            let workspace = &library.read(cx).workspace;
            let all = agenda::sources(workspace, kind).into_iter();
            let all = all.filter(|source| source.name().to_lowercase().contains(&typed));
            let all = all.map(|source| Choice {
                id: source.id().to_owned(),
                title: source.name().to_owned(),
                sign: match (source.query, source.data) {
                    (Some(_), _) => "text.magnifyingglass".into(),
                    (_, Some(_)) => "tablecells".into(),
                    _ => "checklist".into(),
                },
                on: source.chosen,
                ..Choice::default()
            });
            all.collect()
        };
        let asks = Asks { hint: "Find a database", makes: None, several: true };
        ask::list(place, asks, cx, find, move |picked, cx| {
            if let Picked::One(id) = picked {
                me.update(cx, |this, cx| {
                    if let Some(one) = this.known(cx).into_iter().find(|one| one.id == id) {
                        this.choose(&one, !one.chosen, cx);
                    }
                });
            }
        });
    }

    fn source_menu(&mut self, id: String, cx: &mut Cx) {
        let Some(one) = self.known(cx).into_iter().find(|one| one.id == id) else {
            return;
        };
        let workspace = &self.library.read(cx).workspace;
        let own = workspace.color(&id);
        let mut colors = Menu::new("Colour");
        for color in std::iter::once(None).chain(Ink::ALL.map(Some)) {
            let id = id.clone();
            colors = colors
                .action(color.map_or("Automatic", Ink::label), move |this: &mut Overview, _, cx| {
                    this.attempt("change the colour", cx, |workspace| workspace.set_color(&id, color));
                })
                .ticked(color == own);
        }
        let page = one.page.clone();
        let mut menu = Menu::new("")
            .action("Open", move |_: &mut Overview, _, _| shell::open(page.clone()))
            .icon("arrow.up.right")
            .submenu(colors);
        if self.place == Place::Calendar
            && let Some(data) = workspace.database(&id)
        {
            let now = workspace.calendar_day(&id).map(|day| day.id.clone());
            let dates: Vec<_> = data.properties.iter().filter(|property| property.kind.is_date()).collect();
            if dates.len() > 1 {
                let mut by = Menu::new("Show By");
                for property in dates {
                    let (id, day) = (id.clone(), property.id.clone());
                    by = by
                        .action(data.label(property), move |this: &mut Overview, _, cx| {
                            this.attempt("change the date", cx, |workspace| workspace.set_calendar_day(&id, &day));
                        })
                        .icon(if now.as_ref() == Some(&property.id) { "checkmark" } else { property.symbol() });
                }
                menu = menu.submenu(by);
            }
        }
        let menu = menu
            .separator()
            .action("Remove", move |this: &mut Overview, _, cx| this.choose(&one, false, cx))
            .icon("minus.circle");
        cx.context_menu(menu);
    }

    /// Makes a row, on a day if there is one to it, in the database there is or one of several.
    fn add(&mut self, day: Option<NaiveDate>, cx: &mut Cx) {
        let into: Vec<(String, String)> = {
            let workspace = &self.library.read(cx).workspace;
            let sources = agenda::sources(workspace, self.kind()).into_iter();
            let sources = sources.filter(|one| {
                one.chosen && one.data.is_some() && (day.is_none() || agenda::editable(one.day))
            });
            sources.map(|one| (one.node.row.id.clone(), one.name().to_owned())).collect()
        };
        if let [(only, _)] = &into[..] {
            return self.add_to(&only.clone(), day, cx);
        }
        let menu = into.into_iter().fold(Menu::new(""), |menu, (id, title)| {
            menu.action(&title, move |this: &mut Overview, _, cx| this.add_to(&id, day, cx)).icon("tablecells")
        });
        cx.context_menu(menu);
    }

    fn add_to(&mut self, database: &str, day: Option<NaiveDate>, cx: &mut Cx) {
        let made = self.attempt("make a page", cx, |workspace| {
            let by = agenda::moved_by(workspace, database);
            let id = workspace.add_row(database, None, "")?;
            if let (Some(day), Some(by)) = (day, by) {
                let day = DateRange::on(Stamp { date: day, time: None });
                workspace.set_value_in(database, &id, &by, Value::Date(day))?;
            }
            Ok(id)
        });
        if let Some(id) = made {
            shell::open(id);
        }
    }

    fn finish(&self, row: &str, done: bool, cx: &mut Cx) {
        self.attempt("tick that off", cx, |workspace| {
            let to = workspace.database_of(row).and_then(|(_, data)| data.done_value(done));
            match to {
                Some((property, value)) => workspace.set_value(row, &property, value),
                None => Ok(()),
            }
        });
    }

    fn tick(&self, page: &str, todo: &Todo, done: bool, cx: &mut Cx) {
        self.attempt("tick that off", cx, |workspace| workspace.tick(page, todo, done));
    }

    fn act_on_month(&mut self, act: Act, cx: &mut Cx) {
        match act {
            Act::Show(month) => self.month = month,
            Act::Open(id) => shell::open(id),
            Act::New(day) => self.add(Some(day), cx),
            Act::Over(day) => self.over = day,
            Act::Menu(id, at) => {
                let open = id.clone();
                let menu = Menu::new("")
                    .action("Open", move |_: &mut Overview, _, _| shell::open(open.clone()))
                    .icon("arrow.up.right")
                    .separator()
                    .action("Move to Bin", move |this: &mut Overview, _, cx| {
                        this.attempt("move the page to the Bin", cx, |workspace| workspace.move_to_trash(&id));
                    })
                    .icon("trash");
                cx.pop_up_menu(menu, at, None);
            }
            Act::Move(id, to) => {
                self.attempt("move the page", cx, |workspace| {
                    let database = workspace.database_of(&id).map(|(database, _)| database.to_owned());
                    let by = database.as_deref().and_then(|database| agenda::moved_by(workspace, database));
                    let old = by.as_ref().and_then(|by| {
                        let row = workspace.row_in(database.as_deref()?, &id)?;
                        row.values.get(by)?.date()
                    });
                    match (by, old) {
                        (Some(by), Some(old)) => workspace.set_value(&id, &by, Value::Date(old.moved_to(to))),
                        _ => Ok(()),
                    }
                });
            }
        }
    }

    // ------------------------------------------------------------ drawing

    fn draw_head(&self, title: &str, adds: bool, look: Look) -> Node {
        row()
            .h(42)
            .mt(16)
            .mb(8)
            .items_center()
            .child(text(title).size(34).weight(700).color(look.label()))
            .child(spacer())
            .child(adds.then(|| {
                look::new_button(look)
                    .on_click(|this: &mut Overview, _, cx| {
                        let day = (this.place == Place::Calendar).then(|| chrono::Local::now().date_naive());
                        this.add(day, cx);
                    })
            }))
    }

    fn draw_legend(&self, known: &[Known], look: Look) -> Node {
        let chips = known.iter().filter(|one| one.chosen).map(|one| {
            let (page, id) = (one.page.clone(), one.id.clone());
            row()
                .h(23)
                .px(8)
                .gap(5)
                .rounded_full()
                .items_center()
                .bg(look.wash(one.color))
                .cursor(Cursor::Pointer)
                .child(look::sign(one.sign(), 14., look.secondary()))
                .child(text(&one.name).size(12).color(look.label()).lines(1))
                .on_click(move |_: &mut Overview, _, _| shell::open(page.clone()))
                .on_right_click(move |this: &mut Overview, _, cx| this.source_menu(id.clone(), cx))
        });
        row().wrap().gap(6).items_center().pb(10).children(chips).child(
            button(
                row()
                    .gap(4)
                    .items_center()
                    .child(look::sign("plus", 12., look.label()))
                    .child(text("Add").size(12).color(look.label())),
            )
            .key("add-source")
            .h(23)
            .px(8)
            .rounded_full()
            .bg(look.hover())
            .hover(move |node| node.bg(look.pressed()))
            .on_click(|this: &mut Overview, _, cx| this.add_source(cx)),
        )
    }

    fn draw_calendar(&self, cx: &mut Cx, look: Look) -> Node {
        let workspace = &self.library.read(cx).workspace;
        let today = chrono::Local::now().date_naive();
        let sources = agenda::sources(workspace, Kind::Calendar);
        let mut entries = Vec::new();
        for source in sources.iter().filter(|source| source.chosen) {
            for item in agenda::items(workspace, *source, today) {
                if let Some(range) = item.date {
                    entries.push(Entry {
                        id: item.row.id.clone(),
                        title: title_of(item.row).to_owned(),
                        color: source.color,
                        range,
                        done: item.is_done(),
                        moves: agenda::editable(source.day),
                    });
                }
            }
        }
        entries.sort_by_key(|entry| (entry.range, entry.title.to_lowercase()));
        let known: Vec<Known> = sources.iter().map(Known::of).collect();
        let width = self.room.0 - 64.;
        let body = month::draw(
            self.month,
            &entries,
            self.over,
            (width, self.room.1 - 130.),
            look,
            Overview::act_on_month,
        );
        col().w(width).child(self.draw_head("Calendar", true, look)).child(self.draw_legend(&known, look)).child(body)
    }

    fn draw_task(&self, task: &Task, today: NaiveDate, look: Look) -> Node {
        let done = task.due(today) == Due::Done;
        let line = |title: &str, color: Ink, beside: Node, tick: Node, page: String| {
            row()
                .h(LINE)
                .px(8)
                .gap(9)
                .rounded(8)
                .items_center()
                .cursor(Cursor::Pointer)
                .hover(move |node| node.bg(look.hover()))
                .child(tick)
                .child(text(title).size(14).color(if done { look.secondary() } else { look.label() }).grow().truncate())
                .child(beside)
                .child(dot(color, look))
                .on_click(move |_: &mut Overview, _, _| shell::open(page.clone()))
        };
        match task {
            Task::Row(item) => {
                let id = item.row.id.clone();
                let tick = button(circle(done, look))
                    .label("Done")
                    .on_click(move |this: &mut Overview, _, cx| this.finish(&id, !done, cx));
                let late = task.due(today) == Due::Overdue;
                let when = item.date.map_or(col(), |date| {
                    let color = if late { look.alarm() } else { look.secondary() };
                    text(date.label(today)).size(12.5).color(color).lines(1).shrink(0.)
                });
                line(title_of(item.row), item.source.color, when, tick, item.row.id.clone())
            }
            Task::Line(own) => {
                let (page, todo) = (own.page.row.id.clone(), own.todo.clone());
                let tick = button(circle(done, look))
                    .label("Done")
                    .on_click(move |this: &mut Overview, _, cx| this.tick(&page, &todo, !done, cx));
                let from = text(own.page.title()).size(12.5).color(look.secondary()).lines(1).shrink(0.);
                line(&own.todo.shown, own.source.color, from, tick, own.page.row.id.clone())
            }
        }
    }

    fn draw_tasks(&self, cx: &mut Cx, look: Look) -> Node {
        let workspace = &self.library.read(cx).workspace;
        let today = chrono::Local::now().date_naive();
        let sources = agenda::sources(workspace, Kind::Tasks);
        let mut tasks = agenda::tasks(workspace, &sources, today);
        tasks.sort_by_cached_key(Task::order);
        let known: Vec<Known> = sources.iter().map(Known::of).collect();
        let width = (self.room.0 - 64.).min(WIDTH);
        let mut all =
            col().w(width).child(self.draw_head("Tasks", true, look)).child(self.draw_legend(&known, look));
        if tasks.is_empty() {
            let says = if known.iter().any(|one| one.chosen) {
                "There is nothing to do."
            } else {
                "Add a database with a status or a checkbox, or a page with a to-do list."
            };
            return all.child(hint(says, look));
        }
        for due in Due::ALL {
            let own: Vec<&Task> = tasks.iter().filter(|task| task.due(today) == due).collect();
            if own.is_empty() {
                continue;
            }
            let folded = due == Due::Done && !self.unfolded;
            let arrow = (due == Due::Done).then(|| {
                look::sign(if folded { "chevron.right" } else { "chevron.down" }, 12., look.secondary())
            });
            let mut title = row()
                .h(30)
                .mt(10)
                .px(8)
                .gap(6)
                .items_center()
                .child(arrow)
                .child(head(due.label(), look))
                .child(text(own.len()).size(12).font(Font::TABULAR).color(look.tertiary()));
            if due == Due::Done {
                title = title
                    .cursor(Cursor::Pointer)
                    .on_click(|this: &mut Overview, _, _| this.unfolded = !this.unfolded);
            }
            all = all.child(title);
            if !folded {
                all = all.children(own.iter().take(self.limit).map(|task| self.draw_task(task, today, look)));
                let more = own.len() > self.limit;
                all = all.child(more.then(|| {
                    button(text("Load More").size(12.5).color(look.accent))
                        .h(30)
                        .px(8)
                        .on_click(|this: &mut Overview, _, _| this.limit += FIRST)
                }));
            }
        }
        all.child(col().h(30))
    }

    fn draw_recent(&self, node: &Shelved, root: &Path, when: String, look: Look) -> Node {
        let id = node.row.id.clone();
        let cover = node.look.cover.as_deref();
        let strip = stack().w(152).h(46).clip().bg(look.inset());
        let strip = match cover {
            Some(cover) => strip.child(look::picture(cover, root, 152., 46., look)),
            None => strip,
        };
        stack()
            .w(152)
            .h(148)
            .shrink(0.)
            .rounded(12)
            .clip()
            .bg(look.raised())
            .border(1, look.line())
            .cursor(Cursor::Pointer)
            .hover(move |node| node.border(1, look.tertiary()))
            .child(strip)
            .child(look::page_icon(node, root, 26., look).absolute().left(12).top(33))
            .child(
                text(node.title())
                    .size(13.5)
                    .weight(500)
                    .color(look.label())
                    .lines(2)
                    .w(128)
                    .absolute()
                    .left(12)
                    .top(68),
            )
            .child(text(when).size(11).color(look.secondary()).absolute().left(12).bottom(10))
            .on_click(move |_: &mut Overview, _, _| shell::open(id.clone()))
    }

    fn draw_home(&self, cx: &mut Cx, look: Look) -> Node {
        let workspace = &self.library.read(cx).workspace;
        let now = Stamp::now();
        let width = (self.room.0 - 64.).min(WIDTH);
        let part = |says: &str, to: Place| {
            row()
                .h(30)
                .gap(5)
                .items_center()
                .cursor(Cursor::Pointer)
                .child(head(says, look))
                .child(look::sign("chevron.right", 11., look.tertiary()))
                .on_click(move |_: &mut Overview, _, _| {
                    let to = to.clone();
                    shell::later(move |shell, cx| shell.go(to, cx));
                })
        };
        let hour = now.time.map_or(12, |time| time.hour());
        let clock = chrono::Local::now().timestamp();
        let visits = self.visits.iter().filter_map(|(id, then)| Some((workspace.node(id)?, *then)));
        let recents: Vec<Node> = visits
            .take(RECENTS)
            .map(|(node, then)| self.draw_recent(node, workspace.root(), home::ago(then, clock), look))
            .collect();
        let recents = if recents.is_empty() {
            card(look).child(hint("The pages you open will be here.", look))
        } else {
            row().key("recents").w(width).gap(12).scroll_x().children(recents)
        };
        let mut events = card(look).w(width);
        let sources = agenda::sources(workspace, Kind::Calendar);
        let coming = agenda::coming(workspace, &sources, now);
        if coming.is_empty() {
            events = events.child(hint("Nothing is coming up in the databases that the calendar shows.", look));
        }
        let mut last = None;
        for (day, date, item) in coming.iter().take(EVENTS) {
            let (name, written) = home::day_label(*day, now.date);
            let color = if *day == now.date { look.alarm() } else { look.label() };
            // A day says what it is once.
            let beside = (last.replace(*day) != Some(*day)).then(|| {
                col()
                    .child(text(name).size(12.5).weight(500).color(color).lines(1))
                    .child(text(written).size(11.5).color(look.secondary()).lines(1))
            });
            let id = item.row.id.clone();
            let title = text(title_of(item.row)).size(13.5).color(look.label()).lines(1);
            let hours = text(home::hours(*date, *day)).size(12).color(look.secondary()).lines(1);
            events = events.child(
                row()
                    .h(44)
                    .px(10)
                    .gap(10)
                    .rounded(8)
                    .items_center()
                    .cursor(Cursor::Pointer)
                    .hover(move |node| node.bg(look.hover()))
                    .child(col().w(130).shrink(0.).justify_center().child(beside))
                    .child(col().w(3).h(26).rounded(2).shrink(0.).bg(look.ink(item.source.color)))
                    .child(col().grow().justify_center().child(title).child(hours))
                    .on_click(move |_: &mut Overview, _, _| shell::open(id.clone())),
            );
        }
        let sources = agenda::sources(workspace, Kind::Tasks);
        let mut open = agenda::tasks(workspace, &sources, now.date);
        open.retain(|task| task.due(now.date) != Due::Done);
        // What has no date can wait here.
        let order = [Due::Overdue, Due::Today, Due::Soon, Due::Later, Due::Never];
        open.sort_by_cached_key(|task| (order.iter().position(|due| *due == task.due(now.date)), task.order()));
        let mut tasks = card(look).w(width);
        if open.is_empty() {
            tasks = tasks.child(hint("There is nothing to do.", look));
        }
        tasks = tasks.children(open.iter().take(TASKS).map(|task| self.draw_task(task, now.date, look)));
        col()
            .w(width)
            .gap(6)
            .child(self.draw_head(home::greeting(hour), false, look))
            .child(row().h(30).items_center().child(head("Recently Visited", look)))
            .child(recents)
            .child(part("Upcoming Events", Place::Calendar).mt(14))
            .child(events)
            .child(part("My Tasks", Place::Tasks).mt(14))
            .child(tasks)
            .child(col().h(30))
    }

    fn draw_trash(&self, cx: &mut Cx, look: Look) -> Node {
        let workspace = &self.library.read(cx).workspace;
        let width = (self.room.0 - 64.).min(WIDTH);
        let mut all = col().w(width).child(self.draw_head("Bin", false, look));
        if workspace.trash().is_empty() {
            return all.child(hint("The Bin is empty.", look));
        }
        // What was thrown away last is what one is most likely after.
        for entry in workspace.trash().iter().rev().take(self.limit) {
            let (back, gone) = (entry.id.clone(), entry.id.clone());
            let title = if entry.title.is_empty() { "Untitled" } else { &entry.title };
            let name = title.to_owned();
            let when = Stamp::parse(&entry.when).map(|then| then.date.format("%-d %b %Y").to_string());
            all = all.child(
                row()
                    .h(38)
                    .px(8)
                    .gap(9)
                    .rounded(8)
                    .items_center()
                    .hover(move |node| node.bg(look.hover()))
                    .child(look::sign(if entry.attachments { "paperclip" } else { "doc.text" }, 17., look.secondary()))
                    .child(text(title).size(14).color(look.label()).grow().truncate())
                    .child(text(when.unwrap_or_default()).size(12.5).color(look.secondary()).lines(1).shrink(0.))
                    .child(look::small_button("arrow.uturn.backward", "Put Back", look).on_click(
                        move |this: &mut Overview, _, cx| {
                            this.attempt("put that back", cx, |workspace| workspace.restore(&back));
                        },
                    ))
                    .child(look::small_button("trash", "Delete Forever", look).on_click(
                        move |_: &mut Overview, _, cx| {
                            let (me, id): (Entity<Overview>, _) = (cx.entity(), gone.clone());
                            ask::whether(
                                &format!("Delete “{name}” forever?"),
                                "This cannot be undone.",
                                "Delete",
                                cx,
                                move |cx| {
                                    me.update(cx, |this, cx| {
                                        this.attempt("delete that", cx, |workspace| workspace.erase(&id));
                                    });
                                },
                            );
                        },
                    )),
            );
        }
        all
    }
}

impl View for Overview {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        let content = match self.place {
            Place::Calendar => self.draw_calendar(cx, look),
            Place::Tasks => self.draw_tasks(cx, look),
            Place::Trash => self.draw_trash(cx, look),
            _ => self.draw_home(cx, look),
        };
        let content = col()
            .key("page")
            .size_full()
            .scroll_y()
            .on_scroll(|_: &mut Overview, _, cx| {
                scroll_bar::follow_page(cx);
                shell::scrolled(16., cx);
            })
            .child(col().w_full().shrink(0.).pt(shell::top()).items_center().child(content));
        stack().size_full().child(content).child(scroll_bar::beside_page(cx))
    }
}
