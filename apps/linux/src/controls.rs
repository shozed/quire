//! The controls of the desktop, as far as this app needs them in a way of its own.

use gpui::{
    div, prelude::*, px, AnyElement, AnyView, App, Bounds, ClickEvent, Decorations, ElementId,
    Entity, Focusable, FontWeight, Hsla, IntoElement, MouseButton, Pixels, ScrollHandle,
    SharedString, Window, WindowButton, WindowButtonLayout,
};
use gpui_component::button::{Button as Plain, ButtonVariants};
use gpui_component::scroll::Scrollbar;
use gpui_component::switch::Switch;
use gpui_component::tooltip::Tooltip;
use gpui_component::{Disableable, TitleBar};

use crate::field::Field;
use crate::float::{self, Layer, SurfaceAnchor};
use crate::line::Look;
use crate::menu::MenuEntry;
use crate::theme::{self, SystemColor};

/// What text in controls is set in: as GNOME has it, 11 points.
pub fn text() -> Pixels {
    if theme::adwaita() {
        px(14.5)
    } else {
        px(14.)
    }
}

const FIELD: Pixels = px(34.);
/// What the buttons of the window take at most.
pub const WINDOW_BUTTONS: Pixels = px(120.);

type Act = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Usual,
    /// What is suggested, in the accent colour.
    Primary,
    /// What cannot be undone.
    Danger,
}

/// A button with a title.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    title: SharedString,
    kind: Kind,
    off: bool,
    wide: bool,
    round: bool,
    act: Option<Act>,
}

pub fn button(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Button {
    let (id, title) = (id.into(), title.into());
    Button {
        id,
        title,
        kind: Kind::Usual,
        off: false,
        wide: false,
        round: false,
        act: None,
    }
}

impl Button {
    pub fn primary(self) -> Self {
        Self {
            kind: Kind::Primary,
            ..self
        }
    }

    pub fn danger(self) -> Self {
        Self {
            kind: Kind::Danger,
            ..self
        }
    }

    pub fn disabled(self, off: bool) -> Self {
        Self { off, ..self }
    }

    /// As wide as there is room for, as in a dialog.
    pub fn wide(self) -> Self {
        Self { wide: true, ..self }
    }

    /// The one thing to do on a screen, which is larger and round on GNOME.
    pub fn round(self) -> Self {
        Self {
            round: true,
            ..self
        }
    }

    pub fn on_click(self, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self {
            act: Some(Box::new(act)),
            ..self
        }
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if !theme::adwaita() {
            let button = Plain::new(self.id).label(self.title).disabled(self.off);
            let button = match self.kind {
                Kind::Usual => button,
                Kind::Primary => button.primary(),
                Kind::Danger => button.danger(),
            };
            let button = button.when(self.wide, |button| button.w_full());
            return button
                .when_some(self.act, |button, act| button.on_click(act))
                .into_any_element();
        }
        let (fill, over, down, ink) = match self.kind {
            Kind::Usual => fills(theme::label()),
            Kind::Primary => {
                let (fill, white) = (theme::accent(), gpui::white());
                (
                    fill,
                    fill.blend(white.opacity(0.1)),
                    fill.blend(gpui::black().opacity(0.2)),
                    theme::on_accent(),
                )
            }
            Kind::Danger => {
                let ink = theme::alarm();
                (ink.opacity(0.15), ink.opacity(0.2), ink.opacity(0.35), ink)
            }
        };
        let off = self.off;
        div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(FIELD)
            .px(px(17.))
            .rounded(theme::corner())
            .when(self.wide, |button| {
                button.w_full().h(px(44.)).px(px(12.)).rounded(px(12.))
            })
            .when(self.round, |button| {
                button.h(px(44.)).px(px(32.)).rounded_full()
            })
            .bg(fill)
            .text_size(text())
            .line_height(px(20.))
            .font_weight(FontWeight::BOLD)
            .text_color(ink)
            .whitespace_nowrap()
            .role(gpui::Role::Button)
            .aria_label(self.title.clone())
            .when(off, |button| button.opacity(0.5))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .when(!off, |button| {
                button
                    .tab_index(0)
                    .focus_visible(|button| {
                        button.border_2().border_color(theme::accent().opacity(0.5))
                    })
                    .hover(move |button| button.bg(over))
                    .active(move |button| button.bg(down))
                    .when_some(self.act, |button, act| button.on_click(act))
            })
            .child(div().truncate().child(self.title))
            .into_any_element()
    }
}

/// Behind something grey to press: as it is, with the pointer over it, and pressed.
fn fills(ink: Hsla) -> (Hsla, Hsla, Hsla, Hsla) {
    (ink.opacity(0.1), ink.opacity(0.15), ink.opacity(0.3), ink)
}

/// The dark label of GNOME.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().pt(px(18.)).pl(px(4.)).child(
            div()
                .px(px(10.))
                .py(px(6.))
                .rounded(theme::corner())
                .bg(gpui::black().opacity(0.8))
                .border_1()
                .border_color(gpui::white().opacity(0.1))
                .font_family(theme::font())
                .text_size(text())
                .line_height(px(20.))
                .text_color(gpui::white())
                .child(self.0.clone()),
        )
    }
}

