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
    LayoutId, MouseDownEvent, Pixels, Point, Render, SharedString, Size, Subscription, Window,
    WindowId,
};

use crate::controls::{self, button, text, Bar};
use crate::keys::{self, Escape};
use crate::menu::{self, Key, MenuEntry, OpenMenu};
use crate::theme;

/// Lets nothing through of what the window would do.
macro_rules! stay {
    ($element:expr, $($action:ident),* $(,)?) => {
        $element$(.on_action(|_: &keys::$action, _, _| {}))*
    };
}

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

/// Draws `child` as it is, and has `anchor` know where.
pub fn anchor(anchor: &SurfaceAnchor, child: impl IntoElement) -> Anchored {
    Anchored {
        child: child.into_any_element(),
        anchor: anchor.clone(),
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

impl Dialog {
    /// What Enter does before another button is chosen.
    fn first(&self) -> Answer {
        match self.verb {
            Some(_) if self.eager => Answer::Verb,
            _ => Answer::Close,
        }
    }

    /// What there is to click, from left to right.
    fn answers(&self) -> Vec<Answer> {
        let verb = self.verb.iter().map(|_| Answer::Verb);
        let other = self.other.iter().map(|_| Answer::Other);
        match theme::look().verb_first {
            true => verb.chain(other).chain([Answer::Close]).collect(),
            false => [Answer::Close].into_iter().chain(other).chain(verb).collect(),
        }
    }
}

/// A dialog in the window that is about more than one thing, such as the settings of GNOME apps.
struct Sheet {
    name: usize,
    title: SharedString,
    view: AnyView,
    size: Size<Pixels>,
    /// Whether it has a bar with its title. Without it, what is in it draws its own.
    bar: bool,
    before: Option<FocusHandle>,
}

#[derive(Default)]
pub struct Layer {
    sheet: Option<Sheet>,
    popovers: Vec<Popover>,
    opened: usize,
    menu: Option<OpenMenu>,
    keys: Option<Subscription>,
    dialogs: Vec<(usize, Dialog, oneshot::Sender<Answer>)>,
    /// Whether Tab has come to the button that does it, and not to the one that closes the dialog.
    on: Answer,
    /// Whether it was Tab that came to a button, which then shows it.
    tabbed: bool,
}

#[derive(Default)]
struct Layers(HashMap<WindowId, Entity<Layer>>);

impl Global for Layers {}

impl Layer {
    /// That of a window. Its root draws it after everything else.
    pub fn of(window: &Window, cx: &mut App) -> Entity<Self> {
        let id = window.window_handle().window_id();
        if let Some(layer) = cx.default_global::<Layers>().0.get(&id) {
            return layer.clone();
        }
        let layer = cx.new(|_| Self::default());
        cx.default_global::<Layers>().0.insert(id, layer.clone());
        layer
    }

    fn purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (kept, gone): (Vec<_>, Vec<_>) = self
            .popovers
            .drain(..)
            .partition(|popover| popover.kept.strong_count() > 0);
        self.popovers = kept;
        for popover in gone {
            // Focus that has been moved elsewhere stays there.
            let inside = popover.focus.contains_focused(window, cx) || window.focused(cx).is_none();
            if let Some(before) = popover.before.filter(|_| inside) {
                window.defer(cx, move |window, cx| window.focus(&before, cx));
            }
        }
    }

    /// A click somewhere else than in the popover called `name`, which it leaves, unless it is on another
    /// that was opened from it.
    fn leave(
        &mut self,
        name: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.menu.is_some() || !self.dialogs.is_empty() {
            return;
        }
        let Some(index) = self
            .popovers
            .iter()
            .position(|popover| popover.name == name)
        else {
            return;
        };
        let within =
            |popover: &Popover| popover.place.get().is_some_and(|place| place.contains(&at));
        if !self.popovers[index + 1..].iter().any(within) {
            let left = self.popovers[index].left.clone();
            window.defer(cx, move |window, cx| left(window, cx));
        }
    }

    /// Leaves the popover that was opened last, if there is one, for windows where Escape does more without.
    pub fn escape(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let last = self
            .popovers
            .iter()
            .rev()
            .find(|popover| popover.kept.strong_count() > 0);
        let left = last.map(|popover| popover.left.clone());
        let any = left.is_some();
        if let Some(left) = left {
            window.defer(cx, move |window, cx| left(window, cx));
        }
        any
    }

    fn draw_popover(
        &self,
        popover: &Popover,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let target = popover.anchor.bounds()?;
        let window_height = window.viewport_size().height;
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
        let content = div()
            .id(("popover", name))
            .max_h(window_height - EDGE * 2.)
            .overflow_y_scroll()
            .child(popover.view.clone());
        let panel = card()
            .id(("popover-panel", name))
            // For when a click has taken the keys from its fields, which mind this themselves.
            .key_context("Popover")
            .on_action(cx.listener(|layer, _: &Escape, window, cx| {
                layer.escape(window, cx);
            }))
            .track_focus(&popover.focus)
            .on_mouse_down_out(
                cx.listener(move |layer, event: &MouseDownEvent, window, cx| {
                    layer.leave(name, event.position, window, cx);
                }),
            )
            .child(content)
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

    /// Ends the dialog that is there.
    fn answer(&mut self, answer: Answer, cx: &mut Context<Self>) {
        if !self.dialogs.is_empty() {
            let (.., tell) = self.dialogs.remove(0);
            tell.send(answer).ok();
        }
        self.on = self.dialogs.first().map(|(_, next, _)| next.first()).unwrap_or_default();
        self.tabbed = false;
        if self.dialogs.is_empty() {
            self.keys = None;
        }
        cx.notify();
    }

    fn dialog_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some((_, dialog, _)) = self.dialogs.first() else {
            return;
        };
        match key {
            "escape" => self.answer(Answer::Close, cx),
            "enter" | "space" => self.answer(self.on, cx),
            "tab" | "left" | "right" => {
                let all = dialog.answers();
                let place = all.iter().position(|answer| *answer == self.on).unwrap_or(0);
                let step = if key == "left" { all.len() - 1 } else { 1 };
                self.on = all[(place + step) % all.len()];
                self.tabbed = true;
            }
            _ => return,
        }
        cx.notify();
    }

    fn draw_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (name, dialog, _) = self.dialogs.first()?;
        let answer = |answer: Answer| {
            cx.listener(move |layer: &mut Self, _: &gpui::ClickEvent, _, cx| layer.answer(answer, cx))
        };
        let plain = theme::adwaita();
        let ring = |on: bool, button: controls::Button| {
            let (round, on) = if plain {
                (px(14.), on && self.tabbed)
            } else {
                (theme::corner() + px(3.), on)
            };
            let color = if on {
                theme::accent().opacity(0.6)
            } else {
                gpui::transparent_black()
            };
            div()
                .flex_1()
                .min_w_0()
                .when(!plain, |ring| ring.p(px(2.)))
                .rounded(round)
                .border_2()
                .border_color(color)
                .child(button)
        };
        let close = button("dialog-close", dialog.close.clone())
            .wide()
            .on_click(answer(Answer::Close));
        let close = ring(self.on == Answer::Close, close);
        let other = dialog.other.clone().map(|other| {
            let other = button("dialog-other", other).wide().on_click(answer(Answer::Other));
            ring(self.on == Answer::Other, other)
        });
        let verb = dialog.verb.clone().map(|verb| {
            let verb = button("dialog-verb", verb).wide().on_click(answer(Answer::Verb));
            // What Enter is not to do cannot be undone.
            ring(
                self.on == Answer::Verb,
                if dialog.eager {
                    verb.primary()
                } else {
                    verb.danger()
                },
            )
        });
        // In the order that `answers` has them.
        let buttons: Vec<_> = match theme::look().verb_first {
            true => verb.into_iter().chain(other).chain([close]).collect(),
            false => [close].into_iter().chain(other).chain(verb).collect(),
        };
        // Both buttons are as wide as the longer needs.
        let long = dialog.verb.as_ref().is_some_and(|verb| verb.len() > 16);
        let raised = if theme::is_dark() {
            theme::raised()
        } else {
            theme::ground()
        };
        let panel = plate()
            .id(("dialog", *name))
            .occlude()
            .w(px(if plain && !long { 360. } else { 420. }))
            .max_w_full()
            .p(px(20.))
            // Beside the room that the ring takes.
            .when(plain, |panel| {
                panel
                    .pt(px(32.))
                    .px(px(22.))
                    .pb(px(22.))
                    .rounded(px(18.))
                    .bg(raised)
            })
            .flex()
            .flex_col()
            .gap(px(10.))
            .role(gpui::Role::AlertDialog)
            .aria_label(dialog.title.clone())
            .text_size(text())
            .line_height(px(20.))
            .text_color(theme::label())
            .child(
                div()
                    .text_size(px(if plain { 19.5 } else { 17. }))
                    .line_height(px(if plain { 26. } else { 23. }))
                    .font_weight(if plain {
                        gpui::FontWeight::EXTRA_BOLD
                    } else {
                        gpui::FontWeight::BOLD
                    })
                    .text_center()
                    .child(dialog.title.clone()),
            )
            .child(div().text_center().child(dialog.detail.clone()))
            .child(
                div()
                    .flex()
                    .gap(px(if plain { 8. } else { 6. }))
                    .pt(px(8.))
                    .children(buttons),
            );
        let behind = behind(window, cx).child(enter(("dialog-in", *name), panel));
        Some(deferred(behind).with_priority(OVER * 4).into_any_element())
    }

    pub fn close_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(before) = self.sheet.take().and_then(|sheet| sheet.before) {
            window.defer(cx, move |window, cx| window.focus(&before, cx));
        }
        cx.notify();
    }

    fn draw_sheet(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.sheet.as_ref()?;
        let close = controls::window_button("sheet-close", "xmark", "Close", close_sheet);
        // It has the width of the button at both ends, so that its title is in the middle.
        let title = sheet.title.clone();
        let bar = Bar {
            id: "sheet-bar",
            title,
            start: Vec::new(),
            end: vec![close],
            edges: (false, false),
        };
        let room = window.viewport_size().height - px(48.);
        // What the window can do besides is not for while this is there.
        let panel = stay!(
            div(),
            NewPage,
            NewSubpage,
            NewFromTemplate,
            NewDatabase,
            NewTab,
            OpenFolder,
            Import,
            QuickOpen,
            Back,
            Forward,
            ShowHome,
            ShowCalendar,
            ShowTasks,
            ShowTrash,
            OpenMainMenu,
            TogglePane,
            Undo,
            Redo,
            FindInPage,
            ReplaceInPage,
            FindNext,
            FindPrevious,
            NextTab,
            PreviousTab,
            MovePage,
            MoveToTrash,
            Reveal,
            CopyPageLink,
            ToggleSplit,
            NextMisspelt,
        );
        let panel =
            panel
                .id(("sheet", sheet.name))
                .relative()
                .occlude()
                .flex()
                .flex_col()
                .w(sheet.size.width)
                .max_w_full()
                .h(sheet.size.height.min(room))
                .overflow_hidden()
                .rounded(px(15.))
                .bg(theme::ground())
                .shadow(theme::float_shadow())
                .role(gpui::Role::Dialog)
                .aria_label(sheet.title.clone())
                .on_action(cx.listener(|layer, _: &keys::CloseTab, window, cx| {
                    layer.close_sheet(window, cx)
                }))
                .on_action(cx.listener(|layer, _: &keys::CloseWindow, window, cx| {
                    layer.close_sheet(window, cx)
                }))
                .on_action(cx.listener(|layer, _: &Escape, window, cx| {
                    if !layer.escape(window, cx) {
                        layer.close_sheet(window, cx);
                    }
                }))
                .children(
                    sheet
                        .bar
                        .then(|| controls::flat_bar(bar, px(46.), window, cx)),
                )
                .child(div().flex_1().min_h_0().child(sheet.view.clone()));
        let behind = behind(window, cx).child(enter(("sheet-in", sheet.name), panel));
        Some(deferred(behind).with_priority(OVER - 1).into_any_element())
    }

    fn draw_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.as_mut()?;
        let levels = menu.draw(window, cx);
        // A click beside a menu does no more than close it.
        let around = div().absolute().inset_0().size_full().occlude();
        let close =
            |layer: &mut Self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>| {
                layer.close_menu(cx);
                cx.stop_propagation();
            };
        let around = around.on_any_mouse_down(cx.listener(close));
        let all = div()
            .absolute()
            .inset_0()
            .size_full()
            .child(around)
            .children(levels);
        Some(deferred(all).with_priority(OVER * 3).into_any_element())
    }

    pub fn has_menu(&self) -> bool {
        self.menu.is_some()
    }

    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            self.keys = None;
        }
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
        let dialog = self.draw_dialog(window, cx);
        let menu = self.draw_menu(window, cx);
        let sheet = self.draw_sheet(window, cx);
        div()
            .absolute()
            .inset_0()
            .children(sheet)
            .children(popovers)
            .children(dialog)
            .children(menu)
    }
}

