//! Quire's document model and on-disk format. Nothing in here knows about the UI.

mod base;
pub mod block;
pub mod code;
pub mod csv;
pub mod database;
pub mod date;
pub mod edit;
pub mod emoji;
pub mod facts;
pub mod formula;
pub mod front;
pub mod history;
pub mod home;
pub mod html;
pub mod icon;
pub mod keybinds;
pub mod kitty;
pub mod latex;
pub mod links;
pub mod markdown;
pub mod marks;
pub mod query;
pub mod session;
pub mod settings;
pub mod statistics;
pub mod store;
pub mod system;
pub mod tabs;
pub mod tasks;
pub mod text;
pub mod trade;
pub mod unused;
pub mod watch;
pub mod welcome;

pub use block::{Block, BlockId, BlockKind};
pub use text::{Color, RichText, Run, Style};

/// A version as people see it. The first of its kind goes without the nought that Cargo wants: `27.1.0` is
/// `27.1`, and then comes `27.1.1`.
pub const fn version_shown(version: &'static str) -> &'static str {
    if let [shown @ .., b'.', b'0'] = version.as_bytes()
        && let Ok(shown) = std::str::from_utf8(shown)
    {
        return shown;
    }
    version
}

#[test]
fn a_version_is_shown_without_its_last_nought() {
    assert_eq!(version_shown("27.1.0"), "27.1");
    assert_eq!(version_shown("27.1.10"), "27.1.10");
    assert_eq!(version_shown("27.10.0"), "27.10");
}

/// A new id for something that is kept on disk: short, and safe in a file name or a link.
pub fn fresh_id() -> String {
    use std::hash::{BuildHasher, RandomState};
    use std::time::{SystemTime, UNIX_EPOCH};

    // Every `RandomState` is seeded differently, from the system's own randomness.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let half = || RandomState::new().hash_one(now);
    format!("{:016x}{:08x}", half(), half() as u32)
}
