//! What the shared files ask of macOS. The other apps have a `system` of their own with the same in it.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{Action, App, KeyBinding, KeyBindingContextPredicate, Modifiers, Window};
use native_gpui::focus_gpui;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

/// What was picked in a dialog of the system, or nothing.
pub async fn picked<T>(
    asked: futures::channel::oneshot::Receiver<gpui::Result<Option<T>>>,
    _: &mut gpui::AsyncApp,
) -> Option<T> {
    asked.await.ok().and_then(Result::ok).flatten()
}

/// What shows where a file is, as menus have it.
pub const SHOW: &str = "Show in Finder";

pub fn downloads() -> PathBuf {
    std::env::home_dir().unwrap_or_default().join("Downloads")
}

/// Whether the app has the keys, if not one of its windows.
pub fn is_active() -> bool {
    MainThreadMarker::new().is_some_and(|main| NSApplication::sharedApplication(main).isActive())
}

/// Has the keys go to what GPUI draws, as a field of AppKit may have them.
pub fn take_keys(window: &Window) {
    focus_gpui(window);
}

/// Whether more is to be picked with a click, or a link to be followed, as ⌘ is held.
pub fn is_command(held: &Modifiers, _: &App) -> bool {
    held.secondary()
}

/// Has `keys` do something in one place, or everywhere.
pub fn binding(
    keys: &str,
    action: Box<dyn Action>,
    place: Option<Rc<KeyBindingContextPredicate>>,
    cx: &App,
) -> Option<KeyBinding> {
    KeyBinding::load(
        keys,
        action,
        place,
        false,
        None,
        cx.keyboard_mapper().as_ref(),
    )
    .ok()
}

/// To be called when the keys of commands have changed. The menu bar has them too.
pub fn keys_changed() {
    crate::menus::show_keys();
}
