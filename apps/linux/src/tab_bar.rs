//! The tabs below the title bar, which can be dragged to other places. They are only there if there are several.

use std::cell::Cell;
use std::rc::Rc;

use crate::controls::tool;
use crate::float::measure;
use crate::ink::Icon;
use crate::menu::{menu_on, Menu};
use crate::theme;
use gpui::{
    div, prelude::*, px, AnyElement, App, Bounds, DragMoveEvent, Empty, IntoElement, MouseButton,
    Pixels, Role, SharedString, Window,
};

/// How high it is.
pub fn bar_height() -> Pixels {
    if theme::adwaita() {
        px(41.)
    } else {
        px(42.)
    }
}

const WIDEST: Pixels = px(260.);
const LEAST: Pixels = px(40.);
const ICON: Pixels = px(16.);
/// Narrower tabs have no room for a button that closes them.
const ROOMY: Pixels = px(96.);

#[derive(Clone, Debug, PartialEq)]
pub enum TabEvent {
    Show(usize),
    Close(usize),
    CloseOthers(usize),
    Move(usize, usize),
    /// The tab under the pointer, and where its middle is in the window.
    Hover(Option<(usize, f32)>),
    New,
}

#[derive(Clone, PartialEq)]
pub struct Face {
    /// Which tab it is, wherever that goes.
    pub key: u64,
    pub icon: Icon,
    pub title: String,
}

/// The tab that is being dragged, by its key.
struct Dragged(u64);

type Tell = Rc<dyn Fn(TabEvent, &mut Window, &mut App)>;

/// Where the tab `key` goes when the pointer is at `x`, over the tab `over`. Only once it is beyond the
/// middle of that, or two of different widths would change places for ever.
fn target(
    keys: &[u64],
    key: u64,
    over: usize,
    bounds: Bounds<Pixels>,
    x: Pixels,
) -> Option<(usize, usize)> {
    let from = keys.iter().position(|other| *other == key)?;
    let beyond = match from.cmp(&over) {
        std::cmp::Ordering::Less => x > bounds.center().x,
        std::cmp::Ordering::Greater => x < bounds.center().x,
        std::cmp::Ordering::Equal => false,
    };
    beyond.then_some((from, over))
}

/// How wide a tab was drawn last, for what there is room for in it.
#[derive(Default)]
struct Drawn(Rc<Cell<Option<Bounds<Pixels>>>>);

