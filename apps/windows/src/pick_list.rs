//! A list to pick from that floats over the page: beside the caret it looks like a menu, and under a
//! field to search in it looks like the search of Windows.
//!
//! It never takes the keys: those stay with the text that narrows the list, so it cannot be one of the
//! menus of the window.

use std::rc::Rc;

use gpui::{
    App, Bounds, Entity, IntoElement, MouseButton, Pixels, RenderOnce, ScrollHandle, Window, div, point,
    prelude::*, px, size,
};

use crate::float::card;
use crate::ink::Icon;
use crate::theme;

/// Between a line that parts two groups and the rows beside it.
const APART: f32 = 4.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dress {
    /// As the menus of the window.
    Menu,
    /// The same with room above it, which the caller fills.
    Headed,
    /// With room for a field. The caller puts that over the top of it.
    Search {
        /// The symbol in front of the field.
        symbol: &'static str,
    },
}

/// Those of WinUI for a menu and for a list of suggestions.
struct Sizes {
    /// Above the list, for the field.
    head: f32,
    /// From the edge to what marks the chosen row.
    inset: f32,
    /// From there to the icon.
    pad: f32,
    row: f32,
    /// A row with a second line.
    tall: f32,
    icon: f32,
    gap: f32,
    text: f32,
    small: f32,
}

const MENU: Sizes = Sizes {
    head: 0.,
    inset: 4.,
    pad: 11.,
    row: 32.,
    tall: 48.,
    icon: 16.,
    gap: 12.,
    text: 14.,
    small: 12.,
};

const HEADED: Sizes = Sizes { head: 48., ..MENU };

const SEARCH: Sizes = Sizes {
    head: 52.,
    inset: 6.,
    pad: 12.,
    row: 40.,
    tall: 56.,
    icon: 18.,
    gap: 14.,
    text: 14.,
    small: 12.,
};

/// Where the field is in the head of a list to search in.
pub const FIELD_LEFT: f32 = SEARCH.inset + SEARCH.pad + SEARCH.icon + SEARCH.gap;
pub const HEAD: f32 = SEARCH.head;
/// How high the room above a menu is.
pub const ROOM: f32 = HEADED.head;

impl Dress {
    fn sizes(self) -> &'static Sizes {
        match self {
            Self::Menu => &MENU,
            Self::Headed => &HEADED,
            Self::Search { .. } => &SEARCH,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub icon: Icon,
    pub title: String,
    /// At the end of the row, where a menu has its shortcuts.
    pub detail: String,
    /// On a second line.
    pub below: String,
    /// Whether a line parts it from the row before.
    pub apart: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub dress: Dress,
    pub rows: Vec<Row>,
    pub chosen: usize,
    /// What it says without any rows.
    pub none: &'static str,
}

impl List {
    /// Where each row is from the top, and how high it is.
    fn spans(&self) -> Vec<(f32, f32)> {
        let sizes = self.dress.sizes();
        let mut top = sizes.inset;
        let span = |row: &Row| {
            if row.apart {
                top += 2. * APART + 1.;
            }
            let height = if row.below.is_empty() { sizes.row } else { sizes.tall };
            top += height;
            (top - height, height)
        };
        self.rows.iter().map(span).collect()
    }

    /// How high the rows are together, with the room above and below.
    fn length(&self) -> f32 {
        let sizes = self.dress.sizes();
        let end = self.spans().last().map(|(top, height)| top + height);
        end.unwrap_or(sizes.inset + sizes.row) + sizes.inset
    }

    /// Where a row is in all of it, if nothing is scrolled.
    pub fn row_in(&self, within: Bounds<Pixels>, index: usize) -> Bounds<Pixels> {
        let head = self.dress.sizes().head;
        let (top, height) = self.spans().get(index).copied().unwrap_or_default();
        let origin = within.origin + point(px(0.), px(head + top));
        Bounds::new(origin, size(within.size.width, px(height)))
    }

