//! The pane beside the page, with all pages in it, as WinUI's NavigationView has one. That cannot have its
//! rows dragged or with menus of their own, so these only look and move like it.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, Context, DragMoveEvent, ElementId, Empty, Entity, EventEmitter,
    FocusHandle, Focusable, IntoElement, KeyDownEvent, MouseButton, Pixels, Point, Render, Role,
    ScrollHandle, SharedString, Window, div, prelude::*, px,
};
use gpui_winui::common::animated_visual::{icon as moving_icon, state_name};
use gpui_winui::common::animated_visuals::{CHEVRON_UP_DOWN_SMALL, SETTINGS};
use gpui_winui::common::motion::{parse_key_spline, progress};
use gpui_winui::common::pointer::{pointer_state, track_pointer};
use gpui_winui::theme::keys;
use gpui_winui::{ToolTip, ToolTipPlacement, ToolTipService};
use quire_core::store::{Node, Workspace};

use crate::agenda::{self, Counting, Note};
use crate::controls::{hinted_below, scroll_bar};
use crate::ink::{Icon, icon_of};
use crate::keys::OpenSettings;
use crate::library::Library;
use crate::menu::{self, Menu, menu_on};
use crate::nesting::{Answer, Row, Sidebar};
use crate::shell::{Act, count_menu, page_menu};
use crate::tiles::{self, Tile};
use crate::{prefs, theme};
use quire_core::tabs::Place;

pub const WIDTH: f32 = 320.;
/// What is left of it when it is closed: the icons.
const STRIP: f32 = 48.;
const NARROWEST: f32 = 180.;
const WIDEST: f32 = 480.;
/// What the page keeps, however wide the pane is made.
const PAGE: f32 = 400.;

const PAGES: &str = "group:pages";
const FAVORITE: &str = "favorite:";

/// A row with what is around it, and a header.
const ROW: f32 = 40.;
const SHAPE: f32 = 36.;
/// Where the icon is in the middle of. The arrow has as much.
const SLOT: f32 = 40.;
const STEP: f32 = 31.;
/// What the titles of the innermost pages keep, rather than being moved in further.
const TITLE: f32 = 80.;
const TOP: f32 = 2.;
/// The length of the marker at the row that is open.
const MARK: f32 = 16.;
/// How long the marker takes to another row, in milliseconds.
const GLIDE: u64 = 250;
/// How long it takes to go from one and come to another that is not moved in as far.
const SWAP: u64 = 600;
const SWAP_CURVE: &str = "0.1,0.9,0.2,1";
const LINEAR: &str = "0,0,1,1";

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
    /// Large buttons, which are there in place of the rows that follow.
    tiles: Vec<Tile>,
    /// Such a row, which is only seen in the strip, where the buttons have no room.
    small: bool,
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
            small: false,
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

/// The marker on its way between rows that are not moved in as far.
struct Swap {
    /// The row that it goes from.
    from: String,
    /// Whether the other is below that. Then it goes to the lower end of the one, and comes from the upper end
    /// of the other.
    down: bool,
    motion: Motion,
}

/// Something on its way from one value to another.
#[derive(Clone, Copy)]
struct Motion {
    from: f32,
    to: f32,
    start: Instant,
    lasts: Duration,
    curve: &'static str,
}

impl Motion {
    fn new(from: f32, to: f32, lasts: u64, curve: &'static str) -> Self {
        Self {
            from,
            to,
            start: Instant::now(),
            lasts: Duration::from_millis(lasts),
            curve,
        }
    }

    fn at(&self, now: Instant) -> f32 {
        let on = progress(self.start, Duration::ZERO, self.lasts, now);
        self.from + (self.to - self.from) * ease(self.curve, on)
    }

    fn is_over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.start) >= self.lasts
    }
}

fn ease(curve: &str, on: f32) -> f32 {
    parse_key_spline(curve).map_or(on, |easing| easing.sample(on))
}

