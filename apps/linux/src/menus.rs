//! The main menu, behind the button with the three lines.

use gpui::{Action, App, FocusHandle, Window};
use quire_core::store::{Look, Typeface};

use crate::keys::*;
use crate::menu::{Menu, MenuEntry};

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
    /// Whether words that are wrong are marked.
    pub spelling: bool,
    /// Whether one can look for a new version now.
    pub updates: bool,
    pub look: Look,
}

fn is_ticked(action: &dyn Action, here: &Here) -> Option<bool> {
    let action = action.as_any();
    let font = |face| here.text && here.look.typeface == face;
    if action.is::<ToggleSmallText>() {
        Some(here.text && here.look.small_text)
    } else if action.is::<ToggleFullWidth>() {
        Some(here.text && here.look.full_width)
    } else if action.is::<ToggleTemplate>() {
        Some(here.template)
    } else if action.is::<TogglePane>() {
        Some(here.pane)
    } else if action.is::<ToggleSpelling>() {
        Some(here.spelling)
    } else if action.is::<FontSystem>() {
        Some(font(Typeface::System))
    } else if action.is::<FontSerif>() {
        Some(font(Typeface::Serif))
    } else if action.is::<FontMono>() {
        Some(font(Typeface::Mono))
    } else {
        None
    }
}

fn is_enabled(action: &dyn Action, here: &Here) -> bool {
    let action = action.as_any();
    macro_rules! any {
        ($($kind:ty),*) => { $(action.is::<$kind>())||* };
    }
    if action.is::<Back>() {
        here.back
    } else if action.is::<Forward>() {
        here.onward
    } else if action.is::<ToggleSplit>() {
        here.split || here.shown
    } else if action.is::<CheckForUpdates>() {
        here.updates
    } else if any!(
        ToggleSmallText, ToggleFullWidth, FontSystem, FontSerif, FontMono, Bold, Italic, Underline,
        Strikethrough, InlineCode, InlineEquation, AddLink, PlainText, Heading1, Heading2, Heading3, TodoList,
        BulletList, NumberedList, ToggleList, CodeBlock, QuoteBlock, CalloutBlock, ToggleDone, Duplicate,
        MoveUp, MoveDown, NextMisspelt
    ) {
        here.text
    } else if any!(
        ToggleFavorite, EditIcon, DuplicatePage, MovePage, CopyPageLink, MoveToTrash,
        NewSubpage, RevealInFiles, ExportMarkdown, ExportHtml, ExportPdf,
        ToggleTemplate, FindInPage, ReplaceInPage
    ) {
        here.page
    } else {
        true
    }
}

type Pick = Box<dyn Action>;
type Part = Menu<Pick>;

/// Makes rows that are about what is open.
struct Rows<'a>(&'a Here);

impl Rows<'_> {
    fn row(&self, title: &'static str, action: impl Action, keys: &'static str) -> Part {
        let entry = MenuEntry::item(title)
            .enabled(is_enabled(&action, self.0))
            .checked(is_ticked(&action, self.0).unwrap_or_default())
            .key(keys);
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
    if crate::theme::adwaita() { "Preferences" } else { "Settings" }
}