/// Over all of the window, for a dialog in the middle of it.
fn behind(window: &Window, cx: &App) -> gpui::Div {
    let corners = gpui_component::window_corner_radii(window, cx);
    div()
        .absolute()
        .inset_0()
        .rounded_tl(corners.top_left)
        .rounded_tr(corners.top_right)
        .rounded_bl(corners.bottom_left)
        .rounded_br(corners.bottom_right)
        .size_full()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .p(px(16.))
        .bg(theme::dim())
}

/// Keeps where what it lies in is.
pub fn measure(place: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    let tell = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
        // What opens upwards needs its height first.
        if place.replace(Some(bounds)).map(|old| old.size) != Some(bounds.size) {
            window.request_animation_frame();
        }
    };
    canvas(tell, |_, _, _, _| {}).absolute().inset_0()
}

/// Lets something come in.
pub fn enter(
    id: impl Into<ElementId>,
    panel: impl IntoElement + Styled + 'static,
) -> impl IntoElement {
    let motion = Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint());
    panel.with_animation(id, motion, |panel, done| {
        panel.opacity(0.2 + 0.8 * done).top(px(-6. * (1. - done)))
    })
}

/// What something floats on that is drawn within a page, and not by the layer.
pub fn card() -> gpui::Div {
    plate().occlude()
}

