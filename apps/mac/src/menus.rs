//! The menu bar.

use std::cell::RefCell;

use gpui::Action;
use native_gpui::{
    MenuCommand as Command, MenuSection, TextCommand, add_menu, extend_menu, on_menu_enabled,
    on_menu_state, on_menu_title, replace_about_row, set_menu,
};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{NSApplication, NSEventModifierFlags, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

use quire_core::keybinds::Key;
use quire_core::store::{Look, Typeface};

use crate::keys::*;
use crate::{prefs, updates};

/// Rows that NativeGPUI brings with American spelling.
const SPELLINGS: [(&str, &str); 2] = [
    ("Customize Toolbar…", "Customise Toolbar…"),
    ("Minimize", "Minimise"),
];

const UPDATES: &str = "Check for Updates…";

/// What there is to read about Quire.
pub const HELP: &str = "https://github.com/shozed/quire/wiki/About-Quire";

/// What there is to do with what is open, for the rows that depend on it.
#[derive(Default)]
pub struct Here {
    pub back: bool,
    pub onward: bool,
    /// Whether there is a page beside another.
    pub split: bool,
    /// Whether there is something that one could be beside.
    pub shown: bool,
    /// Whether there is a folder open.
    pub open: bool,
    pub page: bool,
    /// Whether it has text, and is not a database.
    pub text: bool,
    pub favorite: bool,
    pub template: bool,
    pub look: Look,
}

thread_local! {
    /// AppKit asks about the rows while GPUI is busy, so the answers have to be there already.
    static HERE: RefCell<Here> = RefCell::default();
    /// What the rows are called when they are made, and the commands behind them.
    static NAMES: RefCell<Vec<(String, String)>> = RefCell::default();
    /// The rows whose keys can be changed, under the names of their commands.
    static KEYED: RefCell<Vec<(String, Retained<NSMenuItem>)>> = RefCell::default();
}

pub fn tell(here: Here) {
    HERE.set(here);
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
    } else if action.is::<FontSystem>() {
        Some(font(Typeface::System))
    } else if action.is::<FontSerif>() {
        Some(font(Typeface::Serif))
    } else if action.is::<FontMono>() {
        Some(font(Typeface::Mono))
    } else if action.is::<ToggleSpelling>() {
        Some(prefs::get().spelling)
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
        here.shown
    } else if any!(
        ToggleSmallText,
        ToggleFullWidth,
        PageStatistics,
        FontSystem,
        FontSerif,
        FontMono,
        NextMisspelt
    ) {
        here.text
    } else if action.is::<AddGuide>() {
        here.open
    } else if action.is::<CheckForUpdates>() {
        updates::can_check()
    } else if any!(
        ToggleFavorite,
        EditIcon,
        DuplicatePage,
        MovePage,
        CopyPageLink,
        MoveToTrash,
        NewSubpage,
        Reveal,
        ExportMarkdown,
        ExportHtml,
        ExportPdf,
        ToggleTemplate,
        FindInPage,
        ReplaceInPage
    ) {
        here.page
    } else {
        true
    }
}

fn does(title: &str, action: impl Action) -> Command {
    NAMES.with_borrow_mut(|names| names.push((title.to_owned(), id_of(&action))));
    Command::new(title, action)
}

