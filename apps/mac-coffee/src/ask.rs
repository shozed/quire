//! Questions that float over the page: for a line of text, for one of many, or for a yes.

use std::rc::Rc;

use coffee::*;
use quire_core::Color as Ink;
use quire_core::emoji;

use crate::library::Library;
use crate::look::{self, Look};
use crate::{shell, symbols};

type Then<T> = Rc<dyn Fn(T, &mut Cx)>;

// ------------------------------------------------------------ a line of text

struct Line {
    hint: String,
    text: String,
    id: Option<PopoverId>,
    then: Then<String>,
}

/// Asks for a line of text beside something in the window.
pub fn text(anchor: Rect, hint: &str, old: &str, cx: &mut Cx, then: impl Fn(String, &mut Cx) + 'static) {
    let line = cx.new(Line { hint: hint.to_owned(), text: old.to_owned(), id: None, then: Rc::new(then) });
    let id = cx.popover(Popover::new(anchor, Edge::Bottom).size(290., 54.), line);
    line.update(cx, |line, _| line.id = Some(id));
}

impl View for Line {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        cx.default_focus("line");
        col().w(290).h(54).p(12).justify_center().child(
            field(&self.text, &self.hint, "line", look)
                .on_change(|this: &mut Line, e, _| this.text = e.text.to_owned())
                .on_key("enter", |this: &mut Line, _, cx| {
                    if let Some(id) = this.id {
                        cx.close_popover(id);
                    }
                    let (then, text) = (this.then.clone(), this.text.clone());
                    then(text, cx);
                })
                .on_key("escape", |this: &mut Line, _, cx| {
                    if let Some(id) = this.id {
                        cx.close_popover(id);
                    }
                }),
        )
    }
}

/// A field to type into, as those of the system look.
pub fn field(value: &str, hint: &str, key: &str, look: Look) -> Node {
    input(value)
        .key(key)
        .placeholder(hint)
        .size(13)
        .color(look.label())
        .w_full()
        .h(28)
        .px(8)
        .py(6)
        .rounded(7)
        .bg(look.inset())
        .border(1, look.line())
}

// ------------------------------------------------------------ one of many

#[derive(Clone, Default)]
pub struct Choice {
    pub id: String,
    pub title: String,
    /// The name of a symbol.
    pub sign: String,
    pub detail: String,
    /// Shown as a chip then.
    pub color: Option<Option<Ink>>,
    pub on: bool,
}

pub enum Picked {
    One(String),
    /// None of them, but one that is to be made.
    New(String),
}

type Find = Rc<dyn Fn(&str, &mut Cx) -> Vec<Choice>>;

struct List {
    height: f32,
    hint: String,
    typed: String,
    find: Find,
    /// What making another is called, if that can be done.
    makes: Option<String>,
    /// Whether it stays for more than one.
    several: bool,
    at: usize,
    id: Option<PopoverId>,
    then: Then<Picked>,
    /// What there was when this was last drawn.
    shown: Vec<Choice>,
}

const ROW: f32 = 28.;
const LIST: (f32, f32) = (280., 320.);

pub struct Asks {
    pub hint: &'static str,
    pub makes: Option<String>,
    pub several: bool,
}

pub fn list(
    anchor: Rect,
    asks: Asks,
    cx: &mut Cx,
    find: impl Fn(&str, &mut Cx) -> Vec<Choice> + 'static,
    then: impl Fn(Picked, &mut Cx) + 'static,
) {
    // As tall as what there is to choose from, with room for what can be made.
    let count = find("", cx).len() + usize::from(asks.makes.is_some());
    let height = (count.max(1) as f32 * ROW + 50.).min(LIST.1);
    let list = cx.new(List {
        height,
        hint: asks.hint.to_owned(),
        typed: String::new(),
        find: Rc::new(find),
        makes: asks.makes,
        several: asks.several,
        at: 0,
        id: None,
        then: Rc::new(then),
        shown: Vec::new(),
    });
    let id = cx.popover(Popover::new(anchor, Edge::Bottom).size(LIST.0, height), list);
    list.update(cx, |list, _| list.id = Some(id));
}

/// Asks for one of the pages.
pub fn page(anchor: Rect, library: Entity<Library>, cx: &mut Cx, then: impl Fn(String, &mut Cx) + 'static) {
    let find = move |typed: &str, cx: &mut Cx| pages(typed, library, cx);
    list(anchor, Asks { hint: "Find a page", makes: None, several: false }, cx, find, move |picked, cx| {
        if let Picked::One(id) = picked {
            then(id, cx);
        }
    });
}