/// The same for what hangs on the pointer, which has to feel what is below that.
pub fn plate() -> gpui::Div {
    let plate = div()
        .relative()
        .rounded(theme::overlay_corner())
        .bg(theme::raised());
    match theme::adwaita() {
        true => plate.shadow(theme::float_shadow()),
        false => plate.border_1().border_color(theme::stroke()).shadow_lg(),
    }
}

// ---------------------------------------------------------------- opening things

/// Opens a popover beside `anchor` and gives it the keys. It is told by `left` of a click beside it, which
/// also does what it does there.
pub fn open(
    anchor: &SurfaceAnchor,
    side: Side,
    view: impl Into<AnyView>,
    window: &mut Window,
    cx: &mut App,
    left: impl Fn(&mut Window, &mut App) + 'static,
) -> Floating {
    let kept = Rc::new(());
    let popover = |name, cx: &mut App| Popover {
        name,
        kept: Rc::downgrade(&kept),
        view: view.into(),
        anchor: anchor.clone(),
        side,
        place: Rc::default(),
        focus: cx.focus_handle(),
        before: window.focused(cx),
        left: Rc::new(left),
    };
    Layer::of(window, cx).update(cx, |layer, cx| {
        layer.opened += 1;
        let popover = popover(layer.opened, cx);
        layer.popovers.push(popover);
        cx.notify();
    });
    Floating(kept)
}

