//! Icons for lists, menus, tabs and the pane of pages.

use std::path::PathBuf;

use chrono::Datelike;
use gpui::{
    div, px, AnyElement, FontWeight, Hsla, IntoElement, ObjectFit, ParentElement, Pixels,
    Styled, StyledImage,
};
use quire_core::icon::Symbol;
use quire_core::store::{Node, Workspace};
use quire_core::Color;

use crate::pictures;
use crate::theme;

#[derive(Clone, Debug, PartialEq)]
pub enum Icon {
    Symbol(&'static str),
    /// A symbol that someone chose for a page, and its colour.
    Chosen(String, Option<Color>),
    Emoji(String),
    Picture(PathBuf),
    /// A letter or two, where no symbol says it better.
    Letters(&'static str),
    /// A disc in one of the colours that people can change.
    Dot(Color),
    /// A leaf of a calendar with the day of the month on it.
    Today,
}

/// The icon of a page, or the symbol that stands for one.
pub fn icon_of(node: &Node, workspace: &Workspace) -> Icon {
    match &node.look.icon {
        Some(icon) if icon.contains('/') => Icon::Picture(workspace.root().join(icon)),
        Some(icon) => match Symbol::parse(icon) {
            Some(Symbol { name, color }) => Icon::Chosen(name.to_owned(), color),
            None => Icon::Emoji(icon.clone()),
        },
        None if node.is_database() => Icon::Symbol("tablecells"),
        None => Icon::Symbol("doc.text"),
    }
}

/// Icon themes have a symbol for a calendar, but none with the day on it.
fn leaf(side: Pixels, color: Hsla) -> AnyElement {
    let day = crate::tiles::today().day().to_string();
    div()
        .size(side)
        .flex()
        .flex_none()
        .flex_col()
        .overflow_hidden()
        .rounded(side * 0.2)
        .border(px(1.5))
        .border_color(color)
        .child(div().flex_none().h(side * 0.16).bg(color))
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .text_size(side * 0.55)
                .line_height(side * 0.6)
                .font_weight(FontWeight::BOLD)
                .text_color(color)
                .child(day),
        )
        .into_any_element()
}

impl Icon {
    /// In the middle of a square, beside text in `color`.
    pub fn draw(&self, side: Pixels, color: Hsla) -> AnyElement {
        let square = div()
            .size(side)
            .flex()
            .flex_none()
            .items_center()
            .justify_center();
        match self {
            Self::Symbol(name) => square.child(theme::symbol_in(name, side, color)),
            Self::Chosen(name, own) => {
                let own = own.map_or(color, theme::ink);
                let known = crate::glyphs::has(name);
                let name = if known {
                    name
                } else {
                    "questionmark.square.dashed"
                };
                square.child(theme::symbol_chosen(name, side, own))
            }
            Self::Emoji(emoji) => {
                // Fonts for text have some of them too, but without colours.
                let font = match theme::emoji() {
                    Some(font) => square.font_family(font),
                    None => square,
                };
                font.text_size(side * 0.88)
                    .line_height(side)
                    .child(emoji.clone())
            }
            Self::Letters(letters) => square
                .text_size(side * 0.75)
                .line_height(side)
                .text_color(color)
                .font_weight(FontWeight::SEMIBOLD)
                .child(*letters),
            Self::Today => square.child(leaf(side * 0.9, color)),
            Self::Dot(own) => {
                square.child(div().size(side * 0.75).rounded_full().bg(theme::ink(*own)))
            }
            Self::Picture(path) => square.child(
                pictures::picture(path.clone())
                    .size(side)
                    .rounded(side * 0.19)
                    .object_fit(ObjectFit::Cover),
            ),
        }
        .into_any_element()
    }
}
