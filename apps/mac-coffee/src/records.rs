//! A database: its views as a table, a board, a list, cards, a month and a line of time.

use chrono::{Datelike, Days, NaiveDate};
use coffee::pasteboard::{self, Item};
use coffee::*;
use quire_core::Color as Ink;
use quire_core::database::{
    Calculation, Choice, Database, Filter, Group, Layout, NumberFormat, Property, PropertyKind, Row, Sort, Test, Value,
    View as Shown, operands, value_of,
};
use quire_core::date::{Remind, Repeat};
use quire_core::html::plain_value;
use quire_core::store::{Node as Page, Workspace};
use quire_core::tabs::Place;

use crate::ask::{self, Asks, Picked};
use crate::cells::{self, At};
use crate::library::Library;
use crate::look::{self, Look};
use crate::menus::Ticked as _;
use crate::month::{self, Act, Entry};
use crate::rules::{self, Rules};
use crate::shell;

const ROW: f32 = 34.;
const BAR: f32 = 42.;
/// How many rows a database in a page shows at first.
const FIRST: usize = 50;
const NARROWEST: f32 = 60.;
const WIDEST: f32 = 1200.;
const COLUMN: f32 = 252.;
const CARD: f32 = 220.;
const DAY: f32 = 34.;
const DAYS: usize = 120;

#[derive(Clone, PartialEq)]
enum Held {
    Column(String),
    /// A card, and where it is held.
    Card(String, Point),
}

pub struct Records {
    library: Entity<Library>,
    database: String,
    view: Option<String>,
    /// The page that it is on, for a query that asks about that.
    pub host: String,
    /// Whether it is a page of its own, and not on one.
    pub whole: bool,
    /// What is visible, measured from the top of this.
    pub seen: (f32, f32),
    width: f32,
    limit: usize,
    month: NaiveDate,
    search: Option<String>,
    /// The row that the pointer is at.
    over: Option<String>,
    /// A column that gets another width, with the pointer where it was pressed.
    sizing: Option<(String, f32)>,
    held: Option<Held>,
    /// The column or the group that what is held would go to.
    target: Option<String>,
    day: Option<NaiveDate>,
}

/// One line of a table or a list.
enum Line {
    Group(usize),
    Row(usize),
    New(usize),
}

fn title_of(row: &Row) -> &str {
    if row.title.is_empty() { "Untitled" } else { &row.title }
}

fn usual_width(property: &Property) -> f32 {
    if property.kind == PropertyKind::Title { 280. } else { 170. }
}

fn width_of(view: &Shown, property: &Property) -> f32 {
    view.widths.get(&property.id).copied().unwrap_or(usual_width(property)).clamp(NARROWEST, WIDEST)
}

/// What a property can be made, but for those that need to know of another first.
fn kinds() -> Vec<PropertyKind> {
    let options = Vec::new;
    vec![
        PropertyKind::Text,
        PropertyKind::Number { format: NumberFormat::default() },
        PropertyKind::Select { options: options() },
        PropertyKind::MultiSelect { options: options() },
        PropertyKind::new_status(),
        PropertyKind::Date,
        PropertyKind::Checkbox,
        PropertyKind::Url,
        PropertyKind::Email,
        PropertyKind::Phone,
        PropertyKind::Files,
        PropertyKind::Relation { database: String::new() },
        PropertyKind::Rollup { relation: String::new(), property: String::new(), calculation: Calculation::Show },
        PropertyKind::Formula { expression: String::new() },
        PropertyKind::Created,
        PropertyKind::Edited,
    ]
}

/// Makes a property another kind. Its choices stay where the new kind has some as well.
fn turn(property: &mut Property, mut kind: PropertyKind) {
    let old = property.kind.options().filter(|options| !options.is_empty()).cloned();
    if let (Some(old), Some(options)) = (old, kind.options_mut()) {
        *options = old;
    }
    property.kind = kind;
}

/// What a new row has to have, so that the filter of the view shows it.
/// When to be told of an entry.
fn remind_menu(row: &str, now: Option<Remind>, timed: bool, cx: &mut Cx) -> Menu {
    let usual = Remind::usual(timed);
    let own = now.filter(|now| !usual.contains(now));
    let all = usual.iter().copied().chain(own).map(|remind| (Some(remind), remind.label(timed)));
    pick_menu("Remind Me", now, all, cx, {
        let row = row.to_owned();
        move |workspace, remind| workspace.set_remind(&row, remind)
    })
}

/// How often an entry comes round again.
fn repeat_menu(row: &str, now: Option<Repeat>, cx: &mut Cx) -> Menu {
    // One that was written into the file by hand is there as well.
    let own = now.filter(|now| !Repeat::USUAL.contains(now));
    let all = Repeat::USUAL.into_iter().chain(own).map(|repeat| (Some(repeat), repeat.label().to_string()));
    pick_menu("Repeat", now, all, cx, {
        let row = row.to_owned();
        move |workspace, repeat| workspace.set_repeat(&row, repeat)
    })
}

/// One of several, or never, with a tick at the one that it is.
fn pick_menu<T: Copy + PartialEq + 'static>(
    name: &str,
    now: Option<T>,
    all: impl Iterator<Item = (Option<T>, String)>,
    cx: &mut Cx,
    set: impl Fn(&mut Workspace, Option<T>) -> std::io::Result<()> + Clone + 'static,
) -> Menu {
    let me: Entity<Records> = cx.entity();
    let line = |menu: Menu, one: Option<T>, says: &str| {
        let set = set.clone();
        let menu = menu.action(says, move |this: &mut Records, _, cx| {
            this.attempt("change when it is due", cx, |workspace| set(workspace, one));
        });
        menu.checked(&me, move |_: &Records| now == one)
    };
    let menu = line(Menu::new(name), None, "Never").separator();
    all.fold(menu, |menu, (one, says)| line(menu, one, &says))
}

fn asked_for(database: &Database, view: &Shown) -> Vec<(String, Value)> {
    let Filter::All(rules) = &view.filter else {
        return Vec::new();
    };
    let values = rules.iter().filter_map(|rule| {
        let Filter::Rule { property, test: Test::Is | Test::Contains, operand } = rule else {
            return None;
        };
        // Any of several would do, which is not for this to say.
        if operand.is_empty() || operands(operand).count() > 1 {
            return None;
        }
        let value = match database.property(property)?.kind {
            PropertyKind::Select { .. } | PropertyKind::Status { .. } => Value::Choice(operand.clone()),
            PropertyKind::MultiSelect { .. } => Value::Choices(vec![operand.clone()]),
            PropertyKind::Checkbox => Value::Checked(operand == "true"),
            _ => return None,
        };
        Some((property.clone(), value))
    });
    values.collect()
}

fn button_of(sign: &str, says: &str, on: bool, look: Look) -> Node {
    let color = if on { look.accent } else { look.secondary() };
    button(look::sign(sign, 17., color)).shrink(0.).p(4).rounded(6).hover(move |node| node.bg(look.hover())).tooltip(says).label(says)
}

impl Records {
    pub fn open(library: Entity<Library>, database: &str, view: Option<String>, cx: &mut Cx) -> Entity<Records> {
        cx.new(Records {
            library,
            database: database.to_owned(),
            view,
            host: database.to_owned(),
            whole: false,
            seen: (0., 0.),
            width: 0.,
            limit: FIRST,
            month: month::first_of(chrono::Local::now().date_naive()),
            search: None,
            over: None,
            sizing: None,
            held: None,
            target: None,
            day: None,
        })
    }

    pub fn fit(&mut self, width: f32) -> bool {
        std::mem::replace(&mut self.width, width) != width
    }

    // ------------------------------------------------------------ changing it

    fn attempt<T>(
        &self,
        what: &str,
        cx: &mut Cx,
        act: impl FnOnce(&mut Workspace) -> std::io::Result<T>,
    ) -> Option<T> {
        self.library.update(cx, |library, _| {
            let done = library.change(&self.database, what, act);
            // A query on a page is written there anew.
            library.round += 1;
            done
        })
    }

    fn change(&self, cx: &mut Cx, change: impl FnOnce(&mut Database)) {
        self.attempt("change the database", cx, |workspace| workspace.update_database(&self.database, change));
    }

    fn change_view(&self, cx: &mut Cx, change: impl FnOnce(&mut Shown)) {
        let Some(id) = self.shown(cx).map(|view| view.id) else {
            return;
        };
        self.change(cx, |database| database.views.iter_mut().filter(|view| view.id == id).take(1).for_each(change_once(change)));
    }

    fn change_property(&self, id: &str, cx: &mut Cx, change: impl FnOnce(&mut Property)) {
        self.change(cx, |database| {
            if let Some(property) = database.property_mut(id) {
                change(property);
            }
        });
    }

    fn data(&self, cx: &mut Cx) -> Option<Database> {
        self.library.read(cx).workspace.node(&self.database)?.database.clone()
    }

