//! The pane beside the page, with all pages in it. Its rows can be dragged and have menus of their own.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    div, ease_in_out, prelude::*, px, AnyElement, Bounds, Context, DragMoveEvent, ElementId, Empty,
    Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Pixels,
    Point, Render, Role, ScrollHandle, SharedString, Window,
};
use quire_core::store::{Node, Workspace};

use crate::agenda::{self, Counting, Note};
use crate::controls::{hinted, scroll_bar};
use crate::ink::{icon_of, Icon};
use crate::library::Library;
use crate::menu::{self, menu_on, Menu};
use crate::nesting::{Answer, Row, Sidebar};
use crate::shell::{count_menu, page_menu, Act};
use crate::tiles::{self, Tile};
use crate::{prefs, theme};
use quire_core::tabs::Place;

pub const WIDTH: f32 = 260.;
const NARROWEST: f32 = 180.;
const WIDEST: f32 = 480.;
/// What the page keeps, however wide the pane is made.
const PAGE: f32 = 400.;

const PAGES: &str = "group:pages";
const FAVORITE: &str = "favorite:";

/// The arrow has as much as the icon, but for GNOME.
const SLOT: f32 = 34.;
const STEP: f32 = 20.;
/// What the titles of the innermost pages keep, rather than being moved in further.
const TITLE: f32 = 80.;
const TOP: f32 = 6.;

/// How rows are measured.
#[derive(Clone, Copy)]
struct Sizes {
    /// A row with what is around it, and a header.
    row: f32,
    shape: f32,
    /// Before the icon, and from the edge of a row to its title.
    before: f32,
    slot: f32,
}

fn sizes() -> Sizes {
    match theme::adwaita() {
        true => Sizes {
            row: 38.,
            shape: 36.,
            before: 14.,
            slot: 42.,
        },
        false => Sizes {
            row: 36.,
            shape: 34.,
            before: 9.,
            slot: SLOT,
        },
    }
}

pub enum PaneEvent {
    /// Something was clicked, by the id of its place.
    Open(String),
    Act(String, Act),
    /// Puts a page into another, or at the top level, before the one now at the index there or after all.
    Move {
        id: String,
        parent: Option<String>,
        index: Option<usize>,
    },
    /// Other pages are unfolded now.
    Unfolded,
    Width(f32),
}

/// What a row of the pane shows.
struct Line {
    id: String,
    path: Vec<usize>,
    title: SharedString,
    icon: Option<Icon>,
    /// Whether it is unfolded, if there is anything in it.
    open: Option<bool>,
    database: bool,
    favorite: bool,
    /// What is at the end of it.
    note: Option<Note>,
    /// What that can be the number of.
    counting: Option<Counting>,
    /// Large buttons, which are there in place of rows.
    tiles: Vec<Tile>,
}

impl Line {
    fn is_header(&self) -> bool {
        self.icon.is_none() && self.tiles.is_empty()
    }

    fn of_tiles(id: &str, tiles: Vec<Tile>) -> Self {
        Self {
            id: id.into(),
            path: Vec::new(),
            title: SharedString::default(),
            icon: None,
            open: None,
            database: false,
            favorite: false,
            note: None,
            counting: None,
            tiles,
        }
    }

    /// That of the page, if it is one.
    fn page(&self) -> Option<&str> {
        let id = self.id.strip_prefix(FAVORITE).unwrap_or(&self.id);
        (!id.contains(':')).then_some(id)
    }

    /// How far it is moved in.
    fn depth(&self) -> usize {
        self.path.len().saturating_sub(2)
    }
}

/// Something on its way from one value to another.
#[derive(Clone, Copy)]
struct Motion {
    from: f32,
    to: f32,
    start: Instant,
    lasts: Duration,
    curve: fn(f32) -> f32,
}

impl Motion {
    fn new(from: f32, to: f32, lasts: u64, curve: fn(f32) -> f32) -> Self {
        Self {
            from,
            to,
            start: Instant::now(),
            lasts: Duration::from_millis(lasts),
            curve,
        }
    }

    fn at(&self, now: Instant) -> f32 {
        let gone = now.saturating_duration_since(self.start);
        let on = (gone.as_secs_f32() / self.lasts.as_secs_f32()).min(1.);
        self.from + (self.to - self.from) * (self.curve)(on)
    }