pub fn install() {
    on_menu_state(|action| HERE.with_borrow(|here| is_ticked(action, here)));
    on_menu_enabled(|action| HERE.with_borrow(|here| is_enabled(action, here)));
    on_menu_title(|action| {
        let action = action.as_any();
        HERE.with_borrow(|here| match action {
            _ if action.is::<ToggleFavorite>() => Some(star(here.favorite).into()),
            _ if action.is::<ToggleSplit>() => Some(split(here.split).into()),
            _ => None,
        })
    });
    replace_about_row(OpenAbout);
    set_menu(
        "File",
        [
            does("New Tab", NewTab),
            does("New Page", NewPage),
            does("New Page Inside", NewSubpage),
            does("New from Template…", NewFromTemplate),
            does("New Database", NewDatabase),
            Command::separator(),
            does("Choose Folder…", OpenFolder),
            does("Quick Open…", QuickOpen),
            Command::separator(),
            does("Close Tab", CloseTab),
            does("Close Window", CloseWindow),
            Command::separator(),
            does("Import…", Import),
            Command::submenu(
                "Export",
                [
                    does("Markdown or CSV…", ExportMarkdown),
                    does("HTML…", ExportHtml),
                    does("PDF…", ExportPdf),
                ],
            ),
            does("Show in Finder", Reveal),
        ],
    );
    set_menu(
        "Edit",
        [
            does("Undo", Undo).edits_text(TextCommand::Undo),
            does("Redo", Redo).edits_text(TextCommand::Redo),
            Command::separator(),
            does("Cut", Cut).edits_text(TextCommand::Cut),
            does("Copy", Copy).edits_text(TextCommand::Copy),
            does("Paste", Paste).edits_text(TextCommand::Paste),
            does("Paste as Plain Text", PastePlain),
            does("Select All", SelectAll).edits_text(TextCommand::SelectAll),
            Command::separator(),
            does("Find…", FindInPage),
            does("Find and Replace…", ReplaceInPage),
            does("Find Next", FindNext),
            does("Find Previous", FindPrevious),
            Command::separator(),
            Command::submenu(
                "Spelling",
                [
                    does("Find Next Misspelling", NextMisspelt),
                    does("Check Spelling While Typing", ToggleSpelling),
                ],
            ),
        ],
    );
    add_menu(
        "Format",
        [
            does("Bold", Bold),
            does("Italic", Italic),
            does("Underline", Underline),
            does("Strikethrough", Strikethrough),
            does("Code", InlineCode),
            does("Equation", InlineEquation),
            does("Link…", AddLink),
            Command::separator(),
            does("Text", PlainText),
            does("Heading 1", Heading1),
            does("Heading 2", Heading2),
            does("Heading 3", Heading3),
            does("To-do List", TodoList),
            does("Bulleted List", BulletList),
            does("Numbered List", NumberedList),
            does("Toggle List", ToggleList),
            does("Code Block", CodeBlock),
            does("Quote", QuoteBlock),
            does("Callout", CalloutBlock),
            Command::separator(),
            does("Tick Off", ToggleDone),
            does("Duplicate Block", Duplicate),
            does("Move Block Up", MoveUp),
            does("Move Block Down", MoveDown),
        ],
    );
    add_menu(
        "Page",
        [
            does("Back", Back),
            does("Forward", Forward),
            Command::separator(),
            does(star(false), ToggleFavorite),
            does("Change Icon…", EditIcon),
            Command::submenu(
                "Font",
                [
                    does("System", FontSystem),
                    does("Serif", FontSerif),
                    does("Mono", FontMono),
                ],
            ),
            does("Small Text", ToggleSmallText),
            does("Full Width", ToggleFullWidth),
            does("Use as Template", ToggleTemplate),
            Command::separator(),
            does("Page Statistics", PageStatistics),
            Command::separator(),
            does("Duplicate", DuplicatePage),
            does("Move To…", MovePage),
            does("Copy Link", CopyPageLink),
            Command::separator(),
            does("Move to Bin", MoveToTrash),
        ],
    );
    extend_menu(
        MenuSection::View,
        [
            Command::separator(),
            does(split(false), ToggleSplit),
            Command::separator(),
            does("Show Next Tab", NextTab),
            does("Show Previous Tab", PreviousTab),
            Command::separator(),
            does("Show Home", ShowHome),
            does("Show Calendar", ShowCalendar),
            does("Show Tasks", ShowTasks),
            does("Show Bin", ShowTrash),
        ],
    );
    extend_menu(
        MenuSection::App,
        [
            does(UPDATES, CheckForUpdates),
            does("Settings…", OpenSettings),
            Command::separator(),
        ],
    );
    extend_menu(
        MenuSection::Help,
        [
            does("Quire Help", OpenHelp),
            does("Add Welcome Guide…", AddGuide),
        ],
    );
    let Some(bar) = bar() else {
        return;
    };
    respell(&bar);
    raise_updates(&bar);
    drop_unused(&bar);
    show_keys();
}

/// What the settings are called.
pub fn settings() -> &'static str {
    "Settings"
}

pub fn split(open: bool) -> &'static str {
    if open {
        "Close Split View"
    } else {
        "Open Split View…"
    }
}

fn star(favorite: bool) -> &'static str {
    if favorite {
        "Remove from Favourites"
    } else {
        "Add to Favourites"
    }
}

fn bar() -> Option<Retained<NSMenu>> {
    NSApplication::sharedApplication(MainThreadMarker::new()?).mainMenu()
}

/// Its place on a Mac is right below About, where NativeGPUI puts nothing.
fn raise_updates(bar: &NSMenu) {
    let app = bar.itemAtIndex(0).and_then(|item| item.submenu());
    let row = app
        .as_ref()
        .and_then(|app| app.itemWithTitle(&NSString::from_str(UPDATES)));
    if let (Some(app), Some(row)) = (app, row) {
        app.removeItem(&row);
        app.insertItem_atIndex(&row, 1);
    }
}

