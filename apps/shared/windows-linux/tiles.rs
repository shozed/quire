//! Large buttons in the pane of pages, two beside each other, as Reminders has them on the Mac.

use gpui::{
    black, div, linear_color_stop, linear_gradient, point, prelude::*, px, size, white, AnyElement,
    Background, Bounds, Font, FontWeight, Hsla, IntoElement, Pixels, Rgba, Role, SharedString,
    TextRun, Window,
};
use quire_core::date::Stamp;
use quire_core::store::{Node, Overview, Workspace};
use quire_core::Color;

use crate::controls::hinted_below;
use crate::ink::{icon_of, Icon};
use crate::{agenda, prefs, theme};
use quire_core::tabs::Place;

const HEIGHT: f32 = 60.;
/// Between two of them, and to the edges of the pane.
const GAP: f32 = 6.;
const MARGIN: f32 = 8.;
/// Above and below all of a group.
const AROUND: f32 = 5.;
/// The ring around the one that is open.
const RING: f32 = 3.;
const PADDING: f32 = 10.;
const ICON: f32 = 22.;
const TITLE: Pixels = px(13.);

/// Those of favourites that have none of their own. The calendar and the tasks have two others.
const COLORS: [Color; 4] = [Color::Orange, Color::Green, Color::Purple, Color::Pink];

/// A colour for each of these ids. It goes by the id, so that it stays when others come and go, but for as
/// long as there are enough, no two have the same.
fn turns<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<Color> {
    let mut taken: Vec<Color> = Vec::new();
    for id in ids {
        let first = id
            .bytes()
            .fold(0, |sum, byte| (sum * 31 + usize::from(byte)) % 65_521);
        let mut from = COLORS
            .iter()
            .cycle()
            .skip(first % COLORS.len())
            .take(COLORS.len());
        let free = from.find(|color| !taken.contains(color));
        taken.push(*free.unwrap_or(&COLORS[first % COLORS.len()]));
    }
    taken
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    pub id: String,
    pub title: String,
    icon: Icon,
    color: Color,
    /// The colour that was chosen for it, if one was.
    pub own: Option<Color>,
    count: Option<usize>,
    pub database: bool,
}

/// Those for the calendar and the tasks.
pub fn overviews(workspace: &Workspace) -> Vec<Tile> {
    let all = [
        (Place::Calendar, Overview::Calendar, Color::Red),
        (Place::Tasks, Overview::Tasks, Color::Blue),
    ];
    let tile = |(place, overview, usual): (Place, Overview, Color)| {
        let ((title, symbol), id) = (place.label()?, place.id()?);
        let own = workspace.tile_color(id);
        Some(Tile {
            id: id.to_owned(),
            title: title.to_owned(),
            icon: match overview {
                Overview::Calendar => Icon::Today,
                Overview::Tasks => Icon::Symbol(symbol),
            },
            color: own.unwrap_or(usual),
            own,
            count: prefs::get()
                .tiles
                .counts
                .then(|| agenda::count(workspace, overview)),
            database: false,
        })
    };
    all.into_iter().filter_map(tile).collect()
}

/// Those for the favourites.
pub fn favorites(workspace: &Workspace) -> Vec<Tile> {
    let turns = turns(workspace.favorites().map(|node| node.row.id.as_str()));
    let tile = |(node, turn): (&Node, Color)| {
        let id = &node.row.id;
        let own = workspace.tile_color(id);
        // The colour of its symbol becomes that of the button.
        let (icon, inked) = match icon_of(node, workspace) {
            Icon::Chosen(name, color) => (Icon::Chosen(name, None), color),
            icon => (icon, None),
        };
        // Those that are done do not count, where there is such a thing.
        let counted = node.database.as_ref().filter(|_| prefs::get().tiles.counts);
        Tile {
            id: id.clone(),
            title: node.title().to_owned(),
            icon,
            color: own.or(inked).or(workspace.color(id)).unwrap_or(turn),
            own,
            count: counted.map(|data| workspace.rows(id).filter(|row| !data.is_done(row)).count()),
            database: node.is_database(),
        }
    };
    workspace.favorites().zip(turns).map(tile).collect()
}

/// The day that they show, for telling when that is over.
pub fn today() -> chrono::NaiveDate {
    Stamp::today().date
}

/// What so many of them take.
pub fn height_of(count: usize) -> f32 {
    count.div_ceil(2) as f32 * (HEIGHT + GAP) - GAP + 2. * AROUND
}

/// Where one of them goes in a pane that is so wide.
pub fn place(index: usize, width: f32) -> Bounds<Pixels> {
    let (row, column) = ((index / 2) as f32, (index % 2) as f32);
    let wide = (width - 2. * MARGIN - GAP) / 2.;
    let origin = point(
        px(MARGIN + column * (wide + GAP)),
        px(AROUND + row * (HEIGHT + GAP)),
    );
    Bounds::new(origin, size(px(wide), px(HEIGHT)))
}

fn blend(own: Rgba, part: f32, with: f32) -> Rgba {
    let mix = |own: f32| own + (with - own) * part;
    Rgba {
        r: mix(own.r),
        g: mix(own.g),
        b: mix(own.b),
        a: own.a,
    }
}

