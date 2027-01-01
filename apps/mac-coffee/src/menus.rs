//! The menu bar. Each row goes by the name that the core has for its command, which also says its keys.

use coffee::*;
use quire_core::keybinds::Key;
use quire_core::store::Typeface;

use crate::shell::{self, Doorkeeper, Shell};
use crate::{prefs, settings};

/// What there is to read about Quire.
pub const HELP: &str = "https://github.com/shozed/quire/wiki/About-Quire";

/// Signs that are typed with Shift, which Coffee knows by the key they are on.
const SHIFTED: &str = "~!@#$%^&*()_+{}|:\"<>?";

/// For the rows of which one is chosen.
pub trait Ticked {
    /// Puts a tick beside the row added last, if it is the one.
    fn ticked(self, on: bool) -> Self;
}

impl Ticked for Menu {
    fn ticked(self, on: bool) -> Menu {
        if on { self.icon("checkmark") } else { self }
    }
}

fn chord(key: &Key) -> String {
    let all = key.bound();
    let plain = all.iter().find(|chord| !chord.ends_with(|end| SHIFTED.contains(end)));
    plain.or(all.first()).cloned().unwrap_or_default()
}

pub fn keys(id: &str) -> String {
    prefs::get().keybinds.keys(id).first().map(chord).unwrap_or_default()
}

fn add(menu: Menu, title: &str, id: &'static str, shell: &Entity<Shell>) -> Menu {
    let menu = menu.item(title, &keys(id), shell, move |this: &mut Shell, _, cx| this.act(id, cx)).id(id);
    let menu = match id {
        "Back" => menu.enabled(shell, |this: &Shell| this.can_step(-1)),
        "Forward" => menu.enabled(shell, |this: &Shell| this.can_step(1)),
        "NewSubpage" | "ToggleFavorite" | "EditIcon" | "DuplicatePage" | "MovePage" | "CopyPageLink" | "MoveToTrash"
        | "Reveal" | "ExportMarkdown" | "ExportHtml" | "ExportPdf" | "ToggleTemplate" => {
            menu.enabled(shell, |this: &Shell| this.state.page)
        }
        "ToggleSmallText" | "ToggleFullWidth" | "PageStatistics" | "FontSystem" | "FontSerif" | "FontMono"
        | "NextMisspelt" | "FindInPage" | "ReplaceInPage" => menu.enabled(shell, |this: &Shell| this.state.text),
        "NewPage" | "NewDatabase" | "NewFromTemplate" | "QuickOpen" | "Import" | "AddGuide" | "ShowHome"
        | "ShowCalendar" | "ShowTasks" | "ShowTrash" => menu.enabled(shell, |this: &Shell| this.library.is_some()),
        _ => menu,
    };
    match id {
        "ToggleFavorite" => menu.title(shell, |this: &Shell| star(this.state.favorite).to_owned()),
        "ToggleSmallText" => menu.checked(shell, |this: &Shell| this.state.look.small_text),
        "ToggleFullWidth" => menu.checked(shell, |this: &Shell| this.state.look.full_width),
        "ToggleTemplate" => menu.checked(shell, |this: &Shell| this.state.template),
        "FontSystem" => menu.checked(shell, |this: &Shell| this.has_font(Typeface::System)),
        "FontSerif" => menu.checked(shell, |this: &Shell| this.has_font(Typeface::Serif)),
        "FontMono" => menu.checked(shell, |this: &Shell| this.has_font(Typeface::Mono)),
        "ToggleSpelling" => menu.checked(shell, |_: &Shell| prefs::get().spelling),
        "TogglePane" => menu.title(shell, |this: &Shell| {
            if this.memory.hidden { "Show Sidebar" } else { "Hide Sidebar" }.to_owned()
        }),
        _ => menu,
    }
}

pub fn star(favorite: bool) -> &'static str {
    if favorite { "Remove from Favourites" } else { "Add to Favourites" }
}

fn app_menu<T: 'static>(on: &Entity<T>) -> Menu {
    Menu::new("Quire Coffee")
        .item("About Quire", "", on, |_: &mut T, _, cx| settings::show(Some("about"), cx))
        .separator()
        .item("Settings…", &keys("OpenSettings"), on, |_: &mut T, _, cx| settings::show(None, cx))
        .separator()
        .services()
        .separator()
        .standard("Hide Quire", "cmd-h", "hide:")
        .standard("Hide Others", "alt-cmd-h", "hideOtherApplications:")
        .standard("Show All", "", "unhideAllApplications:")
        .separator()
        .standard("Quit Quire", "cmd-q", "terminate:")
}

/// The menus while the main window is closed, such as when only the settings are open.
pub fn install_closed(door: &Entity<Doorkeeper>, cx: &mut Cx) {
    let close = |_: &mut Doorkeeper, _: &Event, cx: &mut Cx| {
        if let Some(window) = cx.key_window() {
            cx.close_window(window);
        }
    };
    let file = Menu::new("File")
        .item("New Page", &keys("NewPage"), door, |_: &mut Doorkeeper, _, cx| {
            shell::open_window(cx);
            shell::later(|shell, cx| shell.act("NewPage", cx));
        })
        .item("Open Quire", &keys("NewTab"), door, |_: &mut Doorkeeper, _, cx| shell::open_window(cx))
        .separator()
        .item("Close Tab", &keys("CloseTab"), door, close)
        .item("Close Window", &keys("CloseWindow"), door, close);
    cx.menus(vec![app_menu(door), file, Menu::edit(), Menu::window(), Menu::new("Help").help_search()]);
}

