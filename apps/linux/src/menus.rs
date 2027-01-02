//! The main menu, behind the button with the three lines.

use gpui::{Action, App, FocusHandle, Window};
use quire_core::store::{Look, Typeface};

use crate::keys::*;
use crate::menu::{Menu, MenuEntry};

#[path = "../../shared/windows-linux/menus.rs"]
mod paired;
pub use paired::*;

/// What there is to do with what is open, for the rows that depend on it.
#[derive(Default)]
pub struct Here {
    pub back: bool,
    pub onward: bool,
    pub page: bool,
    /// Whether it has text, and is not a database.
    pub text: bool,
    pub favorite: bool,
    pub template: bool,
    /// Whether the pane beside the page is there.
    pub pane: bool,
    /// Whether another page is beside it, and whether there is anything that one could be beside.
    pub split: bool,
    pub shown: bool,
    /// Whether there is a folder open.
    pub open: bool,
    /// Whether words that are wrong are marked.
    pub spelling: bool,
    /// Whether one can look for a new version now.
    pub updates: bool,
    pub look: Look,
}

type Pick = Box<dyn Action>;
type Part = Menu<Pick>;

/// Makes rows that are about what is open.
struct Rows<'a>(&'a Here);

impl Rows<'_> {
    fn row(&self, title: &'static str, action: impl Action) -> Part {
        let entry = MenuEntry::item(title)
            .enabled(is_enabled(&action, self.0))
            .checked(is_ticked(&action, self.0).unwrap_or_default())
            .key(shown(&id_of(&action)));
        Menu::new().entry(entry, Box::new(action))
    }

    fn inner(&self, title: &'static str, rows: impl IntoIterator<Item = Part>) -> Part {
        Menu::new().submenu(title, "", together(rows))
    }
}

fn together(rows: impl IntoIterator<Item = Part>) -> Part {
    rows.into_iter().fold(Menu::new(), |mut all, row| {
        all.entries.extend(row.entries);
        all.picks.extend(row.picks);
        all
    })
}

fn line() -> Part {
    Menu::new().separator()
}

/// What the settings are called, which GNOME has its own word for.
pub fn settings() -> &'static str {
    if crate::theme::adwaita() {
        "Preferences"
    } else {
        "Settings"
    }
}

/// The main menu of GNOME apps, which is short: what is about the page has its own, and the rest has keys.
pub fn primary(here: &Here) -> Part {
    let to = Rows(here);
    together([
        to.row("New Page", NewPage),
        to.row("New from Template…", NewFromTemplate),
        to.row("New Database", NewDatabase),
        to.row("New Tab", NewTab),
        line(),
        to.row("Find in Page…", FindInPage),
        to.row(split(here.split), ToggleSplit),
        line(),
        to.row("Choose Folder…", OpenFolder),
        to.row("Import…", Import),
        line(),
        to.row(settings(), OpenSettings),
        to.row("Keyboard Shortcuts", ShowShortcuts),
        to.row("Add Welcome Guide…", AddGuide),
        to.row("Check for Updates…", CheckForUpdates),
        to.row("About Quire", OpenAbout),
    ])
}

/// Does what was picked, to what had the keys before the menu was opened.
pub fn run(action: &dyn Action, focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    window.focus(focus, cx);
    let action = action.boxed_clone();
    window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
}