/// A colour that white can be read on, lighter towards one corner as if there were a light above it.
fn shine(color: Hsla) -> Background {
    let own = Rgba::from(color);
    // White could hardly be read on yellow.
    let (own, less) = match 0.3 * own.r + 0.59 * own.g + 0.11 * own.b > 0.7 {
        true => (blend(own, 0.12, 0.), 0.2),
        false => (own, 0.),
    };
    let shade = |share: f32| blend(own, (share - less).max(0.), 1.);
    linear_gradient(
        145.,
        linear_color_stop(shade(0.3), 0.),
        linear_color_stop(shade(0.08), 1.),
    )
}

impl Tile {
    /// Whether the title is cut off in a pane that is so wide.
    fn is_cut(&self, width: f32, window: &Window) -> bool {
        let title = SharedString::from(self.title.replace('\n', " "));
        let run = TextRun {
            len: title.len(),
            font: Font {
                weight: FontWeight::SEMIBOLD,
                ..window.text_style().font()
            },
            color: white(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window.text_system().shape_line(title, TITLE, &[run], None);
        line.width() > place(0, width).size.width - px(1.5 * PADDING)
    }

    /// `open` for what the window shows, and `width` is that of the pane.
    pub fn draw(
        &self,
        open: bool,
        width: f32,
        window: &Window,
        click: impl Fn(&mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let count = self.count.map(|count| {
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::BOLD)
                .child(count.to_string())
        });
        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(ICON))
            .child(self.icon.draw(px(ICON - 2.), white()))
            .children(count);
        let title = div()
            .text_size(TITLE)
            .line_height(px(18.))
            .font_weight(FontWeight::SEMIBOLD)
            // Closer to the edge than the number, so that “Calendar” fits in the narrowest pane.
            .mr(px(-PADDING / 2.))
            .truncate()
            .child(self.title.clone());
        // Over all of it, as it would be under the gradient else.
        let shade = div()
            .id("shade")
            .absolute()
            .inset_0()
            .rounded(theme::overlay_corner())
            .hover(|shade| shade.bg(white().opacity(0.1)))
            .active(|shade| shade.bg(black().opacity(0.15)));
        let face = div()
            .id(gpui::ElementId::Name(format!("tile-{}", self.id).into()))
            .relative()
            .w_full()
            .h(px(HEIGHT))
            .flex()
            .flex_col()
            .justify_between()
            .px(px(PADDING))
            .pt(px(8.))
            .pb(px(6.))
            .rounded(theme::overlay_corner())
            .bg(shine(theme::deep(self.color)))
            .text_color(white())
            .role(Role::Button)
            .aria_label(self.title.clone())
            .aria_selected(open)
            .on_click(move |_, window, cx| click(window, cx))
            .child(top)
            .child(title)
            .child(shade);
        // What is all there need not be said again.
        let face = if self.is_cut(width, window) {
            hinted_below(
                format!("tile-hint-{}", self.id),
                self.title.clone().into(),
                place(0, width).size,
                face,
            )
        } else {
            face.into_any_element()
        };
        let ring = open.then(|| {
            div()
                .absolute()
                .inset(px(-RING))
                .rounded(theme::overlay_corner() + px(RING))
                .bg(theme::label().opacity(0.2))
        });
        div()
            .relative()
            .size_full()
            .children(ring)
            .child(face)
            .into_any_element()
    }
}

/// Puts them where they belong in a pane that is so wide.
pub fn grid(tiles: Vec<AnyElement>, width: f32) -> impl IntoElement {
    let tiles = tiles.into_iter().enumerate().map(|(index, tile)| {
        let Bounds { origin, size } = place(index, width);
        div()
            .absolute()
            .left(origin.x)
            .top(origin.y)
            .w(size.width)
            .h(size.height)
            .child(tile)
    });
    div().relative().size_full().children(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_differ_and_the_first_stay_when_the_last_goes() {
        let ids = ["a1", "b2", "c3", "d4", "e5", "f6", "g7"];
        let all = turns(ids);
        assert!(
            (0..COLORS.len()).all(|index| !all[..index].contains(&all[index])),
            "{all:?}"
        );
        assert_eq!(turns(ids[..3].iter().copied()), all[..3]);
        assert_eq!(turns(["a1"]), all[..1]);
        assert_eq!(turns(["c3"]), turns(["c3", "zz"])[..1]);
    }

    #[test]
    fn two_go_beside_each_other_and_a_third_below() {
        let places = [0, 1, 2].map(|index| place(index, 236.));
        assert_eq!(places[0].left(), px(MARGIN));
        assert_eq!(places[1].right(), px(236. - MARGIN));
        assert_eq!(places[1].left() - places[0].right(), px(GAP));
        assert_eq!(places[2].left(), px(MARGIN));
        assert_eq!(places[2].bottom() + px(AROUND), px(height_of(3)));
        assert_eq!(height_of(4), height_of(3));
        assert_eq!(height_of(2), height_of(1));
    }
}
