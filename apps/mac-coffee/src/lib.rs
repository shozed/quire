//! Quire for the Mac, with Coffee instead of GPUI. `PORTING.md` says what is not in here yet.

mod agenda;
mod ask;
mod cells;
mod colors;
mod dates;
mod editor;
mod emblem;
mod export;
mod finder;
mod finding;
mod flow;
mod ink;
mod library;
mod look;
mod menus;
mod month;
mod nesting;
mod overview;
mod page;
mod pdf;
mod pinned_row;
mod prefs;
mod pull_down;
mod records;
mod reminders;
mod rules;
mod scroll_bar;
mod settings;
mod sheet;
mod shell;
mod sidebar;
mod spelling;
#[path = "../../mac/src/symbols.rs"]
mod symbols;
mod tab_bar;
mod tex;
mod tiles;
mod toolbar;
mod top_bar;
mod typing;

pub use shell::start;

/// The sidebar and the menus, for tests: those have no window that the system could put them in.
pub mod drive {
    use coffee::Cx;

    use crate::sidebar::Told;
    use crate::{finding, shell};

    /// The names of all rows in the sidebar, from the top.
    pub fn rows(cx: &mut Cx) -> Vec<String> {
        let shell = shell::here().expect("there is a window");
        shell.read(cx).listed().into_iter().map(|(_, title)| title).collect()
    }

    /// Clicks the last row with this name, as pages come after the favourites. False if there is none.
    pub fn pick(cx: &mut Cx, title: &str) -> bool {
        let shell = shell::here().expect("there is a window");
        let row = shell.read(cx).listed().into_iter().rfind(|(_, own)| own == title);
        let Some((id, _)) = row else {
            return false;
        };
        shell.update(cx, |shell, cx| shell.hear(Told::Picked(id), cx));
        true
    }

    /// What a right click on that row brings up. Without a name, the toolbar's menu.
    pub fn menu(cx: &mut Cx, title: Option<&str>) -> Vec<String> {
        let shell = shell::here().expect("there is a window");
        let row = shell.read(cx).listed().into_iter().rfind(|(_, own)| Some(own.as_str()) == title);
        let menu = shell.update(cx, |shell, cx| match row {
            Some((id, _)) => shell.row_menu(&id, cx),
            None => shell.menu_here(cx),
        });
        menu.map(|menu| menu.titles()).unwrap_or_default()
    }

    /// Does what a command of the menu bar stands for.
    pub fn act(cx: &mut Cx, command: &'static str) {
        let shell = shell::here().expect("there is a window");
        shell.update(cx, |shell, cx| shell.act(command, cx));
    }

    /// Types into a field of the bar that finds words, the one for what is to be there instead if `with` is set, and
    /// presses Return in it.
    pub fn find(cx: &mut Cx, typed: &str, with: bool) {
        finding::fill(if with { finding::Field::With } else { finding::Field::Words }, typed, cx);
    }

    /// Closes a tab with its button.
    pub fn close_tab(cx: &mut Cx, index: usize) {
        let shell = shell::here().expect("there is a window");
        shell.update(cx, |shell, cx| shell.close_tab(index, cx));
    }
}
