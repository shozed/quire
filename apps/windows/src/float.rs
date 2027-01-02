//! What floats over a window: popovers beside what they belong to, menus, and dialogs. Each window has one
//! layer for all of them, drawn over everything else in it, so that nothing is cut off by a list or a
//! table that it came from.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use futures::channel::oneshot;
use gpui::{
    anchored, canvas, deferred, div, ease_out_quint, point, prelude::*, px, Anchor as Corner,
    Animation, AnimationExt, AnyElement, AnyView, App, Bounds, Context, Element, ElementId, Entity,
    FocusHandle, Global, GlobalElementId, InspectorElementId, IntoElement, KeystrokeEvent,
    LayoutId, MouseDownEvent, Pixels, Point, Render, SharedString, Subscription, Window, WindowId,
};
use gpui_winui::common::overlay::{OverlaySurface, PresenterChrome};
use gpui_winui::shadow::{elevation_depth, DropShadowRecipe};
use gpui_winui::theme::keys;
use gpui_winui::{ContentDialog, ContentDialogButton, ContentDialogResult};

use crate::menu::{self, Key, MenuEntry, OpenMenu};
use crate::theme;

#[path = "../../shared/windows-linux/float.rs"]
mod paired;
pub use paired::*;

/// Between a popover and what it belongs to, and between it and the edge of the window.
const GAP: Pixels = px(4.);
const EDGE: Pixels = px(8.);
/// In front of the page. Menus and dialogs are further up, as popovers can have a menu.
const OVER: usize = 100;

// ---------------------------------------------------------------- where things are

/// Where something was drawn last, for what is to open beside it.
#[derive(Clone, Default)]
pub struct SurfaceAnchor(Rc<Cell<Option<Bounds<Pixels>>>>);

impl SurfaceAnchor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.0.get()
    }

    /// For what is not an element of its own, such as a word in a text.
    pub fn set(&self, bounds: Bounds<Pixels>) {
        self.0.set(Some(bounds));
    }
}

pub struct Anchored {
    child: AnyElement,
    anchor: SurfaceAnchor,
}

impl Element for Anchored {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.anchor.set(bounds);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

// ---------------------------------------------------------------- the layer

/// On which side of its anchor a popover opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Below,
    Beside,
}

/// A popover, which is there for as long as this is kept.
pub struct Floating(#[allow(dead_code)] Rc<()>);

type Leave = Rc<dyn Fn(&mut Window, &mut App)>;

struct Popover {
    name: usize,
    kept: Weak<()>,
    view: AnyView,
    anchor: SurfaceAnchor,
    side: Side,
    place: Rc<Cell<Option<Bounds<Pixels>>>>,
    focus: FocusHandle,
    /// What had the keys before.
    before: Option<FocusHandle>,
    left: Leave,
}

/// What was clicked in a dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Answer {
    #[default]
    Close,
    Verb,
    Other,
}

/// A question, or word of something.
pub struct Dialog {
    pub title: SharedString,
    pub detail: SharedString,
    /// What to do about it. Without that, there is only something to be told.
    pub verb: Option<SharedString>,
    /// Something else to do instead.
    pub other: Option<SharedString>,
    pub close: SharedString,
    /// Whether Enter does it.
    pub eager: bool,
}

#[derive(Default)]
pub struct Layer {
    popovers: Vec<Popover>,
    opened: usize,
    menu: Option<OpenMenu>,
    keys: Option<Subscription>,
    dialogs: Vec<(usize, Dialog, Option<oneshot::Sender<Answer>>)>,
}

#[derive(Default)]
struct Layers(HashMap<WindowId, Entity<Layer>>);

impl Global for Layers {}

impl Layer {
    fn draw_popover(
        &self,
        popover: &Popover,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target = popover.anchor.bounds()?;
        let theme = theme::current();
        let mut chrome = PresenterChrome::flyout(&theme, None);
        chrome.padding = Default::default();
        chrome.min_width = None;
        chrome.max_width = None;
        chrome.min_height = None;
        let window_height = window.viewport_size().height;
        chrome.max_height = Some((window_height - EDGE * 2.).into());
        let (name, place) = (popover.name, popover.place.clone());
        let at = match popover.side {
            Side::Below => point(target.left(), target.bottom() + GAP),
            Side::Beside => point(target.right() + GAP, target.top()),
        };
        // Where there is more room above, it goes there and does not cover what it belongs to.
        let high = place.get().map_or(px(0.), |place| place.size.height);
        let above = popover.side == Side::Below
            && at.y + high + EDGE > window_height
            && target.top() > window_height - target.bottom();
        let (corner, at) = if above {
            (Corner::BottomLeft, point(target.left(), target.top() - GAP))
        } else {
            (Corner::TopLeft, at)
        };
        let surface = OverlaySurface::new(("popover", name), chrome, elevation_depth(0), &theme)
            .child(popover.view.clone());
        let panel = div()
            .id(("popover-panel", name))
            .relative()
            .occlude()
            .track_focus(&popover.focus)
            .on_mouse_down_out(
                cx.listener(move |layer, event: &MouseDownEvent, window, cx| {
                    layer.leave(name, event.position, window, cx);
                }),
            )
            .child(surface)
            .child(measure(place));
        let floating = anchored()
            .anchor(corner)
            .position(at)
            .snap_to_window_with_margin(EDGE);
        let floating = floating.child(enter(("popover-in", name), panel));
        Some(
            deferred(floating)
                .with_priority(OVER + name.min(OVER))
                .into_any_element(),
        )
    }