/// Opens a menu with its corner at `at`. `act` is told the place of what is picked among `entries`, counted
/// depth first with separators and submenus.
pub fn open_menu(
    entries: Vec<MenuEntry>,
    at: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
    act: impl Fn(usize, &mut Window, &mut App) + 'static,
) {
    show_menu(entries, at, false, window, cx, act);
}

fn show_menu(
    entries: Vec<MenuEntry>,
    at: Point<Pixels>,
    choice: bool,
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
        layer.menu = Some(OpenMenu::new(
            layer.opened,
            entries,
            at,
            choice,
            Rc::new(act),
        ));
        layer.keys = Some(keys);
        cx.notify();
    });
}

/// Closes the menu, and does what was picked in it.
pub fn pick(layer: &Entity<Layer>, index: usize, window: &mut Window, cx: &mut App) {
    let act = layer.update(cx, |layer, cx| {
        let act = layer.menu.as_ref().map(|menu| menu.act.clone());
        layer.close_menu(cx);
        act
    });
    if let Some(act) = act {
        window.defer(cx, move |window, cx| act(index, window, cx));
    }
}

/// Opens a dialog of its own in the window, in place of the one that is there. It has a bar with its title
/// and a button that closes it, and the keys are to go to `focus` in it.
pub fn show_sheet(
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    view: impl Into<AnyView>,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    put_sheet(title.into(), size, true, view.into(), focus, window, cx);
}

