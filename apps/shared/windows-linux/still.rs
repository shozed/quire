//! What a page does when it is scrolled past its top or bottom, which is nothing. On the Mac it gives way.

use gpui::{px, App, Pixels, ScrollHandle, Window};

#[derive(Default)]
pub struct Bounce {}

/// Nothing has to be told of the wheel.
pub fn on_wheel<E>(element: E, _: impl Fn(&(), &mut Window, &mut App) + 'static) -> E {
    element
}

impl Bounce {
    /// Whether there is something new to draw.
    pub fn wheel(&mut self, _: &(), _: &ScrollHandle) -> bool {
        false
    }

    /// How far to draw the page from where it belongs.
    pub fn stretch(&mut self, _: Pixels, _: &Window) -> Pixels {
        px(0.)
    }
}