    fn is_over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.lasts
    }
}

/// How much is seen of each row in a page that is so far unfolded. They come from under it, the last first.
fn unrolled(count: usize, open: f32, high: f32) -> impl Iterator<Item = f32> {
    let hidden = (1. - open) * high * count as f32;
    (0..count).map(move |row| (high * (row + 1) as f32 - hidden).clamp(0., high))
}

/// Where on a row something is held, for where it is to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Before,
    On,
    After,
}

fn part(bounds: Bounds<Pixels>, at: Point<Pixels>, header: bool) -> Part {
    let down = (at.y - bounds.top()) / bounds.size.height;
    match down {
        _ if header => Part::On,
        down if down < 0.28 => Part::Before,
        down if down > 0.72 => Part::After,
        _ => Part::On,
    }
}

/// What a row of the pane is dragged as.
#[derive(Clone)]
struct Dragged {
    path: Vec<usize>,
    title: SharedString,
    icon: Icon,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::float::plate()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .max_w(px(240.))
            .px(px(10.))
            .text_size(px(14.))
            .text_color(theme::label())
            .child(self.icon.draw(px(16.), theme::label()))
            .child(div().truncate().child(self.title.clone()))
    }
}

/// The edge of the pane while it is moved.
struct Edge;

pub struct Pane {
    sidebar: Sidebar,
    lines: Vec<Line>,
    unfolded: Vec<String>,
    selected: Option<String>,
    /// The row that something is held over, on what part of it, and where it would go.
    over: Option<(usize, Part, Answer)>,
    width: f32,
    /// Whether it is there.
    open: bool,
    turning: Option<Motion>,
    /// The page that is being unfolded or folded.
    folding: Option<(String, Motion)>,
    /// The favourite that was clicked last, as a row or a large button, if it is what is shown. Its page has
    /// a row of its own, which is not the one that is selected then.
    picked: Option<String>,
    /// What was brought into view last.
    marked: Option<String>,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<PaneEvent> for Pane {}

impl Focusable for Pane {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Those in a page that are shown there. A database can have thousands of rows, which are better seen in
/// it. Another database is not seen there. It should not be in one, but its file can have been put there.
fn inner<'a>(workspace: &'a Workspace, node: &'a Node) -> impl Iterator<Item = &'a Node> {
    let all = !node.is_database();
    workspace
        .children(Some(&node.row.id))
        .filter(move |child| all || child.is_database())
}

fn row(workspace: &Workspace, node: &Node) -> Row {
    let inner = inner(workspace, node).map(|child| row(workspace, child));
    Row {
        database: node.is_database(),
        ..Row::new(&node.row.id, inner)
    }
}

impl Pane {
    pub fn new(
        unfolded: Vec<String>,
        width: Option<f32>,
        open: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            sidebar: Sidebar {
                rows: Vec::new(),
                pages: PAGES.into(),
            },
            lines: Vec::new(),
            unfolded,
            selected: None,
            over: None,
            width: width.unwrap_or(WIDTH),
            open,
            turning: None,
            folding: None,
            picked: None,
            marked: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        }
    }

    pub fn unfolded(&self) -> &[String] {
        &self.unfolded
    }

    /// How wide it is when it is there.
    pub fn full(&self, window: &Window) -> f32 {
        let most = (f32::from(window.viewport_size().width) - PAGE).clamp(NARROWEST, WIDEST);
        self.width.clamp(NARROWEST, most)
    }

    /// Whether it is there, if only for as long as it is on its way out.
    pub fn is_seen(&self) -> bool {
        self.open || self.turning.is_some()
    }

    /// Has it there, or out of the way.
    pub fn turn(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.open != open {
            let from = self
                .turning
                .map_or(f32::from(self.open), |motion| motion.at(Instant::now()));
            self.open = open;
            self.turning = Some(Motion::new(from, f32::from(open), 200, ease_in_out));
            cx.notify();
        }
    }

