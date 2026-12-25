//! The menu bar.

use native_gpui::{MenuCommand as Command, MenuSection, TextCommand, add_menu, extend_menu, set_menu};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::NSString;

use crate::keys::*;

/// Rows that NativeGPUI brings with American spelling.
const SPELLINGS: [(&str, &str); 2] =
    [("Customize Toolbar…", "Customise Toolbar…"), ("Minimize", "Minimise")];

pub fn install() {
    set_menu(
        "File",
        [
            Command::new("New Tab", NewTab).key("cmd-t"),
            Command::new("New Page", NewPage).key("cmd-n"),
            Command::new("New Page Inside", NewSubpage).key("cmd-shift-n"),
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
            Command::new("Find Next", FindNext).key("cmd-g"),
            Command::new("Find Previous", FindPrevious).key("cmd-shift-g"),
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
            Command::new("Add to or Remove from Favourites", ToggleFavorite),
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
        [Command::new("Settings…", OpenSettings).key("cmd-,"), Command::separator()],
    );
    respell();
}

fn respell() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(bar) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return;
    };
    for menu in bar.itemArray().iter().filter_map(|item| item.submenu()) {
        for (american, british) in SPELLINGS {
            if let Some(row) = menu.itemWithTitle(&NSString::from_str(american)) {
                row.setTitle(&NSString::from_str(british));
            }
        }
    }
}