/// Takes out what NativeGPUI has rows for and Quire does not have: a help book, and windows as tabs of one
/// another. The tabs and the help of Quire have rows of their own.
fn drop_unused(bar: &NSMenu) {
    let unused = [
        sel!(showHelp:),
        sel!(toggleTabBar:),
        sel!(toggleTabOverview:),
        sel!(selectNextTab:),
        sel!(selectPreviousTab:),
        sel!(moveTabToNewWindow:),
        sel!(mergeAllWindows:),
    ];
    for menu in bar.itemArray().iter().filter_map(|item| item.submenu()) {
        let mut parted = true;
        for row in menu.itemArray() {
            let is_line = row.isSeparatorItem();
            // Nor a line right after another, with nothing left between the two.
            if row.action().is_some_and(|action| unused.contains(&action)) || is_line && parted {
                menu.removeItem(&row);
            } else {
                parted = is_line;
            }
        }
    }
}

/// Finds those rows, which NativeGPUI has made.
fn find(
    menu: &NSMenu,
    names: &[(String, String)],
    found: &mut Vec<(String, Retained<NSMenuItem>)>,
) {
    for row in menu.itemArray() {
        let title = row.title().to_string();
        if let Some(menu) = row.submenu() {
            find(&menu, names, found);
        } else if row.action() == Some(sel!(toggleSidebar:)) {
            found.push(("TogglePane".to_owned(), row));
        } else if row.representedObject().is_none() {
            // One of AppKit's own, some of which are called the same.
        } else if title.starts_with("About ") {
            found.push((id_of(&OpenAbout), row));
        } else if let Some((_, id)) = names.iter().find(|(own, _)| *own == title) {
            found.push((id.clone(), row));
        }
    }
}

/// Has the rows show the keys that do the same, which AppKit then also listens for.
pub fn show_keys() {
    KEYED.with_borrow_mut(|keyed| {
        if keyed.is_empty()
            && let Some(bar) = bar()
        {
            NAMES.with_borrow(|names| find(&bar, names, keyed));
        }
        let all = &prefs::get().keybinds;
        for (id, row) in keyed {
            let (key, held) = all
                .keys(id)
                .first()
                .and_then(equivalent)
                .unwrap_or((String::new(), NSEventModifierFlags::empty()));
            row.setKeyEquivalent(&NSString::from_str(&key));
            row.setKeyEquivalentModifierMask(held);
        }
    });
}

/// How AppKit writes keys.
fn equivalent(key: &Key) -> Option<(String, NSEventModifierFlags)> {
    let sign = match key.name.as_str() {
        "backspace" => '\u{8}',
        "tab" => '\t',
        "enter" => '\r',
        "escape" => '\u{1b}',
        "space" => ' ',
        "up" => '\u{f700}',
        "down" => '\u{f701}',
        "left" => '\u{f702}',
        "right" => '\u{f703}',
        "insert" => '\u{f727}',
        "delete" => '\u{f728}',
        "home" => '\u{f729}',
        "end" => '\u{f72b}',
        "pageup" => '\u{f72c}',
        "pagedown" => '\u{f72d}',
        name => match name
            .strip_prefix('f')
            .and_then(|number| number.parse::<u32>().ok())
        {
            Some(number) => char::from_u32(0xf703 + number)?,
            None => name.chars().next()?,
        },
    };
    let held = [
        (key.control, NSEventModifierFlags::Control),
        (key.alt, NSEventModifierFlags::Option),
        (key.shift, NSEventModifierFlags::Shift),
        (key.command, NSEventModifierFlags::Command),
    ];
    let held = held
        .into_iter()
        .filter(|(held, _)| *held)
        .fold(NSEventModifierFlags::empty(), |all, (_, one)| all | one);
    Some((sign.to_string(), held))
}

fn respell(bar: &NSMenu) {
    for menu in bar.itemArray().iter().filter_map(|item| item.submenu()) {
        for (american, british) in SPELLINGS {
            if let Some(row) = menu.itemWithTitle(&NSString::from_str(american)) {
                row.setTitle(&NSString::from_str(british));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_as_appkit_does() {
        let equivalent = |text: &str| {
            Key::parse(text, quire_core::keybinds::System::Mac)
                .as_ref()
                .and_then(equivalent)
        };
        let (command, shift) = (NSEventModifierFlags::Command, NSEventModifierFlags::Shift);
        assert_eq!(
            equivalent("mod-shift-n"),
            Some(("n".to_owned(), command | shift))
        );
        assert_eq!(
            equivalent("f5"),
            Some(("\u{f708}".to_owned(), NSEventModifierFlags::empty()))
        );
        assert_eq!(equivalent("mod-f"), Some(("f".to_owned(), command)));
        assert_eq!(equivalent("mod-up"), Some(("\u{f700}".to_owned(), command)));
    }
}