    fn shown(&self, cx: &mut Cx) -> Option<Shown> {
        let node = self.library.read(cx).workspace.node(&self.database)?;
        node.database.as_ref()?.view_or_default(self.view.as_deref()).cloned()
    }

    fn at(&self, row: &str, property: &str) -> At {
        At {
            library: self.library,
            database: self.database.clone(),
            row: row.to_owned(),
            property: property.to_owned(),
        }
    }

    /// Makes a row. In a table its name is typed right there; elsewhere it opens.
    fn add(&mut self, with: Vec<(String, Value)>, cx: &mut Cx) {
        let (Some(data), Some(view)) = (self.data(cx), self.shown(cx)) else {
            return;
        };
        let mut values = asked_for(&data, &view);
        values.extend(with.into_iter().filter(|(property, _)| {
            data.property(property).is_some_and(|property| !property.kind.is_computed())
        }));
        let made = self.attempt("make a page", cx, |workspace| {
            let id = workspace.add_row(&self.database, Some(&view.id), "")?;
            for (property, value) in values {
                workspace.set_value_in(&self.database, &id, &property, value)?;
            }
            Ok(id)
        });
        let Some(id) = made else {
            return;
        };
        self.begin(id, &data, view.layout, cx);
    }

    // ------------------------------------------------------------ menus

    fn place(&self, cx: &mut Cx) -> Rect {
        cx.anchor(&format!("bar-{}", self.database)).map_or(Rect::new(300., 200., 1., 1.), |bar| {
            Rect::new(bar.x + bar.w - 80., bar.y, 60., bar.h)
        })
    }

    fn view_menu(&mut self, id: String, at: Rect, cx: &mut Cx) {
        let Some(data) = self.data(cx) else {
            return;
        };
        let Some(view) = data.view(&id).cloned() else {
            return;
        };
        self.view = Some(id.clone());
        let mut layouts = Menu::new("Layout");
        for layout in Layout::ALL {
            layouts = layouts
                .action(layout.label(), move |this: &mut Records, _, cx| {
                    this.change_view(cx, |view| view.layout = layout);
                })
                .icon(if layout == view.layout { "checkmark" } else { layout.symbol() });
        }
        let by = |title: &str, now: Option<&str>, none: Option<&str>, fits: &dyn Fn(&Property) -> bool, set: fn(&mut Shown, Option<String>)| {
            let mut menu = Menu::new(title);
            if let Some(none) = none {
                menu = menu.action(none, move |this: &mut Records, _, cx| this.change_view(cx, |view| set(view, None)));
                menu = menu.ticked(now.is_none()).separator();
            }
            for property in data.properties.iter().filter(|property| fits(property)) {
                let id = property.id.clone();
                let on = now == Some(&property.id);
                menu = menu
                    .action(data.label(property), move |this: &mut Records, _, cx| {
                        this.change_view(cx, |view| set(view, Some(id.clone())));
                    })
                    .icon(if on { "checkmark" } else { property.symbol() });
            }
            menu
        };
        let name = view.name.clone();
        let mut menu = Menu::new("")
            .action("Rename…", move |_: &mut Records, _, cx| {
                let me: Entity<Records> = cx.entity();
                ask::text(at, "Name", &name, cx, move |typed, cx| {
                    me.update(cx, |this, cx| this.change_view(cx, |view| view.name = typed.trim().to_owned()));
                });
            })
            .icon("pencil")
            .submenu(layouts);
        if view.layout.is_grouped() {
            let now = data.group_property(&view).map(|property| property.id.as_str());
            let none = (view.layout != Layout::Board).then_some("No Groups");
            let fits = |property: &Property| {
                property.kind.options().is_some() || property.kind == PropertyKind::Checkbox
            };
            menu = menu.submenu(by("Group By", now, none, &fits, |view, id| view.group_by = id));
            if !view.hidden_groups.is_empty() {
                menu = menu
                    .action("Show All Groups", |this: &mut Records, _, cx| {
                        this.change_view(cx, |view| view.hidden_groups.clear());
                    })
                    .icon("eye");
            }
        } else {
            let now = data.date_property(&view).map(|property| property.id.as_str());
            menu = menu.submenu(by("Show By", now, None, &|property| property.kind.is_date(), |view, id| view.date_by = id));
        }
        let copy = id.clone();
        menu = menu
            .separator()
            .action("Duplicate View", move |this: &mut Records, _, cx| {
                let id = quire_core::fresh_id();
                let new = id.clone();
                this.change(cx, |database| {
                    if let Some(old) = database.view(&copy) {
                        let name = database.free_view_name(&old.name);
                        let view = Shown { id: new, name, ..old.clone() };
                        database.views.push(view);
                    }
                });
                this.view = Some(id);
            })
            .icon("plus.square.on.square");
        if data.views.len() > 1 {
            menu = menu
                .action("Delete View", move |this: &mut Records, _, cx| {
                    this.view = None;
                    this.change(cx, |database| database.views.retain(|view| view.id != id));
                })
                .icon("trash");
        }
        cx.context_menu(menu);
    }

    fn new_view(&mut self, cx: &mut Cx) {
        let mut menu = Menu::new("");
        for layout in Layout::ALL {
            menu = menu
                .action(layout.label(), move |this: &mut Records, _, cx| {
                    let mut view = Shown::new(layout.label(), layout);
                    this.view = Some(view.id.clone());
                    this.change(cx, |database| {
                        view.name = database.free_view_name(&view.name);
                        database.views.push(view);
                    });
                })
                .icon(layout.symbol());
        }
        cx.context_menu(menu);
    }

    /// Which properties the view shows.
    fn properties_menu(&mut self, cx: &mut Cx) {
        let (Some(data), Some(view)) = (self.data(cx), self.shown(cx)) else {
            return;
        };
        let mut menu = Menu::new("");
        for property in data.properties.iter().filter(|property| property.kind != PropertyKind::Title) {
            let (id, on) = (property.id.clone(), !view.hidden.contains(&property.id));
            menu = menu
                .action(data.label(property), move |this: &mut Records, _, cx| {
                    this.change_view(cx, |view| {
                        view.hidden.retain(|other| *other != id);
                        if on {
                            view.hidden.push(id.clone());
                        }
                    });
                })
                .icon(if on { "checkmark" } else { property.symbol() });
        }
        self.hang("properties", menu.separator().submenu(self.new_property()), cx);
    }

    fn new_property(&self) -> Menu {
        let mut menu = Menu::new("New Property");
        for kind in kinds() {
            let (label, sign) = (kind.label(), kind.symbol());
            menu = menu
                .action(label, move |this: &mut Records, _, cx| {
                    let mut new = String::new();
                    let kind = kind.clone();
                    let id = this.attempt("add the property", cx, |workspace| {
                        workspace.update_database(&this.database, |database| new = database.add_property(kind.label(), kind.clone()))
                    });
                    if id.is_some() {
                        this.complete(new, cx);
                    }
                })
                .icon(sign);
        }
        menu
    }

    /// Asks for what a kind of property cannot do without.
    fn complete(&mut self, id: String, cx: &mut Cx) {
        let Some(kind) = self.data(cx).and_then(|data| Some(data.property(&id)?.kind.clone())) else {
            return;
        };
        let place = cx.anchor(&format!("head-{id}")).unwrap_or_else(|| self.place(cx));
        let me: Entity<Records> = cx.entity();
        match kind {
            PropertyKind::Relation { .. } => {
                let library = self.library;
                let find = move |typed: &str, cx: &mut Cx| {
                    let mut all = ask::pages(typed, library, cx);
                    let workspace = &library.read(cx).workspace;
                    all.retain(|choice| workspace.node(&choice.id).is_some_and(|node| node.is_database()));
                    all
                };
                let asks = Asks { hint: "Find a database", makes: None, several: false };
                ask::list(place, asks, cx, find, move |picked, cx| {
                    if let Picked::One(database) = picked {
                        me.update(cx, |this, cx| {
                            this.change_property(&id, cx, |property| property.kind = PropertyKind::Relation { database });
                        });
                    }
                });
            }
            PropertyKind::Formula { expression } => {
                ask::text(place, "prop(\"Price\") * 2", &expression, cx, move |expression, cx| {
                    me.update(cx, |this, cx| {
                        this.change_property(&id, cx, |property| property.kind = PropertyKind::Formula { expression });
                    });
                });
            }
            _ => {}
        }
    }

