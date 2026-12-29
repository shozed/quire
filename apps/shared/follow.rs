//! Following the pointer while it is held, also when it leaves what it was pressed on.

use gpui::{
    canvas, Context, DispatchPhase, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, Styled,
    Window,
};

/// Goes in what `view` draws for as long as the pointer is held. Elements hear of the pointer only while
/// it is over them, and selecting should not stop there.
pub fn follow<T: 'static>(
    cx: &Context<T>,
    moved: fn(&mut T, &MouseMoveEvent, &mut Window, &mut Context<T>),
    released: fn(&mut T, &mut Window, &mut Context<T>),
) -> impl IntoElement + use<T> {
    let view = cx.entity();
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let held = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    held.update(cx, |held, cx| moved(held, event, window, cx));
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                    view.update(cx, |view, cx| released(view, window, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}