/// Word of what something is, for `.tooltip`.
pub fn hint(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |window, cx| {
        // It would be over the menu that the button has opened meanwhile.
        if Layer::of(window, cx).read(cx).has_menu() {
            return cx.new(|_| gpui::Empty).into();
        }
        if theme::adwaita() {
            return cx.new(|_| Tip(text.clone())).into();
        }
        Tooltip::new(text.clone()).build(window, cx)
    }
}

/// The look of what is typed into a text box.
pub fn field_look() -> Look {
    Look {
        line_height: px(20.),
        ..Look::new(text())
    }
}

/// A text box around a field with `field_look`. A magnifying glass says that it is to look for something.
pub fn text_box(
    field: &Entity<Field>,
    search: bool,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let handle = field.focus_handle(cx);
    let focused = handle.is_focused(window);
    let ring = if theme::adwaita() {
        theme::accent().opacity(0.5)
    } else {
        theme::accent()
    };
    div()
        .id(("text-box", field.entity_id()))
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(FIELD)
        .px(px(9.))
        .rounded(theme::corner())
        .overflow_hidden()
        .bg(theme::field())
        // The ring is as wide with and without the keys, so that nothing moves.
        .border_2()
        .border_color(if focused {
            ring
        } else {
            gpui::transparent_black()
        })
        .when(!focused && !theme::adwaita(), |shape| {
            shape.border_1().px(px(10.)).border_color(theme::stroke())
        })
        .cursor(gpui::CursorStyle::IBeam)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            window.focus(&handle, cx);
            window.prevent_default();
        })
        .when(search, |shape| {
            shape.child(theme::symbol(
                "magnifyingglass",
                px(16.),
                SystemColor::SecondaryLabel,
            ))
        })
        .child(div().flex_1().min_w_0().child(field.clone()))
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
        theme::disabled()
    };
    let anchor = place.clone();
    let plain = theme::adwaita();
    let button = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(FIELD)
        .px(px(10.))
        .rounded(theme::corner())
        .map(|button| match plain {
            true => button
                .bg(theme::label().opacity(0.1))
                .font_weight(FontWeight::BOLD),
            false => button
                .bg(theme::hover())
                .border_1()
                .border_color(theme::stroke()),
        })
        .role(gpui::Role::ComboBox)
        .text_size(text())
        .line_height(px(20.))
        .text_color(ink)
        .child(div().flex_1().min_w_0().truncate().child(title.into()))
        .child(theme::symbol_in("chevron.down", px(14.), ink))
        // A field beside it keeps the keys.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .when(enabled, |button| {
            button
                .hover(|button| {
                    button.bg(theme::label().opacity(if theme::adwaita() { 0.15 } else { 0.12 }))
                })
                .active(|button| {
                    button.bg(theme::label().opacity(if theme::adwaita() { 0.3 } else { 0.18 }))
                })
                .on_click(move |_, window, cx| {
                    let bounds: Bounds<Pixels> = anchor.bounds().unwrap_or_default();
                    float::open_choice_below(entries(cx), bounds, window, cx, act.clone());
                })
        });
    div().w_full().child(float::anchor(place, button))
}

/// Which buttons the desktop has at the left and at the right of a window, if they are for the app to draw.
fn window_buttons(left: bool, window: &Window, cx: &App) -> Vec<WindowButton> {
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return Vec::new();
    }
    let layout = cx
        .button_layout()
        .unwrap_or_else(WindowButtonLayout::linux_default);
    let can = window.window_controls();
    let side = if left { layout.left } else { layout.right };
    let there = |button: &WindowButton| match button {
        WindowButton::Minimize => can.minimize,
        WindowButton::Maximize => can.maximize,
        WindowButton::Close => true,
    };
    side.into_iter().flatten().filter(there).collect()
}