    /// From which relation a rollup takes what, and what it makes of it.
    fn rollup_menu(&self, data: &Database, own: &Property, cx: &mut Cx) -> Option<Menu> {
        let PropertyKind::Rollup { relation, property, calculation } = &own.kind else {
            return None;
        };
        let set = |change: Box<dyn Fn(&mut String, &mut String, &mut Calculation)>| {
            let id = own.id.clone();
            move |this: &mut Records, _: &Event, cx: &mut Cx| {
                this.change_property(&id, cx, |own| {
                    if let PropertyKind::Rollup { relation, property, calculation } = &mut own.kind {
                        change(relation, property, calculation);
                    }
                });
            }
        };
        let mark = |on: bool, sign: &str| if on { "checkmark".to_owned() } else { sign.to_owned() };
        let mut menu = Menu::new("Rollup");
        let mut from = Menu::new("Relation");
        let mut target = None;
        for one in &data.properties {
            if let PropertyKind::Relation { database } = &one.kind {
                if one.id == *relation {
                    target = Some(database.clone());
                }
                let id = one.id.clone();
                from = from.action(&one.name, set(Box::new(move |relation, _, _| *relation = id.clone())));
                from = from.icon(&mark(one.id == *relation, one.symbol()));
            }
        }
        menu = menu.submenu(from);
        let workspace = &self.library.read(cx).workspace;
        if let Some(other) = target.and_then(|id| workspace.node(&id)?.database.as_ref()) {
            let mut which = Menu::new("Property");
            for one in &other.properties {
                let id = one.id.clone();
                which = which.action(&one.name, set(Box::new(move |_, property, _| *property = id.clone())));
                which = which.icon(&mark(one.id == *property, one.symbol()));
            }
            menu = menu.submenu(which);
        }
        let mut how = Menu::new("Calculate");
        for one in Calculation::ALL {
            how = how.action(one.label(), set(Box::new(move |_, _, calculation| *calculation = one)));
            how = how.ticked(one == *calculation);
        }
        Some(menu.submenu(how))
    }

    fn choices_menu(&self, property: &Property) -> Option<Menu> {
        let options = property.kind.options()?;
        let mut menu = Menu::new("Choices");
        for (index, option) in options.iter().enumerate() {
            let mut own = Menu::new(&option.name);
            let (id, old) = (property.id.clone(), option.name.clone());
            own = own.action("Rename…", move |this: &mut Records, _, cx| {
                let place = cx.anchor(&format!("head-{id}")).unwrap_or_else(|| this.place(cx));
                let (me, id, from): (Entity<Records>, _, _) = (cx.entity(), id.clone(), old.clone());
                ask::text(place, "Name", &old, cx, move |to, cx| {
                    let to = to.trim().to_owned();
                    me.update(cx, |this, cx| {
                        if !to.is_empty() {
                            this.attempt("rename the choice", cx, |workspace| {
                                workspace.rename_choice(&this.database, &id, &from, &to)
                            });
                        }
                    });
                });
            });
            let mut colors = Menu::new("Colour");
            for color in std::iter::once(None).chain(Ink::ALL.map(Some)) {
                let id = property.id.clone();
                colors = colors
                    .action(color.map_or("None", Ink::label), move |this: &mut Records, _, cx| {
                        this.change_property(&id, cx, |property| {
                            if let Some(option) = property.kind.options_mut().and_then(|all| all.get_mut(index)) {
                                option.color = color;
                            }
                        });
                    })
                    .ticked(option.color == color);
            }
            let id = property.id.clone();
            own = own.submenu(colors).separator().action("Delete", move |this: &mut Records, _, cx| {
                this.change_property(&id, cx, |property| {
                    if let Some(options) = property.kind.options_mut() {
                        options.remove(index);
                    }
                });
            });
            menu = menu.submenu(own);
        }
        let id = property.id.clone();
        menu = menu.separator().action("Add Choice…", move |this: &mut Records, _, cx| {
            let place = cx.anchor(&format!("head-{id}")).unwrap_or_else(|| this.place(cx));
            let (me, id): (Entity<Records>, _) = (cx.entity(), id.clone());
            ask::text(place, "Name", "", cx, move |name, cx| {
                let name = name.trim().to_owned();
                me.update(cx, |this, cx| {
                    this.change_property(&id, cx, |property| {
                        if let Some(options) = property.kind.options_mut()
                            && !name.is_empty()
                            && options.iter().all(|option| option.name != name)
                        {
                            options.push(Choice::new(name, Some(Ink::ALL[options.len() % Ink::ALL.len()])));
                        }
                    });
                });
            });
        });
        Some(menu)
    }

    fn property_menu(&mut self, id: String, cx: &mut Cx) {
        let (Some(data), Some(view)) = (self.data(cx), self.shown(cx)) else {
            return;
        };
        let Some(property) = data.property(&id).cloned() else {
            return;
        };
        let place = cx.anchor(&format!("head-{id}")).unwrap_or_else(|| self.place(cx));
        let on = |act: fn(&mut Records, String, &mut Cx)| {
            let id = id.clone();
            move |this: &mut Records, _: &Event, cx: &mut Cx| act(this, id.clone(), cx)
        };
        let (own, old) = (id.clone(), property.name.clone());
        let mut menu = Menu::new("")
            .action("Rename…", move |_: &mut Records, _, cx| {
                let (me, id): (Entity<Records>, _) = (cx.entity(), own.clone());
                ask::text(place, "Name", &old, cx, move |name, cx| {
                    me.update(cx, |this, cx| {
                        this.change_property(&id, cx, |property| {
                            if !name.trim().is_empty() {
                                property.name = name.trim().to_owned();
                            }
                        });
                    });
                });
            })
            .icon("pencil");
        if property.kind != PropertyKind::Title {
            let own = id.clone();
            menu = menu
                .action("Change Icon…", move |_: &mut Records, _, cx| {
                    let (me, id): (Entity<Records>, _) = (cx.entity(), own.clone());
                    ask::icon(place, true, cx, move |icon, cx| {
                        me.update(cx, |this, cx| this.change_property(&id, cx, |property| property.icon = icon));
                    });
                })
                .icon("face.smiling");
            let mut types = Menu::new("Type");
            for kind in kinds() {
                let own = id.clone();
                let same = std::mem::discriminant(&kind) == std::mem::discriminant(&property.kind);
                types = types
                    .action(kind.label(), {
                        let kind = kind.clone();
                        move |this: &mut Records, _, cx| {
                            if !same {
                                this.change_property(&own, cx, |property| turn(property, kind.clone()));
                            }
                            this.complete(own.clone(), cx);
                        }
                    })
                    .icon(if same { "checkmark" } else { kind.symbol() });
            }
            menu = menu.submenu(types);
        }
        if let PropertyKind::Number { format } = property.kind {
            let mut formats = Menu::new("Format");
            for one in NumberFormat::ALL {
                let own = id.clone();
                formats = formats
                    .action(one.label(), move |this: &mut Records, _, cx| {
                        this.change_property(&own, cx, |property| property.kind = PropertyKind::Number { format: one });
                    })
                    .ticked(one == format);
            }
            menu = menu.submenu(formats);
        }
        if let Some(choices) = self.choices_menu(&property) {
            menu = menu.submenu(choices);
        }
        if let Some(rollup) = self.rollup_menu(&data, &property, cx) {
            menu = menu.submenu(rollup);
        }
        if matches!(property.kind, PropertyKind::Formula { .. }) {
            menu = menu.action("Edit Formula…", on(Records::complete)).icon("function");
        }
        fn sort(this: &mut Records, id: String, descending: bool, cx: &mut Cx) {
            this.change_view(cx, |view| view.sorts = vec![Sort { property: id, descending }]);
        }
        menu = menu
            .separator()
            .action("Sort Ascending", on(|this, id, cx| sort(this, id, false, cx)))
            .icon("arrow.up")
            .action("Sort Descending", on(|this, id, cx| sort(this, id, true, cx)))
            .icon("arrow.down")
            .action("Filter…", on(|this, id, cx| {
                let kind = this.data(cx).and_then(|data| Some(data.property(&id)?.kind.clone()));
                if let Some(kind) = kind {
                    let rule = Filter::Rule { property: id, test: Test::for_kind(&kind)[0], operand: String::new() };
                    this.change_view(cx, |view| match &mut view.filter {
                        Filter::All(rules) | Filter::Any(rules) => rules.push(rule),
                        one => *one = Filter::All(vec![std::mem::take(one), rule]),
                    });
                    this.ask_rules(false, cx);
                }
            }))
            .icon("line.3.horizontal.decrease");
        let now = view.calculations.get(&id).copied();
        let mut sums = Menu::new("Calculate");
        for one in std::iter::once(None).chain(Calculation::ALL.map(Some)).filter(|one| *one != Some(Calculation::Show)) {
            let own = id.clone();
            sums = sums
                .action(one.map_or("None", Calculation::label), move |this: &mut Records, _, cx| {
                    this.change_view(cx, |view| match one {
                        Some(one) => drop(view.calculations.insert(own.clone(), one)),
                        None => drop(view.calculations.remove(&own)),
                    });
                })
                .ticked(one == now);
        }
        if view.layout == Layout::Table {
            menu = menu.submenu(sums);
        }
        if property.kind != PropertyKind::Title {
            menu = menu
                .separator()
                .action("Hide", on(|this, id, cx| this.change_view(cx, |view| view.hidden.push(id))))
                .icon("eye.slash")
                .action("Duplicate", on(|this, id, cx| {
                    this.change(cx, |database| {
                        if let Some(old) = database.property(&id).cloned() {
                            let new = database.add_property(&old.name, old.kind);
                            if let Some(new) = database.property_mut(&new) {
                                new.icon = old.icon;
                            }
                        }
                    });
                }))
                .icon("plus.square.on.square")
                .action("Delete Property", on(|this, id, cx| this.change(cx, |database| database.remove_property(&id))))
                .icon("trash");
        }
        cx.context_menu(menu);
    }