/// The same without a bar, for what draws its own.
pub fn show_bare(
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    view: impl Into<AnyView>,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    put_sheet(title.into(), size, false, view.into(), focus, window, cx);
}

fn put_sheet(
    title: SharedString,
    size: Size<Pixels>,
    bar: bool,
    view: AnyView,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let now = window.focused(cx);
    window.focus(focus, cx);
    Layer::of(window, cx).update(cx, |layer, cx| {
        layer.close_menu(cx);
        layer.opened += 1;
        let before = layer.sheet.take().map_or(now, |sheet| sheet.before);
        layer.sheet = Some(Sheet {
            name: layer.opened,
            title,
            view,
            size,
            bar,
            before,
        });
        cx.notify();
    });
}

/// Closes the one that is there.
pub fn close_sheet(window: &mut Window, cx: &mut App) {
    Layer::of(window, cx).update(cx, |layer, cx| layer.close_sheet(window, cx));
}

/// Asks something, or tells it.
pub fn ask(dialog: Dialog, window: &Window, cx: &mut App) -> oneshot::Receiver<Answer> {
    let (tell, answered) = oneshot::channel();
    let owner = window.window_handle();
    let layer = Layer::of(window, cx);
    let answering = layer.downgrade();
    let keys = cx.intercept_keystrokes(move |event: &KeystrokeEvent, window, cx| {
        if window.window_handle() == owner {
            cx.stop_propagation();
            answering
                .update(cx, |layer, cx| layer.dialog_key(&event.keystroke.key, cx))
                .ok();
        }
    });
    layer.update(cx, |layer, cx| {
        layer.close_menu(cx);
        layer.opened += 1;
        if layer.dialogs.is_empty() {
            layer.on = dialog.first();
            layer.tabbed = false;
            layer.keys = Some(keys);
        }
        layer.dialogs.push((layer.opened, dialog, tell));
        cx.notify();
    });
    answered
}

/// Opens a menu below something, as a button does that has one.
pub fn open_menu_below(
    entries: Vec<MenuEntry>,
    button: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    act: impl Fn(usize, &mut Window, &mut App) + 'static,
) {
    open_menu(entries, menu::below(button), window, cx, act);
}

/// The same for a drop-down, whose menu says which of its rows is chosen.
pub fn open_choice_below(
    entries: Vec<MenuEntry>,
    button: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
    act: impl Fn(usize, &mut Window, &mut App) + 'static,
) {
    show_menu(entries, menu::below(button), true, window, cx, act);
}

/// What buttons over a picture stand on.
pub fn plate_on_picture() -> gpui::Div {
    plate().flex().gap_2().p(px(6.))
}
