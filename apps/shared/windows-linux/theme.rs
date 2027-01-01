//! What of the look is found in the same way on Windows and on Linux.

use super::*;

/// Whether the app is light or dark now, whatever that comes from.
pub(super) fn appearance() -> Appearance {
    if is_dark() {
        Appearance::Dark
    } else {
        Appearance::Light
    }
}

/// What a colour is unless another was chosen for it in the settings: as the system has it, which in the dark
/// is lighter.
pub(super) fn system(color: Color, appearance: Appearance) -> Hsla {
    let (light, dark) = shades(color);
    rgb(match appearance {
        Appearance::Light => light,
        Appearance::Dark => dark,
    })
    .into()
}

pub fn task_tick(on: bool, color: Color) -> AnyElement {
    if on {
        tick_box_inked(color)
    } else {
        tick_box(false)
    }
}

/// Behind code within a line, if there is to be anything.
pub fn code_fill() -> Option<Hsla> {
    match prefs::get().code_fill {
        Fill::Usual => Some(inset()),
        Fill::Nothing => None,
        Fill::Of(color) => Some(wash(color)),
    }
}