    /// Shows what there is now.
    pub fn fill(
        &mut self,
        library: &Entity<Library>,
        selected: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        (self.sidebar.rows, self.lines) = self.lay_out(&library.read(cx).workspace);
        self.selected = selected.map(str::to_owned);
        let workspace = &library.read(cx).workspace;
        self.picked
            .take_if(|picked| Some(picked.as_str()) != selected || !workspace.is_favorite(picked));
        cx.notify();
    }

    /// The rows as they are in one another, and those of them that are seen.
    fn lay_out(&self, workspace: &Workspace) -> (Vec<Row>, Vec<Line>) {
        let mut lines = Vec::new();
        let mut rows = Vec::new();
        let place = |place: Place, path: Vec<usize>| {
            let (name, symbol) = place.label()?;
            Some(Line {
                id: place.id()?.to_owned(),
                path,
                title: name.into(),
                icon: Some(Icon::Symbol(symbol)),
                open: None,
                database: false,
                favorite: false,
                note: agenda::note(workspace, &place),
                counting: None,
                tiles: Vec::new(),
            })
        };
        let header = |id: &str, title: &'static str, path| Line {
            id: id.into(),
            path,
            title: title.into(),
            icon: None,
            open: None,
            database: false,
            favorite: false,
            note: None,
            counting: None,
            tiles: Vec::new(),
        };
        let page = |node: &Node, prefix: &str, path, open| Line {
            id: format!("{prefix}{}", node.row.id),
            path,
            title: node.title().to_owned().into(),
            icon: Some(icon_of(node, workspace)),
            open,
            database: node.is_database(),
            favorite: workspace.is_favorite(&node.row.id),
            note: None,
            counting: None,
            tiles: Vec::new(),
        };
        let large = prefs::get().tiles;
        if large.has_large() {
            lines.push(Line::of_tiles(
                "tiles:overviews",
                tiles::overviews(workspace),
            ));
        }
        let overviews = [Place::Home, Place::Calendar, Place::Tasks];
        for overview in overviews.into_iter().filter(|place| large.has(place)) {
            lines.extend(place(overview.clone(), vec![rows.len()]).filter(|_| !large.overviews));
            rows.push(Row::new(overview.id().unwrap_or_default(), []));
        }
        let favorites: Vec<&Node> = workspace.favorites().collect();
        if !favorites.is_empty() {
            let group = rows.len();
            lines.push(header("group:favorites", "Favourites", vec![group]));
            if large.favorites {
                lines.push(Line::of_tiles(
                    "tiles:favorites",
                    tiles::favorites(workspace),
                ));
            }
            for (index, node) in favorites.iter().enumerate() {
                lines.extend((!large.favorites).then(|| Line {
                    note: agenda::favorite_note(workspace, node),
                    counting: Counting::of(workspace, node),
                    ..page(node, FAVORITE, vec![group, index], None)
                }));
            }
            rows.push(Row::new(
                "group:favorites",
                favorites.iter().map(|node| Row::new(&node.row.id, [])),
            ));
        }
        let group = rows.len();
        lines.push(header(PAGES, "Pages", vec![group]));
        // Those still to be shown, with the next one last.
        let mut left: Vec<(&Node, Vec<usize>)> = workspace
            .children(None)
            .enumerate()
            .map(|(index, node)| (node, vec![group, index]))
            .collect();
        left.reverse();
        while let Some((node, path)) = left.pop() {
            let within: Vec<&Node> = inner(workspace, node).collect();
            let open = self.unfolded.contains(&node.row.id);
            lines.push(page(
                node,
                "",
                path.clone(),
                (!within.is_empty()).then_some(open),
            ));
            // What is folded is there until it is out of sight.
            if open || self.closing() == Some(&node.row.id) {
                let within = within.into_iter().enumerate().rev();
                left.extend(
                    within.map(|(index, child)| {
                        (child, path.iter().copied().chain([index]).collect())
                    }),
                );
            }
        }
        rows.push(Row::new(
            PAGES,
            workspace.children(None).map(|node| row(workspace, node)),
        ));
        (rows, lines)
    }

    /// Shows what is in a page.
    pub fn unfold(&mut self, id: &str, cx: &mut Context<Self>) {
        self.fold(id, true, cx);
    }

