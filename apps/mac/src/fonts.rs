//! The fonts there are.

use std::collections::HashSet;

use gpui::App;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSFontManager, NSFontTraitMask};

/// The font families there are, by name, or only those with letters all of one width.
pub fn families(mono: bool, _: &App) -> Vec<String> {
    let Some(main) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let manager = NSFontManager::sharedFontManager(main);
    let all = manager.availableFontFamilies();
    let mut all: Vec<String> = all.iter().map(|family| family.to_string()).collect();
    if mono {
        let fixed = manager.availableFontNamesWithTraits(NSFontTraitMask::FixedPitchFontMask);
        let fixed: Vec<String> = fixed
            .iter()
            .flat_map(|names| names.iter())
            .map(|name| name.to_string())
            .collect();
        // These are the names of single fonts, which begin with that of their family.
        let plain = |name: &str| name.replace([' ', '-'], "").to_lowercase();
        let mut found = HashSet::new();
        for name in fixed.iter().map(|name| plain(name)) {
            // That of another family can begin with it too, as Noto Sans Mono does with Noto Sans.
            let own = all.iter().filter(|family| name.starts_with(&plain(family)));
            found.extend(own.max_by_key(|family| family.len()).cloned());
        }
        all.retain(|family| found.contains(family));
    }
    // Those that begin with a full stop are the system's own.
    all.retain(|family| !family.starts_with('.'));
    all.sort_by_key(|family| family.to_lowercase());
    all.dedup();
    all
}
