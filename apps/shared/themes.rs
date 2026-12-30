//! Takes over colour themes of kitty's, for the Settings window.

use std::path::PathBuf;

use gpui::AsyncApp;
use quire_core::kitty::Scheme;

use crate::{ask, prefs};

/// Reads these files, and has their colours used. A theme has colours for light or for dark only, so it is asked
/// where it is to be used. Says what went wrong, if anything did.
pub async fn import(paths: Vec<PathBuf>, cx: &mut AsyncApp) -> Option<String> {
    let (mut themes, mut trouble) = (Vec::new(), None);
    for path in paths {
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let text = std::fs::read(&path).unwrap_or_default();
        match Scheme::read(&String::from_utf8_lossy(&text)) {
            Some(theme) => themes.push((name, theme)),
            None => trouble = Some(format!("“{name}” is no theme of kitty")),
        }
    }
    // With one for each, it is plain what they are for.
    let is_pair = matches!(&themes[..], [(_, one), (_, other)] if one.dark != other.dark);
    for (name, mut theme) in themes {
        if !is_pair {
            let (own, other) = if theme.dark { ("dark", "light") } else { ("light", "dark") };
            let title = format!("Use “{name}” in light or dark mode?");
            let detail = format!(
                "It has one set of colours, made for {own} mode. In {other} mode, they can be harder to read."
            );
            let verbs = if theme.dark { ["Dark", "Light"] } else { ["Light", "Dark"] };
            match ask::picks(title, detail, verbs, cx).await {
                Some(as_made) => theme.dark = theme.dark == as_made,
                None => continue,
            }
        }
        cx.update(|cx| prefs::change(cx, |prefs| prefs.dress(&theme)));
    }
    trouble
}