    fn row_menu(&mut self, id: String, at: Rect, cx: &mut Cx) {
        let (Some(data), Some(view)) = (self.data(cx), self.shown(cx)) else {
            return;
        };
        let workspace = &self.library.read(cx).workspace;
        let Some(node) = workspace.node(&id) else {
            // One that is another file than a note.
            let file = workspace.root().join(id.split_once(':').map_or(&*id, |(_, path)| path));
            if file.is_file() {
                let shown = file.clone();
                let menu = Menu::new("")
                    .action("Show in Finder", move |_: &mut Records, _, _| shell::reveal(&shown))
                    .icon("folder");
                cx.pop_up_menu(menu, at, None);
            }
            return;
        };
        let link = format!("[{}](page:{id})", node.title());
        let link = workspace.markdown_of(None, &link);
        let file = workspace.file(&id);
        let (repeat, remind) = (node.row.repeat, node.row.remind);
        let day = data.day_property().filter(|day| day.kind == PropertyKind::Date);
        let date = day.and_then(|day| node.row.values.get(&day.id)?.date());
        let timed = date.is_some_and(|date| date.start.time.is_some());
        let doable = day.is_some() && data.done_property().is_some();
        let own = || id.clone();
        let (open, tab, below, copy, template, bin) = (own(), own(), own(), own(), own(), own());
        let mut menu = Menu::new("")
            .action("Open", move |_: &mut Records, _, _| shell::open(open.clone()))
            .icon("arrow.up.left.and.arrow.down.right")
            .action("Open in New Tab", move |_: &mut Records, _, _| {
                let id = tab.clone();
                shell::later(move |shell, _| shell.open_behind(Place::Page(id)));
            })
            .icon("plus.rectangle.on.rectangle");
        if view.layout == Layout::Table && view.sorts.is_empty() && !data.gathers {
            menu = menu
                .action("Insert Below", move |this: &mut Records, _, cx| this.insert_below(&below, cx))
                .icon("arrow.down.to.line");
        }
        menu = menu
            .action("Duplicate", move |this: &mut Records, _, cx| {
                this.attempt("copy the page", cx, |workspace| workspace.duplicate(&copy));
            })
            .icon("plus.square.on.square")
            .action("Copy Link", move |_: &mut Records, _, _| {
                pasteboard::general().set(&[Item::Text(&link)]);
            })
            .icon("link");
        menu = match file.filter(|_| data.gathers) {
            Some(file) => menu.action("Show in Finder", move |_: &mut Records, _, _| shell::reveal(&file)).icon("folder"),
            None => menu
                .action("Use as Template", move |this: &mut Records, _, cx| this.set_template(&template, true, cx))
                .icon("doc.on.doc"),
        };
        if day.is_some() {
            menu = menu.separator().submenu(remind_menu(&id, remind, timed, cx)).icon("bell");
            if doable {
                menu = menu.submenu(repeat_menu(&id, repeat, cx)).icon("repeat");
            }
        }
        let menu = menu
            .separator()
            .action("Move to Bin", move |this: &mut Records, _, cx| {
                this.attempt("move the page to the Bin", cx, |workspace| workspace.move_to_trash(&bin));
            })
            .icon("trash");
        cx.pop_up_menu(menu, at, None);
    }

    fn insert_below(&mut self, row: &str, cx: &mut Cx) {
        let Some(data) = self.data(cx) else {
            return;
        };
        let database = self.database.clone();
        let made = self.attempt("make a page", cx, |workspace| {
            let new = workspace.add_page(Some(&database), "")?;
            let at = workspace.all_rows(&database).position(|other| other.id == row);
            workspace.move_to(&new, Some(&database), at.map_or(0, |at| at + 1))?;
            Ok(new)
        });
        if let Some(id) = made {
            self.begin(id, &data, Layout::Table, cx);
        }
    }

    fn ask_rules(&mut self, sorts: bool, cx: &mut Cx) {
        let own = format!("{}-{}", if sorts { "sort" } else { "filter" }, self.database);
        let place = cx.anchor(&own).unwrap_or_else(|| self.place(cx));
        if let Some(view) = self.shown(cx) {
            let rules = Rules { library: self.library, database: self.database.clone(), view: view.id, sorts, id: None };
            rules::ask(rules, place, cx);
        }
    }

    // ------------------------------------------------------------ dragging

    /// Which of the nodes with these keys is at a point, sideways and, if `both`, down as well.
    fn under(&self, at: Point, prefix: &str, ids: &[String], cx: &mut Cx) -> Option<String> {
        let found = ids.iter().find(|id| {
            cx.anchor(&format!("{prefix}{id}")).is_some_and(|place| (place.x..place.x + place.w).contains(&at.x))
        });
        found.cloned()
    }

    fn drag_column(&mut self, id: &str, e: &Event, cx: &mut Cx) {
        match e.phase {
            Phase::Began => {}
            Phase::Changed => {
                let ids: Vec<String> = match (self.data(cx), self.shown(cx)) {
                    (Some(data), Some(view)) => data.shown(&view).map(|property| property.id.clone()).collect(),
                    _ => return,
                };
                self.held = Some(Held::Column(id.to_owned()));
                self.target = self.under(e.window_pos, "head-", &ids, cx).filter(|to| to != id);
            }
            _ => {
                self.held = None;
                if let (Some(to), Some(view)) = (self.target.take(), self.shown(cx)) {
                    self.change(cx, |database| database.shift(&view.id, id, &to));
                }
            }
        }
    }

    fn drag_card(&mut self, id: &str, groups: &[(String, Value)], property: &str, e: &Event, cx: &mut Cx) {
        match e.phase {
            Phase::Began => {}
            Phase::Changed => {
                let ids: Vec<String> = groups.iter().map(|(title, _)| title.clone()).collect();
                self.held = Some(Held::Card(id.to_owned(), e.window_pos));
                self.target = self.under(e.window_pos, "group-", &ids, cx);
            }
            _ => {
                self.held = None;
                let to = self.target.take();
                if let Some((_, value)) = groups.iter().find(|(title, _)| Some(title) == to.as_ref()) {
                    self.at(id, property).set(value.clone(), cx);
                }
            }
        }
    }

    fn act_on_month(&mut self, act: Act, cx: &mut Cx) {
        let day = |this: &Self, cx: &mut Cx| {
            let (data, view) = (this.data(cx)?, this.shown(cx)?);
            data.date_property(&view).map(|property| property.id.clone())
        };
        match act {
            Act::Show(month) => self.month = month,
            Act::Open(id) => shell::open(id),
            Act::Menu(id, at) => self.row_menu(id, at, cx),
            Act::Over(day) => self.day = day,
            Act::New(on) => {
                let date = quire_core::date::DateRange::on(quire_core::date::Stamp { date: on, time: None });
                let with = day(self, cx).map(|property| (property, Value::Date(date)));
                self.add(with.into_iter().collect(), cx);
            }
            Act::Move(id, to) => {
                let Some(property) = day(self, cx) else {
                    return;
                };
                let old = {
                    let workspace = &self.library.read(cx).workspace;
                    workspace.row_in(&self.database, &id).and_then(|row| row.values.get(&property)?.date())
                };
                if let Some(old) = old {
                    self.at(&id, &property).set(Value::Date(old.moved_to(to)), cx);
                }
            }
        }
    }

    // ------------------------------------------------------------ drawing

