//! Quick Open: finds pages by their titles and by what is in them. The same list asks where a page is to
//! go, and which template a new one is made from.

use std::path::Path;

use coffee::*;
use quire_core::store::{Node as Item, Workspace};
use quire_core::tabs::Place;

use crate::editor::matches;
use crate::library::Library;
use crate::look::{self, Look};
use crate::prefs;
use crate::shell;

const WIDTH: f32 = 620.;
/// The sizes of Spotlight's, as the list beside the caret has those of a menu.
const ROW: f32 = 38.;
/// A row with a second line.
const TALL: f32 = 52.;
const HEAD: f32 = 56.;
const INSET: f32 = 10.;
const MOST: f32 = 470.;
/// From the top of the window, and what stays free below.
pub const TOP: f32 = 96.;
const BOTTOM: f32 = 16.;

/// What a page is looked for.
#[derive(Clone, Debug, PartialEq)]
pub enum Aim {
    Open,
    /// To move this page into it.
    Move(String),
    Template,
}

enum Pick {
    Page(String),
    TopLevel,
    Create(String),
}

struct Found {
    pick: Pick,
    title: String,
    /// The pages it is in.
    path: String,
    excerpt: String,
    /// An icon of its own, or the name of a symbol.
    icon: Result<String, &'static str>,
}

impl Found {
    fn height(&self) -> f32 {
        if self.excerpt.is_empty() { ROW } else { TALL }
    }
}

pub struct Finder {
    library: Entity<Library>,
    pub aim: Aim,
    typed: String,
    at: usize,
    found: Vec<Found>,
    /// Where the pointer was when this came up under it. A row is only chosen by moving to it.
    rested: Option<Point>,
}

fn of_page(workspace: &Workspace, id: &str, excerpt: String) -> Option<Found> {
    let node = workspace.node(id)?;
    let above: Vec<_> = workspace.ancestors(id).into_iter().map(Item::title).collect();
    Some(Found {
        pick: Pick::Page(id.to_owned()),
        title: node.title().to_owned(),
        path: above.join(" › "),
        excerpt,
        icon: node.look.icon.clone().ok_or(if node.is_database() { "tablecells" } else { "doc.text" }),
    })
}

impl Finder {
    pub fn open(library: Entity<Library>, aim: Aim, cx: &mut Cx) -> Entity<Finder> {
        cx.new(Finder { library, aim, typed: String::new(), at: 0, found: Vec::new(), rested: None })
    }

    fn look(&mut self, cx: &mut Cx) {
        let workspace = &self.library.read(cx).workspace;
        let query = self.typed.trim();
        let page = |node: &Item| of_page(workspace, &node.row.id, String::new());
        self.found = match &self.aim {
            Aim::Template => {
                let templates = workspace.templates(None).into_iter();
                templates.filter(|node| matches(node.title(), query).is_some()).filter_map(page).collect()
            }
            Aim::Move(moving) => {
                let database = workspace.node(moving).is_some_and(Item::is_database);
                let fitting = workspace
                    .nodes()
                    .filter(|node| !workspace.is_inside(&node.row.id, moving))
                    .filter(|node| !(database && node.is_database()));
                let mut fitting: Vec<(usize, &Item)> =
                    fitting.filter_map(|node| Some((matches(node.title(), query)?, node))).collect();
                fitting.sort_by_key(|(score, node)| (*score, node.title().to_lowercase()));
                let top = matches("Top Level", query).map(|_| Found {
                    pick: Pick::TopLevel,
                    title: "Top Level".into(),
                    path: String::new(),
                    excerpt: String::new(),
                    icon: Err("tray"),
                });
                let pages = fitting.into_iter().take(50).filter_map(|(_, node)| page(node));
                top.into_iter().chain(pages).collect()
            }
            Aim::Open if query.is_empty() => {
                let mut recent: Vec<&Item> = workspace.nodes().collect();
                recent.sort_by_key(|node| std::cmp::Reverse(node.row.edited));
                recent.into_iter().take(20).filter_map(page).collect()
            }
            Aim::Open => {
                let hits = workspace.search(query).into_iter().take(50);
                let create = Found {
                    pick: Pick::Create(query.to_owned()),
                    title: format!("New page “{query}”"),
                    path: String::new(),
                    excerpt: String::new(),
                    icon: Err("plus"),
                };
                hits.filter_map(|hit| of_page(workspace, &hit.id, hit.excerpt)).chain([create]).collect()
            }
        };
    }

    /// What it says without any rows.
    fn nothing(&self, cx: &mut Cx) -> String {
        let workspace = &self.library.read(cx).workspace;
        if self.aim == Aim::Template && workspace.templates(None).is_empty() {
            return "No templates yet. Open a page and choose Page ▸ Use as Template.".into();
        }
        if workspace.nodes().next().is_some() {
            return "Nothing found".into();
        }
        match prefs::get().keybinds.shown("NewPage") {
            Some(keys) => format!("No pages yet. Press {keys} for a new one."),
            None => "No pages yet.".into(),
        }
    }

