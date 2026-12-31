//! Quire for the Mac, with Coffee instead of GPUI. `PORTING.md` says what is not in here yet.

mod agenda;
mod ask;
mod cells;
mod dates;
mod editor;
mod export;
mod finder;
mod flow;
mod library;
mod look;
mod menus;
mod month;
mod overview;
mod page;
mod pdf;
mod prefs;
mod records;
mod rules;
mod settings;
mod shell;
mod spelling;
#[path = "../../mac/src/symbols.rs"]
mod symbols;
mod tex;
mod typing;

pub use shell::start;
