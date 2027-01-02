//! Large buttons in the pane of pages, two beside each other, as Reminders has them on the Mac.

use gpui::{
    black, div, linear_color_stop, Div, linear_gradient, point, prelude::*, px, size, transparent_black,
    white, AnyElement, Background, Bounds, Font, FontWeight, Hsla, IntoElement, Pixels, Rgba, Role,
    SharedString, Size, TextRun, Window,
};
use quire_core::date::Stamp;
use quire_core::store::{Node, Overview, Workspace};
use quire_core::Color;

use crate::agenda::{Counting, Next, Note};
use crate::controls::hinted_below;
use crate::ink::{icon_of, Icon};
use crate::prefs::TileStyle;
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
/// What the icon of a card is on.
const DISC: f32 = 24.;
const TITLE: Pixels = px(13.);

/// Those of favourites that have none of their own. The calendar and the tasks have two others, and Home is
/// orange.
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
    /// What that can be the number of.
    pub counting: Option<Counting>,
    pub database: bool,
    /// Whether it is across all of the pane, above the others.
    wide: bool,
    /// What it says comes up next.
    next: Option<Next>,
}

/// Those for Home, the calendar and the tasks.
pub fn overviews(workspace: &Workspace) -> Vec<Tile> {
    let all = [
        (Place::Home, None, Color::Orange),
        (Place::Calendar, Some(Overview::Calendar), Color::Red),
        (Place::Tasks, Some(Overview::Tasks), Color::Blue),
    ];
    let shown = prefs::get().tiles;
    let all: Vec<_> = all
        .into_iter()
        .filter(|(place, ..)| shown.has(place))
        .collect();
    let tile = |(place, overview, usual): (Place, Option<Overview>, Color)| {
        let ((title, symbol), id) = (place.label()?, place.id()?);
        let own = workspace.tile_color(id);
        Some(Tile {
            id: id.to_owned(),
            title: title.to_owned(),
            icon: match overview {
                Some(Overview::Calendar) => Icon::Today,
                _ => Icon::Symbol(symbol),
            },
            color: own.unwrap_or(usual),
            own,
            count: overview
                .filter(|_| shown.counts)
                .map(|overview| agenda::count(workspace, overview)),
            counting: None,
            database: false,
            wide: place == Place::Home,
            next: match place {
                Place::Home if shown.has_next() => agenda::next(workspace),
                _ => None,
            },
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
        Tile {
            id: id.clone(),
            title: node.title().to_owned(),
            icon,
            color: own.or(inked).or(workspace.color(id)).unwrap_or(turn),
            own,
            count: agenda::left(workspace, node).filter(|_| prefs::get().tiles.counts),
            counting: Counting::of(workspace, node),
            database: node.is_database(),
            wide: false,
            next: None,
        }
    };
    workspace.favorites().zip(turns).map(tile).collect()
}

/// What a plain row has at its end, beside its name.
pub fn end_of(note: &Note) -> Div {
    let end = div().flex().gap(px(6.)).mr(px(8.)).text_size(px(12.)).text_color(theme::secondary());
    match note {
        Note::Count(count) => end.flex_none().child(count.to_string()),
        // When it is is always there. What it is gets the room that is left.
        Note::Next(next) => end
            .flex_1()
            .min_w_0()
            .ml(px(4.))
            .justify_end()
            .child(div().min_w_0().truncate().child(next.title.clone()))
            .child(div().flex_none().child(next.brief().to_owned())),
    }
}

/// The day that they show, for telling when that is over.
pub fn today() -> chrono::NaiveDate {
    Stamp::today().date
}

/// What these take.
pub fn height_of(tiles: &[Tile]) -> f32 {
    let ends = places(tiles, 0.).into_iter().map(|place| place.bottom().into());
    ends.fold(0., f32::max) + AROUND
}

/// Where these go in a pane that is so wide.
pub fn places(tiles: &[Tile], width: f32) -> Vec<Bounds<Pixels>> {
    let wide = tiles.first().is_some_and(|tile| tile.wide);
    (0..tiles.len())
        .map(|index| place(index, tiles.len(), wide, width))
        .collect()
}

/// Where one of so many goes. With `wide`, the first is across all of the pane, above the others.
fn place(index: usize, count: usize, wide: bool, width: f32) -> Bounds<Pixels> {
    let full = width - 2. * MARGIN;
    if wide && index == 0 {
        return Bounds::new(point(px(MARGIN), px(AROUND)), size(px(full), px(HEIGHT)));
    }
    let (index, top) = match wide {
        true => (index - 1, AROUND + HEIGHT + GAP),
        false => (index, AROUND),
    };
    let half = (full - GAP) / 2.;
    // One alone below that is as wide.
    let own = if wide && count == 2 { full } else { half };
    let (row, column) = ((index / 2) as f32, (index % 2) as f32);
    let origin = point(
        px(MARGIN + column * (half + GAP)),
        px(top + row * (HEIGHT + GAP)),
    );
    Bounds::new(origin, size(px(own), px(HEIGHT)))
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
    /// Whether the title is cut off in a button of this size.
    fn is_cut(&self, size: Size<Pixels>, window: &Window) -> bool {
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
        line.width() > size.width - px(1.5 * PADDING)
    }

    /// On a card, on a disc in the colour of the button.
    fn draw_icon(&self, card: bool, open: bool) -> AnyElement {
        if !card {
            return self.icon.draw(px(ICON - 2.), white());
        }
        if matches!(self.icon, Icon::Picture(_)) {
            return self.icon.draw(px(DISC), white());
        }
        div()
            .size(px(DISC))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(match open {
                true => white().opacity(0.25),
                // As it is in the menu.
                false => theme::ink(self.color),
            })
            .child(self.icon.draw(px(14.), white()))
            .into_any_element()
    }

    /// `open` for what the window shows, and `size` is what it has been given.
    pub fn draw(
        &self,
        open: bool,
        size: Size<Pixels>,
        window: &Window,
        click: impl Fn(&mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let card = prefs::get().tiles.style == TileStyle::Cards;
        let filled = open || !card;
        let icon = self.draw_icon(card, open);
        let count = self.count.map(|count| {
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::BOLD)
                .child(count.to_string())
        });
        let title = div()
            .text_size(TITLE)
            .line_height(px(18.))
            .font_weight(FontWeight::SEMIBOLD)
            // Closer to the edge than the number, so that “Calendar” fits in the narrowest pane.
            .mr(px(-PADDING / 2.))
            .truncate()
            .child(self.title.clone());
        // Across from the icon is when it is, and across from the title what.
        let when = self.next.as_ref().map(|next| {
            div()
                .text_size(px(12.))
                .text_color(match filled {
                    true => white().opacity(0.85),
                    false => theme::secondary(),
                })
                .child(next.when.clone())
        });
        let what = self.next.as_ref().map(|next| {
            div()
                .min_w_0()
                .text_size(px(12.))
                .line_height(px(18.))
                .truncate()
                .child(next.title.clone())
        });
        // Over all of it, as it would be under the gradient else.
        let (over, down) = match filled {
            true => (white().opacity(0.1), black().opacity(0.15)),
            false => (theme::label().opacity(0.04), theme::label().opacity(0.08)),
        };
        let shade = div()
            .id("shade")
            .absolute()
            .inset(px(-1.))
            .rounded(theme::overlay_corner())
            .hover(move |shade| shade.bg(over))
            .active(move |shade| shade.bg(down));
        let face = div()
            .id(gpui::ElementId::Name(format!("tile-{}", self.id).into()))
            .relative()
            .size_full()
            .flex()
            // Only a card has one that is seen.
            .border_1()
            .border_color(transparent_black())
            .px(px(PADDING - 1.))
            .rounded(theme::overlay_corner())
            .map(|face| match filled {
                true => face.bg(shine(theme::deep(self.color))),
                false => theme::on_card(face),
            })
            .text_color(if filled { white() } else { theme::label() })
            .role(Role::Button)
            .aria_label(match &self.next {
                Some(next) => format!("{}, {}", self.title, next.full()),
                None => self.title.clone(),
            })
            .aria_selected(open)
            .on_click(move |_, window, cx| click(window, cx))
            .flex_col()
            .justify_between()
            .pt(px(6.))
            .pb(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(DISC))
                    .child(icon)
                    .children(count)
                    .children(when),
            )
            .child(match what {
                Some(what) => div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(2. * PADDING))
                    .child(title.flex_none().mr_0())
                    .child(what)
                    .into_any_element(),
                None => title.into_any_element(),
            })
            .child(shade);
        let hint = match &self.next {
            Some(next) => Some(next.full()),
            // What is all there need not be said again.
            None => self.is_cut(size, window).then(|| self.title.clone()),
        };
        let face = if let Some(hint) = hint {
            hinted_below(
                format!("tile-hint-{}", self.id),
                hint.into(),
                size,
                face,
            )
        } else {
            face.into_any_element()
        };
        // A card says it with its colour.
        let ring = (open && !card).then(|| {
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

/// Puts them where `places` has them.
pub fn grid(tiles: Vec<AnyElement>, places: Vec<Bounds<Pixels>>) -> impl IntoElement {
    let tiles = tiles.into_iter().zip(places).map(|(tile, place)| {
        div()
            .absolute()
            .left(place.origin.x)
            .top(place.origin.y)
            .w(place.size.width)
            .h(place.size.height)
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

    /// As many as there are, and where they end.
    fn of(count: usize, wide: bool) -> (Vec<Bounds<Pixels>>, Pixels) {
        let tile = |index: usize| Tile {
            id: index.to_string(),
            title: String::new(),
            icon: Icon::Today,
            color: Color::Red,
            own: None,
            count: None,
            counting: None,
            database: false,
            wide: wide && index == 0,
            next: None,
        };
        let tiles: Vec<Tile> = (0..count).map(tile).collect();
        (places(&tiles, 236.), px(height_of(&tiles) - AROUND))
    }

    #[test]
    fn two_go_beside_each_other_and_a_third_below() {
        let (places, end) = of(3, false);
        assert_eq!(places[0].left(), px(MARGIN));
        assert_eq!(places[1].right(), px(236. - MARGIN));
        assert_eq!(places[1].left() - places[0].right(), px(GAP));
        assert_eq!(places[2].left(), px(MARGIN));
        assert_eq!(places[2].bottom(), end);
        assert_eq!(of(4, false).1, end);
        assert_eq!(of(2, false).1, of(1, false).1);
    }

    #[test]
    fn a_wide_one_has_the_others_below_it() {
        let (places, end) = of(3, true);
        assert_eq!(places[0].left(), px(MARGIN));
        assert_eq!(places[0].right(), px(236. - MARGIN));
        assert_eq!(places[0].size.height, px(HEIGHT));
        assert_eq!(places[1].top(), places[0].bottom() + px(GAP));
        assert_eq!(places[2].top(), places[1].top());
        assert_eq!(places[2].bottom(), end);
        // One alone leaves no gap beside it.
        let (places, two) = of(2, true);
        assert_eq!(places[1].size.width, places[0].size.width);
        assert_eq!(two, end);
        assert_eq!(of(1, true).1, px(AROUND + HEIGHT));
    }
}
