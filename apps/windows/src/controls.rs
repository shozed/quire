//! The controls of WinUI, as far as this app needs them in a way of its own.

use gpui::{
    div, prelude::*, px, AnyElement, App, Bounds, ElementId, Entity, Focusable, FontWeight,
    IntoElement, Pixels, ScrollHandle, SharedString, Window,
};
use gpui_winui::common::animated_visual::{icon as moving_icon, state_name};
use gpui_winui::common::animated_visuals::GLOBAL_NAVIGATION_BUTTON;
use gpui_winui::common::pointer::{pointer_state, track_pointer};
use gpui_winui::theme::keys;
pub use gpui_winui::Button;
use gpui_winui::{
    ScrollBar, SelectorBar, SelectorBarItem, ToolTip, ToolTipPlacement, ToolTipService,
};

use crate::field::Field;
use crate::float::{self, SurfaceAnchor};
use crate::line::Look;
use crate::menu::MenuEntry;
use crate::theme::{self, SystemColor};

/// What text in controls is set in.
pub fn text() -> Pixels {
    px(14.)
}

const FIELD: Pixels = px(32.);

pub fn button(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Button {
    Button::new(id).content(title.into())
}

/// The look of what is typed into a text box.
pub fn field_look() -> Look {
    Look {
        line_height: px(20.),
        ..Look::new(text())
    }
}

/// A text box as those of WinUI, around a field with `field_look`. A magnifying glass says that it is to
/// look for something.
pub fn text_box(
    field: &Entity<Field>,
    search: bool,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let handle = field.focus_handle(cx);
    let focused = handle.is_focused(window);
    let (fill, line) = if focused {
        (keys::TEXT_CONTROL_BACKGROUND_FOCUSED, theme::accent())
    } else {
        (
            keys::TEXT_CONTROL_BACKGROUND,
            theme::key(keys::CONTROL_STRONG_STROKE_COLOR_DEFAULT),
        )
    };
    let under = div()
        .absolute()
        .left_0()
        .right_0()
        .bottom_0()
        .h(px(if focused { 2. } else { 1. }))
        .bg(line);
    div()
        .id(("text-box", field.entity_id()))
        .relative()
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(FIELD)
        .px(px(11.))
        .rounded(theme::corner())
        .overflow_hidden()
        .bg(theme::key(fill))
        .border_1()
        .border_color(theme::key(keys::CONTROL_STROKE_COLOR_DEFAULT))
        .when(!focused, |shape| {
            shape.hover(|shape| shape.bg(theme::key(keys::CONTROL_FILL_COLOR_SECONDARY)))
        })
        .cursor(gpui::CursorStyle::IBeam)
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            window.focus(&handle, cx);
            window.prevent_default();
        })
        .when(search, |shape| {
            shape.child(theme::symbol(
                "magnifyingglass",
                px(14.),
                SystemColor::SecondaryLabel,
            ))
        })
        .child(div().flex_1().min_w_0().child(field.clone()))
        .child(under)
}

/// A button that says what is chosen, and opens a menu to choose something else.
pub fn drop_down(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    enabled: bool,
    place: &SurfaceAnchor,
    entries: impl Fn(&App) -> Vec<MenuEntry> + 'static,
    act: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let ink = if enabled {
        theme::label()
    } else {
        theme::key(keys::TEXT_FILL_COLOR_DISABLED)
    };
    let anchor = place.clone();
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(FIELD)
        .px(px(11.))
        .rounded(theme::corner())
        .bg(theme::key(keys::CONTROL_FILL_COLOR_DEFAULT))
        .border_1()
        .border_color(theme::key(keys::CONTROL_STROKE_COLOR_DEFAULT))
        .text_size(text())
        .line_height(px(20.))
        .text_color(ink)
        .child(div().flex_1().min_w_0().truncate().child(title.into()))
        .child(theme::symbol_in(
            "chevron.down",
            px(12.),
            theme::secondary(),
        ))
        .when(enabled, |button| {
            button
                .hover(|button| button.bg(theme::key(keys::CONTROL_FILL_COLOR_SECONDARY)))
                .active(|button| button.bg(theme::key(keys::CONTROL_FILL_COLOR_TERTIARY)))
                .on_click(move |_, window, cx| {
                    let bounds: Bounds<Pixels> = anchor.bounds().unwrap_or_default();
                    float::open_menu_below(entries(cx), bounds, window, cx, act.clone());
                })
        });
    div().w_full().child(float::anchor(place, button))
}