pub fn all(here: &Here) -> Part {
    let to = Rows(here);
    let new = [
        to.row("New Tab", NewTab),
        to.row("New Page", NewPage),
        to.row("New Page Inside", NewSubpage),
        to.row("New from Template…", NewFromTemplate),
        to.row("New Database", NewDatabase),
        line(),
        to.row("Quick Open…", QuickOpen),
        to.row("Choose Folder…", OpenFolder),
        to.row("Import…", Import),
        line(),
        to.row("Check for Updates…", CheckForUpdates),
        to.row("About Quire", OpenAbout),
        line(),
    ];
    let edit = [
        to.row("Undo", Undo),
        to.row("Redo", Redo),
        line(),
        to.row("Cut", Cut),
        to.row("Copy", Copy),
        to.row("Paste", Paste),
        to.row("Paste as Plain Text", PastePlain),
        to.row("Select All", SelectAll),
        line(),
        to.row("Find…", FindInPage),
        to.row("Replace…", ReplaceInPage),
        to.row("Find Next", FindNext),
        to.row("Find Previous", FindPrevious),
        line(),
        to.inner(
            "Spelling",
            [
                to.row("Find Next Misspelling", NextMisspelt),
                to.row("Check Spelling While Typing", ToggleSpelling),
            ],
        ),
    ];
    let format = [
        to.row("Bold", Bold),
        to.row("Italic", Italic),
        to.row("Underline", Underline),
        to.row("Strikethrough", Strikethrough),
        to.row("Code", InlineCode),
        to.row("Equation", InlineEquation),
        to.row("Link…", AddLink),
        line(),
        to.inner(
            "Turn Into",
            [
                to.row("Text", PlainText),
                to.row("Heading 1", Heading1),
                to.row("Heading 2", Heading2),
                to.row("Heading 3", Heading3),
                to.row("To-do List", TodoList),
                to.row("Bulleted List", BulletList),
                to.row("Numbered List", NumberedList),
                to.row("Toggle List", ToggleList),
                to.row("Code Block", CodeBlock),
                to.row("Quote", QuoteBlock),
                to.row("Callout", CalloutBlock),
            ],
        ),
        line(),
        to.row("Tick Off", ToggleDone),
        to.row("Duplicate Block", Duplicate),
        to.row("Move Block Up", MoveUp),
        to.row("Move Block Down", MoveDown),
    ];
    let page = [
        to.row("Back", Back),
        to.row("Forward", Forward),
        line(),
        to.row(star(here.favorite), ToggleFavorite),
        to.row("Change Icon…", EditIcon),
        to.inner(
            "Font",
            [
                to.row("System", FontSystem),
                to.row("Serif", FontSerif),
                to.row("Mono", FontMono),
            ],
        ),
        to.row("Small Text", ToggleSmallText),
        to.row("Full Width", ToggleFullWidth),
        to.row("Use as Template", ToggleTemplate),
        line(),
        to.row("Page Statistics", PageStatistics),
        line(),
        to.inner(
            "Export",
            [
                to.row("Markdown or CSV…", ExportMarkdown),
                to.row("HTML…", ExportHtml),
                to.row("PDF…", ExportPdf),
            ],
        ),
        to.row("Show in Files", Reveal),
        line(),
        to.row("Duplicate", DuplicatePage),
        to.row("Move To…", MovePage),
        to.row("Copy Link", CopyPageLink),
        line(),
        to.row("Move to Bin", MoveToTrash),
    ];
    let view = [
        to.row("Sidebar", TogglePane),
        to.row(split(here.split), ToggleSplit),
        line(),
        to.row("Next Tab", NextTab),
        to.row("Previous Tab", PreviousTab),
        line(),
        to.row("Home", ShowHome),
        to.row("Calendar", ShowCalendar),
        to.row("Tasks", ShowTasks),
        to.row("Bin", ShowTrash),
    ];
    let help = [to.row("Add Welcome Guide…", AddGuide)];
    let end = [
        line(),
        to.row(settings(), OpenSettings),
        line(),
        to.row("Close Tab", CloseTab),
        to.row("Close Window", CloseWindow),
    ];
    let parts = [
        to.inner("Edit", edit),
        to.inner("Format", format),
        to.inner("Page", page),
        to.inner("View", view),
        to.inner("Help", help),
    ];
    together(new.into_iter().chain(parts).chain(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_row_does_what_it_says() {
        fn titles(entries: &[MenuEntry], all: &mut Vec<Option<String>>) {
            for entry in entries {
                match entry {
                    MenuEntry::Item { title, submenu, .. } => {
                        all.push(submenu.is_empty().then(|| title.clone()));
                        titles(submenu, all);
                    }
                    MenuEntry::Separator => all.push(None),
                }
            }
        }
        let menu = all(&Here {
            page: true,
            text: true,
            ..Here::default()
        });
        let mut rows = Vec::new();
        titles(&menu.entries, &mut rows);
        let picks: Vec<bool> = menu.picks.iter().map(Option::is_some).collect();
        assert_eq!(rows.iter().map(Option::is_some).collect::<Vec<_>>(), picks);
        let bold = rows
            .iter()
            .position(|title| title.as_deref() == Some("Bold"))
            .unwrap();
        assert!(menu.picks[bold].as_ref().unwrap().as_any().is::<Bold>());
    }
}
