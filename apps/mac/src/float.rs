//! What floats over a page, under the names that the shared files have for it. It is of AppKit, all but `card`.

use gpui::{App, Bounds, Pixels, div, point, prelude::*, px};
use native_gpui::MenuEntry;
pub use native_gpui::{SurfaceAnchor, native_anchor as anchor};

use crate::{drop_down, theme};

/// What something floats on that is drawn within a page, rounded and shaded as the system's menus are.
pub fn card() -> gpui::Div {
    let shade = |y: f32, blur: f32, dark: f32| gpui::BoxShadow {
        color: gpui::black().opacity(dark),
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset: false,
    };
    div()
        .occlude()
        .rounded(px(13.))
        .bg(theme::raised())
        .border_1()
        .border_color(theme::separator())
        .shadow(vec![shade(8., 28., 0.2), shade(1., 3., 0.1)])
}

/// What buttons over a picture stand on, which is nothing here.
pub fn plate_on_picture() -> gpui::Div {
    div().flex().gap_2()
}

/// Opens a menu below something, as a button does that has one. `act` is told the place of what is picked among
/// `entries`, counted depth first with separators and submenus.
pub fn open_menu_below(
    entries: Vec<MenuEntry>,
    button: Bounds<Pixels>,
    window: &mut gpui::Window,
    cx: &mut App,
    act: impl Fn(usize, &mut gpui::Window, &mut App) + 'static,
) {
    open(window, cx, move || drop_down::ask(&entries, button), act);
}

/// The same where the pointer is.
pub fn open_menu_here(
    entries: Vec<MenuEntry>,
    window: &mut gpui::Window,
    cx: &mut App,
    act: impl Fn(usize, &mut gpui::Window, &mut App) + 'static,
) {
    open(window, cx, move || drop_down::ask_here(&entries), act);
}

/// AppKit goes on with the app while a menu is open, so nothing may be borrowed then.
fn open(
    window: &mut gpui::Window,
    cx: &mut App,
    ask: impl FnOnce() -> Option<usize> + 'static,
    act: impl Fn(usize, &mut gpui::Window, &mut App) + 'static,
) {
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        if let Some(row) = ask() {
            window.update(cx, |_, window, cx| act(row, window, cx)).ok();
        }
    })
    .detach();
}