/// How much is seen of each row in a page that is so far unfolded. They come from under it, the last first.
fn unrolled(count: usize, open: f32) -> impl Iterator<Item = f32> {
    let hidden = (1. - open) * ROW * count as f32;
    (0..count).map(move |row| (ROW * (row + 1) as f32 - hidden).clamp(0., ROW))
}

/// Where the marker is seen in the pane.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    left: f32,
    top: f32,
    length: f32,
}

/// The marker on its way from one row to another, over those between them. The end that is ahead leaves at
/// once and the other follows, so that it stretches and comes to rest without going too far.
fn glide(from: Mark, to: Mark, on: f32) -> Mark {
    let ahead = ease("0.2,0.6,0.2,1", (on / 0.7).min(1.));
    let behind = ease("0.5,0,0.2,1", on);
    let (upper, lower) = if to.top > from.top {
        (behind, ahead)
    } else {
        (ahead, behind)
    };
    let between = |from: f32, to: f32, share: f32| from + (to - from) * share;
    let top = between(from.top, to.top, upper);
    let end = between(from.top + from.length, to.top + to.length, lower);
    Mark {
        left: between(from.left, to.left, behind),
        top,
        length: end - top,
    }
}

/// Where in its row the marker begins and how long it is, once so much of the way is over. `goes` is for the row
/// that it leaves.
fn extent(goes: bool, down: bool, on: f32) -> (f32, f32) {
    let length = MARK * if goes { 1. - on } else { on };
    (if goes == down { MARK - length } else { 0. }, length)
}

/// The marker of a short list that neither scrolls nor folds, such as that of the pages in the settings.
#[derive(Default)]
pub struct Marker {
    row: Option<usize>,
    seen: Option<Mark>,
    gliding: Option<(Mark, Motion)>,
}

