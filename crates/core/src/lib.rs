//! Quire's document model and on-disk format. Nothing in here knows about the UI.

mod base;
pub mod block;
pub mod code;
pub mod csv;
pub mod database;
pub mod date;
pub mod edit;
pub mod facts;
pub mod formula;
pub mod front;
pub mod history;
pub mod html;
pub mod icon;
pub mod links;
pub mod markdown;
pub mod marks;
pub mod query;
pub mod store;
pub mod text;
pub mod watch;

pub use block::{Block, BlockId, BlockKind};
pub use text::{Color, RichText, Run, Style};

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
