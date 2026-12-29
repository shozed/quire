//! The fonts there are.

use gpui::{px, App};

/// The font families there are, by name, or only those with letters all of one width.
pub fn families(mono: bool, cx: &App) -> Vec<String> {
    let system = cx.text_system();
    let mut all = system.all_font_names();
    // Those that begin with a full stop or an at sign are for the system's own use.
    all.retain(|family| !family.starts_with(['.', '@']));
    if mono {
        all.retain(|family| {
            let font = system.resolve_font(&gpui::font(family.clone()));
            let wide = |letter| {
                system
                    .advance(font, px(100.), letter)
                    .map(|size| size.width)
                    .ok()
            };
            // Symbols and scripts without Latin letters have neither.
            wide('i').is_some_and(|narrow| narrow > px(0.) && Some(narrow) == wide('W'))
        });
    }
    all.sort_by_key(|family| family.to_lowercase());
    all.dedup();
    all
}