/// The pages whose titles have what was typed, those that begin with it first.
pub fn pages(typed: &str, library: Entity<Library>, cx: &mut Cx) -> Vec<Choice> {
    let workspace = &library.read(cx).workspace;
    let typed = typed.to_lowercase();
    let mut found: Vec<(bool, String, Choice)> = workspace
        .nodes()
        .filter_map(|node| {
            let title = node.title().to_lowercase();
            let at = title.find(&typed)?;
            let inside = workspace.ancestors(&node.row.id).last().map_or("", |node| node.title());
            let choice = Choice {
                id: node.row.id.clone(),
                title: node.title().to_owned(),
                sign: if node.is_database() { "tablecells" } else { "doc.text" }.into(),
                detail: inside.to_owned(),
                ..Choice::default()
            };
            Some((at > 0, title, choice))
        })
        .collect();
    found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
    found.into_iter().take(200).map(|(.., choice)| choice).collect()
}

impl List {
    fn count(&self) -> usize {
        self.shown.len() + usize::from(self.offers_new())
    }

    fn offers_new(&self) -> bool {
        let typed = self.typed.trim();
        self.makes.is_some() && !typed.is_empty() && !self.shown.iter().any(|one| one.title.eq_ignore_ascii_case(typed))
    }

    fn pick(&mut self, index: usize, cx: &mut Cx) {
        let picked = match self.shown.get(index) {
            Some(choice) => Picked::One(choice.id.clone()),
            None if self.offers_new() => Picked::New(self.typed.trim().to_owned()),
            None => return,
        };
        if self.several {
            self.typed.clear();
        } else {
            self.close(cx);
        }
        let then = self.then.clone();
        then(picked, cx);
    }

    fn close(&self, cx: &mut Cx) {
        if let Some(id) = self.id {
            cx.close_popover(id);
        }
    }

    fn step(&mut self, by: isize, cx: &mut Cx) {
        let count = self.count().max(1) as isize;
        self.at = (self.at as isize + by).rem_euclid(count) as usize;
        let from = (self.at as f32 * ROW - 200.).max(0.);
        cx.scroll_to("choices", pt(0., from), false);
    }
}

impl View for List {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        cx.default_focus("typed");
        let find = self.find.clone();
        self.shown = find(&self.typed, cx);
        self.at = self.at.min(self.count().saturating_sub(1));
        let typed = field(&self.typed, &self.hint, "typed", look)
            .on_change(|this: &mut List, e, _| {
                this.typed = e.text.to_owned();
                this.at = 0;
            })
            .on_key("down", |this: &mut List, _, cx| this.step(1, cx))
            .on_key("up", |this: &mut List, _, cx| this.step(-1, cx))
            .on_key("enter", |this: &mut List, _, cx| this.pick(this.at, cx))
            .on_key("escape", |this: &mut List, _, cx| this.close(cx));
        let makes = self.makes.clone().unwrap_or_default();
        let rows = list_node(self.count(), move |this: &List, index| match this.shown.get(index) {
            Some(choice) => draw_choice(choice, index == this.at, look),
            None => look::menu_row("plus", &format!("{makes} “{}”", this.typed.trim()), index == this.at, look),
        });
        let empty = (self.count() == 0).then(|| coffee::text("Nothing found").size(12.5).color(look.secondary()).p(8));
        col().w(LIST.0).h(self.height).p(8).gap(6).child(typed).child(empty).child(rows)
    }
}

fn list_node(count: usize, draw: impl Fn(&List, usize) -> Node + 'static) -> Node {
    coffee::list(count).key("choices").item_height(ROW).grow().indicators().item(move |this: &List, index| {
        draw(this, index)
            .h(ROW)
            .on_hover(move |this: &mut List, e, _| {
                if e.value > 0. {
                    this.at = index;
                }
            })
            .on_click(move |this: &mut List, _, cx| this.pick(index, cx))
    })
}

fn draw_choice(choice: &Choice, here: bool, look: Look) -> Node {
    let (ink, faint) = if here { (Color::WHITE, Color::WHITE) } else { (look.label(), look.secondary()) };
    let name = match choice.color {
        Some(color) => look::chip(&choice.title, color, if here { Look { dark: true, ..look } } else { look }),
        None => coffee::text(&choice.title).size(13).color(ink).truncate(),
    };
    row()
        .px(8)
        .gap(8)
        .rounded(7)
        .items_center()
        .when(here, |node| node.bg(look.accent))
        .child((!choice.sign.is_empty()).then(|| look::sign(&choice.sign, 16., faint)))
        .child(name)
        .child(spacer())
        .child((!choice.detail.is_empty()).then(|| coffee::text(&choice.detail).size(11.5).color(faint).truncate()))
        .child(choice.on.then(|| look::sign("checkmark", 13., ink)))
}