    fn step(&mut self, by: isize, cx: &mut Cx) {
        let last = self.found.len().saturating_sub(1);
        self.at = self.at.saturating_add_signed(by).min(last);
        // No further than it takes to see all of the row.
        let above: f32 = self.found.iter().take(self.at).map(Found::height).sum();
        let high = self.found.get(self.at).map_or(0., Found::height);
        let scroll = cx.scroll("found");
        let (from, seen) = (scroll.offset.y, scroll.viewport.h);
        if above < from {
            cx.scroll_to("found", pt(0., above), false);
        } else if seen > 0. && above + high + 2. * INSET > from + seen {
            cx.scroll_to("found", pt(0., above + high + 2. * INSET - seen), false);
        }
    }

    /// Takes back what was typed, as in a field to search in.
    pub fn clear(&mut self) {
        self.typed.clear();
        self.at = 0;
    }

    fn go(&mut self, index: usize) {
        let Some(found) = self.found.get(index) else {
            return;
        };
        let to = match &found.pick {
            Pick::Page(id) => Some(id.clone()),
            Pick::TopLevel => None,
            Pick::Create(title) => {
                let title = title.clone();
                return shell::later(move |shell, cx| {
                    shell.close_finder(cx);
                    shell.make_called(&title, cx);
                });
            }
        };
        let aim = self.aim.clone();
        shell::later(move |shell, cx| {
            shell.close_finder(cx);
            match (aim, to) {
                (Aim::Move(page), to) => shell.move_into(&page, to.as_deref(), cx),
                (Aim::Template, Some(id)) => shell.make_from(&id, cx),
                (Aim::Open, Some(id)) => shell.go(Place::Page(id), cx),
                _ => {}
            }
        });
    }

    fn draw(&self, index: usize, found: &Found, root: &Path, look: Look) -> Node {
        let icon = match &found.icon {
            Ok(icon) => look::icon(icon, root, 20., look),
            Err(sign) => look::sign(sign, 20., look.label()),
        };
        let below = (!found.excerpt.is_empty())
            .then(|| text(&found.excerpt).size(12).color(look.secondary()).truncate());
        row()
            .key(format!("found-{index}"))
            .h(found.height())
            .shrink(0.)
            .px(12)
            .gap(12)
            .rounded(14)
            .items_center()
            .when(index == self.at, |node| node.bg(look.pressed()))
            .child(icon)
            .child(col().grow().gap(1).child(text(&found.title).size(15).color(look.label()).truncate()).child(below))
            .child(text(&found.path).size(12).color(look.secondary()).lines(1).max_w(240).truncate())
            .on_hover(move |this: &mut Finder, e, _| {
                if e.value > 0. && *this.rested.get_or_insert(e.window_pos) != e.window_pos {
                    this.at = index;
                }
            })
            .on_click(move |this: &mut Finder, _, _| this.go(index))
    }
}

impl View for Finder {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        self.look(cx);
        self.at = self.at.min(self.found.len().saturating_sub(1));
        let root = self.library.read(cx).workspace.root().to_owned();
        let window = cx.window_size();
        let rows: f32 = self.found.iter().map(Found::height).sum();
        let rows = if self.found.is_empty() { ROW } else { rows };
        let height = (HEAD + rows + 2. * INSET).min(MOST).min(window.h - TOP - BOTTOM);
        let wide = WIDTH.min(window.w - shell::left() - 32.);
        let (sign, hint) = match self.aim {
            Aim::Open => ("magnifyingglass", "Search or open a page…"),
            Aim::Move(_) => ("arrow.turn.down.right", "Move to…"),
            Aim::Template => ("doc.on.doc", "New page from…"),
        };
        let typed = row()
            .h(HEAD - 1.)
            .shrink(0.)
            .px(INSET + 12.)
            .gap(12)
            .items_center()
            .child(look::sign(sign, 20., look.secondary()))
            .child(
                input(&self.typed)
                    .key("quick")
                    .placeholder(hint)
                    .size(20)
                    .color(look.label())
                    .grow()
                    .h(32)
                    .py(4)
                    .on_change(|this: &mut Finder, e, cx| {
                        this.typed = e.text.to_owned();
                        this.at = 0;
                        cx.scroll_to("found", pt(0., 0.), false);
                    })
                    .on_key("down", |this: &mut Finder, _, cx| this.step(1, cx))
                    .on_key("up", |this: &mut Finder, _, cx| this.step(-1, cx))
                    // Tab has nowhere to go from here, and is taken for it to stay.
                    .on_key("tab", |_: &mut Finder, _, _| {})
                    .on_key("enter", |this: &mut Finder, _, _| this.go(this.at))
                    .on_key("escape", |_: &mut Finder, _, _| shell::later(|shell, cx| shell.leave_finder(true, cx))),
            );
        let list = if self.found.is_empty() {
            let says = self.nothing(cx);
            row().h(ROW + 2. * INSET).px(INSET + 12.).items_center().child(text(&says).size(15).color(look.secondary()))
        } else {
            let rows = self.found.iter().enumerate().map(|(index, found)| self.draw(index, found, &root, look));
            col().key("found").w(wide).h(height - HEAD).scroll_y().p(INSET).children(rows.collect::<Vec<_>>())
        };
        let line = col().h(1).shrink(0.).mx(INSET + 12.).bg(look.line());
        look::floating(26., wide, height, col().child(typed).child(line).child(list)).on_press(|_: &mut Finder, _, _| {})
    }
}