    fn draw_bar(&self, data: &Database, view: &Shown, fixed: bool, look: Look) -> Node {
        // Many views on a narrow page are scrolled through, so that all of the names can be read.
        let mut tabs = row().key(format!("views-{}", self.database)).gap(2).h(BAR).items_center().min_w(0.).scroll_x();
        for one in &data.views {
            let on = one.id == view.id;
            let (id, menu) = (one.id.clone(), one.id.clone());
            let key = format!("view-{}", one.id);
            tabs = tabs.child(
                button(
                    row()
                        .gap(5)
                        .items_center()
                        .child(look::sign(one.layout.symbol(), 15., if on { look.label() } else { look.secondary() }))
                        .child(
                            text(&one.name)
                                .size(13)
                                .weight(if on { 500 } else { 400 })
                                .color(if on { look.label() } else { look.secondary() })
                                .lines(1),
                        ),
                )
                .key(key.clone())
                .shrink(0.)
                .px(8)
                .h(28)
                .rounded(7)
                .when(on, |node| node.bg(look.pressed()))
                .hover(move |node| node.bg(look.hover()))
                .on_click(move |this: &mut Records, _, cx| {
                    // Once more on the one that is shown is for its menu.
                    if on && !fixed {
                        let place = cx.anchor(&key).unwrap_or(Rect::new(300., 200., 1., 1.));
                        this.view_menu(id.clone(), place, cx);
                    } else {
                        this.view = Some(id.clone());
                    }
                })
                .on_right_click(move |this: &mut Records, e, cx| {
                    if !fixed {
                        this.view_menu(menu.clone(), Rect::new(e.window_pos.x, e.window_pos.y, 1., 1.), cx);
                    }
                }),
            );
        }
        let add = (!fixed).then(|| {
            look::small_button("plus", "New View", look).on_click(|this: &mut Records, _, cx| this.new_view(cx))
        });
        let mut bar = row()
            .key(format!("bar-{}", self.database))
            .w(self.width)
            .h(BAR)
            .gap(2)
            .items_center()
            .child(tabs)
            .child(add)
            .child(spacer());
        if let Some(typed) = &self.search {
            bar = bar.child(
                ask::field(typed, "Search", "search", look)
                    .w(170)
                    .on_change(|this: &mut Records, e, _| this.search = Some(e.text.to_owned()))
                    .on_key("escape", |this: &mut Records, _, cx| {
                        this.search = None;
                        cx.blur();
                    }),
            );
        }
        bar = bar.child(button_of("magnifyingglass", "Search", self.search.is_some(), look).on_click(
            |this: &mut Records, _, cx| {
                this.search = if this.search.is_some() { None } else { Some(String::new()) };
                if this.search.is_some() {
                    cx.focus("search");
                }
            },
        ));
        if fixed {
            return bar;
        }
        bar.child(
            button_of("line.3.horizontal.decrease", "Filter", !view.filter.is_empty(), look)
                .key(format!("filter-{}", self.database))
                .on_click(|this: &mut Records, _, cx| this.ask_rules(false, cx)),
        )
        .child(
            button_of("arrow.up.arrow.down", "Sort", !view.sorts.is_empty(), look)
                .key(format!("sort-{}", self.database))
                .on_click(|this: &mut Records, _, cx| this.ask_rules(true, cx)),
        )
        .child(
            button_of("slider.horizontal.3", "Properties", false, look)
                .key(format!("properties-{}", self.database))
                .on_click(|this: &mut Records, _, cx| this.properties_menu(cx)),
        )
        .child(self.draw_new_button(data, look))
    }

    /// Templates are of a database with pages of its own.
    fn draw_new_button(&self, data: &Database, look: Look) -> Node {
        if data.gathers {
            return look::new_button(look).ml(6).on_click(|this: &mut Records, _, cx| this.add(Vec::new(), cx));
        }
        let (new, arrow) = look::new_halves(look);
        let line = col().w(1).h(28).bg(look.accent).child(col().w(1).h(16).mt(6).bg(Color::WHITE.alpha(0.35)));
        row()
            .ml(6)
            .shrink(0.)
            .child(new.on_click(|this: &mut Records, _, cx| this.add(Vec::new(), cx)))
            .child(line)
            .child(
                arrow
                    .key(format!("new-from-{}", self.database))
                    .on_click(|this: &mut Records, _, cx| this.template_menu(cx)),
            )
    }

    /// What there is to make an entry from.
    fn template_menu(&mut self, cx: &mut Cx) {
        let workspace = &self.library.read(cx).workspace;
        let own = |node: &&Page| (node.row.id.clone(), node.title().to_owned());
        let all: Vec<(String, String)> = workspace.templates(Some(&self.database)).iter().map(own).collect();
        let mut menu = Menu::new("").action("Empty Page", |this: &mut Records, _, cx| this.add(Vec::new(), cx)).icon("doc");
        let (mut edit, mut drop) = (Menu::new("Edit Template"), Menu::new("Make an Ordinary Page"));
        for (id, title) in &all {
            let (from, open, other) = (id.clone(), id.clone(), id.clone());
            menu = menu.action(title, move |this: &mut Records, _, cx| this.add_like(&from, cx)).icon("doc.on.doc");
            edit = edit.action(title, move |_: &mut Records, _, _| shell::open(open.clone()));
            drop = drop.action(title, move |this: &mut Records, _, cx| this.set_template(&other, false, cx));
        }
        menu = menu.separator().action("New Template", |this: &mut Records, _, cx| {
            let made = this.attempt("make a template", cx, |workspace| {
                let id = workspace.add_page(Some(&this.database), "")?;
                workspace.set_template(&id, true)?;
                Ok(id)
            });
            if let Some(id) = made {
                shell::open(id);
            }
        });
        menu = menu.icon("plus");
        if !all.is_empty() {
            menu = menu.submenu(edit).icon("pencil").submenu(drop).icon("arrow.uturn.backward");
        }
        self.hang("new-from", menu, cx);
    }

    /// Opens a menu below one of the buttons of the bar.
    fn hang(&self, button: &str, menu: Menu, cx: &mut Cx) {
        match cx.anchor(&format!("{button}-{}", self.database)) {
            Some(button) => cx.pop_up_menu(menu, Rect::new(button.x, button.y + button.h + 4., 0., 0.), None),
            None => cx.context_menu(menu),
        }
    }

    fn set_template(&mut self, id: &str, on: bool, cx: &mut Cx) {
        self.attempt("remember the template", cx, |workspace| workspace.set_template(id, on));
    }

    /// Makes an entry from a template that the view will show.
    fn add_like(&mut self, template: &str, cx: &mut Cx) {
        let (Some(data), Some(view)) = (self.data(cx), self.shown(cx)) else {
            return;
        };
        let values = asked_for(&data, &view);
        let made = self.attempt("make a page", cx, |workspace| {
            let id = workspace.make_from(template)?;
            if !values.is_empty() {
                workspace.update(&id, |node| node.row.values.extend(values))?;
            }
            Ok(id)
        });
        if let Some(id) = made {
            self.begin(id, &data, view.layout, cx);
        }
    }

    /// Writes the name of a new entry where there is a table, and opens it where there is none.
    fn begin(&mut self, id: String, data: &Database, layout: Layout, cx: &mut Cx) {
        self.limit = self.limit.max(FIRST) + 1;
        match data.title().filter(|_| layout == Layout::Table) {
            Some(title) => cells::edit(self.at(&id, &title.id), cx),
            None => shell::open(id),
        }
    }

    fn icon_of(&self, row: &Row, workspace: &Workspace, look: Look) -> Node {
        match workspace.node(&row.id) {
            Some(node) if node.look.icon.is_some() => look::page_icon(node, workspace.root(), 16., look),
            // A sheet with lines on it, if there is something on the page.
            Some(node) if !node.body.trim().is_empty() => look::sign("doc.text", 16., look.tertiary()),
            _ => look::sign("doc", 16., look.tertiary()),
        }
    }

    fn draw_cell(&self, sight: &Sight, row_of: &Row, property: &Property, width: f32, look: Look) -> Node {
        let at = self.at(&row_of.id, &property.id);
        let line = row()
            .key(at.key())
            .w(width)
            .h(ROW)
            .px(8)
            .gap(6)
            .clip()
            .items_center()
            .shrink(0.)
            .border_r(1, look.line());
        let title = property.kind == PropertyKind::Title;
        let icon = title.then(|| self.icon_of(row_of, sight.workspace, look));
        if let Some(field) = cells::field(&at, look) {
            return line.child(icon).child(field);
        }
        let shown = match title {
            true => text(title_of(row_of))
                .size(13)
                .color(if row_of.title.is_empty() { look.tertiary() } else { look.label() })
                .grow()
                .truncate(),
            false => {
                let value = value_of(&sight.library(), sight.data, row_of, property);
                cells::draw(&value, property, sight.workspace, false, look)
            }
        };
        let open = (title && self.over.as_deref() == Some(&row_of.id)).then(|| {
            let id = row_of.id.clone();
            button(text("Open").size(11.5).weight(600).color(look.secondary()))
                .px(7)
                .h(21)
                .rounded(5)
                .shrink(0.)
                .items_center()
                .bg(look.inset())
                .on_click(move |_: &mut Records, _, _| shell::open(id.clone()))
        });
        let fixed = sight.fixed && (title || property.kind.is_computed());
        let id = row_of.id.clone();
        line.child(icon)
            .child(shown)
            .child(open)
            .when(!property.kind.is_computed(), |node| node.hover(move |node| node.bg(look.hover())))
            .on_click(move |_: &mut Records, e, cx| {
                if fixed || e.mods.cmd {
                    shell::open(id.clone());
                } else {
                    cells::edit(at.clone(), cx);
                }
            })
    }

    fn lines(&self, groups: Option<&[Group]>, rows: usize, fixed: bool) -> Vec<Line> {
        let Some(groups) = groups else {
            let mut lines: Vec<Line> = (0..rows).map(Line::Row).collect();
            if !self.whole {
                lines.truncate(self.limit);
            }
            if !fixed {
                lines.push(Line::New(0));
            }
            return lines;
        };
        let mut lines = Vec::new();
        for (index, group) in groups.iter().enumerate() {
            lines.push(Line::Group(index));
            lines.extend(group.rows.iter().copied().map(Line::Row));
            if !fixed {
                lines.push(Line::New(index));
            }
        }
        lines
    }

