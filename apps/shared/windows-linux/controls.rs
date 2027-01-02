//! The controls that are the same on Windows and on Linux.

use super::*;

/// The look of what is typed into a text box.
pub fn field_look() -> Look {
    Look {
        line_height: px(20.),
        ..Look::new(text())
    }
}

/// What a page is made with, in the accent colour.
pub fn new_button(id: &'static str, title: &'static str) -> gpui::Stateful<gpui::Div> {
    new_frame()
        .id(id)
        .px(px(12.))
        .py(px(5.))
        .hover(|style| style.opacity(0.9))
        .child(title)
}

/// The left half, or the right one, or all of it if it is both.
pub fn new_half(id: &'static str, left: bool, right: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        // Given to both, as what the menu puts around its half does not pass on that of the whole.
        .h(px(30.))
        .hover(|style| style.bg(theme::on_accent().opacity(0.1)))
        // Each half has its own corners, as those of the whole do not cut it off.
        .when(left, |half| half.rounded_l(theme::corner()))
        .when(right, |half| half.rounded_r(theme::corner()))
}

/// Between the halves, and in the right one.
pub fn new_line() -> gpui::Div {
    div()
        .w(px(1.))
        .my(px(6.))
        .bg(theme::on_accent().opacity(0.3))
}
