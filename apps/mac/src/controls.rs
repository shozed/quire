//! The controls of AppKit, under the names that the shared files have for them.

use gpui::{
    Div, ElementId, FontWeight, IntoElement, Pixels, ScrollHandle, SharedString, Stateful, div,
    prelude::*, px,
};
use native_gpui::{ControlSize, native_scroll_bars};
pub use native_gpui::{NativeButton as Button, native_button as button};

use crate::theme;

/// A button for what comes up over a cell, or stands in a line of others.
pub fn small_button(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Button {
    button(id, title.into()).control_size(ControlSize::Small)
}

/// The same button, which can be pressed only if there is something to do.
pub fn when_useful(button: Button, useful: bool) -> Button {
    button.enabled(useful)
}

/// The bar at the right of what is scrolled, over it. It begins at `top`, as behind the toolbar AppKit would lay
/// a strip over the page for it.
pub fn scroll_bar_below(id: &'static str, scroll: &ScrollHandle, top: Pixels) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .top(top)
        .child(native_scroll_bars(id).vertical(scroll))
}

/// What a page is made with, in the accent colour.
pub fn new_button(id: &'static str, title: &'static str) -> Stateful<Div> {
    new_frame()
        .id(id)
        .px(px(11.))
        .py(px(4.))
        .cursor(gpui::CursorStyle::PointingHand)
        .hover(|style| style.opacity(0.88))
        .child(title)
}

/// The same for a button of two halves.
pub fn new_frame() -> Div {
    div()
        .flex()
        .flex_none()
        .rounded_full()
        .bg(theme::accent())
        .text_color(gpui::white())
        .font_weight(FontWeight::MEDIUM)
}

/// The left half, or the right one, or all of it if it is both.
pub fn new_half(id: &'static str, left: bool, right: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .h_full()
        .py(px(4.))
        .cursor(gpui::CursorStyle::PointingHand)
        .hover(|style| style.bg(gpui::white().opacity(0.14)))
        // Each half has its own round end, as that of the whole does not cut it off.
        .when(left, |half| half.rounded_l_full())
        .when(right, |half| half.rounded_r_full())
}

/// Between the halves, and in the right one.
pub fn new_line() -> Div {
    div().w(px(1.)).my(px(6.)).bg(gpui::white().opacity(0.35))
}

pub fn new_arrow() -> Div {
    div()
        .pl(px(6.))
        .pr(px(9.))
        .child(theme::symbol_white("chevron.down", px(9.)))
}

/// How the keys of a command are shown where they can be changed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShortcutKind {
    Usual,
    /// It has none.
    Nothing,
    /// New ones are to be pressed.
    Listening,
}

/// The keys of a command, to be clicked for others.
pub fn shortcut_button(
    index: usize,
    title: &str,
    keys: String,
    kind: ShortcutKind,
) -> Stateful<Div> {
    let listening = kind == ShortcutKind::Listening;
    div()
        .id(("keys", index))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .min_w(px(92.))
        .h(px(24.))
        .px(px(9.))
        .rounded(px(6.))
        .border_1()
        .border_color(if listening {
            theme::accent()
        } else {
            theme::separator()
        })
        .text_color(match kind {
            ShortcutKind::Listening => theme::accent(),
            ShortcutKind::Nothing => theme::tertiary(),
            ShortcutKind::Usual => theme::label(),
        })
        .when(!listening, |chip| {
            chip.hover(|chip| chip.bg(theme::hover()))
        })
        .role(gpui::Role::Button)
        .aria_label(SharedString::from(format!("{title}, {keys}")))
        .child(keys)
}
