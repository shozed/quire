//! The outermost element of the main window, which has the views of AppKit come and go with those of
//! GPUI that they belong to.
//!
//! That of NativeGPUI does so before GPUI draws what floats over the page. The views in that would
//! stay until the page is drawn once more after they are gone, which can take until the caret blinks.

use gpui::{
    AnyElement, App, DispatchPhase, IntoElement, MouseDownEvent, Window, canvas, deferred, div,
    prelude::*,
};
use native_gpui::{NativeHost, focus_gpui};

pub fn root(child: AnyElement, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    // It has to be there before anything asks for a view.
    let host = NativeHost::get(window, cx);
    let keys = canvas(
        |_, _, _| (),
        |_, _, window, _| {
            window.on_mouse_event(|_: &MouseDownEvent, phase, window, _| {
                if phase == DispatchPhase::Capture {
                    focus_gpui(window);
                }
            });
        },
    );
    // Drawn after everything else.
    let last = canvas(|_, _, _| (), move |_, _, _, _| host.commit());
    div()
        .size_full()
        .child(keys.absolute().size_0())
        .child(child)
        .child(deferred(last.absolute().size_0()).with_priority(usize::MAX))
}