    fn draw_dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, dialog, _) = self.dialogs.first()?;
        let layer = cx.entity();
        let shown = ContentDialog::new(("dialog", *name))
            .open(true)
            .title(dialog.title.clone())
            .content(div().w_full().child(dialog.detail.clone()))
            .close_button_text(dialog.close.clone())
            .default_button(match dialog.eager {
                true => ContentDialogButton::Primary,
                false => ContentDialogButton::Close,
            })
            .on_result(move |result, window, cx| {
                layer.update(cx, |layer, cx| {
                    if !layer.dialogs.is_empty() {
                        let (.., tell) = layer.dialogs.remove(0);
                        let answer = match result {
                            ContentDialogResult::Primary => Answer::Verb,
                            ContentDialogResult::Secondary => Answer::Other,
                            ContentDialogResult::None => Answer::Close,
                        };
                        tell.map(|tell| tell.send(answer));
                    }
                    cx.notify();
                });
                window.refresh();
            });
        let shown = match &dialog.verb {
            Some(verb) => shown.primary_button_text(verb.clone()),
            None => shown,
        };
        let shown = match &dialog.other {
            Some(other) => shown.secondary_button_text(other.clone()),
            None => shown,
        };
        Some(shown.into_any_element())
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.keys = None;
        cx.notify();
    }

    pub fn menu(&mut self) -> Option<&mut OpenMenu> {
        self.menu.as_mut()
    }
}

impl Render for Layer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.purge(window, cx);
        let popovers: Vec<_> = self
            .popovers
            .iter()
            .filter_map(|popover| self.draw_popover(popover, window, cx))
            .collect();
        let dialog = self.draw_dialog(cx);
        let menu = self.draw_menu(window, cx);
        div()
            .absolute()
            .inset_0()
            .children(popovers)
            .children(dialog)
            .children(menu)
    }
}

/// Lets something come in as WinUI's flyouts do.
pub fn enter(
    id: impl Into<ElementId>,
    panel: impl IntoElement + Styled + 'static,
) -> impl IntoElement {
    let motion = Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint());
    panel.with_animation(id, motion, |panel, done| {
        panel.opacity(0.2 + 0.8 * done).top(px(-10. * (1. - done)))
    })
}

/// What something floats on that is drawn within a page, and not by the layer.
pub fn card() -> gpui::Div {
    plate().occlude()
}

/// The same for what hangs on the pointer, which has to feel what is below that.
pub fn plate() -> gpui::Div {
    let theme = theme::current();
    let shadow = DropShadowRecipe::new(elevation_depth(0), theme.variant());
    div()
        .relative()
        .rounded(theme::overlay_corner())
        .bg(theme::raised())
        .border_1()
        .border_color(theme::key(keys::SURFACE_STROKE_COLOR_FLYOUT))
        .shadow(shadow.box_shadows())
}

// ---------------------------------------------------------------- opening things

/// Opens a menu with its corner at `at`. `act` is told the place of what is picked among `entries`, counted
/// depth first with separators and submenus.
pub fn open_menu(
    entries: Vec<MenuEntry>,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
    act: impl Fn(usize, &mut Window, &mut App) + 'static,
) {
    if entries.is_empty() {
        return;
    }
    let owner = window.window_handle();
    let layer = Layer::of(window, cx);
    let answering = layer.downgrade();
    // The keys stay where they are, and the menu only listens in on them.
    let keys = cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
        if window.window_handle() != owner {
            return;
        }
        let Some(layer) = answering
            .upgrade()
            .filter(|layer| layer.read(cx).menu.is_some())
        else {
            return;
        };
        cx.stop_propagation();
        let answer = layer.update(cx, |layer, cx| {
            cx.notify();
            layer.menu.as_mut().map(|menu| menu.key(&event.keystroke))
        });
        match answer {
            Some(Key::Close) => layer.update(cx, |layer, cx| layer.close_menu(cx)),
            Some(Key::Pick(index)) => pick(&layer, index, window, cx),
            Some(Key::Stay) | None => {}
        }
    });
    layer.update(cx, |layer, cx| {
        layer.opened += 1;
        layer.menu = Some(OpenMenu::new(layer.opened, entries, at, Rc::new(act)));
        layer.keys = Some(keys);
        cx.notify();
    });
}

/// Asks something, or tells it.
pub fn ask(dialog: Dialog, window: &Window, cx: &mut App) -> oneshot::Receiver<Answer> {
    let (tell, answered) = oneshot::channel();
    Layer::of(window, cx).update(cx, |layer, cx| {
        layer.opened += 1;
        layer.dialogs.push((layer.opened, dialog, Some(tell)));
        layer.close_menu(cx);
    });
    answered
}

/// What buttons over a picture stand on, which is nothing here.
pub fn plate_on_picture() -> gpui::Div {
    div().flex().gap_2()
}