    /// Only those lines that can be seen, with room for the others above and below.
    fn draw_lines(&self, lines: &[Line], head: f32, draw: impl Fn(&Line) -> Node) -> Vec<Node> {
        let (mut from, mut to) = (0, lines.len());
        if self.whole {
            let (top, bottom) = if self.seen == (0., 0.) { (0., 1200.) } else { self.seen };
            from = (((top - head) / ROW).floor().max(0.) as usize).min(lines.len());
            to = (((bottom - head) / ROW).ceil().max(0.) as usize).clamp(from, lines.len());
        }
        let mut all = vec![col().h(from as f32 * ROW).shrink(0.)];
        all.extend(lines[from..to].iter().map(draw));
        all.push(col().h((lines.len() - to) as f32 * ROW).shrink(0.));
        all
    }

    fn draw_group(&self, group: &Group, look: Look) -> Node {
        let title = group.title.clone();
        row()
            .h(ROW)
            .gap(8)
            .px(6)
            .items_center()
            .child(look::chip(&group.title, group.color, look))
            .child(text(group.rows.len()).size(12).font(Font::TABULAR).color(look.secondary()))
            .on_right_click(move |_: &mut Records, _, cx| {
                let title = title.clone();
                cx.context_menu(
                    Menu::new("")
                        .action("Hide Group", move |this: &mut Records, _, cx| {
                            this.change_view(cx, |view| view.hidden_groups.push(title.clone()));
                        })
                        .icon("eye.slash"),
                );
            })
    }

    fn draw_new(&self, group: Option<(&Property, &Group)>, look: Look) -> Node {
        let with: Vec<(String, Value)> =
            group.map(|(property, group)| (property.id.clone(), group.value.clone())).into_iter().collect();
        row()
            .h(ROW)
            .px(8)
            .gap(6)
            .items_center()
            .hover(move |node| node.bg(look.hover()))
            .child(look::sign("plus", 14., look.secondary()))
            .child(text("New").size(13).color(look.secondary()))
            .on_click(move |this: &mut Records, _, cx| this.add(with.clone(), cx))
    }

    fn draw_table(&self, sight: &Sight, view: &Shown, look: Look) -> Node {
        let columns: Vec<(&Property, f32)> = sight.data.shown(view).map(|one| (one, self.width_now(view, one))).collect();
        let whole = columns.iter().map(|(_, width)| width).sum::<f32>() + if sight.fixed { 0. } else { 40. };
        let whole = whole.max(self.width);
        let mut head = row().h(32).w(whole).border_b(1, look.line());
        for (property, width) in &columns {
            head = head.child(self.draw_head(sight, view, property, *width, look));
        }
        if !sight.fixed {
            head = head.child(look::small_button("plus", "New Property", look).m(4).on_click(
                |this: &mut Records, _, cx| {
                    let menu = this.new_property();
                    cx.context_menu(menu);
                },
            ));
        }
        let lines = self.lines(sight.groups.as_deref(), sight.rows.len(), sight.fixed);
        let by = sight.by;
        let body = self.draw_lines(&lines, BAR + 32., |line| {
            let node = match line {
                Line::Group(index) => self.draw_group(&sight.groups.as_ref().expect("it is of one")[*index], look),
                Line::New(index) => {
                    let group = by.zip(sight.groups.as_ref().and_then(|groups| groups.get(*index)));
                    self.draw_new(group, look)
                }
                Line::Row(index) => {
                    let one = sight.rows[*index];
                    let cells = columns.iter().map(|(property, width)| self.draw_cell(sight, one, property, *width, look));
                    let (over, menu) = (one.id.clone(), one.id.clone());
                    row()
                        .key(format!("row-{}", one.id))
                        .h(ROW)
                        .children(cells)
                        .on_hover(move |this: &mut Records, e, _| {
                            if e.value > 0. {
                                this.over = Some(over.clone());
                            } else if this.over.as_ref() == Some(&over) {
                                this.over = None;
                            }
                        })
                        .on_right_click(move |this: &mut Records, e, cx| {
                            this.row_menu(menu.clone(), Rect::new(e.window_pos.x, e.window_pos.y, 1., 1.), cx);
                        })
                }
            };
            node.w(whole).shrink(0.).border_b(1, look.line())
        });
        let sums = (!view.calculations.is_empty()).then(|| {
            row().h(ROW).children(columns.iter().map(|(property, width)| {
                let sum = view.calculations.get(&property.id).map(|own| {
                    let says = calculated(sight, property, *own);
                    row()
                        .gap(5)
                        .items_center()
                        .child(text(own.label()).size(11).color(look.secondary()).lines(1))
                        .child(text(says).size(12.5).font(Font::TABULAR).color(look.label()).lines(1))
                });
                row().w(*width).h(ROW).px(8).clip().shrink(0.).items_center().child(sum)
            }))
        });
        let more = (!self.whole && sight.groups.is_none() && sight.rows.len() > self.limit).then(|| {
            button(text(format!("Load {} More", (sight.rows.len() - self.limit).min(FIRST))).size(12.5).color(look.accent))
                .h(30)
                .px(8)
                .on_click(|this: &mut Records, _, _| this.limit += FIRST)
        });
        let table = col().w(whole).child(head).children(body).child(sums).child(more);
        col().key(format!("across-{}", self.database)).w(self.width).scroll_x().child(table)
    }

    fn width_now(&self, view: &Shown, property: &Property) -> f32 {
        match &self.sizing {
            Some((id, width)) if *id == property.id => width.clamp(NARROWEST, WIDEST),
            _ => width_of(view, property),
        }
    }

    fn draw_head(&self, sight: &Sight, view: &Shown, property: &Property, width: f32, look: Look) -> Node {
        let sorted = view.sorts.iter().find(|sort| sort.property == property.id);
        let (menu, held, size, fit) = (property.id.clone(), property.id.clone(), property.id.clone(), property.id.clone());
        let (fixed, title) = (sight.fixed, property.kind == PropertyKind::Title);
        let target = self.target.as_ref() == Some(&property.id) && matches!(self.held, Some(Held::Column(_)));
        let edge = col()
            .key(format!("edge-{}", property.id))
            .absolute()
            .right(0)
            .top(0)
            .bottom(0)
            .w(7)
            .cursor(Cursor::ResizeX)
            .on_click(move |this: &mut Records, e, cx| {
                if e.clicks == 2 {
                    this.fit_column(&fit, cx);
                }
            })
            .on_drag(move |this: &mut Records, e, cx| {
                let left = cx.anchor(&format!("head-{size}")).map_or(0., |place| place.x);
                match e.phase {
                    Phase::Began => {}
                    Phase::Changed => this.sizing = Some((size.clone(), e.window_pos.x - left)),
                    _ => {
                        if let Some((id, width)) = this.sizing.take() {
                            let width = width.clamp(NARROWEST, WIDEST).round();
                            this.change_view(cx, |view| { view.widths.insert(id, width); });
                        }
                    }
                }
            });
        stack()
            .key(format!("head-{}", property.id))
            .w(width)
            .h(32)
            .shrink(0.)
            .child(
                row()
                    .size_full()
                    .px(8)
                    .gap(6)
                    .items_center()
                    .border_r(1, look.line())
                    .when(target, |node| node.bg(look.selection()))
                    .hover(move |node| node.bg(look.hover()))
                    .child(look::sign(property.symbol(), 15., look.secondary()))
                    .child(text(sight.data.label(property)).size(12.5).color(look.secondary()).truncate())
                    .child(sorted.map(|sort| {
                        look::sign(if sort.descending { "arrow.down" } else { "arrow.up" }, 12., look.accent)
                    }))
                    .on_click(move |this: &mut Records, _, cx| {
                        if !fixed {
                            this.property_menu(menu.clone(), cx);
                        }
                    })
                    .when(!fixed && !title, |node| {
                        node.on_drag(move |this: &mut Records, e, cx| this.drag_column(&held, e, cx))
                    }),
            )
            .child((!fixed).then_some(edge))
    }

    /// Makes a column as wide as what is in it.
    fn fit_column(&mut self, id: &str, cx: &mut Cx) {
        let (Some(data), Some(_)) = (self.data(cx), self.shown(cx)) else {
            return;
        };
        let Some(property) = data.property(id) else {
            return;
        };
        let workspace = &self.library.read(cx).workspace;
        let measure = |says: &str, weight: u16| text_advance(says, 13.5, weight, Font::SYSTEM);
        let chips = matches!(property.kind, PropertyKind::MultiSelect { .. } | PropertyKind::Relation { .. });
        let mut widest = measure(data.label(property), 400) + 40.;
        for one in workspace.rows(&self.database).take(1000) {
            let value = value_of(workspace, &data, one, property);
            let says = match property.kind {
                PropertyKind::Title => title_of(one).to_owned(),
                PropertyKind::Date => value.date().map(|date| date.label(chrono::Local::now().date_naive())).unwrap_or_default(),
                _ => plain_value(workspace, property, &value),
            };
            let more = match property.kind {
                PropertyKind::Title => 24.,
                _ if chips => 24. * value.items().len() as f32,
                _ if property.kind.options().is_some() => 14.,
                _ => 0.,
            };
            widest = widest.max(measure(&says, 500) + more + 18.);
        }
        let id = id.to_owned();
        self.change_view(cx, |view| { view.widths.insert(id, widest.ceil().clamp(NARROWEST, 600.)); });
    }