/// The main menu of GNOME apps, which is short: what is about the page has its own, and the rest has keys.
pub fn primary(here: &Here) -> Part {
    let to = Rows(here);
    together([
        to.row("New Page", NewPage, "Ctrl+N"),
        to.row("New from Template…", NewFromTemplate, "Ctrl+Alt+N"),
        to.row("New Database", NewDatabase, ""),
        to.row("New Tab", NewTab, "Ctrl+T"),
        line(),
        to.row("Find in Page…", FindInPage, "Ctrl+F"),
        to.row(split(here.split), ToggleSplit, "Ctrl+Shift+D"),
        line(),
        to.row("Choose Folder…", OpenFolder, "Ctrl+O"),
        to.row("Import…", Import, ""),
        line(),
        to.row(settings(), OpenSettings, "Ctrl+,"),
        to.row("Keyboard Shortcuts", ShowShortcuts, "Ctrl+?"),
        to.row("Check for Updates…", CheckForUpdates, ""),
        to.row("About Quire", OpenAbout, ""),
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
        to.row("New Tab", NewTab, "Ctrl+T"),
        to.row("New Page", NewPage, "Ctrl+N"),
        to.row("New Page Inside", NewSubpage, "Ctrl+Shift+N"),
        to.row("New from Template…", NewFromTemplate, "Ctrl+Alt+N"),
        to.row("New Database", NewDatabase, ""),
        line(),
        to.row("Quick Open…", QuickOpen, "Ctrl+P"),
        to.row("Choose Folder…", OpenFolder, "Ctrl+O"),
        to.row("Import…", Import, ""),
        line(),
        to.row("Check for Updates…", CheckForUpdates, ""),
        to.row("About Quire", OpenAbout, ""),
        line(),
    ];
    let edit = [
        to.row("Undo", Undo, "Ctrl+Z"),
        to.row("Redo", Redo, "Ctrl+Y"),
        line(),
        to.row("Cut", Cut, "Ctrl+X"),
        to.row("Copy", Copy, "Ctrl+C"),
        to.row("Paste", Paste, "Ctrl+V"),
        to.row("Paste as Plain Text", PastePlain, "Ctrl+Shift+V"),
        to.row("Select All", SelectAll, "Ctrl+A"),
        line(),
        to.row("Find…", FindInPage, "Ctrl+F"),
        to.row("Replace…", ReplaceInPage, "Ctrl+H"),
        to.row("Find Next", FindNext, "F3"),
        to.row("Find Previous", FindPrevious, "Shift+F3"),
        line(),
        to.inner(
            "Spelling",
            [
                to.row("Find Next Misspelling", NextMisspelt, "F7"),
                to.row("Check Spelling While Typing", ToggleSpelling, ""),
            ],
        ),
    ];
    let format = [
        to.row("Bold", Bold, "Ctrl+B"),
        to.row("Italic", Italic, "Ctrl+I"),
        to.row("Underline", Underline, "Ctrl+U"),
        to.row("Strikethrough", Strikethrough, "Ctrl+Shift+S"),
        to.row("Code", InlineCode, "Ctrl+E"),
        to.row("Equation", InlineEquation, "Ctrl+Shift+E"),
        to.row("Link…", AddLink, "Ctrl+K"),
        line(),
        to.inner(
            "Turn Into",
            [
                to.row("Text", PlainText, "Ctrl+Alt+0"),
                to.row("Heading 1", Heading1, "Ctrl+Alt+1"),
                to.row("Heading 2", Heading2, "Ctrl+Alt+2"),
                to.row("Heading 3", Heading3, "Ctrl+Alt+3"),
                to.row("To-do List", TodoList, "Ctrl+Alt+4"),
                to.row("Bulleted List", BulletList, "Ctrl+Alt+5"),
                to.row("Numbered List", NumberedList, "Ctrl+Alt+6"),
                to.row("Toggle List", ToggleList, "Ctrl+Alt+7"),
                to.row("Code Block", CodeBlock, "Ctrl+Alt+8"),
                to.row("Quote", QuoteBlock, ""),
                to.row("Callout", CalloutBlock, ""),
            ],
        ),
        line(),
        to.row("Tick Off", ToggleDone, "Ctrl+Enter"),
        to.row("Duplicate Block", Duplicate, "Ctrl+D"),
        to.row("Move Block Up", MoveUp, "Alt+Shift+Up"),
        to.row("Move Block Down", MoveDown, "Alt+Shift+Down"),
    ];
    let page = [
        to.row("Back", Back, "Alt+Left"),
        to.row("Forward", Forward, "Alt+Right"),
        line(),
        to.row(star(here.favorite), ToggleFavorite, ""),
        to.row("Change Icon…", EditIcon, ""),
        to.inner(
            "Font",
            [
                to.row("System", FontSystem, ""),
                to.row("Serif", FontSerif, ""),
                to.row("Mono", FontMono, ""),
            ],
        ),
        to.row("Small Text", ToggleSmallText, ""),
        to.row("Full Width", ToggleFullWidth, ""),
        to.row("Use as Template", ToggleTemplate, ""),
        line(),
        to.inner(
            "Export",
            [
                to.row("Markdown or CSV…", ExportMarkdown, ""),
                to.row("HTML…", ExportHtml, ""),
                to.row("PDF…", ExportPdf, ""),
            ],
        ),
        to.row("Show in Files", RevealInFiles, "Ctrl+Shift+R"),
        line(),
        to.row("Duplicate", DuplicatePage, ""),
        to.row("Move To…", MovePage, "Ctrl+Shift+P"),
        to.row("Copy Link", CopyPageLink, "Ctrl+Shift+L"),
        line(),
        to.row("Move to Bin", MoveToTrash, ""),
    ];
    let view = [
        to.row("Sidebar", TogglePane, "Ctrl+\\"),
        to.row(split(here.split), ToggleSplit, "Ctrl+Shift+D"),
        line(),
        to.row("Next Tab", NextTab, "Ctrl+Tab"),
        to.row("Previous Tab", PreviousTab, "Ctrl+Shift+Tab"),
        line(),
        to.row("Calendar", ShowCalendar, ""),
        to.row("Tasks", ShowTasks, ""),
        to.row("Bin", ShowTrash, ""),
    ];
    let end = [
        line(),
        to.row(settings(), OpenSettings, "Ctrl+,"),
        line(),
        to.row("Close Tab", CloseTab, "Ctrl+W"),
        to.row("Close Window", CloseWindow, "Ctrl+Shift+W"),
    ];
    let parts =
        [to.inner("Edit", edit), to.inner("Format", format), to.inner("Page", page), to.inner("View", view)];
    together(new.into_iter().chain(parts).chain(end))
}

fn star(favorite: bool) -> &'static str {
    if favorite { "Remove from Favourites" } else { "Add to Favourites" }
}

pub fn split(open: bool) -> &'static str {
    if open { "Close Split View" } else { "Open Split View…" }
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
        let menu = all(&Here { page: true, text: true, ..Here::default() });
        let mut rows = Vec::new();
        titles(&menu.entries, &mut rows);
        let picks: Vec<bool> = menu.picks.iter().map(Option::is_some).collect();
        assert_eq!(rows.iter().map(Option::is_some).collect::<Vec<_>>(), picks);
        let bold = rows.iter().position(|title| title.as_deref() == Some("Bold")).unwrap();
        assert!(menu.picks[bold].as_ref().unwrap().as_any().is::<Bold>());
    }
}