    fn fold(&mut self, id: &str, open: bool, cx: &mut Context<Self>) {
        if self.unfolded.iter().any(|other| other == id) == open {
            return;
        }
        let now = Instant::now();
        let from = match self.folding.take() {
            Some((other, motion)) if other == id => motion.at(now),
            other => {
                self.folding = other;
                self.settle();
                f32::from(!open)
            }
        };
        self.folding = Some((
            id.to_owned(),
            Motion::new(from, f32::from(open), 160, ease_in_out),
        ));
        if open {
            self.unfolded.push(id.to_owned());
        } else {
            self.unfolded.retain(|other| other != id);
        }
        cx.emit(PaneEvent::Unfolded);
    }

    /// The page that is being folded.
    fn closing(&self) -> Option<&String> {
        self.folding
            .as_ref()
            .filter(|(_, motion)| motion.to == 0.)
            .map(|(id, _)| id)
    }

    /// The rows in the page that is being unfolded or folded.
    fn rolling(&self) -> Range<usize> {
        let page = self
            .folding
            .as_ref()
            .and_then(|(id, _)| self.lines.iter().position(|line| line.id == *id));
        page.map_or(0..0, |page| {
            let path = &self.lines[page].path;
            let inner = self.lines[page + 1..]
                .iter()
                .take_while(|line| line.path.starts_with(path));
            page + 1..page + 1 + inner.count()
        })
    }

    /// Ends the unfolding or folding.
    fn settle(&mut self) {
        if self.closing().is_some() {
            self.lines.drain(self.rolling());
        }
        self.folding = None;
    }

    /// The rows that can be opened, without those that are on their way out.
    fn rows(&self) -> Vec<usize> {
        let leaving = if self.closing().is_some() {
            self.rolling()
        } else {
            0..0
        };
        let is_row = |row: &usize| self.lines[*row].icon.is_some();
        (0..self.lines.len())
            .filter(|row| !leaving.contains(row) && is_row(row))
            .collect()
    }

    /// The row of what is open. A favourite stands in for a page that is folded away, or else what it is in.
    /// There is none if a large button stands in for it.
    fn chosen(&self) -> Option<usize> {
        let selected = self.selected.as_deref()?;
        let rows = self.rows();
        let find =
            |is: &dyn Fn(&Line) -> bool| rows.iter().copied().find(|row| is(&self.lines[*row]));
        let favorite = || find(&|line| line.id.strip_prefix(FAVORITE) == Some(selected));
        let own = || find(&|line| line.id == selected);
        let mut tiles = self.lines.iter().flat_map(|line| &line.tiles);
        let tile = self.open && tiles.any(|tile| tile.id == selected);
        let row = match self.picked {
            Some(_) if tile => return None,
            Some(_) => favorite().or_else(own),
            None => own().or_else(favorite),
        };
        if tile {
            return row;
        }
        row.or_else(|| {
            let path = self.sidebar.path(selected)?;
            rows.iter()
                .copied()
                .rev()
                .find(|row| path.starts_with(&self.lines[*row].path))
        })
    }