/// A round button of a window, as those of GNOME are.
pub fn window_button(
    id: &'static str,
    symbol: &str,
    title: &'static str,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let group = SharedString::from(id);
    let (fill, over, down, ink) = fills(theme::label());
    div()
        .id(id)
        .group(group.clone())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(FIELD)
        .role(gpui::Role::Button)
        .aria_label(title)
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            act(window, cx);
        })
        .child(
            div()
                .id("circle")
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded_full()
                .bg(fill)
                .group_hover(group.clone(), move |circle| circle.bg(over))
                .group_active(group, move |circle| circle.bg(down))
                .child(theme::symbol_in(symbol, px(16.), ink)),
        )
        .into_any_element()
}

/// The buttons of the window at one end of a bar.
fn draw_window_buttons(left: bool, window: &Window, cx: &App) -> Option<AnyElement> {
    let whole = window.is_maximized();
    let buttons = window_buttons(left, window, cx)
        .into_iter()
        .map(|button| match button {
            WindowButton::Minimize => window_button(
                "window-minimize",
                "window.minimize",
                "Minimise",
                |window, _| {
                    window.minimize_window();
                },
            ),
            WindowButton::Maximize => {
                let (symbol, title) = if whole {
                    ("window.restore", "Restore")
                } else {
                    ("window.maximize", "Maximise")
                };
                window_button("window-maximize", symbol, title, |window, _| {
                    window.zoom_window()
                })
            }
            // As the desktop does it, so that what is to be saved is.
            WindowButton::Close => window_button("window-close", "xmark", "Close", |window, cx| {
                window.dispatch_action(Box::new(crate::keys::CloseWindow), cx);
            }),
        });
    let buttons: Vec<_> = buttons.collect();
    (!buttons.is_empty()).then(|| {
        div()
            .flex()
            .flex_none()
            .gap(px(3.))
            .children(buttons)
            .into_any_element()
    })
}

/// What a bar of a window of GNOME has in it. A window can have two beside one another.
pub struct Bar {
    pub id: &'static str,
    pub title: SharedString,
    pub start: Vec<AnyElement>,
    pub end: Vec<AnyElement>,
    /// Whether it reaches the left and the right edge of the window, where that has its buttons.
    pub edges: (bool, bool),
}

/// A bar at the top of a window of GNOME, which has nothing around it and by which the window is moved.
pub fn flat_bar(bar: Bar, height: Pixels, window: &Window, cx: &App) -> AnyElement {
    let left = bar
        .edges
        .0
        .then(|| draw_window_buttons(true, window, cx))
        .flatten();
    let right = bar
        .edges
        .1
        .then(|| draw_window_buttons(false, window, cx))
        .flatten();
    let side = || div().flex().flex_none().items_center().gap(px(6.));
    // The title is in the middle, unless what is beside it is too wide for that.
    let start = side().children(left).children(bar.start);
    let end = side().children(bar.end).children(right);
    let row = div()
        .flex()
        .size_full()
        .items_center()
        .gap(px(6.))
        .child(div().flex().flex_1().child(start))
        .child(
            strong(bar.title)
                .min_w_0()
                .truncate()
                .px(px(6.))
                .text_color(theme::label()),
        )
        .child(div().flex().flex_1().justify_end().child(end))
        .when(!window.is_window_active(), |row| row.opacity(0.5));
    let clear = gpui::transparent_black();
    let own = TitleBar::new()
        .window_controls(false)
        .h(height)
        .bg(clear)
        .border_color(clear);
    // Over the bar, which has the pointer where there is nothing to press.
    let row = row.absolute().inset_0().px(px(7.));
    div()
        .id(bar.id)
        .relative()
        .flex_none()
        .w_full()
        .child(own)
        .child(row)
        .into_any_element()
}

/// A title bar with a title in the middle of the window. What is at its ends is at most as wide as `ends`.
pub fn header(bar: TitleBar, ends: Pixels, title: impl Into<SharedString>) -> gpui::Div {
    // Over the bar, but the pointer goes through it.
    let title = div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .px(ends)
        .child(
            strong(title)
                .text_color(theme::label())
                .min_w_0()
                .truncate(),
        );
    div().relative().flex_none().child(bar).child(title)
}

/// A button that is only a symbol, with word of what it does for whoever rests on it.
pub fn tool(
    id: &'static str,
    symbol: &str,
    title: impl Into<SharedString>,
    enabled: bool,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let title = title.into();
    let ink = if enabled {
        theme::label()
    } else {
        theme::disabled()
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(FIELD)
        .rounded(theme::corner())
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        // Or the title bar would move the window, and text would lose the keys.
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| {
            // Two quick clicks on it are not two on the title bar.
            cx.stop_propagation();
            if enabled {
                act(window, cx);
            }
        })
        .when(enabled, |button| {
            button
                .hover(|button| button.bg(theme::hover()))
                .active(|button| button.bg(theme::pressed()))
        })
        .child(theme::symbol_in(symbol, px(16.), ink))
        .tooltip(hint(title))
        .into_any_element()
}