/// A button that is only a symbol, with word of what it does for whoever rests on it.
pub fn tool(
    id: &'static str,
    symbol: &str,
    hint: impl Into<SharedString>,
    enabled: bool,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let hint = hint.into();
    let ink = if enabled {
        theme::label()
    } else {
        theme::key(keys::TEXT_FILL_COLOR_DISABLED)
    };
    let button = tool_shape(id, &hint, enabled, act).child(theme::symbol_in(symbol, px(16.), ink));
    ToolTipService::new((id, 0_usize), ToolTip::new(hint), button).into_any_element()
}

/// The button with the three lines that opens and closes the pane. They draw together while it is pressed.
pub fn pane_button(
    id: &'static str,
    hint: impl Into<SharedString>,
    act: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let hint = hint.into();
    let pointer = pointer_state((id, 1_usize), window, cx);
    let state = state_name(pointer.read(cx).common_state(false));
    let lines = moving_icon(
        (id, 2_usize),
        &GLOBAL_NAVIGATION_BUTTON,
        state,
        16.,
        window,
        cx,
    );
    let button = tool_shape(id, &hint, true, act)
        .text_color(theme::label())
        .child(lines);
    let button = track_pointer(button, &pointer);
    ToolTipService::new((id, 0_usize), ToolTip::new(hint), button).into_any_element()
}

fn tool_shape(
    id: &'static str,
    hint: &SharedString,
    enabled: bool,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(32.))
        .rounded(theme::corner())
        .role(gpui::Role::Button)
        .aria_label(hint.clone())
        .when(enabled, |button| {
            button
                .hover(|button| button.bg(theme::hover()))
                .active(|button| button.bg(theme::pressed()))
                .on_click(move |_, window, cx| act(window, cx))
        })
}

/// The bar at the right of what is scrolled, over it.
pub fn scroll_bar(id: &'static str, scroll: &ScrollHandle) -> impl IntoElement {
    // Only once it is laid out is it known whether there is anything to scroll to.
    let needed = |scroll: &ScrollHandle| scroll.max_offset().y > px(1.);
    let shown = needed(scroll);
    let later = scroll.clone();
    let check = gpui::canvas(
        move |_, window, _| {
            if needed(&later) != shown {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    );
    div()
        .absolute()
        .top_0()
        .right_0()
        .bottom_0()
        .child(check.size_0())
        .when(shown, |side| side.child(ScrollBar::vertical(id, scroll)))
}

pub fn strong(title: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(text())
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(title.into())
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

/// The same for a button of two halves.
pub fn new_frame() -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .rounded(theme::corner())
        .bg(theme::accent())
        .text_color(theme::on_accent())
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

pub fn new_arrow() -> gpui::Div {
    div()
        .pl(px(6.))
        .pr(px(9.))
        .child(theme::symbol_white("chevron.down", px(9.)))
}

/// The same button, which can be pressed only if there is something to do.
pub fn when_useful(button: Button, useful: bool) -> Button {
    button.disabled(!useful)
}

/// A button for what comes up over a cell, or stands in a line of others.
pub fn small_button(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Button {
    button(id, title)
}

/// The bar at the right of what is scrolled, over it. There is nothing at its top that it has to keep clear of.
pub fn scroll_bar_below(id: &'static str, scroll: &ScrollHandle, _: Pixels) -> impl IntoElement {
    scroll_bar(id, scroll)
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
pub fn shortcut_button(index: usize, _: &str, keys: String, kind: ShortcutKind) -> Button {
    let keys = button(("keys", index), keys);
    if kind == ShortcutKind::Listening {
        keys.accent()
    } else {
        keys
    }
}

/// Something with a word of what it is.
pub fn hinted(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on: gpui::Stateful<gpui::Div>,
) -> AnyElement {
    ToolTipService::new(id, ToolTip::new(text.into()), on).into_any_element()
}

/// The same for something of `size`, below which it is to be. By the pointer it would be in the corner of the window
/// until that has moved.
pub fn hinted_below(
    id: String,
    text: SharedString,
    size: gpui::Size<Pixels>,
    on: gpui::Stateful<gpui::Div>,
) -> AnyElement {
    let own = Bounds::new(gpui::Point::default(), size);
    let hint = ToolTip::new(text)
        .placement(ToolTipPlacement::Bottom)
        .placement_rect(own);
    // What the service puts around it is only as large as what is in it.
    let on = on.w(size.width).h(size.height);
    ToolTipService::new(ElementId::Name(id.into()), hint, on).into_any_element()
}

/// A few things of which one is chosen, side by side.
pub fn choice(
    id: &'static str,
    titles: &[&'static str],
    chosen: usize,
    act: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let bar = titles.iter().fold(SelectorBar::new(id), |bar, title| {
        bar.item(SelectorBarItem::new(*title))
    });
    bar.selected_index(Some(chosen)).on_selection_changed(act)
}
