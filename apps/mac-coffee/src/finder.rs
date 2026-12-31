//! Quick Open: finds pages by their titles and by what is in them, and what the app can do by its name.

use coffee::*;
use quire_core::keybinds;
use quire_core::store::Workspace;
use quire_core::tabs::Place;

use crate::library::Library;
use crate::look::{self, Look};
use crate::shell::{self, SYSTEM};
use crate::prefs;

const WIDTH: f32 = 620.;
const ROW: f32 = 40.;
/// How many rows are seen at once.
const ROWS: usize = 9;

enum Aim {
    Go(Place),
    Do(&'static str),
    New,
}

struct Found {
    aim: Aim,
    title: String,
    detail: String,
    /// An icon of its own, or the name of a symbol.
    icon: Result<String, String>,
}

pub struct Finder {
    library: Entity<Library>,
    visits: Vec<(String, i64)>,
    typed: String,
    at: usize,
    found: Vec<Found>,
}

fn of_page(workspace: &Workspace, id: &str, detail: String) -> Option<Found> {
    let node = workspace.node(id)?;
    let inside = || {
        let above = workspace.ancestors(id).into_iter().map(|node| node.title());
        above.collect::<Vec<_>>().join(" / ")
    };
    let sign = if node.is_database() { "tablecells" } else { "doc.text" };
    Some(Found {
        aim: Aim::Go(Place::Page(id.to_owned())),
        title: node.title().to_owned(),
        detail: if detail.is_empty() { inside() } else { detail },
        icon: node.look.icon.clone().ok_or(sign.to_owned()),
    })
}

/// What cannot be done from here, or is done by what is typed.
const HIDDEN: [&str; 14] = [
    "QuickOpen", "Undo", "Redo", "Cut", "Copy", "Paste", "SelectAll", "ToggleSplit", "CheckForUpdates", "CloseTab",
    "FindNext", "FindPrevious", "PastePlain", "ToggleDone",
];

impl Finder {
    pub fn open(library: Entity<Library>, visits: Vec<(String, i64)>, cx: &mut Cx) -> Entity<Finder> {
        cx.new(Finder { library, visits, typed: String::new(), at: 0, found: Vec::new() })
    }

    fn look(&mut self, cx: &mut Cx) {
        let workspace = &self.library.read(cx).workspace;
        let typed = self.typed.trim();
        if typed.is_empty() {
            let last = self.visits.iter().filter_map(|(id, _)| of_page(workspace, id, String::new()));
            self.found = last.take(ROWS).collect();
            return;
        }
        let hits = workspace.search(typed).into_iter();
        self.found = hits.filter_map(|hit| of_page(workspace, &hit.id, hit.excerpt)).take(60).collect();
        let lower = typed.to_lowercase();
        let commands = keybinds::commands(SYSTEM).filter(|command| {
            let known = !HIDDEN.contains(&command.id) && !command.id.starts_with("ShowTab");
            known && command.title(SYSTEM).to_lowercase().contains(&lower)
        });
        let keys = &prefs::get().keybinds;
        self.found.extend(commands.take(8).map(|command| Found {
            aim: Aim::Do(command.id),
            title: command.title(SYSTEM).to_owned(),
            detail: keys.shown(command.id).unwrap_or_default(),
            icon: Err("command".into()),
        }));
        self.found.push(Found {
            aim: Aim::New,
            title: format!("New Page “{typed}”"),
            detail: String::new(),
            icon: Err("plus".into()),
        });
    }

    fn step(&mut self, by: isize, cx: &mut Cx) {
        let count = self.found.len().max(1) as isize;
        self.at = (self.at as isize + by).rem_euclid(count) as usize;
        let from = (self.at as f32 * ROW - ROW * (ROWS as f32 - 2.)).max(0.);
        cx.scroll_to("found", pt(0., from), false);
    }

    fn go(&mut self, index: usize, _: &mut Cx) {
        let Some(found) = self.found.get(index) else {
            return;
        };
        let typed = self.typed.trim().to_owned();
        match &found.aim {
            Aim::Go(place) => {
                let place = place.clone();
                shell::later(move |shell, cx| {
                    shell.close_finder(cx);
                    shell.go(place, cx);
                });
            }
            Aim::Do(id) => {
                let id = *id;
                shell::later(move |shell, cx| {
                    shell.close_finder(cx);
                    shell.act(id, cx);
                });
            }
            Aim::New => shell::later(move |shell, cx| {
                shell.close_finder(cx);
                shell.make_called(&typed, cx);
            }),
        }
    }

    fn draw(&self, index: usize, look: Look, root: &std::path::Path) -> Node {
        let Some(found) = self.found.get(index) else {
            return col();
        };
        let here = index == self.at;
        let (ink, faint) = if here { (Color::WHITE, rgba(0xffffffcc)) } else { (look.label(), look.secondary()) };
        let icon = match &found.icon {
            Ok(icon) => look::icon(icon, root, 20., look),
            Err(sign) => look::sign(sign, 19., faint),
        };
        row()
            .h(ROW)
            .px(10)
            .gap(10)
            .rounded(10)
            .items_center()
            .when(here, |node| node.bg(look.accent))
            .child(icon)
            .child(text(&found.title).size(14).color(ink).lines(1).shrink(0.))
            .child(text(&found.detail).size(12.5).color(faint).truncate())
            .on_hover(move |this: &mut Finder, e, _| {
                if e.value > 0. {
                    this.at = index;
                }
            })
            .on_click(move |this: &mut Finder, _, cx| this.go(index, cx))
    }
}

impl View for Finder {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        self.look(cx);
        self.at = self.at.min(self.found.len().saturating_sub(1));
        let root = self.library.read(cx).workspace.root().to_owned();
        let shown = self.found.len().min(ROWS) as f32 * ROW;
        let height = 54. + if shown > 0. { shown + 12. } else { 0. };
        let typed = row()
            .h(54)
            .px(16)
            .gap(10)
            .items_center()
            .child(look::sign("magnifyingglass", 21., look.secondary()))
            .child(
                input(&self.typed)
                    .key("quick")
                    .placeholder("Find pages, words in them, or something to do")
                    .size(18)
                    .color(look.label())
                    .grow()
                    .h(30)
                    .py(4)
                    .on_change(|this: &mut Finder, e, cx| {
                        this.typed = e.text.to_owned();
                        this.at = 0;
                        cx.scroll_to("found", pt(0., 0.), false);
                    })
                    .on_key("down", |this: &mut Finder, _, cx| this.step(1, cx))
                    .on_key("up", |this: &mut Finder, _, cx| this.step(-1, cx))
                    .on_key("enter", |this: &mut Finder, _, cx| this.go(this.at, cx))
                    .on_key("escape", |_: &mut Finder, _, _| shell::later(|shell, cx| shell.close_finder(cx))),
            );
        let rows = (shown > 0.).then(|| {
            list(self.found.len())
                .key("found")
                .item_height(ROW)
                .w(WIDTH - 12.)
                .h(shown)
                .ml(6)
                .indicators()
                .item(move |this: &Finder, index| this.draw(index, look, &root))
        });
        look::floating(WIDTH, height, col().child(typed).child(rows)).on_press(|_: &mut Finder, _, _| {})
    }
}