pub fn install(shell: &Entity<Shell>, cx: &mut Cx) {
    let fill = |mut menu: Menu, rows: &[(&str, &'static str)]| {
        for (title, id) in rows {
            menu = if id.is_empty() { menu.separator() } else { add(menu, title, id, shell) };
        }
        menu
    };
    const LINE: (&str, &str) = ("", "");
    let app = app_menu(shell);
    let export = fill(Menu::new("Export"), &[
        ("Markdown or CSV…", "ExportMarkdown"),
        ("HTML…", "ExportHtml"),
        ("PDF…", "ExportPdf"),
    ]);
    let file = fill(Menu::new("File"), &[
        ("New Tab", "NewTab"),
        ("New Page", "NewPage"),
        ("New Page Inside", "NewSubpage"),
        ("New from Template…", "NewFromTemplate"),
        ("New Database", "NewDatabase"),
        LINE,
        ("Choose Folder…", "OpenFolder"),
        ("Quick Open…", "QuickOpen"),
        LINE,
        ("Close Tab", "CloseTab"),
        ("Close Window", "CloseWindow"),
        LINE,
        ("Import…", "Import"),
    ])
    .submenu(export);
    let file = fill(file, &[("Show in Finder", "Reveal")]);
    let spelling = fill(Menu::new("Spelling"), &[
        ("Find Next Misspelling", "NextMisspelt"),
        ("Check Spelling While Typing", "ToggleSpelling"),
    ]);
    let edit = fill(Menu::edit().separator(), &[
        ("Find…", "FindInPage"),
        ("Find and Replace…", "ReplaceInPage"),
        ("Find Next", "FindNext"),
        ("Find Previous", "FindPrevious"),
        LINE,
    ])
    .submenu(spelling);
    let format = fill(Menu::new("Format"), &[
        ("Bold", "Bold"),
        ("Italic", "Italic"),
        ("Underline", "Underline"),
        ("Strikethrough", "Strikethrough"),
        ("Code", "InlineCode"),
        ("Equation", "InlineEquation"),
        ("Link…", "AddLink"),
        LINE,
        ("Text", "PlainText"),
        ("Heading 1", "Heading1"),
        ("Heading 2", "Heading2"),
        ("Heading 3", "Heading3"),
        ("To-do List", "TodoList"),
        ("Bulleted List", "BulletList"),
        ("Numbered List", "NumberedList"),
        ("Toggle List", "ToggleList"),
        ("Code Block", "CodeBlock"),
        ("Quote", "QuoteBlock"),
        ("Callout", "CalloutBlock"),
        LINE,
        ("Tick Off", "ToggleDone"),
        ("Duplicate Block", "Duplicate"),
        ("Move Block Up", "MoveUp"),
        ("Move Block Down", "MoveDown"),
    ]);
    let font = fill(Menu::new("Font"), &[("System", "FontSystem"), ("Serif", "FontSerif"), ("Mono", "FontMono")]);
    let page = fill(Menu::new("Page"), &[
        ("Back", "Back"),
        ("Forward", "Forward"),
        LINE,
        ("Add to Favourites", "ToggleFavorite"),
        ("Change Icon…", "EditIcon"),
    ])
    .submenu(font);
    let page = fill(page, &[
        ("Small Text", "ToggleSmallText"),
        ("Full Width", "ToggleFullWidth"),
        ("Use as Template", "ToggleTemplate"),
        LINE,
        ("Page Statistics", "PageStatistics"),
        LINE,
        ("Duplicate", "DuplicatePage"),
        ("Move To…", "MovePage"),
        ("Copy Link", "CopyPageLink"),
        LINE,
        ("Move to Bin", "MoveToTrash"),
    ]);
    let view = fill(Menu::new("View"), &[
        ("Sidebar", "TogglePane"),
        LINE,
        ("Show Home", "ShowHome"),
        ("Show Calendar", "ShowCalendar"),
        ("Show Tasks", "ShowTasks"),
        ("Show Bin", "ShowTrash"),
        LINE,
    ])
    .enter_full_screen();
    let numbers = (1..=9).fold(Menu::new("Show Tab"), |menu, number: usize| {
        // The ninth is whichever comes last, as in Safari.
        let title = if number == 9 { "Last Tab".to_owned() } else { format!("Tab {number}") };
        let show = move |this: &mut Shell, _: &Event, cx: &mut Cx| this.show_numbered(number, cx);
        let key = keys(&format!("ShowTab{number}"));
        menu.item(&title, &key, shell, show).enabled(shell, move |this: &Shell| this.has_tab(number))
    });
    let window = fill(Menu::window().separator(), &[("Next Tab", "NextTab"), ("Previous Tab", "PreviousTab")])
        .submenu(numbers);
    let help = fill(Menu::new("Help").help_search(), &[
        ("Quire Help", "OpenHelp"),
        ("Add Welcome Guide…", "AddGuide"),
    ]);
    cx.menus(vec![app, file, edit, format, page, view, window, help]);
}