/// A few things of which one is chosen, side by side.
pub fn choice(
    id: &'static str,
    titles: &[&'static str],
    chosen: usize,
    act: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> impl IntoElement {
    let plain = theme::adwaita();
    let inset = if plain { px(3.) } else { px(2.) };
    let parts = titles.iter().enumerate().map(|(index, title)| {
        let (act, on) = (act.clone(), index == chosen);
        div()
            .id((id, index))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .h(px(28.))
            .rounded(theme::corner() - inset)
            .role(gpui::Role::Tab)
            .aria_selected(on)
            .aria_label(*title)
            .when(on, |part| {
                let fill = if theme::is_dark() {
                    theme::label().opacity(0.18)
                } else {
                    theme::raised()
                };
                let part = part.bg(fill);
                if plain {
                    part.shadow(theme::card_shadow())
                } else {
                    part.shadow_xs().font_weight(FontWeight::MEDIUM)
                }
            })
            .when(plain, |part| part.px(px(8.)).font_weight(FontWeight::BOLD))
            .when(!on, |part| part.hover(|part| part.bg(theme::hover())))
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(move |_, window, cx| act(index, window, cx))
            .child(*title)
    });
    div()
        .id(id)
        .flex()
        .gap(px(2.))
        .p(inset)
        .rounded(theme::corner())
        .bg(theme::label().opacity(if plain { 0.1 } else { 0.08 }))
        .role(gpui::Role::TabList)
        .children(parts)
}

/// Something that is on or off. `title` is what it is about, which stands beside it.
pub fn switch(
    id: &'static str,
    title: &'static str,
    on: bool,
    enabled: bool,
    act: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    if !theme::adwaita() {
        let switch = Switch::new(id)
            .checked(on)
            .disabled(!enabled)
            .accessibility_label(title);
        return switch
            .on_change(move |on, window, cx| act(*on, window, cx))
            .into_any_element();
    }
    let (fill, over) = match on {
        true => (
            theme::accent(),
            theme::accent().blend(gpui::white().opacity(0.1)),
        ),
        false => (theme::label().opacity(0.15), theme::label().opacity(0.2)),
    };
    let knob = div()
        .size(px(20.))
        .rounded_full()
        .bg(gpui::white())
        .shadow(theme::card_shadow());
    div()
        .id(id)
        .flex()
        .flex_none()
        .w(px(46.))
        .p(px(3.))
        .rounded_full()
        .when(on, |track| track.justify_end())
        .bg(fill)
        .role(gpui::Role::Switch)
        .aria_label(title)
        .aria_toggled(on.into())
        .when(!enabled, |track| track.opacity(0.5))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .when(enabled, |track| {
            track
                .tab_index(0)
                .focus_visible(|track| track.shadow(vec![theme::focus_ring()]))
                .hover(move |track| track.bg(over))
                .on_click(move |_, window, cx| act(!on, window, cx))
        })
        .child(knob)
        .into_any_element()
}

/// The bar at the right of what is scrolled, over it.
pub fn scroll_bar(id: &'static str, scroll: &ScrollHandle) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .child(Scrollbar::vertical(scroll).id(id))
}

pub fn strong(title: impl Into<SharedString>) -> gpui::Div {
    let weight = if theme::adwaita() {
        FontWeight::BOLD
    } else {
        FontWeight::SEMIBOLD
    };
    div()
        .text_size(text())
        .line_height(px(20.))
        .font_weight(weight)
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
        .overflow_hidden()
        .rounded(theme::corner())
        .bg(theme::accent())
        .text_color(theme::on_accent())
        .when(theme::adwaita(), |button| {
            button.font_weight(FontWeight::BOLD)
        })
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
    let arrow = div().pl(px(6.));
    match theme::adwaita() {
        true => arrow
            .pr(px(7.))
            .child(theme::symbol_white("disclosure.open", px(16.))),
        false => arrow
            .pr(px(9.))
            .child(theme::symbol_white("chevron.down", px(9.))),
    }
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
        keys.primary()
    } else {
        keys
    }
}

/// Something with a word of what it is.
pub fn hinted(
    _: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on: gpui::Stateful<gpui::Div>,
) -> AnyElement {
    on.tooltip(hint(text)).into_any_element()
}

/// The same for something of `size`, below which it is to be.
pub fn hinted_below(
    id: String,
    text: SharedString,
    _: gpui::Size<Pixels>,
    on: gpui::Stateful<gpui::Div>,
) -> AnyElement {
    hinted(id, text, on)
}