impl Marker {
    /// Lies over the rows, from the top of the first.
    pub fn draw(&mut self, row: usize, window: &mut Window, cx: &gpui::App) -> AnyElement {
        let now = Instant::now();
        let to = Mark {
            left: 4.,
            top: ROW * row as f32 + (ROW - MARK) / 2.,
            length: MARK,
        };
        if self.row.replace(row).is_some_and(|before| before != row) {
            self.gliding = self
                .seen
                .map(|seen| (seen, Motion::new(0., 1., GLIDE, LINEAR)));
        }
        self.gliding = self
            .gliding
            .filter(|(_, motion)| !cx.reduce_motion() && !motion.is_over(now));
        let mark = self
            .gliding
            .map_or(to, |(from, motion)| glide(from, to, motion.at(now)));
        self.seen = Some(mark);
        if self.gliding.is_some() {
            window.request_animation_frame();
        }
        div()
            .absolute()
            .left(px(mark.left))
            .top(px(mark.top))
            .child(pill(mark.length))
            .into_any_element()
    }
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
    /// Whether the titles are seen, not only the icons.
    open: bool,
    turning: Option<Motion>,
    /// The page that is being unfolded or folded.
    folding: Option<(String, Motion)>,
    /// The favourite that was clicked last, as a row or a large button, if it is what is shown. Its page has
    /// a row of its own, which is not the one that is selected then.
    picked: Option<String>,
    /// What has the marker, where that was seen last, and where it comes from while it is on its way.
    marked: Option<String>,
    seen: Option<Mark>,
    gliding: Option<(Mark, Motion)>,
    swapping: Option<Swap>,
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
            seen: None,
            gliding: None,
            swapping: None,
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
        }
    }

    pub fn unfolded(&self) -> &[String] {
        &self.unfolded
    }

    /// Shows the titles, or only the icons.
    pub fn turn(&mut self, open: bool, cx: &mut Context<Self>) {
        if self.open != open {
            let from = self
                .turning
                .map_or(f32::from(self.open), |motion| motion.at(Instant::now()));
            self.open = open;
            self.gliding = None;
            self.swapping = None;
            self.turning = Some(Motion::new(
                from,
                f32::from(open),
                if open { 200 } else { 100 },
                "0,0.35,0.15,1",
            ));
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
                small: false,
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
            small: false,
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
            small: false,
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
            let line = place(overview.clone(), vec![rows.len()]);
            lines.extend(line.map(|line| Line {
                small: large.overviews,
                ..line
            }));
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
                let line = page(node, FAVORITE, vec![group, index], None);
                lines.push(Line {
                    note: agenda::favorite_note(workspace, node),
                    counting: Counting::of(workspace, node),
                    small: large.favorites,
                    ..line
                });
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
        let (lasts, curve) = if open {
            (333, "0,0,0,1")
        } else {
            (167, "1,1,0,1")
        };
        self.folding = Some((
            id.to_owned(),
            Motion::new(from, f32::from(open), lasts, curve),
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
        let seen = |line: &Line| {
            line.icon.is_some()
                && if self.open {
                    !line.small
                } else {
                    line.depth() == 0
                }
        };
        (0..self.lines.len())
            .filter(|row| !leaving.contains(row) && seen(&self.lines[*row]))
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
            ("left" | "right", Some(here)) if self.open => {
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
            (Part::After, _) if self.open && line.open == Some(true) => {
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

    /// How high each row is just now. In the strip there are neither headers nor what is in other pages.
    fn heights(&self, spread: f32, now: Instant) -> Vec<f32> {
        let whole = |line: &Line| match line {
            line if !line.tiles.is_empty() => tiles::height_of(&line.tiles) * spread,
            line if line.small => ROW * (1. - spread),
            line if line.is_header() || line.depth() > 0 => ROW * spread,
            _ => ROW,
        };
        let mut heights: Vec<f32> = self.lines.iter().map(whole).collect();
        if let Some((_, motion)) = &self.folding {
            let rolling = self.rolling();
            for (row, seen) in rolling.clone().zip(unrolled(rolling.len(), motion.at(now))) {
                heights[row] = seen * spread;
            }
        }
        heights
    }

    fn draw_header(
        &self,
        index: usize,
        line: &Line,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .id(("pane-header", index))
            .flex()
            .flex_none()
            .items_center()
            .h(px(height))
            .overflow_hidden()
            .px(px(16.))
            .whitespace_nowrap()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(theme::key(keys::NAVIGATION_VIEW_ITEM_HEADER_FOREGROUND))
            .child(line.title.clone())
            .on_drag_move::<Dragged>(
                cx.listener(move |pane, event, _, cx| pane.hold(index, event, cx)),
            )
            .on_drop(cx.listener(|pane, dragged: &Dragged, _, cx| pane.drop(dragged, cx)))
            .into_any_element()
    }

    /// They keep their size when the pane is closed, and are only cut off.
    fn draw_tiles(
        &self,
        line: &Line,
        height: f32,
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
            .h(px(height))
            // The ring around the one that is open reaches into what is around them.
            .when(self.turning.is_some(), |row| row.overflow_hidden())
            .child(
                div()
                    .h(px(tiles::height_of(&line.tiles)))
                    .child(tiles::grid(faces, places)),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_line(
        &self,
        index: usize,
        height: f32,
        full: f32,
        step: f32,
        titles: bool,
        chosen: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let line = &self.lines[index];
        if height <= 0. {
            // It keeps its place among the others, for scrolling to one of them.
            return div().flex_none().into_any_element();
        }
        if !line.tiles.is_empty() {
            return self.draw_tiles(line, height, full, window, cx);
        }
        let Some(icon) = &line.icon else {
            return self.draw_header(index, line, height, cx);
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
        let [fill, over, pressed] = fills(chosen);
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
        let chevron = line.open.filter(|_| titles).map(|open| {
            let id = line.id.clone();
            let state = if open { "NormalOn" } else { "NormalOff" };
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
                .child(moving_icon(
                    named("chevron"),
                    &CHEVRON_UP_DOWN_SMALL,
                    state,
                    12.,
                    window,
                    cx,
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
            .ml(px(4.))
            .mr(px(8.))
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
            .h(px(SHAPE))
            .rounded(theme::corner())
            .pl(px(left))
            .role(Role::TreeItem)
            .aria_label(spoken)
            .aria_selected(chosen)
            .bg(fill)
            .hover(move |shape| shape.bg(over))
            .active(move |shape| shape.bg(pressed))
            .when(held == Some(Part::On), |shape| {
                shape.bg(theme::accent().opacity(0.2))
            })
            .child(slot(icon.draw(px(16.), theme::label())))
            .when(titles, |shape| shape.child(title).children(line.note.as_ref().map(tiles::end_of)))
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
            None => match next.filter(|_| titles) {
                Some(next) => hinted_below(
                    format!("next-{}", line.id),
                    next.full().into(),
                    gpui::size(px(full - 8.), px(SHAPE)),
                    shape,
                ),
                None => shape.into_any_element(),
            },
        };
        let shape = match titles {
            true => shape,
            false => ToolTipService::new(named("hint"), beside(line.title.clone()), shape)
                .into_any_element(),
        };
        div()
            .relative()
            .flex()
            .flex_none()
            .flex_col()
            .justify_end()
            .h(px(height))
            // What is on its way is cut off by the row above.
            .when(height < ROW, |row| row.overflow_hidden())
            .child(div().flex_none().px(px(4.)).py(px(2.)).child(shape))
            .when(held == Some(Part::Before), |row| row.child(mark(true)))
            .when(held == Some(Part::After), |row| row.child(mark(false)))
            .into_any_element()
    }

    /// Whether the Bin is what is open. It is not among the rows.
    fn is_bin(&self) -> bool {
        self.selected.as_deref() == Place::Trash.id()
    }

    /// Where the marker belongs in the pane, which nothing has if a large button is what is open.
    fn resting(&self, chosen: Option<usize>, heights: &[f32], step: f32) -> Option<Mark> {
        let height = f32::from(self.scroll.bounds().size.height);
        let (left, top) = match chosen {
            Some(row) => {
                let bottom =
                    TOP + heights[..=row].iter().sum::<f32>() + f32::from(self.scroll.offset().y);
                let top = bottom - (ROW + MARK) / 2.;
                // From a row that is out of sight it comes from the edge.
                let top = if height > 0. {
                    top.clamp(-MARK, height)
                } else {
                    top
                };
                (4. + step * self.lines[row].depth() as f32, top)
            }
            None if self.is_bin() => (4., height + 2. + (SHAPE - MARK) / 2.),
            None => return None,
        };
        Some(Mark {
            left,
            top,
            length: MARK,
        })
    }

    /// How far the row is moved in, if it is seen. The Bin is as far out as any.
    fn depth_of(&self, id: &str) -> Option<usize> {
        let bin = (Some(id) == Place::Trash.id()).then_some(0);
        self.lines
            .iter()
            .find(|line| line.id == id)
            .map(Line::depth)
            .or(bin)
    }

    /// Where in its row the marker begins, and how long it is, which is less for as long as it comes or goes.
    fn extent(&self, id: &str, now: Instant) -> (f32, f32) {
        let Some(swap) = &self.swapping else {
            return (0., MARK);
        };
        extent(id == swap.from, swap.down, swap.motion.at(now))
    }

    /// The marker in its row, with which it is scrolled.
    fn draw_mark(&self, chosen: usize, heights: &[f32], step: f32, now: Instant) -> AnyElement {
        let bottom = TOP + heights[..=chosen].iter().sum::<f32>();
        // A row on its way out from under another is only seen in part, and so is this.
        let end = bottom - 2.;
        let start = (end - SHAPE).max(end + 2. - heights[chosen]);
        let (into, length) = self.extent(&self.lines[chosen].id, now);
        let top = bottom - (ROW + MARK) / 2. + into;
        div()
            .absolute()
            .left(px(4. + step * self.lines[chosen].depth() as f32))
            .top(px(start))
            .w(px(3.))
            .h(px((end - start).max(0.)))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(top - start))
                    .child(pill(length)),
            )
            .into_any_element()
    }

    /// Below all others, where it stays however long the list of pages is.
    fn draw_bin(&self, titles: bool, now: Instant, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = Place::Trash.id()?;
        let (name, symbol) = Place::Trash.label()?;
        let chosen = self.is_bin();
        let [fill, over, pressed] = fills(chosen);
        let marked = chosen || self.swapping.as_ref().is_some_and(|swap| swap.from == id);
        let (into, length) = self.extent(id, now);
        let mark = div()
            .absolute()
            .left_0()
            .top(px((SHAPE - MARK) / 2. + into))
            .child(pill(length));
        let row = div()
            .id("pane-bin")
            .relative()
            .flex()
            .items_center()
            .h(px(SHAPE))
            .rounded(theme::corner())
            .role(Role::Button)
            .aria_label(name)
            .aria_selected(chosen)
            .bg(fill)
            .hover(move |row| row.bg(over))
            .active(move |row| row.bg(pressed))
            .on_click(cx.listener(move |pane, _, window, cx| pane.pick(id, window, cx)))
            .child(slot(Icon::Symbol(symbol).draw(px(16.), theme::label())))
            .when(titles, |row| row.child(div().ml(px(4.)).child(name)))
            .when(marked && self.gliding.is_none(), |row| row.child(mark));
        Some(match titles {
            true => row.into_any_element(),
            false => ToolTipService::new("pane-bin-hint", beside(name), row).into_any_element(),
        })
    }

    fn draw_settings(
        &self,
        titles: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pointer = pointer_state("pane-settings-pointer", window, cx);
        let state = state_name(pointer.read(cx).common_state(false));
        let gear = moving_icon("pane-settings-gear", &SETTINGS, state, 16., window, cx);
        let row = div()
            .id("pane-settings")
            .flex()
            .items_center()
            .h(px(SHAPE))
            .rounded(theme::corner())
            .role(Role::Button)
            .aria_label("Settings")
            .hover(|row| row.bg(theme::hover()))
            .active(|row| row.bg(theme::pressed()))
            .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenSettings), cx))
            .child(slot(gear))
            .when(titles, |row| row.child(div().ml(px(4.)).child("Settings")));
        let row = track_pointer(row, &pointer);
        match titles {
            true => row.into_any_element(),
            false => ToolTipService::new("pane-settings-hint", beside("Settings"), row)
                .into_any_element(),
        }
    }
}

/// The name of a row in the strip, to the right of its icon. By the pointer it would be in the corner of the
/// window for a row that came to be under the pointer without that having moved.
fn beside(name: impl Into<SharedString>) -> ToolTip {
    let row = Bounds::new(Point::default(), gpui::size(px(SLOT), px(SHAPE)));
    let hint = ToolTip::new(name)
        .placement(ToolTipPlacement::Right)
        .placement_rect(row);
    hint.horizontal_offset(8.).vertical_offset(-16.)
}

/// Behind a row, also under the pointer and while it is pressed.
fn fills(chosen: bool) -> [gpui::Hsla; 3] {
    let keys = match chosen {
        true => [
            keys::NAVIGATION_VIEW_ITEM_BACKGROUND_SELECTED,
            keys::NAVIGATION_VIEW_ITEM_BACKGROUND_SELECTED_POINTER_OVER,
            keys::NAVIGATION_VIEW_ITEM_BACKGROUND_SELECTED_PRESSED,
        ],
        false => [
            keys::NAVIGATION_VIEW_ITEM_BACKGROUND,
            keys::NAVIGATION_VIEW_ITEM_BACKGROUND_POINTER_OVER,
            keys::NAVIGATION_VIEW_ITEM_BACKGROUND_PRESSED,
        ],
    };
    keys.map(theme::key)
}

/// A row of such a list as `Marker` is for.
pub fn plain_row(
    title: &'static str,
    icon: impl IntoElement,
    chosen: bool,
) -> gpui::Stateful<gpui::Div> {
    let [fill, over, pressed] = fills(chosen);
    div()
        .id(title)
        .flex()
        .items_center()
        .h(px(SHAPE))
        .rounded(theme::corner())
        .role(Role::ListItem)
        .aria_label(title)
        .aria_selected(chosen)
        .bg(fill)
        .hover(move |shape| shape.bg(over))
        .active(move |shape| shape.bg(pressed))
        .child(slot(icon))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .ml(px(4.))
                .mr(px(8.))
                .truncate()
                .child(title),
        )
}

/// With what is around it.
pub fn framed(row: impl IntoElement) -> gpui::Div {
    div()
        .flex_none()
        .h(px(ROW))
        .px(px(4.))
        .py(px(2.))
        .child(row)
}

/// The marker of the row that is open.
fn pill(length: f32) -> gpui::Div {
    let color = theme::key(keys::NAVIGATION_VIEW_SELECTION_INDICATOR_FOREGROUND);
    div().w(px(3.)).h(px(length)).rounded_full().bg(color)
}

fn slot(icon: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .flex_none()
        .justify_center()
        .w(px(SLOT))
        .child(icon)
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
        let titles = self.open || spread > 0.;
        let most = (f32::from(window.viewport_size().width) - PAGE).clamp(NARROWEST, WIDEST);
        let full = self.width.clamp(NARROWEST, most);
        let width = STRIP + (full - STRIP) * spread;
        let deepest = self
            .lines
            .iter()
            .map(Line::depth)
            .max()
            .unwrap_or_default()
            .max(1);
        let step = ((full - 2. * SLOT - TITLE) / deepest as f32).clamp(8., STEP);
        let heights = self.heights(spread, now);

        let rest = self.resting(chosen, &heights, step);
        let bin = self.is_bin().then_some(self.selected.as_ref()).flatten();
        let marked = chosen.map(|row| &self.lines[row].id).or(bin).cloned();
        if self.marked != marked {
            let before = std::mem::replace(&mut self.marked, marked);
            let ends = self.seen.zip(rest).filter(|_| self.turning.is_none());
            let depth = |id: &Option<String>| id.as_ref().and_then(|id| self.depth_of(id));
            let depths = depth(&before).zip(depth(&self.marked));
            // As in the navigation of WinUI: over the rows between them if both are moved in as far, and otherwise
            // it goes from the one and comes to the other.
            (self.gliding, self.swapping) = match (before, ends, depths) {
                (Some(_), Some((from, _)), Some((old, new))) if old == new => {
                    (Some((from, Motion::new(0., 1., GLIDE, LINEAR))), None)
                }
                (Some(id), Some((from, to)), Some(_)) => {
                    let motion = Motion::new(0., 1., SWAP, SWAP_CURVE);
                    (
                        None,
                        Some(Swap {
                            from: id,
                            down: to.top > from.top,
                            motion,
                        }),
                    )
                }
                _ => (None, None),
            };
            if let Some(row) = chosen {
                self.scroll.scroll_to_item(row);
            }
        }
        self.gliding = self.gliding.filter(|(_, motion)| !over(motion));
        self.swapping.take_if(|swap| over(&swap.motion));
        self.seen = rest.map(|to| {
            self.gliding
                .map_or(to, |(from, motion)| glide(from, to, motion.at(now)))
        });
        let on_its_way = self.seen.filter(|_| self.gliding.is_some());
        if self.turning.is_some()
            || self.folding.is_some()
            || self.gliding.is_some()
            || self.swapping.is_some()
        {
            window.request_animation_frame();
        }

        let mut lines = Vec::new();
        for (row, height) in heights.iter().enumerate() {
            lines.push(self.draw_line(
                row,
                *height,
                full,
                step,
                titles,
                chosen == Some(row),
                window,
                cx,
            ));
        }
        let at_rest = chosen.filter(|_| on_its_way.is_none());
        let mark = at_rest.map(|chosen| self.draw_mark(chosen, &heights, step, now));
        let left = self
            .swapping
            .as_ref()
            .and_then(|swap| self.lines.iter().position(|line| line.id == swap.from));
        let going = left.map(|row| self.draw_mark(row, &heights, step, now));
        // Not in one of the rows, as it goes over all that are between two of them.
        let on_its_way = on_its_way.map(|mark| {
            div()
                .absolute()
                .left(px(mark.left))
                .top(px(mark.top))
                .child(pill(mark.length))
        });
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
        let bin = self.draw_bin(titles, now, cx);
        let settings = self.draw_settings(titles, window, cx);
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
            .w(px(if titles { full } else { STRIP }))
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
                            .child(empty)
                            .children(mark)
                            .children(going),
                    )
                    .child(scroll_bar("pane-bar", &self.scroll)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .gap(px(ROW - SHAPE))
                    .px(px(4.))
                    .pt(px(2.))
                    .pb(px(6.))
                    .children(bin)
                    .child(settings),
            )
            .children(on_its_way);
        div()
            .id("pane")
            .relative()
            .flex_none()
            .w(px(width))
            .h_full()
            .track_focus(&self.focus)
            .key_context("Pane")
            .role(Role::Tree)
            .aria_label("Pages")
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(theme::label())
            .on_key_down(cx.listener(Self::key))
            .on_drag_move::<Edge>(cx.listener(|pane, event: &DragMoveEvent<Edge>, _, cx| {
                pane.width = (event.event.position.x - event.bounds.left()).into();
                pane.width = pane.width.clamp(NARROWEST, WIDEST);
                cx.emit(PaneEvent::Width(pane.width));
                cx.notify();
            }))
            .child(div().flex().size_full().overflow_hidden().child(inside))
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
        let rows = |open| unrolled(3, open).collect::<Vec<_>>();
        assert_eq!(rows(0.), [0., 0., 0.]);
        assert_eq!(rows(0.5), [0., 20., 40.]);
        assert_eq!(rows(1.), [40., 40., 40.]);
    }

    #[test]
    fn the_marker_leaves_towards_the_row_that_it_comes_to() {
        assert_eq!(
            (extent(true, true, 0.), extent(false, true, 1.)),
            ((0., MARK), (0., MARK))
        );
        // On the way down it goes to the lower end, and comes from the upper one.
        assert_eq!(
            (extent(true, true, 0.75), extent(false, true, 0.25)),
            ((12., 4.), (0., 4.))
        );
        assert_eq!(
            (extent(true, false, 0.75), extent(false, false, 0.25)),
            ((0., 4.), (12., 4.))
        );
    }

    #[test]
    fn the_marker_goes_from_one_row_to_another() {
        let mark = |top: f32, left: f32| Mark {
            left,
            top,
            length: MARK,
        };
        for (from, to) in [
            (mark(12., 4.), mark(132., 35.)),
            (mark(132., 35.), mark(12., 4.)),
        ] {
            assert_eq!((glide(from, to, 0.), glide(from, to, 1.)), (from, to));
            let way: Vec<Mark> = (0..=20)
                .map(|on| glide(from, to, on as f32 / 20.))
                .collect();
            // Both ends only ever go the one way, and it is never shorter than at rest.
            let sign = (to.top - from.top).signum();
            for pair in way.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                assert!((b.top - a.top) * sign >= -0.01);
                assert!((b.top + b.length - a.top - a.length) * sign >= -0.01);
                assert!(b.length >= MARK - 0.01);
            }
            assert!(way[8].length > MARK * 2.);
        }
    }
}