    /// How high all of it is, if there is room for that.
    pub fn height(&self) -> f32 {
        self.dress.sizes().head + self.length()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ListEvent {
    /// The pointer came to a row, which is chosen now.
    Over(usize),
    Pick(usize),
}

type Tell = Rc<dyn Fn(&ListEvent, &mut Window, &mut App)>;

/// As large as what it is in. A list that is higher than that scrolls.
pub fn pick_list(
    list: List,
    tell: impl Fn(&ListEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    PickList { list, tell: Rc::new(tell) }
}

#[derive(IntoElement)]
struct PickList {
    list: List,
    tell: Tell,
}

/// What stays from one time it is drawn to the next.
#[derive(Default)]
struct Kept {
    scroll: ScrollHandle,
    /// What was shown last.
    rows: Vec<Row>,
    chosen: usize,
    /// The row that was chosen with the pointer last. That is not to scroll away from under it.
    pointed: Option<usize>,
}

impl RenderOnce for PickList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { list, tell } = self;
        let kept = window.use_keyed_state("pick-list-kept", cx, |_, _| Kept::default());
        let scroll = kept.update(cx, |kept, _| {
            let other = kept.rows != list.rows;
            if (other || kept.chosen != list.chosen) && kept.pointed.take() != Some(list.chosen) {
                kept.scroll.scroll_to_item(list.chosen);
            }
            if other {
                kept.rows.clone_from(&list.rows);
            }
            kept.chosen = list.chosen;
            kept.scroll.clone()
        });
        let sizes = list.dress.sizes();
        let head = match list.dress {
            Dress::Menu => None,
            Dress::Headed => Some(
                div().flex_none().h(px(sizes.head)).border_b_1().border_color(theme::separator()),
            ),
            Dress::Search { symbol } => Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(sizes.head))
                    .pl(px(sizes.inset + sizes.pad))
                    .border_b_1()
                    .border_color(theme::separator())
                    .child(theme::symbol_in(symbol, px(sizes.icon), theme::secondary())),
            ),
        };
        let none = list.rows.is_empty().then(|| {
            div()
                .flex()
                .items_center()
                .h(px(sizes.row))
                .px(px(sizes.pad))
                .text_color(theme::secondary())
                .child(list.none)
        });
        let rows = list.rows.iter().enumerate().map(|(index, row)| {
            draw_row(row, list.dress, index, index == list.chosen, &kept, &tell)
        });
        let rows = div()
            .id("pick-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .p(px(sizes.inset))
            .children(none)
            .children(rows);
        card()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .text_size(px(sizes.text))
            .line_height(px(20.))
            .text_color(theme::label())
            // The page under it would take the keys on getting a click.
            .on_any_mouse_down(|_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .children(head)
            .child(rows)
    }
}

fn draw_row(
    row: &Row,
    dress: Dress,
    index: usize,
    chosen: bool,
    kept: &Entity<Kept>,
    tell: &Tell,
) -> impl IntoElement {
    let sizes = dress.sizes();
    let faint = theme::secondary();
    let small = |text: &str| {
        div().text_size(px(sizes.small)).line_height(px(16.)).text_color(faint).truncate().child(text.to_owned())
    };
    let first = div()
        .flex()
        .items_center()
        .gap(px(2. * sizes.gap))
        .child(div().flex_1().min_w(gpui::relative(0.4)).truncate().child(row.title.clone()))
        .when(!row.detail.is_empty(), |line| line.child(small(&row.detail)));
    let text = div()
        .flex_1()
        .min_w_0()
        .child(first)
        .when(!row.below.is_empty(), |text| text.child(small(&row.below)));
    let height = if row.below.is_empty() { sizes.row } else { sizes.tall };
    let (over, pick) = (tell.clone(), tell.clone());
    let kept = kept.clone();
    // Not when it is entered, as a list that opens under the pointer was not pointed at.
    let slot = div()
        .id(index)
        .role(gpui::Role::ListItem)
        .aria_label(row.title.clone())
        .flex()
        .items_center()
        .gap(px(sizes.gap))
        .h(px(height))
        .px(px(sizes.pad))
        .rounded(theme::CORNER)
        .when(chosen, |slot| slot.bg(theme::hover()))
        .child(row.icon.draw(px(sizes.icon), theme::label()))
        .child(text)
        .on_mouse_move(move |_, window, cx| {
            if !chosen {
                kept.update(cx, |kept, _| kept.pointed = Some(index));
                over(&ListEvent::Over(index), window, cx);
            }
        })
        // As in a menu, what counts is where the button is let go.
        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            pick(&ListEvent::Pick(index), window, cx);
        });
    let line = row.apart.then(|| {
        div().h(px(1.)).mx(px(-sizes.inset)).my(px(APART)).bg(theme::separator())
    });
    div().flex_none().children(line).child(slot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(below: &str, apart: bool) -> Row {
        Row {
            icon: Icon::Symbol("doc"),
            title: "Title".into(),
            detail: String::new(),
            below: below.into(),
            apart,
        }
    }

    #[test]
    fn rows_follow_one_another_with_room_for_lines_and_groups() {
        let rows = vec![row("", false), row("More", false), row("", true)];
        let list = List { dress: Dress::Menu, rows, chosen: 0, none: "" };
        assert_eq!(list.spans(), [(4., 32.), (36., 48.), (93., 32.)]);
        assert_eq!(list.height(), 129.);
    }

    #[test]
    fn without_rows_there_is_room_to_say_so() {
        let dress = Dress::Search { symbol: "magnifyingglass" };
        let list = List { dress, rows: Vec::new(), chosen: 0, none: "Nothing found" };
        assert_eq!(list.height(), 52. + 6. + 40. + 6.);
    }
}
