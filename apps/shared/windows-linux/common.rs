//! What the `system` of Windows and that of Linux have in common. That of the Mac has it in its own way.

use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, Modifiers, Window};

/// Whether the app has the keys though none of its windows has them, which only happens on the Mac.
pub fn is_active() -> bool {
    false
}

/// Has the keys go to what GPUI draws, which there is nothing else beside here.
pub fn take_keys(_: &Window) {}

/// Whether more is to be picked with a click, or a link to be followed, as Ctrl is held.
pub fn is_command(held: &Modifiers, cx: &App) -> bool {
    held.secondary(cx)
}

/// Has `keys` do something in one place, or everywhere.
pub fn binding(
    keys: &str,
    action: Box<dyn Action>,
    place: Option<Rc<KeyBindingContextPredicate>>,
    cx: &App,
) -> Option<KeyBinding> {
    KeyBinding::load(keys, action, place, false, None, cx).ok()
}

/// To be called when the keys of commands have changed. Menus ask for them each time.
pub fn keys_changed() {}