    /// Opens what was clicked, in the pane by its id there.
    fn pick(&mut self, id: &str, window: &Window, cx: &mut Context<Self>) {
        let own = id.strip_prefix(FAVORITE);
        // With the Control key it opens behind what is shown, which stays the one that is selected.
        if !window.modifiers().secondary(cx) {
            self.picked = own.map(str::to_owned);
        }
        cx.emit(PaneEvent::Open(own.unwrap_or(id).to_owned()));
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.modifiers.modified() {
            return;
        }
        let here = self.chosen();
        let beside = |down: bool| {
            let rows = self.rows();
            match here {
                None => rows.first().copied(),
                Some(here) if down => rows.into_iter().find(|index| *index > here),
                Some(here) => rows.into_iter().rev().find(|index| *index < here),
            }
        };
        match (key.key.as_str(), here) {
            ("up" | "down", _) => {
                if let Some(index) = beside(key.key == "down") {
                    self.scroll.scroll_to_item(index);
                    self.pick(&self.lines[index].id.clone(), window, cx);
                    // The page takes the keys as it opens.
                    let focus = self.focus.clone();
                    window.on_next_frame(move |window, cx| window.focus(&focus, cx));
                }
            }
            ("left" | "right", Some(here)) => {
                let line = &self.lines[here];
                if line.open.is_some() {
                    self.fold(&line.id.clone(), key.key == "right", cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // ------------------------------------------------------------ dragging

    /// Where something goes that is dropped on this part of a row.
    fn answer(&self, from: &[usize], index: usize, part: Part) -> Answer {
        let Some(line) = self.lines.get(index) else {
            return self.sidebar.answer(from, &[], None);
        };
        match (part, line.path.split_last()) {
            (Part::On, _) | (_, None) => self.sidebar.answer(from, &line.path, None),
            // Right below one that is unfolded is before the first in it.
            (Part::After, _) if line.open == Some(true) => {
                self.sidebar.answer(from, &line.path, Some(0))
            }
            (Part::Before, Some((at, onto))) => self.sidebar.answer(from, onto, Some(*at)),
            (Part::After, Some((at, onto))) => self.sidebar.answer(from, onto, Some(at + 1)),
        }
    }

    fn hold(&mut self, index: usize, event: &DragMoveEvent<Dragged>, cx: &mut Context<Self>) {
        let at = event.event.position;
        let over = event.bounds.contains(&at).then(|| {
            let header = self.lines.get(index).is_none_or(Line::is_header);
            let part = part(event.bounds, at, header);
            (index, part, self.answer(&event.drag(cx).path, index, part))
        });
        let own = self.over.as_ref().is_some_and(|(row, ..)| *row == index);
        if (over.is_some() || own) && self.over != over {
            self.over = over;
            cx.notify();
        }
    }

    fn drop(&mut self, dragged: &Dragged, cx: &mut Context<Self>) {
        cx.notify();
        let Some((.., Answer::Into(onto, index))) = self.over.take() else {
            return;
        };
        let (Some(row), Some(parent)) = (self.sidebar.row(&dragged.path), self.sidebar.row(&onto))
        else {
            return;
        };
        let (id, parent) = (
            row.id.clone(),
            Some(parent.id.clone()).filter(|parent| parent != PAGES),
        );
        if let Some(parent) = &parent {
            self.unfold(parent, cx);
        }
        cx.emit(PaneEvent::Move { id, parent, index });
    }

    // ------------------------------------------------------------ drawing

    /// How high each row is just now.
    fn heights(&self, now: Instant) -> Vec<f32> {
        let high = sizes().row;
        let whole = |line: &Line| match line.tiles.len() {
            0 => high,
            _ => tiles::height_of(&line.tiles),
        };
        let mut heights: Vec<f32> = self.lines.iter().map(whole).collect();
        if let Some((_, motion)) = &self.folding {
            let rolling = self.rolling();
            for (row, seen) in rolling
                .clone()
                .zip(unrolled(rolling.len(), motion.at(now), high))
            {
                heights[row] = seen;
            }
        }
        heights
    }

    fn draw_header(&self, index: usize, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(("pane-header", index))
            .flex()
            .flex_none()
            .items_end()
            .whitespace_nowrap()
            .map(|header| match theme::adwaita() {
                true => header
                    .h(px(42.))
                    .pb(px(9.))
                    .px(px(12.))
                    .font_weight(gpui::FontWeight::BOLD),
                false => header
                    .h(px(sizes().row))
                    .pb(px(5.))
                    .px(px(16.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(theme::secondary()),
            })
            .child(line.title.clone())
            .on_drag_move::<Dragged>(
                cx.listener(move |pane, event, _, cx| pane.hold(index, event, cx)),
            )
            .on_drop(cx.listener(|pane, dragged: &Dragged, _, cx| pane.drop(dragged, cx)))
            .into_any_element()
    }

    fn draw_tiles(
        &self,
        line: &Line,
        full: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chosen = self.chosen().is_some();
        let places = tiles::places(&line.tiles, full);
        let draw = |(tile, place): (&Tile, &Bounds<Pixels>)| {
            let overview = Place::of(&tile.id).label().is_some();
            let (pane, id) = (cx.entity(), tile.id.clone());
            // A page is also further down, and is selected there unless this was clicked.
            let open = self.selected.as_ref() == Some(&id) && !chosen;
            let picked = if overview {
                id
            } else {
                format!("{FAVORITE}{id}")
            };
            let face = tile.draw(open, place.size, window, move |window, cx| {
                pane.update(cx, |pane, cx| pane.pick(&picked, window, cx));
            });
            let (own, database) = (tile.own, tile.database);
            let counting = tile.counting.clone();
            let build = move |_: &gpui::App| {
                let colors = menu::colors(own, Act::Color);
                let own = Menu::new().submenu("Colour", "paintpalette", colors);
                if overview {
                    return Menu::new()
                        .item("Open in New Tab", "macwindow.badge.plus", Act::NewTab)
                        .separator()
                        .then(own);
                }
                let own = own.then(count_menu(counting.as_ref()));
                page_menu(None, database, true, false, false, false, own)
            };
            let (pane, id) = (cx.entity(), tile.id.clone());
            menu_on(
                ElementId::Name(format!("tile-menu-{id}").into()),
                face,
                build,
                move |act, _, cx| {
                    pane.update(cx, |_, cx| cx.emit(PaneEvent::Act(id.clone(), act.clone())));
                },
            )
            .into_any_element()
        };
        let faces = line.tiles.iter().zip(&places).map(draw).collect();
        div()
            .flex_none()
            .h(px(tiles::height_of(&line.tiles)))
            .child(tiles::grid(faces, places))
            .into_any_element()
    }

    fn draw_line(
        &self,
        index: usize,
        height: f32,
        full: f32,
        step: f32,
        chosen: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = &self.lines[index];
        let sizes = sizes();
        if height <= 0. {
            // It keeps its place among the others, for scrolling to one of them.
            return div().flex_none().into_any_element();
        }
        if !line.tiles.is_empty() {
            return self.draw_tiles(line, full, window, cx);
        }
        let Some(icon) = &line.icon else {
            return self.draw_header(index, line, cx);
        };
        let named = |name: &str| ElementId::Name(format!("{name}-{}", line.id).into());
        // One that a page is in shows the marker for it, but is not what is open.
        let own = self
            .selected
            .as_deref()
            .is_some_and(|id| line.id == id || line.page() == Some(id));
        let chosen = chosen && own;
        let held = self
            .over
            .as_ref()
            .filter(|(row, _, answer)| *row == index && *answer != Answer::Never);
        let held = held.map(|(_, part, _)| *part);
        let left = step * line.depth() as f32;
        let look = theme::look();
        let (fill, over, pressed) = look.side_row(chosen);
        let ink = if chosen {
            look.side_chosen_ink
        } else {
            theme::label()
        };
        let mark = |top: bool| {
            let line = div()
                .absolute()
                .left(px(12. + left))
                .right(px(8.))
                .h(px(2.))
                .rounded_full();
            let line = line.bg(theme::accent());
            if top {
                line.top(px(-1.))
            } else {
                line.bottom(px(-1.))
            }
        };
        let chevron = line.open.map(|open| {
            let id = line.id.clone();
            let symbol = match (theme::adwaita(), open) {
                (true, true) => "disclosure.open",
                (true, false) => "disclosure.closed",
                (false, true) => "chevron.down",
                (false, false) => "chevron.right",
            };
            div()
                .id(named("unfold"))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(SLOT))
                .h_full()
                .role(Role::Button)
                .aria_label(if open { "Collapse" } else { "Expand" })
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |pane, _, _, cx| {
                    cx.stop_propagation();
                    pane.fold(&id, !open, cx);
                }))
                .child(theme::symbol_in(
                    symbol,
                    px(if theme::adwaita() { 16. } else { 14. }),
                    if chosen { ink } else { theme::secondary() },
                ))
        });
        let id = line.id.clone();
        let dragged = Dragged {
            path: line.path.clone(),
            title: line.title.clone(),
            icon: icon.clone(),
        };
        let movable = line.page().is_some() && !line.id.starts_with(FAVORITE);
        let next = match &line.note {
            Some(Note::Next(next)) => Some(next),
            _ => None,
        };
        let title = div()
            // What comes up next has the room beside it.
            .map(|title| if next.is_some() { title.flex_none() } else { title.flex_1() })
            .min_w_0()
            .mr(px(6.))
            .truncate()
            .child(line.title.clone());
        let spoken: SharedString = match &line.note {
            Some(Note::Count(count)) => format!("{}, {count}", line.title).into(),
            Some(Note::Next(next)) => format!("{}, {}", line.title, next.full()).into(),
            None => line.title.clone(),
        };
        let shape = div()
            .id(named("pane-row"))
            .relative()
            .flex()
            .items_center()
            .h(px(sizes.shape))
            .rounded(theme::corner())
            .pl(px(left))
            .text_color(ink)
            .role(Role::TreeItem)
            .aria_label(spoken)
            .aria_selected(chosen)
            .bg(fill)
            .hover(move |shape| shape.bg(over))
            .active(move |shape| shape.bg(pressed))
            .when(held == Some(Part::On), |shape| {
                shape.bg(theme::accent().opacity(0.2))
            })
            .child(
                div()
                    .flex_none()
                    .w(px(sizes.slot))
                    .pl(px(sizes.before))
                    .child(icon.draw(px(16.), ink)),
            )
            .child(title)
            .children(line.note.as_ref().map(tiles::end_of))
            .children(chevron)
            .on_click(cx.listener(move |pane, _, window, cx| pane.pick(&id, window, cx)))
            .when(movable, |shape| {
                shape.on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
            })
            .on_drag_move::<Dragged>(
                cx.listener(move |pane, event, _, cx| pane.hold(index, event, cx)),
            )
            .on_drop(cx.listener(|pane, dragged: &Dragged, _, cx| pane.drop(dragged, cx)));
        let shape = match line.page().map(str::to_owned) {
            Some(page) => {
                let (database, favorite) = (line.database, line.favorite);
                let counting = line.counting.clone();
                let pane = cx.entity();
                let build = move |_: &gpui::App| {
                    let own = count_menu(counting.as_ref());
                    page_menu(None, database, favorite, false, false, false, own)
                };
                menu_on(named("pane-menu"), shape, build, move |act, _, cx| {
                    pane.update(cx, |_, cx| {
                        cx.emit(PaneEvent::Act(page.clone(), act.clone()))
                    });
                })
                .into_any_element()
            }
            None => match next {
                Some(next) => hinted(named("next"), next.full(), shape),
                None => shape.into_any_element(),
            },
        };
        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .justify_end()
            .h(px(height))
            // What is on its way is cut off by the row above.
            .when(height < sizes.row, |row| row.overflow_hidden())
            .child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .py(px((sizes.row - sizes.shape) / 2.))
                    .child(shape),
            )
            .when(held == Some(Part::Before), |row| row.child(mark(true)))
            .when(held == Some(Part::After), |row| row.child(mark(false)))
            .into_any_element()
    }

    /// Whether the Bin is what is open. It is not among the rows.
    fn is_bin(&self) -> bool {
        self.selected.as_deref() == Place::Trash.id()
    }

    /// Below all others, where it stays however long the list of pages is.
    fn draw_bin(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = Place::Trash.id()?;
        let (name, symbol) = Place::Trash.label()?;
        let (sizes, look, chosen) = (sizes(), theme::look(), self.is_bin());
        let (fill, over, pressed) = look.side_row(chosen);
        let ink = if chosen {
            look.side_chosen_ink
        } else {
            theme::label()
        };
        let icon = Icon::Symbol(symbol).draw(px(16.), ink);
        let row = div()
            .id("pane-bin")
            .flex()
            .items_center()
            .h(px(sizes.shape))
            .rounded(theme::corner())
            .text_color(ink)
            .role(Role::Button)
            .aria_label(name)
            .aria_selected(chosen)
            .bg(fill)
            .hover(move |row| row.bg(over))
            .active(move |row| row.bg(pressed))
            .on_click(cx.listener(move |pane, _, window, cx| pane.pick(id, window, cx)))
            .child(
                div()
                    .flex_none()
                    .w(px(sizes.slot))
                    .pl(px(sizes.before))
                    .child(icon),
            )
            .child(name);
        Some(row.into_any_element())
    }
}

impl Render for Pane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !cx.has_active_drag() {
            self.over = None;
        }
        let (now, still) = (Instant::now(), cx.reduce_motion());
        let over = |motion: &Motion| still || motion.is_over(now);
        self.turning = self.turning.filter(|motion| !over(motion));
        if self
            .folding
            .as_ref()
            .is_some_and(|(_, motion)| over(motion))
        {
            self.settle();
        }
        let chosen = self.chosen();
        let spread = self
            .turning
            .map_or(f32::from(self.open), |motion| motion.at(now));
        let full = self.full(window);
        let width = full * spread;
        let deepest = self
            .lines
            .iter()
            .map(Line::depth)
            .max()
            .unwrap_or_default()
            .max(1);
        let step = ((full - 2. * SLOT - TITLE) / deepest as f32).clamp(8., STEP);
        let heights = self.heights(now);

        let bin = self.is_bin().then_some(self.selected.as_ref()).flatten();
        let marked = chosen.map(|row| &self.lines[row].id).or(bin).cloned();
        if self.marked != marked {
            self.marked = marked;
            if let Some(row) = chosen {
                self.scroll.scroll_to_item(row);
            }
        }
        if self.turning.is_some() || self.folding.is_some() {
            window.request_animation_frame();
        }

        let mut lines = Vec::new();
        for (row, height) in heights.iter().enumerate() {
            lines.push(self.draw_line(row, *height, full, step, chosen == Some(row), window, cx));
        }
        let below = self.lines.len();
        // Below all rows is after all pages.
        let empty = div()
            .id("pane-rest")
            .flex_1()
            .min_h(px(24.))
            .on_drag_move::<Dragged>(
                cx.listener(move |pane, event, _, cx| pane.hold(below, event, cx)),
            )
            .on_drop(cx.listener(|pane, dragged: &Dragged, _, cx| pane.drop(dragged, cx)));
        let bin = self.draw_bin(cx);
        let edge = div()
            .id("pane-edge")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-3.))
            .w(px(6.))
            .cursor_col_resize()
            .on_drag(Edge, |_, _, _, cx| cx.new(|_| Empty));
        // On its way it is as wide as it will be, or was, and only cut off.
        let inside = div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .w(px(full))
            .h_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("pane-scroll")
                            .relative()
                            .size_full()
                            .flex()
                            .flex_col()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .pt(px(TOP))
                            .children(lines)
                            .child(empty),
                    )
                    .child(scroll_bar("pane-bar", &self.scroll)),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(6.))
                    .pt(px(2.))
                    .pb(px(6.))
                    .children(bin),
            );
        div()
            .id("pane")
            .relative()
            .flex_none()
            .w(px(width))
            .h_full()
            // On GNOME what it stands in, up to the top of the window, has the colour.
            .when(!theme::adwaita(), |pane| {
                let corners = gpui_component::window_corner_radii(window, cx);
                pane.bg(theme::side()).rounded_bl(corners.bottom_left)
            })
            .track_focus(&self.focus)
            .key_context("Pane")
            .role(Role::Tree)
            .aria_label("Pages")
            .text_size(crate::controls::text())
            .line_height(px(20.))
            .text_color(theme::label())
            .on_key_down(cx.listener(Self::key))
            .on_drag_move::<Edge>(cx.listener(|pane, event: &DragMoveEvent<Edge>, _, cx| {
                pane.width = (event.event.position.x - event.bounds.left()).into();
                pane.width = pane.width.clamp(NARROWEST, WIDEST);
                cx.emit(PaneEvent::Width(pane.width));
                cx.notify();
            }))
            // It slides out at the left.
            .child(
                div()
                    .flex()
                    .justify_end()
                    .size_full()
                    .overflow_hidden()
                    .child(inside),
            )
            .when(self.open, |pane| pane.child(edge))
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn a_row_has_a_part_to_go_before_into_and_after() {
        let bounds = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(34.)));
        let part = |y: f32, header| part(bounds, point(px(20.), px(y)), header);
        assert_eq!(part(102., false), Part::Before);
        assert_eq!(part(117., false), Part::On);
        assert_eq!(part(131., false), Part::After);
        assert_eq!(part(102., true), Part::On);
    }

    #[test]
    fn rows_come_out_from_under_their_page() {
        let rows = |open| unrolled(3, open, 36.).collect::<Vec<_>>();
        assert_eq!(rows(0.), [0., 0., 0.]);
        assert_eq!(rows(0.5), [0., 18., 36.]);
        assert_eq!(rows(1.), [36., 36., 36.]);
    }
}
