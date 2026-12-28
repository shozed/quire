//! The menu bar.

use gpui::{Action, App, FocusHandle, Window};
use gpui_winui::{
    MenuBar, MenuBarItem, MenuFlyoutItem, MenuFlyoutItemBase as Entry, MenuFlyoutSeparator, MenuFlyoutSubItem,
    ToggleMenuFlyoutItem,
};
use quire_core::store::{Look, Typeface};

use crate::keys::*;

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
    /// What had the keys last, which is what the rows are about and not the menu.
    pub focus: Option<FocusHandle>,
    /// The whole window, for when that is no longer there.
    pub root: Option<FocusHandle>,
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
        NewSubpage, RevealInExplorer, ExportMarkdown, ExportHtml, ExportPdf,
        ToggleTemplate, FindInPage, ReplaceInPage
    ) {
        here.page
    } else {
        true
    }
}

/// Makes rows that are about what is open.
struct Rows<'a>(&'a Here);

impl Rows<'_> {
    fn row(&self, title: &'static str, action: impl Action, keys: &'static str) -> Entry {
        let enabled = is_enabled(&action, self.0);
        let ticked = is_ticked(&action, self.0);
        let (focus, root) = (self.0.focus.clone(), self.0.root.clone());
        let act = move |window: &mut Window, cx: &mut App| {
            // The bar has taken the keys from the text that this is for. With them at something that went with
            // its page, nothing would hear of this.
            let there = |focus: &&FocusHandle| root.as_ref().is_some_and(|root| root.contains(focus, window));
            if let Some(focus) = focus.as_ref().filter(there).or(root.as_ref()) {
                window.focus(focus, cx);
            }
            let action = action.boxed_clone();
            window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
        };
        match ticked {
            Some(ticked) => ToggleMenuFlyoutItem::new(title)
                .checked(ticked)
                .disabled(!enabled)
                .keyboard_accelerator_text(keys)
                .on_change(move |_, window, cx| act(window, cx))
                .into(),
            None => MenuFlyoutItem::new(title)
                .disabled(!enabled)
                .keyboard_accelerator_text(keys)
                .on_click(act)
                .into(),
        }
    }

    fn inner(&self, title: &'static str, rows: impl IntoIterator<Item = Entry>) -> Entry {
        MenuFlyoutSubItem::new(title).items(rows).into()
    }
}

fn line() -> Entry {
    MenuFlyoutSeparator.into()
}

pub fn bar(here: &Here) -> MenuBar {
    let to = Rows(here);
    let file = [
        to.row("New Tab", NewTab, "Ctrl+T"),
        to.row("New Page", NewPage, "Ctrl+N"),
        to.row("New Page Inside", NewSubpage, "Ctrl+Shift+N"),
        to.row("New from Template…", NewFromTemplate, "Ctrl+Alt+N"),
        to.row("New Database", NewDatabase, ""),
        line(),
        to.row("Choose Folder…", OpenFolder, "Ctrl+O"),
        to.row("Quick Open…", QuickOpen, "Ctrl+P"),
        line(),
        to.row("Import…", Import, ""),
        to.inner(
            "Export",
            [
                to.row("Markdown or CSV…", ExportMarkdown, ""),
                to.row("HTML…", ExportHtml, ""),
                to.row("PDF…", ExportPdf, ""),
            ],
        ),
        to.row("Show in File Explorer", RevealInExplorer, "Ctrl+Shift+R"),
        line(),
        to.row("Settings", OpenSettings, "Ctrl+,"),
        to.row("Check for Updates…", CheckForUpdates, ""),
        to.row("About Quire", OpenAbout, ""),
        line(),
        to.row("Close Tab", CloseTab, "Ctrl+W"),
        to.row("Close Window", CloseWindow, "Ctrl+Shift+W"),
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
        to.row("Duplicate", DuplicatePage, ""),
        to.row("Move To…", MovePage, "Ctrl+Shift+P"),
        to.row("Copy Link", CopyPageLink, "Ctrl+Shift+L"),
        line(),
        to.row("Move to Bin", MoveToTrash, ""),
    ];
    let view = [
        to.row("Navigation Pane", TogglePane, "Ctrl+\\"),
        to.row(split(here.split), ToggleSplit, "Ctrl+Shift+D"),
        line(),
        to.row("Next Tab", NextTab, "Ctrl+Tab"),
        to.row("Previous Tab", PreviousTab, "Ctrl+Shift+Tab"),
        line(),
        to.row("Calendar", ShowCalendar, ""),
        to.row("Tasks", ShowTasks, ""),
        to.row("Bin", ShowTrash, ""),
    ];
    MenuBar::new("menus")
        .item(MenuBarItem::new("File").items(file))
        .item(MenuBarItem::new("Edit").items(edit))
        .item(MenuBarItem::new("Format").items(format))
        .item(MenuBarItem::new("Page").items(page))
        .item(MenuBarItem::new("View").items(view))
}

fn star(favorite: bool) -> &'static str {
    if favorite { "Remove from Favourites" } else { "Add to Favourites" }
}

pub fn split(open: bool) -> &'static str {
    if open { "Close Split View" } else { "Open Split View…" }
}