// ------------------------------------------------------------ an icon

struct Icons {
    typed: String,
    symbols: bool,
    /// Whether nothing but symbols can be chosen.
    only: bool,
    color: Option<Ink>,
    id: Option<PopoverId>,
    then: Then<Option<String>>,
    shown: Vec<String>,
}

/// Asks for an emoji or a symbol. `None` is for no icon at all.
pub fn icon(anchor: Rect, only: bool, cx: &mut Cx, then: impl Fn(Option<String>, &mut Cx) + 'static) {
    let icons = cx.new(Icons {
        typed: String::new(),
        symbols: only,
        only,
        color: None,
        id: None,
        then: Rc::new(then),
        shown: Vec::new(),
    });
    let id = cx.popover(Popover::new(anchor, Edge::Bottom).size(350., 380.), icons);
    icons.update(cx, |icons, _| icons.id = Some(id));
}

impl Icons {
    fn give(&mut self, icon: Option<String>, cx: &mut Cx) {
        if let Some(id) = self.id {
            cx.close_popover(id);
        }
        let then = self.then.clone();
        then(icon, cx);
    }
}

impl View for Icons {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        cx.default_focus("icon");
        self.shown = match self.symbols {
            true => symbols::find(&self.typed).into_iter().map(|name| name.to_string()).collect(),
            false => emoji::find(&self.typed).into_iter().map(str::to_owned).collect(),
        };
        let ink = self.color.map_or(look.label(), |color| look.ink(color));
        let own = self.symbols;
        let grid = masonry(self.shown.len())
            .key(if own { "symbols" } else { "emoji" })
            .column_width(38)
            .item_height(38)
            .pr(14)
            .grow()
            .indicators()
            .item(move |this: &Icons, index| {
                let one = &this.shown[index];
                let shape = if own { symbol(one).size(19).color(ink) } else { coffee::text(one).size(23) };
                button(shape).size_full().rounded(8).items_center().justify_center().tooltip(one).label(one).on_click(
                    move |this: &mut Icons, _, cx| {
                        let one = this.shown[index].clone();
                        let icon = match (this.symbols, this.color) {
                            (true, Some(color)) => format!("symbol:{one}:{}", color.name()),
                            (true, None) => format!("symbol:{one}"),
                            _ => one,
                        };
                        this.give(Some(icon), cx);
                    },
                )
            });
        let kinds = native::segmented(&["Emoji", "Symbols"], usize::from(self.symbols))
            .key("kinds")
            .w(150)
            .h(24)
            .on_change(|this: &mut Icons, e, _| this.symbols = e.value > 0.);
        let dots = Ink::ALL.map(|color| {
            let on = self.color == Some(color);
            col().w(18).h(18).rounded_full().bg(look.ink(color)).when(on, |node| node.border(2, look.label())).on_click(
                move |this: &mut Icons, _, _| this.color = if on { None } else { Some(color) },
            )
        });
        col()
            .w(350)
            .h(380)
            .p(10)
            .gap(8)
            .child(
                row()
                    .h(26)
                    .items_center()
                    .child((!self.only).then_some(kinds))
                    .child(spacer())
                    .child(
                        button(coffee::text("Remove").size(12.5).color(look.secondary()))
                            .px(8)
                            .py(4)
                            .rounded(6)
                            .on_click(|this: &mut Icons, _, cx| this.give(None, cx)),
                    ),
            )
            .child(
                field(&self.typed, "Search", "icon", look)
                    .on_change(|this: &mut Icons, e, _| this.typed = e.text.to_owned())
                    .on_key("escape", |this: &mut Icons, _, cx| {
                        if let Some(id) = this.id {
                            cx.close_popover(id);
                        }
                    }),
            )
            .child((self.symbols && !self.only).then(|| row().h(22).gap(9).items_center().children(dots)))
            .child(grid)
    }
}

// ------------------------------------------------------------ yes or no

/// Asks before something is done.
pub fn whether(title: &str, detail: &str, does: &str, cx: &mut Cx, then: impl Fn(&mut Cx) + 'static) {
    let Some(shell) = shell::here() else {
        return;
    };
    let alert = Alert::new(title).message(detail).button(does).button("Cancel");
    cx.alert(alert, &shell, move |_: &mut shell::Shell, e, cx| {
        if e.button == 0 {
            then(cx);
        }
    });
}

pub fn tell(title: &str, detail: &str, cx: &mut Cx) {
    if let Some(shell) = shell::here() {
        cx.alert(Alert::new(title).message(detail).button("OK"), &shell, |_: &mut shell::Shell, _, _| {});
    }
}
