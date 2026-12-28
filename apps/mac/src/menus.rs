//! The menu bar.

use std::cell::RefCell;

use gpui::Action;
use native_gpui::{
    MenuCommand as Command, MenuSection, TextCommand, add_menu, extend_menu, on_menu_enabled,
    on_menu_state, on_menu_title, replace_about_row, set_menu,
};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSMenu};
use objc2_foundation::NSString;

use quire_core::store::{Look, Typeface};

use crate::keys::*;
use crate::{prefs, updates};

/// Rows that NativeGPUI brings with American spelling.
const SPELLINGS: [(&str, &str); 2] =
    [("Customize Toolbar…", "Customise Toolbar…"), ("Minimize", "Minimise")];

const UPDATES: &str = "Check for Updates…";

/// What there is to do with what is open, for the rows that depend on it.
#[derive(Default)]
pub struct Here {
    pub back: bool,
    pub onward: bool,
    /// Whether there is a page beside another.
    pub split: bool,
    /// Whether there is something that one could be beside.
    pub shown: bool,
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
    } else if any!(ToggleSmallText, ToggleFullWidth, FontSystem, FontSerif, FontMono, NextMisspelt) {
        here.text
    } else if action.is::<CheckForUpdates>() {
        updates::can_check()
    } else if any!(
        ToggleFavorite, EditIcon, DuplicatePage, MovePage, CopyPageLink, MoveToTrash,
        NewSubpage, RevealInFinder, ExportMarkdown, ExportHtml, ExportPdf,
        ToggleTemplate, FindInPage, ReplaceInPage
    ) {
        here.page
    } else {
        true
    }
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
            Command::new("New Tab", NewTab).key("cmd-t"),
            Command::new("New Page", NewPage).key("cmd-n"),
            Command::new("New Page Inside", NewSubpage).key("cmd-shift-n"),
            Command::new("New from Template…", NewFromTemplate).key("cmd-alt-n"),
            Command::new("New Database", NewDatabase),
            Command::separator(),
            Command::new("Choose Folder…", OpenFolder).key("cmd-o"),
            Command::new("Quick Open…", QuickOpen).key("cmd-p"),
            Command::separator(),
            Command::new("Close Tab", CloseTab).key("cmd-w"),
            Command::new("Close Window", CloseWindow).key("cmd-shift-w"),
            Command::separator(),
            Command::new("Import…", Import),
            Command::submenu(
                "Export",
                [
                    Command::new("Markdown or CSV…", ExportMarkdown),
                    Command::new("HTML…", ExportHtml),
                    Command::new("PDF…", ExportPdf),
                ],
            ),
            Command::new("Show in Finder", RevealInFinder).key("cmd-shift-r"),
        ],
    );
    set_menu(
        "Edit",
        [
            Command::new("Undo", Undo).key("cmd-z").edits_text(TextCommand::Undo),
            Command::new("Redo", Redo)
                .key("cmd-shift-z")
                .edits_text(TextCommand::Redo),
            Command::separator(),
            Command::new("Cut", Cut).key("cmd-x").edits_text(TextCommand::Cut),
            Command::new("Copy", Copy).key("cmd-c").edits_text(TextCommand::Copy),
            Command::new("Paste", Paste)
                .key("cmd-v")
                .edits_text(TextCommand::Paste),
            Command::new("Paste as Plain Text", PastePlain).key("cmd-shift-v"),
            Command::new("Select All", SelectAll)
                .key("cmd-a")
                .edits_text(TextCommand::SelectAll),
            Command::separator(),
            Command::new("Find…", FindInPage).key("cmd-f"),
            Command::new("Find and Replace…", ReplaceInPage).key("alt-cmd-f"),
            Command::new("Find Next", FindNext).key("cmd-g"),
            Command::new("Find Previous", FindPrevious).key("cmd-shift-g"),
            Command::separator(),
            Command::submenu(
                "Spelling",
                [
                    Command::new("Find Next Misspelling", NextMisspelt).key("cmd-;"),
                    Command::new("Check Spelling While Typing", ToggleSpelling),
                ],
            ),
        ],
    );
    add_menu(
        "Format",
        [
            Command::new("Bold", Bold).key("cmd-b"),
            Command::new("Italic", Italic).key("cmd-i"),
            Command::new("Underline", Underline).key("cmd-u"),
            Command::new("Strikethrough", Strikethrough).key("cmd-shift-s"),
            Command::new("Code", InlineCode).key("cmd-e"),
            Command::new("Equation", InlineEquation).key("cmd-shift-e"),
            Command::new("Link…", AddLink).key("cmd-k"),
            Command::separator(),
            Command::new("Text", PlainText).key("cmd-alt-0"),
            Command::new("Heading 1", Heading1).key("cmd-alt-1"),
            Command::new("Heading 2", Heading2).key("cmd-alt-2"),
            Command::new("Heading 3", Heading3).key("cmd-alt-3"),
            Command::new("To-do List", TodoList).key("cmd-alt-4"),
            Command::new("Bulleted List", BulletList).key("cmd-alt-5"),
            Command::new("Numbered List", NumberedList).key("cmd-alt-6"),
            Command::new("Toggle List", ToggleList).key("cmd-alt-7"),
            Command::new("Code Block", CodeBlock).key("cmd-alt-8"),
            Command::new("Quote", QuoteBlock),
            Command::new("Callout", CalloutBlock),
            Command::separator(),
            Command::new("Tick Off", ToggleDone).key("cmd-enter"),
            Command::new("Duplicate Block", Duplicate).key("cmd-d"),
            Command::new("Move Block Up", MoveUp).key("alt-shift-up"),
            Command::new("Move Block Down", MoveDown).key("alt-shift-down"),
        ],
    );
    add_menu(
        "Page",
        [
            Command::new("Back", Back).key("cmd-["),
            Command::new("Forward", Forward).key("cmd-]"),
            Command::separator(),
            Command::new(star(false), ToggleFavorite),
            Command::new("Change Icon…", EditIcon),
            Command::submenu(
                "Font",
                [
                    Command::new("System", FontSystem),
                    Command::new("Serif", FontSerif),
                    Command::new("Mono", FontMono),
                ],
            ),
            Command::new("Small Text", ToggleSmallText),
            Command::new("Full Width", ToggleFullWidth),
            Command::new("Use as Template", ToggleTemplate),
            Command::separator(),
            Command::new("Duplicate", DuplicatePage),
            Command::new("Move To…", MovePage).key("cmd-shift-p"),
            Command::new("Copy Link", CopyPageLink).key("cmd-shift-l"),
            Command::separator(),
            Command::new("Move to Bin", MoveToTrash),
        ],
    );
    extend_menu(
        MenuSection::View,
        [
            Command::separator(),
            Command::new(split(false), ToggleSplit).key("cmd-shift-d"),
            Command::separator(),
            Command::new("Show Next Tab", NextTab).key("ctrl-tab"),
            Command::new("Show Previous Tab", PreviousTab).key("ctrl-shift-tab"),
            Command::separator(),
            Command::new("Show Calendar", ShowCalendar),
            Command::new("Show Tasks", ShowTasks),
            Command::new("Show Bin", ShowTrash),
        ],
    );
    extend_menu(
        MenuSection::App,
        [
            Command::new(UPDATES, CheckForUpdates),
            Command::new("Settings…", OpenSettings).key("cmd-,"),
            Command::separator(),
        ],
    );
    let Some(bar) = bar() else {
        return;
    };
    respell(&bar);
    raise_updates(&bar);
}

pub fn split(open: bool) -> &'static str {
    if open { "Close Split View" } else { "Open Split View…" }
}

fn star(favorite: bool) -> &'static str {
    if favorite { "Remove from Favourites" } else { "Add to Favourites" }
}

fn bar() -> Option<Retained<NSMenu>> {
    NSApplication::sharedApplication(MainThreadMarker::new()?).mainMenu()
}

/// Its place on a Mac is right below About, where NativeGPUI puts nothing.
fn raise_updates(bar: &NSMenu) {
    let app = bar.itemAtIndex(0).and_then(|item| item.submenu());
    let row = app.as_ref().and_then(|app| app.itemWithTitle(&NSString::from_str(UPDATES)));
    if let (Some(app), Some(row)) = (app, row) {
        app.removeItem(&row);
        app.insertItem_atIndex(&row, 1);
    }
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