    /// The values of a row below its name, but for those it has none of.
    fn draw_values(&self, sight: &Sight, view: &Shown, one: &Row, across: bool, look: Look) -> Vec<Node> {
        let shown = sight.data.shown(view).filter(|property| property.kind != PropertyKind::Title);
        // What the group says is not said once more.
        let shown = shown.filter(|property| sight.by.is_none_or(|by| by.id != property.id));
        let values = shown.filter_map(|property| {
            let value = value_of(&sight.library(), sight.data, one, property);
            if value.is_empty() || value == Value::Checked(false) {
                return None;
            }
            let node = cells::draw(&value, property, sight.workspace, !across, look);
            Some(if property.kind == PropertyKind::Checkbox {
                row().gap(5).items_center().child(node).child(
                    text(sight.data.label(property)).size(12.5).color(look.secondary()).lines(1),
                )
            } else {
                node
            })
        });
        values.collect()
    }

    fn draw_card(&self, sight: &Sight, view: &Shown, one: &Row, width: f32, look: Look) -> Node {
        let node = sight.workspace.node(&one.id);
        let own = sight.data.picture(&sight.library(), view, one);
        let cover = own.or_else(|| node?.look.cover.clone()).filter(|_| view.layout == Layout::Gallery);
        let cover = (view.layout == Layout::Gallery).then(|| {
            let band = stack().w(width).h(112).clip().bg(look.inset());
            match cover.as_deref() {
                Some(cover) => band.child(look::picture(cover, sight.workspace.root(), width, 112., look)),
                None => band,
            }
        });
        let (open, menu) = (one.id.clone(), one.id.clone());
        col()
            .key(format!("card-{}", one.id))
            .w(width)
            .rounded(10)
            .clip()
            .bg(look.raised())
            .border(1, look.line())
            .cursor(Cursor::Pointer)
            .hover(move |node| node.border(1, look.tertiary()))
            .child(cover)
            .child(
                col()
                    .p(10)
                    .gap(6)
                    .child(
                        row().gap(6).items_center().child(self.icon_of(one, sight.workspace, look)).child(
                            text(title_of(one)).size(13.5).weight(600).color(look.label()).truncate(),
                        ),
                    )
                    .children(self.draw_values(sight, view, one, false, look)),
            )
            .on_click(move |_: &mut Records, _, _| shell::open(open.clone()))
            .on_right_click(move |this: &mut Records, e, cx| {
                this.row_menu(menu.clone(), Rect::new(e.window_pos.x, e.window_pos.y, 1., 1.), cx);
            })
    }

    fn draw_board(&self, sight: &Sight, view: &Shown, look: Look) -> Node {
        let (Some(by), Some(groups)) = (sight.by, sight.groups.as_ref()) else {
            return hint("Add a Status or Select property to see rows on a board.", look);
        };
        let targets: Vec<(String, Value)> =
            groups.iter().map(|group| (group.title.clone(), group.value.clone())).collect();
        let mut board = row().gap(10).items_start().py(6);
        for group in groups {
            let target = self.target.as_ref() == Some(&group.title) && matches!(self.held, Some(Held::Card(..)));
            let fill = group.color.map_or(look.inset(), |color| look.wash(color).alpha(0.35));
            let limit = self.limit.max(FIRST);
            let cards = group.rows.iter().take(limit).map(|index| {
                let one = sight.rows[*index];
                let (id, targets, by) = (one.id.clone(), targets.clone(), by.id.clone());
                let card = self.draw_card(sight, view, one, COLUMN - 16., look);
                if sight.fixed {
                    return card;
                }
                card.on_drag(move |this: &mut Records, e, cx| this.drag_card(&id, &targets, &by, e, cx))
            });
            let more = (group.rows.len() > limit).then(|| {
                button(text(format!("{} more", group.rows.len() - limit)).size(12.5).color(look.accent))
                    .h(28)
                    .px(6)
                    .on_click(|this: &mut Records, _, _| this.limit += FIRST)
            });
            board = board.child(
                col()
                    .key(format!("group-{}", group.title))
                    .w(COLUMN)
                    .shrink(0.)
                    .p(8)
                    .gap(8)
                    .rounded(12)
                    .bg(fill)
                    .when(target, |node| node.border(2, look.accent))
                    .child(self.draw_group(group, look))
                    .children(cards)
                    .child(more)
                    .child((!sight.fixed).then(|| self.draw_new(Some((by, group)), look).rounded(8))),
            );
        }
        col().key(format!("across-{}", self.database)).w(self.width).scroll_x().child(board)
    }

    fn draw_list(&self, sight: &Sight, view: &Shown, look: Look) -> Node {
        let lines = self.lines(sight.groups.as_deref(), sight.rows.len(), sight.fixed);
        let body = self.draw_lines(&lines, BAR, |line| match line {
            Line::Group(index) => self.draw_group(&sight.groups.as_ref().expect("it is of one")[*index], look),
            Line::New(index) => {
                let group = sight.by.zip(sight.groups.as_ref().and_then(|groups| groups.get(*index)));
                self.draw_new(group, look)
            }
            Line::Row(index) => {
                let one = sight.rows[*index];
                let (open, menu) = (one.id.clone(), one.id.clone());
                row()
                    .key(format!("row-{}", one.id))
                    .w(self.width)
                    .h(ROW)
                    .px(8)
                    .gap(8)
                    .rounded(7)
                    .clip()
                    .items_center()
                    .cursor(Cursor::Pointer)
                    .hover(move |node| node.bg(look.hover()))
                    .child(self.icon_of(one, sight.workspace, look))
                    .child(text(title_of(one)).size(14).weight(500).color(look.label()).lines(1))
                    .child(spacer())
                    .children(self.draw_values(sight, view, one, true, look))
                    .on_click(move |_: &mut Records, _, _| shell::open(open.clone()))
                    .on_right_click(move |this: &mut Records, e, cx| {
                        this.row_menu(menu.clone(), Rect::new(e.window_pos.x, e.window_pos.y, 1., 1.), cx);
                    })
            }
        });
        let more = (!self.whole && sight.groups.is_none() && sight.rows.len() > self.limit).then(|| {
            button(text("Load More").size(12.5).color(look.accent))
                .h(30)
                .px(8)
                .on_click(|this: &mut Records, _, _| this.limit += FIRST)
        });
        col().w(self.width).children(body).child(more)
    }

    fn draw_gallery(&self, sight: &Sight, view: &Shown, look: Look) -> Node {
        let across = ((self.width + 12.) / (CARD + 12.)).floor().max(1.);
        let width = ((self.width + 12.) / across - 12.).floor();
        let grid = |rows: Vec<&Row>| {
            let lines = rows.chunks(across as usize).map(|line| {
                let cards = line.iter().map(|one| self.draw_card(sight, view, one, width, look));
                row().gap(12).items_start().children(cards)
            });
            col().gap(12).py(6).children(lines)
        };
        let limit = self.limit.max(FIRST);
        let mut all = col().w(self.width);
        match &sight.groups {
            Some(groups) => {
                for group in groups {
                    let rows = group.rows.iter().take(limit).map(|index| sight.rows[*index]).collect();
                    all = all.child(self.draw_group(group, look)).child(grid(rows));
                }
            }
            None => all = all.child(grid(sight.rows.iter().take(limit).copied().collect())),
        }
        let more = (sight.rows.len() > limit).then(|| {
            button(text("Load More").size(12.5).color(look.accent))
                .h(30)
                .px(8)
                .on_click(|this: &mut Records, _, _| this.limit += FIRST)
        });
        all.child(more).child((!sight.fixed).then(|| self.draw_new(None, look).rounded(7)))
    }

    fn draw_calendar(&self, sight: &Sight, view: &Shown, look: Look) -> Node {
        let Some(day) = sight.data.date_property(view) else {
            return hint("Add a Date property to see rows on a calendar.", look);
        };
        let paint = sight.data.properties.iter().find(|property| property.kind.options().is_some());
        let entries = sight.rows.iter().filter_map(|one| {
            let range = value_of(&sight.library(), sight.data, one, day).date()?;
            let color = paint.and_then(|property| {
                let value = value_of(&sight.library(), sight.data, one, property);
                let name = value.items().first()?.clone();
                property.kind.options()?.iter().find(|option| option.name == name)?.color
            });
            Some(Entry {
                id: one.id.clone(),
                title: title_of(one).to_owned(),
                color: color.unwrap_or(Ink::Blue),
                range,
                done: sight.data.is_done(one),
                moves: !sight.fixed && day.kind == PropertyKind::Date,
            })
        });
        let entries: Vec<Entry> = entries.collect();
        month::draw(self.month, &entries, self.day, (self.width, 0.), look, Records::act_on_month)
    }