pub fn tab_bar(
    faces: Vec<Face>,
    shown: usize,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(TabEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let tell: Tell = Rc::new(tell);
    let keys: Rc<[u64]> = faces.iter().map(|face| face.key).collect();
    let several = faces.len() > 1;
    let tabs: Vec<_> = faces
        .into_iter()
        .enumerate()
        .map(|(index, face)| {
            tab(
                index,
                face,
                index == shown,
                several,
                &keys,
                &tell,
                window,
                cx,
            )
        })
        .collect();
    let plain = theme::adwaita();
    // Between two of which neither is shown.
    let tabs = tabs.into_iter().enumerate().flat_map(|(index, tab)| {
        let apart = index > 0 && index != shown && index != shown + 1;
        let color = if apart {
            theme::separator()
        } else {
            gpui::transparent_black()
        };
        let line = (plain && index > 0).then(|| {
            div()
                .flex_none()
                .w(px(1.))
                .h(px(22.))
                .bg(color)
                .into_any_element()
        });
        line.into_iter().chain([tab])
    });
    let new = tell.clone();
    let add = tool(
        "new-tab",
        "plus",
        crate::keys::hint("New tab", "NewTab"),
        true,
        move |window, cx| {
            new(TabEvent::New, window, cx);
        },
    );
    div()
        .flex()
        .flex_none()
        .w_full()
        .items_center()
        .gap(px(4.))
        .h(bar_height())
        .px(px(6.))
        .map(|bar| match plain {
            // It is one with the bar above it, and nearer to that.
            true => bar
                .pb(px(7.))
                .when(!window.is_window_active(), |bar| bar.opacity(0.5)),
            false => bar
                .bg(theme::bar())
                .border_b_1()
                .border_color(theme::separator()),
        })
        .child(
            div()
                .id("tabs")
                .flex()
                .flex_1()
                .gap(px(if plain { 2. } else { 4. }))
                .min_w_0()
                .items_center()
                .role(Role::TabList)
                .children(tabs),
        )
        .child(add)
}

#[allow(clippy::too_many_arguments)]
fn tab(
    index: usize,
    face: Face,
    open: bool,
    several: bool,
    all: &Rc<[u64]>,
    tell: &Tell,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = face.key;
    let place = window.use_keyed_state(("tab-place", key), cx, |_, _| Drawn::default());
    let place = place.read(cx).0.clone();
    let width = place.get().map_or(WIDEST, |bounds| bounds.size.width);
    let closes = several && (open || width >= ROOMY) && width >= px(64.);
    let plain = theme::adwaita();
    let ink = if open || plain {
        theme::label()
    } else {
        theme::secondary()
    };
    let telling = |event: TabEvent| {
        let tell = tell.clone();
        move |window: &mut Window, cx: &mut App| tell(event.clone(), window, cx)
    };
    let group = SharedString::from(format!("tab-{key}"));
    let (show, close, middle) = (
        telling(TabEvent::Show(index)),
        telling(TabEvent::Close(index)),
        telling(TabEvent::Close(index)),
    );
    let hover = tell.clone();
    let middle_of = place.clone();
    let mover = tell.clone();
    let order = all.clone();
    let cross = div()
        .id(("close-tab", key))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(24.))
        .h(px(24.))
        .rounded(if plain { px(12.) } else { theme::corner() })
        .role(Role::Button)
        .aria_label("Close tab")
        .when(!open, |cross| {
            cross
                .invisible()
                .group_hover(group.clone(), |cross| cross.visible())
        })
        .hover(|cross| cross.bg(theme::hover()))
        .active(|cross| cross.bg(theme::pressed()))
        // The tab is not to be shown first.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            close(window, cx);
        })
        .child(theme::symbol_in(
            "xmark",
            px(if plain { 16. } else { 12. }),
            if plain { ink } else { theme::secondary() },
        ));
    let body = div()
        .id(("tab", key))
        .group(group)
        .relative()
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(px(if plain { 34. } else { 32. }))
        .pl(px(if plain { 5. } else { 12. }))
        .pr(px(if plain { 5. } else { 6. }))
        .overflow_hidden()
        .rounded(theme::corner())
        .role(Role::Tab)
        .aria_label(face.title.clone())
        .aria_selected(open)
        .text_size(if plain {
            crate::controls::text()
        } else {
            px(13.)
        })
        .line_height(px(18.))
        .text_color(ink)
        .when(open, |tab| {
            tab.bg(if plain {
                theme::label().opacity(0.1)
            } else {
                theme::pressed()
            })
        })
        .when(!open, |tab| tab.hover(|tab| tab.bg(theme::hover())))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| show(window, cx))
        .when(several, |tab| {
            tab.on_mouse_up(MouseButton::Middle, move |_, window, cx| middle(window, cx))
        })
        .on_hover(move |over, window, cx| {
            let middle = middle_of.get().map_or(px(0.), |bounds| bounds.center().x);
            let over = over.then_some((index, middle.into()));
            hover(TabEvent::Hover(over), window, cx);
        })
        .on_drag(Dragged(key), |_, _, _, cx| cx.new(|_| Empty))
        .on_drag_move::<Dragged>(move |event: &DragMoveEvent<Dragged>, window, cx| {
            let at = event.event.position;
            if !event.bounds.contains(&at) {
                return;
            }
            let key = event.drag(cx).0;
            if let Some((from, to)) = target(&order, key, index, event.bounds, at.x) {
                mover(TabEvent::Move(from, to), window, cx);
            }
        })
        .child(measure(place))
        .map(|tab| {
            let icon = div().flex_none().child(face.icon.draw(ICON, ink));
            let title = div()
                .min_w_0()
                .truncate()
                .child(SharedString::from(face.title));
            if !plain {
                return tab
                    .child(icon)
                    .child(title.flex_1())
                    .when(closes, |tab| tab.child(cross));
            }
            // In the middle of the tab, so there is as much at its other end as the cross takes.
            let both = div()
                .flex()
                .flex_1()
                .min_w_0()
                .justify_center()
                .items_center()
                .gap(px(6.));
            tab.when(closes, |tab| tab.child(div().flex_none().w(px(24.))))
                .child(both.child(icon).child(title))
                .when(closes, |tab| tab.child(cross))
        });
    let picks = tell.clone();
    let menu = move |_: &App| {
        Menu::new()
            .item("New Tab", "plus", TabEvent::New)
            .when(several, |menu| {
                menu.separator()
                    .item("Close Tab", "xmark", TabEvent::Close(index))
                    .item("Close Other Tabs", "", TabEvent::CloseOthers(index))
            })
    };
    let body = menu_on(("tab-menu", key), body, menu, move |event, window, cx| {
        picks(event.clone(), window, cx)
    });
    div().flex_1().min_w(LEAST).child(body).into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn a_tab_moves_once_it_is_over_half_of_another() {
        let keys = [7, 8, 9];
        let bounds = Bounds::new(point(px(100.), px(0.)), size(px(100.), px(36.)));
        assert_eq!(target(&keys, 7, 1, bounds, px(120.)), None);
        assert_eq!(target(&keys, 7, 1, bounds, px(160.)), Some((0, 1)));
        assert_eq!(target(&keys, 9, 1, bounds, px(160.)), None);
        assert_eq!(target(&keys, 9, 1, bounds, px(120.)), Some((2, 1)));
        assert_eq!(target(&keys, 8, 1, bounds, px(120.)), None);
        assert_eq!(target(&keys, 1, 1, bounds, px(120.)), None);
    }
}
