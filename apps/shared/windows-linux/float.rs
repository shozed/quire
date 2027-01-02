//! What floats above the window in the same way on Windows and on Linux.

use super::*;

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

    pub(super) fn purge(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
    pub(super) fn leave(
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

    pub(super) fn draw_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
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
}

/// Draws `child` as it is, and has `anchor` know where.
pub fn anchor(anchor: &SurfaceAnchor, child: impl IntoElement) -> Anchored {
    Anchored {
        child: child.into_any_element(),
        anchor: anchor.clone(),
    }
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