    fn draw_timeline(&self, sight: &Sight, view: &Shown, look: Look) -> Node {
        let Some(day) = sight.data.date_property(view) else {
            return hint("Add a Date property to see rows on a timeline.", look);
        };
        let today = chrono::Local::now().date_naive();
        // The month with today in it opens at today, not where the month began.
        let same = (today.year(), today.month()) == (self.month.year(), self.month.month());
        let start = (if same { today } else { self.month }) - Days::new(7);
        let days: Vec<NaiveDate> = start.iter_days().take(DAYS).collect();
        let head = row().h(40).children(days.iter().map(|day| {
            let first = day.day() == 1 || *day == start;
            stack()
                .w(DAY)
                .h(40)
                .child(first.then(|| {
                    let name = day.format("%B %Y").to_string();
                    text(name).size(11).weight(600).color(look.label()).lines(1).w(120).absolute().left(6).top(2)
                }))
                .child(
                    text(day.day())
                        .size(11)
                        .color(if *day == today { look.alarm() } else { look.secondary() })
                        .absolute()
                        .left(6)
                        .top(21),
                )
        }));
        let whole = DAYS as f32 * DAY;
        let lines = sight.rows.iter().take(self.limit.max(FIRST)).map(|one| {
            let range = value_of(&sight.library(), sight.data, one, day).date();
            let bar = range.map(|range| {
                let from = (range.start.date - start).num_days() as f32;
                let count = (range.last_day() - range.start.date).num_days() as f32 + 1.;
                let (open, moved) = (one.id.clone(), one.id.clone());
                let (day, moves) = (day.id.clone(), !sight.fixed && day.kind == PropertyKind::Date);
                let shift = match &self.held {
                    Some(Held::Card(id, by)) if *id == one.id => by.x,
                    _ => 0.,
                };
                row()
                    .key(format!("bar-{}", one.id))
                    .absolute()
                    .left(from * DAY + 2. + shift)
                    .top(4)
                    .w((count * DAY - 4.).max(DAY - 4.))
                    .h(ROW - 8.)
                    .px(8)
                    .rounded(7)
                    .items_center()
                    .bg(look.accent.alpha(0.22))
                    .cursor(Cursor::Pointer)
                    .on_click(move |_: &mut Records, _, _| shell::open(open.clone()))
                    .when(moves, |node| {
                        node.on_drag(move |this: &mut Records, e, cx| {
                            let by = (e.delta.x / DAY).round();
                            match e.phase {
                                Phase::Began => {}
                                Phase::Changed => this.held = Some(Held::Card(moved.clone(), pt(by * DAY, 0.))),
                                _ => {
                                    this.held = None;
                                    let to = range.moved_to(range.start.date + chrono::Duration::days(by as i64));
                                    if to != range {
                                        this.at(&moved, &day).set(Value::Date(to), cx);
                                    }
                                }
                            }
                        })
                    })
            });
            // A name can be longer than its bar, and goes on beside it.
            let named = {
                let open = one.id.clone();
                let from = range.map_or(0., |range| (range.start.date - start).num_days() as f32);
                let shift = match &self.held {
                    Some(Held::Card(id, by)) if *id == one.id => by.x,
                    _ => 0.,
                };
                let name = text(title_of(one))
                    .size(12.5)
                    .weight(500)
                    .color(if range.is_some() { look.label() } else { look.secondary() })
                    .lines(1)
                    .w(320)
                    .absolute()
                    .left(from * DAY + 10. + shift)
                    .top(9);
                match range {
                    Some(_) => name.passthrough(),
                    None => name.on_click(move |_: &mut Records, _, _| shell::open(open.clone())),
                }
            };
            stack().w(whole).h(ROW).clip().border_b(1, look.line()).child(bar).child(named)
        });
        let now = (today - start).num_days() as f32;
        let mark = (0. ..DAYS as f32).contains(&now).then(|| {
            col().absolute().left(now * DAY).top(40).bottom(0).w(DAY).bg(look.alarm().alpha(0.1)).passthrough()
        });
        let step = |sign: &str, says: &str, by: i32| {
            look::small_button(sign, says, look).on_click(move |this: &mut Records, _, _| {
                let months = chrono::Months::new(1);
                this.month = match by {
                    -1 => this.month.checked_sub_months(months).unwrap_or(this.month),
                    1 => this.month.checked_add_months(months).unwrap_or(this.month),
                    _ => month::first_of(chrono::Local::now().date_naive()),
                };
            })
        };
        let bar = row()
            .h(32)
            .items_center()
            .child(spacer())
            .child(step("chevron.left", "Previous Month", -1))
            .child(step("circle", "Today", 0))
            .child(step("chevron.right", "Next Month", 1));
        let sheet = stack().w(whole).child(mark).child(col().child(head).children(lines));
        col().w(self.width).child(bar).child(
            col().key(format!("across-{}", self.database)).w(self.width).scroll_x().child(sheet),
        )
    }
}

/// Lets something that is done once stand where many could be.
fn change_once<T>(change: impl FnOnce(&mut T)) -> impl FnMut(&mut T) {
    let mut change = Some(change);
    move |one| {
        if let Some(change) = change.take() {
            change(one);
        }
    }
}

fn hint(says: &str, look: Look) -> Node {
    row().h(80).items_center().child(text(says).size(13).color(look.secondary()))
}

fn calculated(sight: &Sight, property: &Property, calculation: Calculation) -> String {
    let values: Vec<Value> =
        sight.rows.iter().map(|one| value_of(&sight.library(), sight.data, one, property)).collect();
    let result = calculation.over(&values);
    let counts = matches!(
        calculation,
        Calculation::Count | Calculation::Empty | Calculation::Filled | Calculation::Unique
    );
    match (&result, &property.kind) {
        (Value::Number(number), _) if calculation == Calculation::PercentFilled => {
            NumberFormat::Percent.show((number * 1000.).round() / 1000.)
        }
        (Value::Number(number), PropertyKind::Number { format }) if !counts => format.show(*number),
        _ => plain_value(sight.workspace, property, &result),
    }
}

/// All that is there to draw a view from.
struct Sight<'a> {
    workspace: &'a Workspace,
    host: &'a str,
    data: &'a Database,
    rows: Vec<&'a Row>,
    by: Option<&'a Property>,
    groups: Option<Vec<Group>>,
    /// Whether it is a query, and only shows what it finds.
    fixed: bool,
}

impl<'a> Sight<'a> {
    fn library(&self) -> quire_core::store::Here<'a> {
        self.workspace.seen_from(self.host)
    }
}

impl View for Records {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        let workspace = &self.library.read(cx).workspace;
        let Some(node) = workspace.node(&self.database) else {
            return hint("This database is not there any more.", look);
        };
        let Some(data) = node.database.as_ref() else {
            return hint("This is not a database.", look);
        };
        let Some(view) = data.view_or_default(self.view.as_deref()) else {
            return hint("This database has no views.", look);
        };
        let library = workspace.seen_from(&self.host);
        let today = chrono::Local::now().date_naive();
        let mut rows = data.arrange(&library, view, workspace.rows(&self.database), today);
        if let Some(typed) = self.search.as_deref().map(str::trim).filter(|typed| !typed.is_empty()) {
            let typed = typed.to_lowercase();
            rows.retain(|one| {
                data.properties.iter().any(|property| {
                    let value = value_of(&library, data, one, property);
                    plain_value(workspace, property, &value).to_lowercase().contains(&typed)
                })
            });
        }
        let by = data.group_property(view).filter(|_| view.layout.is_grouped());
        let groups = by.map(|property| {
            let mut groups = data.group(&library, view, property, &rows);
            groups.retain(|group| !view.hidden_groups.contains(&group.title));
            groups
        });
        let fixed = workspace.is_fixed(&self.database);
        let sight = Sight { workspace, host: &self.host, data, rows, by, groups, fixed };
        let body = match view.layout {
            Layout::Table => self.draw_table(&sight, view, look),
            Layout::Board => self.draw_board(&sight, view, look),
            Layout::List => self.draw_list(&sight, view, look),
            Layout::Gallery => self.draw_gallery(&sight, view, look),
            Layout::Calendar => self.draw_calendar(&sight, view, look),
            Layout::Timeline => self.draw_timeline(&sight, view, look),
        };
        col().w(self.width).child(self.draw_bar(data, view, fixed, look)).child(body)
    }
}

#[test]
fn choices_outlive_another_kind() {
    let options = vec![Choice::new("A", None)];
    let mut property = Property::new("p", "P", PropertyKind::Select { options: options.clone() });
    turn(&mut property, PropertyKind::MultiSelect { options: Vec::new() });
    assert_eq!(property.kind.options(), Some(&options));
    turn(&mut property, PropertyKind::Text);
    assert_eq!(property.kind.options(), None);
}
