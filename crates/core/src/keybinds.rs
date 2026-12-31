//! What can be asked for with keys, the keys that do so, and those that someone has chosen instead. The apps
//! know the commands by their names here, bind the keys, and show them.

use std::collections::BTreeMap;

use serde_json::{Map, Value as Json, json};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum System {
    Mac,
    Windows,
    Linux,
}

impl System {
    pub const HERE: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(target_os = "windows") {
        Self::Windows
    } else {
        Self::Linux
    };

    fn name(self) -> &'static str {
        match self {
            Self::Mac => "macOS",
            Self::Windows => "Windows",
            Self::Linux => "the desktop",
        }
    }
}

/// Keys that are called by a name, that name, and the sign for it on a Mac.
const NAMED: [(&str, &str, &str); 15] = [
    ("up", "Up", "↑"),
    ("down", "Down", "↓"),
    ("left", "Left", "←"),
    ("right", "Right", "→"),
    ("enter", "Enter", "↩"),
    ("tab", "Tab", "⇥"),
    ("space", "Space", "Space"),
    ("escape", "Esc", "⎋"),
    ("backspace", "Backspace", "⌫"),
    ("delete", "Delete", "⌦"),
    ("insert", "Insert", "Insert"),
    ("home", "Home", "↖"),
    ("end", "End", "↘"),
    ("pageup", "Page Up", "⇞"),
    ("pagedown", "Page Down", "⇟"),
];

/// What Shift makes of a key on an American keyboard. Some systems tell of `?`, and some of Shift and `/`.
const SHIFTED: [(&str, &str); 21] = [
    ("`", "~"),
    ("1", "!"),
    ("2", "@"),
    ("3", "#"),
    ("4", "$"),
    ("5", "%"),
    ("6", "^"),
    ("7", "&"),
    ("8", "*"),
    ("9", "("),
    ("0", ")"),
    ("-", "_"),
    ("=", "+"),
    ("[", "{"),
    ("]", "}"),
    ("\\", "|"),
    (";", ":"),
    ("'", "\""),
    (",", "<"),
    (".", ">"),
    ("/", "?"),
];

/// A key with what is held down with it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Key {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    /// ⌘ on a Mac, and elsewhere the key with the logo.
    pub command: bool,
    /// As GPUI has it: `n`, `?`, `f3` or `pageup`.
    pub name: String,
}

/// Why keys cannot be chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    /// They would type something.
    Typing,
    /// They move through text, or change it.
    Text,
    /// The system has them.
    System,
}

impl Refusal {
    pub fn text(self, key: &Key, system: System) -> String {
        let shown = key.shown(system);
        match (self, system) {
            (Self::Typing, System::Mac) => format!("{shown} is for typing. Hold ⌘ or ⌃ as well."),
            (Self::Typing, _) => format!("{shown} is for typing. Hold Ctrl or Alt as well."),
            (Self::Text, _) => format!("{shown} is needed for editing text."),
            (Self::System, _) => format!("{shown} is used by {}.", system.name()),
        }
    }
}

impl Key {
    /// Reads `mod-shift-n`, where `mod` is what the system has most of its shortcuts with: ⌘ or Ctrl.
    pub fn parse(text: &str, system: System) -> Option<Self> {
        let text = text.trim().to_lowercase();
        let mut key = Self::default();
        let mut rest = text.as_str();
        while let Some((word, after)) = rest
            .split_once('-')
            .filter(|(word, after)| !word.is_empty() && !after.is_empty())
        {
            match word {
                "mod" if system == System::Mac => key.command = true,
                "mod" | "ctrl" => key.control = true,
                "cmd" => key.command = true,
                "alt" => key.alt = true,
                "shift" => key.shift = true,
                _ => return None,
            }
            rest = after;
        }
        key.name = rest.to_owned();
        key.is_known().then_some(key)
    }

    /// Whether there is such a key. Those that are only held down are none.
    fn is_known(&self) -> bool {
        let mut letters = self.name.chars();
        let single = letters
            .next()
            .is_some_and(|letter| !letter.is_whitespace() && !letter.is_control());
        (single && letters.next().is_none()) || self.is_function() || self.named().is_some()
    }

    fn is_function(&self) -> bool {
        let number = self
            .name
            .strip_prefix('f')
            .and_then(|number| number.parse::<u8>().ok());
        number.is_some_and(|number| (1..=24).contains(&number))
    }

    fn named(&self) -> Option<&'static (&'static str, &'static str, &'static str)> {
        NAMED.iter().find(|(name, ..)| *name == self.name)
    }

    /// The same for a file, in a way that all systems can read.
    pub fn write(&self, system: System) -> String {
        let mac = system == System::Mac;
        let held = [
            (if mac { self.command } else { self.control }, "mod-"),
            (mac && self.control, "ctrl-"),
            (!mac && self.command, "cmd-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
        ];
        let held: String = held
            .into_iter()
            .filter(|(held, _)| *held)
            .map(|(_, word)| word)
            .collect();
        held + &self.name
    }

    /// As people know it: `⇧⌘N`, or `Ctrl+Shift+N`.
    pub fn shown(&self, system: System) -> String {
        let mac = system == System::Mac;
        let held = if mac {
            [
                (self.control, "⌃"),
                (self.alt, "⌥"),
                (self.shift, "⇧"),
                (self.command, "⌘"),
            ]
        } else {
            [
                (self.command, "Super+"),
                (self.control, "Ctrl+"),
                (self.alt, "Alt+"),
                (self.shift, "Shift+"),
            ]
        };
        let held: String = held
            .into_iter()
            .filter(|(held, _)| *held)
            .map(|(_, word)| word)
            .collect();
        held + &match self.named() {
            Some((_, name, sign)) => (if mac { *sign } else { *name }).to_owned(),
            None => self.name.to_uppercase(),
        }
    }

    /// What GPUI is to listen for: the key, and also how else a system may tell of it.
    pub fn bound(&self) -> Vec<String> {
        let write = |key: &Self| {
            let held = [
                (key.control, "ctrl-"),
                (key.alt, "alt-"),
                (key.shift, "shift-"),
                (key.command, "cmd-"),
            ];
            let held: String = held
                .into_iter()
                .filter(|(held, _)| *held)
                .map(|(_, word)| word)
                .collect();
            held + &key.name
        };
        let mut all = vec![write(self)];
        let plain = self.plain();
        if plain != *self {
            all.push(write(&plain));
        } else if self.shift
            && let Some((_, shifted)) = SHIFTED.iter().find(|(name, _)| *name == self.name)
        {
            all.push(write(&Self {
                shift: false,
                name: (*shifted).to_owned(),
                ..self.clone()
            }));
        }
        all
    }

    /// With Shift and `/` instead of `?`.
    fn plain(&self) -> Self {
        match SHIFTED.iter().find(|(_, shifted)| *shifted == self.name) {
            Some((name, _)) => Self {
                shift: true,
                name: (*name).to_owned(),
                ..self.clone()
            },
            None => self.clone(),
        }
    }

    fn is_like(&self, other: &Self) -> bool {
        self.plain() == other.plain()
    }

    /// Whether a command may have it.
    pub fn check(&self, system: System) -> Result<(), Refusal> {
        let among = |keys: &str| {
            keys.split_whitespace()
                .filter_map(|key| Self::parse(key, system))
                .any(|key| key.is_like(self))
        };
        let (text, own) = match system {
            System::Mac => (MAC_TEXT, MAC_OWN),
            System::Windows => (OTHER_TEXT, WINDOWS_OWN),
            System::Linux => (OTHER_TEXT, LINUX_OWN),
        };
        if among(own) || (system != System::Mac && self.command) {
            return Err(Refusal::System);
        }
        if among(text) {
            return Err(Refusal::Text);
        }
        let held = match system {
            // ⌥ alone is for the letters that are not on the keyboard.
            System::Mac => self.command || self.control || (self.alt && self.named().is_some()),
            _ => {
                self.control
                    || self.alt
                    || (self.shift && matches!(self.name.as_str(), "insert" | "delete"))
            }
        };
        if held || self.is_function() {
            Ok(())
        } else {
            Err(Refusal::Typing)
        }
    }
}

/// What the apps bind for text themselves, which stays as it is.
const MAC_TEXT: &str = "left right up down shift-left shift-right shift-up shift-down \
    alt-left alt-right alt-shift-left alt-shift-right cmd-left cmd-right cmd-up cmd-down \
    cmd-shift-left cmd-shift-right cmd-shift-up cmd-shift-down home end shift-home shift-end \
    backspace shift-backspace alt-backspace cmd-backspace delete enter shift-enter tab shift-tab escape \
    ctrl-a ctrl-b ctrl-d ctrl-e ctrl-f ctrl-h ctrl-n ctrl-p";
const OTHER_TEXT: &str = "left right up down shift-left shift-right shift-up shift-down \
    ctrl-left ctrl-right ctrl-shift-left ctrl-shift-right home end shift-home shift-end \
    ctrl-home ctrl-end ctrl-shift-home ctrl-shift-end \
    backspace shift-backspace ctrl-backspace delete ctrl-delete enter shift-enter tab shift-tab escape";
/// What the systems themselves have, or their part of the menu bar.
const MAC_OWN: &str = "cmd-q cmd-h cmd-alt-h cmd-m cmd-alt-m cmd-tab cmd-shift-tab cmd-` cmd-space cmd-alt-space \
    ctrl-space ctrl-cmd-space ctrl-cmd-f ctrl-cmd-q cmd-shift-q cmd-alt-escape cmd-alt-t cmd-shift-t cmd-shift-\\ \
    cmd-shift-3 cmd-shift-4 cmd-shift-5 ctrl-up ctrl-down ctrl-left ctrl-right";
const WINDOWS_OWN: &str = "alt-f4 alt-tab alt-shift-tab alt-space alt-escape ctrl-escape ctrl-shift-escape \
    ctrl-alt-delete f10 shift-f10";
const LINUX_OWN: &str =
    "alt-f4 alt-tab alt-shift-tab alt-space alt-escape ctrl-alt-delete shift-f10";

/// Something that keys can ask for.
#[derive(Debug, PartialEq)]
pub struct Command {
    /// What it is called in files, which has to stay.
    pub id: &'static str,
    pub group: &'static str,
    title: &'static str,
    /// Its keys by system, the one to be shown first. Without a list, the system has no such command.
    keys: [Option<&'static str>; 3],
}

impl Command {
    pub fn title(&self, system: System) -> &'static str {
        match (self.id, system) {
            ("Reveal", System::Windows) => "Show in File Explorer",
            ("Reveal", System::Linux) => "Show in Files",
            ("TogglePane", System::Windows) => "Navigation Pane",
            _ => self.title,
        }
    }

    /// The keys that it has if nobody chooses others.
    pub fn usual(&self, system: System) -> Vec<Key> {
        let keys = self.keys[system as usize].unwrap_or_default();
        keys.split_whitespace()
            .filter_map(|key| Key::parse(key, system))
            .collect()
    }
}

/// One with the same keys on Windows and Linux.
const fn command(
    group: &'static str,
    id: &'static str,
    title: &'static str,
    mac: &'static str,
    others: &'static str,
) -> Command {
    Command {
        id,
        group,
        title,
        keys: [Some(mac), Some(others), Some(others)],
    }
}

const PAGES: &str = "Pages";
const TABS: &str = "Tabs and Windows";
const VIEW: &str = "View";
const EDIT: &str = "Editing";
const FIND: &str = "Find and Spelling";
const FORMAT: &str = "Format";
const BLOCKS: &str = "Blocks";

/// In the order in which they are shown, those of a group together.
static COMMANDS: [Command; 88] = [
    command(PAGES, "NewPage", "New Page", "mod-n", "mod-n"),
    command(
        PAGES,
        "NewSubpage",
        "New Page Inside",
        "mod-shift-n",
        "mod-shift-n",
    ),
    command(
        PAGES,
        "NewFromTemplate",
        "New from Template",
        "mod-alt-n",
        "mod-alt-n",
    ),
    command(PAGES, "NewDatabase", "New Database", "", ""),
    command(PAGES, "QuickOpen", "Quick Open", "mod-p", "mod-p"),
    command(PAGES, "OpenFolder", "Choose Folder", "mod-o", "mod-o"),
    command(PAGES, "Back", "Back", "mod-[", "alt-left"),
    command(PAGES, "Forward", "Forward", "mod-]", "alt-right"),
    command(PAGES, "MovePage", "Move Page", "mod-shift-p", "mod-shift-p"),
    command(
        PAGES,
        "CopyPageLink",
        "Copy Link to Page",
        "mod-shift-l",
        "mod-shift-l",
    ),
    command(
        PAGES,
        "Reveal",
        "Show in Finder",
        "mod-shift-r",
        "mod-shift-r",
    ),
    command(PAGES, "DuplicatePage", "Duplicate Page", "", ""),
    command(PAGES, "MoveToTrash", "Move to Bin", "", ""),
    command(PAGES, "ToggleFavorite", "Add to Favourites", "", ""),
    command(PAGES, "EditIcon", "Change Icon", "", ""),
    command(PAGES, "ToggleTemplate", "Use as Template", "", ""),
    command(PAGES, "FontSystem", "System Font", "", ""),
    command(PAGES, "FontSerif", "Serif Font", "", ""),
    command(PAGES, "FontMono", "Mono Font", "", ""),
    command(PAGES, "ToggleSmallText", "Small Text", "", ""),
    command(PAGES, "ToggleFullWidth", "Full Width", "", ""),
    command(PAGES, "PageStatistics", "Page Statistics", "", ""),
    command(PAGES, "Import", "Import", "", ""),
    command(PAGES, "ExportMarkdown", "Export as Markdown or CSV", "", ""),
    command(PAGES, "ExportHtml", "Export as HTML", "", ""),
    command(PAGES, "ExportPdf", "Export as PDF", "", ""),
    command(TABS, "NewTab", "New Tab", "mod-t", "mod-t"),
    command(TABS, "CloseTab", "Close Tab", "mod-w", "mod-w mod-f4"),
    command(
        TABS,
        "CloseWindow",
        "Close Window",
        "mod-shift-w",
        "mod-shift-w",
    ),
    command(
        TABS,
        "NextTab",
        "Next Tab",
        "ctrl-tab mod-}",
        "ctrl-tab ctrl-pagedown",
    ),
    command(
        TABS,
        "PreviousTab",
        "Previous Tab",
        "ctrl-shift-tab mod-{",
        "ctrl-shift-tab ctrl-pageup",
    ),
    command(TABS, "ShowTab1", "Show Tab 1", "mod-1", "mod-1"),
    command(TABS, "ShowTab2", "Show Tab 2", "mod-2", "mod-2"),
    command(TABS, "ShowTab3", "Show Tab 3", "mod-3", "mod-3"),
    command(TABS, "ShowTab4", "Show Tab 4", "mod-4", "mod-4"),
    command(TABS, "ShowTab5", "Show Tab 5", "mod-5", "mod-5"),
    command(TABS, "ShowTab6", "Show Tab 6", "mod-6", "mod-6"),
    command(TABS, "ShowTab7", "Show Tab 7", "mod-7", "mod-7"),
    command(TABS, "ShowTab8", "Show Tab 8", "mod-8", "mod-8"),
    command(TABS, "ShowTab9", "Show Last Tab", "mod-9", "mod-9"),
    Command {
        id: "TogglePane",
        group: VIEW,
        title: "Sidebar",
        keys: [Some("ctrl-cmd-s"), Some("mod-\\"), Some("mod-\\ f9")],
    },
    command(
        VIEW,
        "ToggleSplit",
        "Split View",
        "mod-shift-d",
        "mod-shift-d",
    ),
    command(VIEW, "ShowHome", "Show Home", "mod-shift-h", "mod-shift-h"),
    command(VIEW, "ShowCalendar", "Show Calendar", "", ""),
    command(VIEW, "ShowTasks", "Show Tasks", "", ""),
    command(VIEW, "ShowTrash", "Show Bin", "", ""),
    command(VIEW, "OpenSettings", "Settings", "mod-,", "mod-,"),
    Command {
        id: "OpenMainMenu",
        group: VIEW,
        title: "Main Menu",
        keys: [None, None, Some("f10")],
    },
    Command {
        id: "ShowShortcuts",
        group: VIEW,
        title: "Keyboard Shortcuts",
        keys: [None, None, Some("mod-?")],
    },
    Command {
        id: "OpenHelp",
        group: VIEW,
        title: "Quire Help",
        keys: [Some("mod-?"), None, None],
    },
    command(VIEW, "AddGuide", "Add Welcome Guide", "", ""),
    command(VIEW, "CheckForUpdates", "Check for Updates", "", ""),
    command(VIEW, "OpenAbout", "About Quire", "", ""),
    command(EDIT, "Undo", "Undo", "mod-z", "mod-z"),
    command(EDIT, "Redo", "Redo", "mod-shift-z", "mod-y mod-shift-z"),
    command(EDIT, "Cut", "Cut", "mod-x", "mod-x shift-delete"),
    command(EDIT, "Copy", "Copy", "mod-c", "mod-c mod-insert"),
    command(EDIT, "Paste", "Paste", "mod-v", "mod-v shift-insert"),
    command(
        EDIT,
        "PastePlain",
        "Paste as Plain Text",
        "mod-shift-v",
        "mod-shift-v",
    ),
    command(EDIT, "SelectAll", "Select All", "mod-a", "mod-a"),
    command(FIND, "FindInPage", "Find", "mod-f", "mod-f"),
    command(
        FIND,
        "ReplaceInPage",
        "Find and Replace",
        "mod-alt-f",
        "mod-h",
    ),
    command(FIND, "FindNext", "Find Next", "mod-g", "f3 mod-g"),
    command(
        FIND,
        "FindPrevious",
        "Find Previous",
        "mod-shift-g",
        "shift-f3 mod-shift-g",
    ),
    command(FIND, "NextMisspelt", "Find Next Misspelling", "mod-;", "f7"),
    command(
        FIND,
        "ToggleSpelling",
        "Check Spelling While Typing",
        "",
        "",
    ),
    command(FORMAT, "Bold", "Bold", "mod-b", "mod-b"),
    command(FORMAT, "Italic", "Italic", "mod-i", "mod-i"),
    command(FORMAT, "Underline", "Underline", "mod-u", "mod-u"),
    command(
        FORMAT,
        "Strikethrough",
        "Strikethrough",
        "mod-shift-s",
        "mod-shift-s",
    ),
    command(FORMAT, "InlineCode", "Code", "mod-e", "mod-e"),
    command(
        FORMAT,
        "InlineEquation",
        "Equation",
        "mod-shift-e",
        "mod-shift-e",
    ),
    command(FORMAT, "AddLink", "Link", "mod-k", "mod-k"),
    command(BLOCKS, "PlainText", "Text", "mod-alt-0", "mod-alt-0"),
    command(BLOCKS, "Heading1", "Heading 1", "mod-alt-1", "mod-alt-1"),
    command(BLOCKS, "Heading2", "Heading 2", "mod-alt-2", "mod-alt-2"),
    command(BLOCKS, "Heading3", "Heading 3", "mod-alt-3", "mod-alt-3"),
    command(BLOCKS, "TodoList", "To-do List", "mod-alt-4", "mod-alt-4"),
    command(
        BLOCKS,
        "BulletList",
        "Bulleted List",
        "mod-alt-5",
        "mod-alt-5",
    ),
    command(
        BLOCKS,
        "NumberedList",
        "Numbered List",
        "mod-alt-6",
        "mod-alt-6",
    ),
    command(
        BLOCKS,
        "ToggleList",
        "Toggle List",
        "mod-alt-7",
        "mod-alt-7",
    ),
    command(BLOCKS, "CodeBlock", "Code Block", "mod-alt-8", "mod-alt-8"),
    command(BLOCKS, "QuoteBlock", "Quote", "", ""),
    command(BLOCKS, "CalloutBlock", "Callout", "", ""),
    command(BLOCKS, "ToggleDone", "Tick Off", "mod-enter", "mod-enter"),
    command(BLOCKS, "Duplicate", "Duplicate Block", "mod-d", "mod-d"),
    command(
        BLOCKS,
        "MoveUp",
        "Move Block Up",
        "alt-shift-up",
        "alt-shift-up",
    ),
    command(
        BLOCKS,
        "MoveDown",
        "Move Block Down",
        "alt-shift-down",
        "alt-shift-down",
    ),
];

/// Those that there are on a system.
pub fn commands(system: System) -> impl Iterator<Item = &'static Command> {
    COMMANDS
        .iter()
        .filter(move |command| command.keys[system as usize].is_some())
}

fn find(id: &str, system: System) -> Option<&'static Command> {
    commands(system).find(|command| command.id == id)
}

/// The keys of all commands: the usual ones, and what has been chosen instead.
#[derive(Clone, Debug, PartialEq)]
pub struct Keybinds {
    system: System,
    /// Only of those that differ. Nothing can be chosen too.
    own: BTreeMap<&'static str, Vec<Key>>,
}

impl Default for Keybinds {
    fn default() -> Self {
        Self::new(System::HERE)
    }
}

/// What came of reading a file.
#[derive(Debug, PartialEq)]
pub struct Import {
    pub keybinds: Keybinds,
    /// How many commands were in it that do not exist here, or have keys that cannot be used.
    pub skipped: usize,
}

impl Keybinds {
    pub fn new(system: System) -> Self {
        Self {
            system,
            own: BTreeMap::new(),
        }
    }

    pub fn keys(&self, id: &str) -> Vec<Key> {
        match self.own.get(id) {
            Some(own) => own.clone(),
            None => find(id, self.system)
                .map(|command| command.usual(self.system))
                .unwrap_or_default(),
        }
    }

    /// The first of its keys as people know them, or nothing.
    pub fn shown(&self, id: &str) -> Option<String> {
        self.keys(id).first().map(|key| key.shown(self.system))
    }

    /// What something is, with its keys if it has any: `New tab (Ctrl+T)`.
    pub fn hint(&self, text: &str, id: &str) -> String {
        self.shown(id)
            .map_or_else(|| text.to_owned(), |keys| format!("{text} ({keys})"))
    }

    pub fn is_changed(&self, id: &str) -> bool {
        self.own.contains_key(id)
    }

    /// How many commands have other keys than usual.
    pub fn changes(&self) -> usize {
        self.own.len()
    }

    /// Another command that has one of these keys, and which of them.
    pub fn clash(&self, id: &str, keys: &[Key]) -> Option<(&'static Command, Key)> {
        commands(self.system)
            .filter(|command| command.id != id)
            .find_map(|command| {
                let theirs = self.keys(command.id);
                let key = keys
                    .iter()
                    .find(|key| theirs.iter().any(|other| other.is_like(key)))?;
                Some((command, key.clone()))
            })
    }

    /// Gives a command these keys, and takes them from those that have them.
    pub fn give(&mut self, id: &str, keys: Vec<Key>) {
        let Some(command) = find(id, self.system) else {
            return;
        };
        while let Some((other, _)) = self.clash(id, &keys) {
            let mut theirs = self.keys(other.id);
            theirs.retain(|key| !keys.iter().any(|taken| taken.is_like(key)));
            self.put(other, theirs);
        }
        self.put(command, keys);
    }

    fn put(&mut self, command: &'static Command, keys: Vec<Key>) {
        if keys == command.usual(self.system) {
            self.own.remove(command.id);
        } else {
            self.own.insert(command.id, keys);
        }
    }

    /// What differs, by command.
    pub fn write(&self) -> Json {
        let keys = |keys: &Vec<Key>| {
            keys.iter()
                .map(|key| key.write(self.system))
                .collect::<Vec<_>>()
        };
        Json::Object(
            self.own
                .iter()
                .map(|(id, own)| ((*id).to_owned(), json!(keys(own))))
                .collect::<Map<_, _>>(),
        )
    }

    pub fn read(json: &Json, system: System) -> Import {
        let (mut keybinds, mut skipped) = (Self::new(system), 0);
        let entries: &Map<String, Json> = match json.as_object() {
            Some(entries) => entries,
            None => &Map::new(),
        };
        let known = |id: &String| find(id, system).is_some();
        skipped += entries.keys().filter(|id| !known(id)).count();
        // In the order of the commands, so that it does not depend on that of the file who gets a key that is
        // in it twice.
        let mut taken: Vec<Key> = Vec::new();
        for command in commands(system) {
            let Some(entry) = entries.get(command.id) else {
                continue;
            };
            let texts: Vec<&Json> = match entry {
                Json::Null => Vec::new(),
                Json::Array(texts) => texts.iter().collect(),
                text => vec![text],
            };
            let usual = command.usual(system);
            let read = |text: &&Json| {
                let key = text.as_str().and_then(|text| Key::parse(text, system))?;
                (usual.contains(&key) || key.check(system).is_ok()).then_some(key)
            };
            let mut keys: Vec<Key> = Vec::new();
            for key in texts.iter().filter_map(read) {
                if !keys.iter().chain(&taken).any(|other| other.is_like(&key)) {
                    keys.push(key);
                }
            }
            if keys.len() < texts.len() {
                skipped += 1;
                if keys.is_empty() {
                    continue;
                }
            }
            taken.extend(keys.iter().cloned());
            keybinds.put(command, keys);
        }
        // What was chosen goes before what others have as usual.
        for command in commands(system).filter(|command| !entries.contains_key(command.id)) {
            let mut keys = command.usual(system);
            keys.retain(|key| !taken.iter().any(|other| other.is_like(key)));
            keybinds.put(command, keys);
        }
        Import { keybinds, skipped }
    }

    /// For a file that can be read on another computer, whatever its system.
    pub fn export(&self) -> String {
        format!(
            "{:#}\n",
            json!({ "app": "Quire", "shortcuts": self.write() })
        )
    }

    /// Reads such a file. Nothing if it is none.
    pub fn import(text: &str, system: System) -> Option<Import> {
        let json: Json = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let shortcuts = json
            .get("shortcuts")
            .filter(|shortcuts| shortcuts.is_object())?;
        Some(Self::read(shortcuts, system))
    }
}

/// Choosing the keys of a command, one at a time, and what there is to say about it.
#[derive(Debug, Default)]
pub struct Chooser {
    now: Option<(&'static str, State)>,
    /// What came of importing.
    told: Option<String>,
}

#[derive(Debug)]
enum State {
    /// The next keys are the ones, unless there is something against them.
    Listening(Option<String>),
    /// Whether these are to be taken from another command.
    Asking(Vec<Key>, String),
}

/// How a command is to be shown.
#[derive(Debug, PartialEq)]
pub struct Row {
    /// Its keys, or that they are to be pressed.
    pub keys: String,
    pub listening: bool,
    pub note: Option<String>,
    /// Whether the note is a question, which is to be answered.
    pub asks: bool,
    pub changed: bool,
}

pub const IMPORTS: &str =
    "Take your shortcuts to another computer. Importing replaces those you have changed.";

impl Chooser {
    pub fn listen(&mut self, id: &'static str) {
        *self = Self {
            now: Some((id, State::Listening(None))),
            told: None,
        };
    }

    pub fn is_listening(&self) -> bool {
        matches!(self.now, Some((_, State::Listening(_))))
    }

    pub fn stop(&mut self) {
        self.now = None;
    }

    /// Hears of keys while it listens, and says what all are from then on if that changes them.
    pub fn press(&mut self, key: Key, all: &Keybinds) -> Option<Keybinds> {
        let (id, State::Listening(_)) = self.now.take()? else {
            return None;
        };
        let bare = !(key.control || key.alt || key.shift || key.command);
        match key.name.as_str() {
            "escape" if bare => return None,
            "backspace" | "delete" if bare => return Self::give(id, Vec::new(), all),
            _ => {}
        }
        if !key.is_known() {
            // Only what is held down with others, so far.
            self.now = Some((id, State::Listening(None)));
            return None;
        }
        if let Err(refusal) = key.check(all.system)
            && !all.keys(id).contains(&key)
            && !find(id, all.system).is_some_and(|command| command.usual(all.system).contains(&key))
        {
            self.now = Some((id, State::Listening(Some(refusal.text(&key, all.system)))));
            return None;
        }
        self.propose(id, vec![key], all)
    }

    /// Goes back to what a command usually has.
    pub fn reset(&mut self, id: &'static str, all: &Keybinds) -> Option<Keybinds> {
        self.stop();
        let usual = find(id, all.system)?.usual(all.system);
        self.propose(id, usual, all)
    }

    /// Takes the keys from the other command that was asked about.
    pub fn agree(&mut self, all: &Keybinds) -> Option<Keybinds> {
        match self.now.take()? {
            (id, State::Asking(keys, _)) => Self::give(id, keys, all),
            _ => None,
        }
    }

    fn propose(&mut self, id: &'static str, keys: Vec<Key>, all: &Keybinds) -> Option<Keybinds> {
        let Some((other, key)) = all.clash(id, &keys) else {
            return Self::give(id, keys, all);
        };
        let question = format!(
            "{} is used for “{}”.",
            key.shown(all.system),
            other.title(all.system)
        );
        self.now = Some((id, State::Asking(keys, question)));
        None
    }

    fn give(id: &str, keys: Vec<Key>, all: &Keybinds) -> Option<Keybinds> {
        let mut new = all.clone();
        new.give(id, keys);
        (new != *all).then_some(new)
    }

    /// Reads what was in a file of this name.
    pub fn import(&mut self, name: &str, text: &str, system: System) -> Option<Keybinds> {
        let read = Keybinds::import(text, system);
        self.now = None;
        self.told = Some(match &read {
            None => format!("“{name}” has no shortcuts from Quire."),
            Some(Import { skipped: 0, .. }) => format!("The shortcuts in “{name}” are now yours."),
            Some(Import { skipped: 1, .. }) => {
                format!("Imported “{name}”, but for one shortcut that cannot be used here.")
            }
            Some(Import { skipped, .. }) => {
                format!("Imported “{name}”, but for {skipped} shortcuts that cannot be used here.")
            }
        });
        read.map(|read| read.keybinds)
    }

    pub fn tell(&mut self, text: String) {
        self.told = Some(text);
    }

    /// What to say beside the buttons for files.
    pub fn told(&self) -> &str {
        self.told.as_deref().unwrap_or(IMPORTS)
    }

    pub fn row(&self, id: &str, all: &Keybinds) -> Row {
        let state = self
            .now
            .as_ref()
            .filter(|(own, _)| *own == id)
            .map(|(_, state)| state);
        let (listening, note, asks) = match state {
            Some(State::Listening(note)) => (true, note.clone(), false),
            Some(State::Asking(_, question)) => (false, Some(question.clone()), true),
            None => (false, None, false),
        };
        let keys: Vec<String> = all
            .keys(id)
            .iter()
            .map(|key| key.shown(all.system))
            .collect();
        let keys = match (listening, keys.is_empty()) {
            (true, _) => "Press keys…".to_owned(),
            (_, true) => "None".to_owned(),
            _ => keys.join(" or "),
        };
        Row {
            keys,
            listening,
            note,
            asks,
            changed: all.is_changed(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [System; 3] = [System::Mac, System::Windows, System::Linux];

    fn key(text: &str, system: System) -> Key {
        Key::parse(text, system).unwrap_or_else(|| panic!("{text}"))
    }

    #[test]
    fn the_usual_keys_are_read_and_no_two_commands_share_one() {
        for system in ALL {
            let mut seen: Vec<(&str, Key)> = Vec::new();
            for command in commands(system) {
                let keys = command.keys[system as usize].unwrap();
                assert_eq!(
                    command.usual(system).len(),
                    keys.split_whitespace().count(),
                    "{}",
                    command.id
                );
                for key in command.usual(system) {
                    let other = seen.iter().find(|(_, other)| other.is_like(&key));
                    assert_eq!(other, None, "{} on {system:?}", command.id);
                    assert_ne!(
                        key.check(system),
                        Err(Refusal::System),
                        "{} on {system:?}",
                        command.id
                    );
                    seen.push((command.id, key));
                }
            }
            for keys in [MAC_TEXT, OTHER_TEXT, MAC_OWN, WINDOWS_OWN, LINUX_OWN] {
                assert!(
                    keys.split_whitespace()
                        .all(|key| Key::parse(key, system).is_some())
                );
            }
        }
        let mut groups: Vec<&str> = COMMANDS.iter().map(|command| command.group).collect();
        groups.dedup();
        assert_eq!(groups, [PAGES, TABS, VIEW, EDIT, FIND, FORMAT, BLOCKS]);
        let mut ids: Vec<&str> = COMMANDS.iter().map(|command| command.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len());
    }

    #[test]
    fn keys_are_shown_as_each_system_does() {
        let shown = |text: &str| ALL.map(|system| key(text, system).shown(system));
        assert_eq!(
            shown("mod-shift-n"),
            ["⇧⌘N", "Ctrl+Shift+N", "Ctrl+Shift+N"]
        );
        assert_eq!(shown("mod-alt-0"), ["⌥⌘0", "Ctrl+Alt+0", "Ctrl+Alt+0"]);
        assert_eq!(
            shown("alt-shift-up"),
            ["⌥⇧↑", "Alt+Shift+Up", "Alt+Shift+Up"]
        );
        assert_eq!(shown("ctrl-tab"), ["⌃⇥", "Ctrl+Tab", "Ctrl+Tab"]);
        assert_eq!(shown("shift-f3"), ["⇧F3", "Shift+F3", "Shift+F3"]);
        assert_eq!(shown("mod--"), ["⌘-", "Ctrl+-", "Ctrl+-"]);
    }

    #[test]
    fn what_is_written_is_read_again() {
        for system in ALL {
            for text in [
                "mod-shift-n",
                "ctrl-alt-pageup",
                "mod--",
                "mod-shift--",
                "f12",
                "mod-ö",
                "alt-shift-up",
            ] {
                let key = key(text, system);
                assert_eq!(Key::parse(&key.write(system), system), Some(key));
            }
            for none in [
                "",
                "mod-",
                "shift",
                "hyper-a",
                "f25",
                "f0",
                "mod-shift-",
                "ab",
                "mod- ",
            ] {
                assert_eq!(Key::parse(none, system), None, "{none}");
            }
        }
        assert_eq!(key("cmd-k", System::Mac).write(System::Mac), "mod-k");
        assert_eq!(key("ctrl-k", System::Linux).write(System::Linux), "mod-k");
        assert_eq!(key("ctrl-k", System::Mac).write(System::Mac), "ctrl-k");
    }

    #[test]
    fn both_ways_to_tell_of_a_sign_are_listened_for() {
        assert_eq!(
            key("mod-?", System::Linux).bound(),
            ["ctrl-?", "ctrl-shift-/"]
        );
        assert_eq!(
            key("mod-shift-]", System::Mac).bound(),
            ["shift-cmd-]", "cmd-}"]
        );
        assert_eq!(key("mod-n", System::Mac).bound(), ["cmd-n"]);
        assert_eq!(key("mod-shift-n", System::Mac).bound(), ["shift-cmd-n"]);
    }

    #[test]
    fn some_keys_cannot_be_chosen() {
        let check = |text, system| key(text, system).check(system);
        for system in ALL {
            assert_eq!(check("a", system), Err(Refusal::Typing));
            assert_eq!(check("shift-a", system), Err(Refusal::Typing));
            assert_eq!(check("space", system), Err(Refusal::Typing));
            assert_eq!(check("enter", system), Err(Refusal::Text));
            assert_eq!(check("left", system), Err(Refusal::Text));
            assert_eq!(check("f5", system), Ok(()));
            assert_eq!(check("mod-j", system), Ok(()));
            assert_eq!(check("ctrl-alt-j", system), Ok(()));
        }
        assert_eq!(check("alt-a", System::Mac), Err(Refusal::Typing));
        assert_eq!(check("alt-a", System::Linux), Ok(()));
        assert_eq!(check("ctrl-a", System::Mac), Err(Refusal::Text));
        assert_eq!(check("cmd-q", System::Mac), Err(Refusal::System));
        assert_eq!(check("alt-f4", System::Windows), Err(Refusal::System));
        assert_eq!(check("cmd-e", System::Windows), Err(Refusal::System));
        let said = Refusal::System.text(&key("cmd-q", System::Mac), System::Mac);
        assert_eq!(said, "⌘Q is used by macOS.");
    }

    #[test]
    fn a_key_goes_from_one_command_to_another() {
        let system = System::Mac;
        let mut all = Keybinds::new(system);
        let bold = key("mod-b", system);
        assert_eq!(all.clash("Bold", &[bold.clone()]), None);
        assert_eq!(
            all.clash("Italic", &[bold.clone()])
                .map(|(command, _)| command.id),
            Some("Bold")
        );
        // Some systems tell of the same key in another way.
        let help = all.clash("Italic", &[key("cmd-shift-/", system)]);
        assert_eq!(help.map(|(command, _)| command.id), Some("OpenHelp"));
        all.give("Italic", vec![bold.clone()]);
        assert_eq!(
            (all.shown("Italic").as_deref(), all.shown("Bold")),
            (Some("⌘B"), None)
        );
        assert_eq!(all.changes(), 2);
        // Back to what is usual, for both.
        all.give("Bold", vec![bold]);
        assert_eq!((all.shown("Italic"), all.is_changed("Bold")), (None, false));
        all.give("Italic", find("Italic", system).unwrap().usual(system));
        assert_eq!(all, Keybinds::new(system));
        // Of two keys, only the one goes.
        all.give("Quote", vec![]);
        all.give("QuoteBlock", vec![key("mod-shift-]", system)]);
        assert_eq!(all.keys("NextTab"), [key("ctrl-tab", system)]);
        assert_eq!(all.changes(), 2);
    }

    #[test]
    fn a_file_from_one_system_is_good_on_another() {
        let mut mac = Keybinds::new(System::Mac);
        mac.give("Bold", vec![key("cmd-shift-b", System::Mac)]);
        mac.give("Duplicate", vec![]);
        mac.give("QuoteBlock", vec![key("cmd-h", System::Linux)]);
        let file = mac.export();
        assert_eq!(
            Keybinds::import(&file, System::Mac),
            Some(Import {
                keybinds: Keybinds::read(&mac.write(), System::Mac).keybinds,
                skipped: 1
            })
        );
        let there = Keybinds::import(&file, System::Linux).unwrap();
        // There, that is what replaces.
        assert_eq!(there.skipped, 0);
        assert_eq!(
            there.keybinds.shown("Bold").as_deref(),
            Some("Ctrl+Shift+B")
        );
        assert_eq!(
            there.keybinds.shown("QuoteBlock").as_deref(),
            Some("Ctrl+H")
        );
        assert_eq!(there.keybinds.shown("ReplaceInPage"), None);
        assert_eq!(there.keybinds.keys("Duplicate"), []);
        assert_eq!(
            Keybinds::read(&there.keybinds.write(), System::Linux).keybinds,
            there.keybinds
        );
    }

    #[test]
    fn what_cannot_be_used_is_left_out() {
        let file = r#"{"shortcuts": {"Bold": "mod-j", "Italic": ["mod-j"], "Fly": "mod-1", "Underline": ["b", "mod-shift-u"],
            "Back": 7, "Forward": null}}"#;
        let Import { keybinds, skipped } = Keybinds::import(file, System::Windows).unwrap();
        assert_eq!(skipped, 4);
        let shown = |id| keybinds.shown(id);
        assert_eq!(shown("Bold").as_deref(), Some("Ctrl+J"));
        assert_eq!(shown("Italic").as_deref(), Some("Ctrl+I"));
        assert_eq!(shown("Underline").as_deref(), Some("Ctrl+Shift+U"));
        assert_eq!(shown("Back").as_deref(), Some("Alt+Left"));
        assert_eq!(shown("Forward"), None);
        for none in ["", "{}", "[]", "hello", r#"{"shortcuts": 1}"#] {
            assert_eq!(Keybinds::import(none, System::Windows), None);
        }
        assert_eq!(
            Keybinds::read(&Json::Null, System::Windows).keybinds,
            Keybinds::new(System::Windows)
        );
    }

    #[test]
    fn keys_are_chosen_by_pressing_them() {
        let system = System::Mac;
        let mut all = Keybinds::new(system);
        let mut chooser = Chooser::default();
        let row = |chooser: &Chooser, all: &Keybinds, id| chooser.row(id, all);
        assert_eq!(chooser.press(key("cmd-j", system), &all), None);
        assert_eq!(row(&chooser, &all, "NextTab").keys, "⌃⇥ or ⌘}");
        chooser.listen("QuoteBlock");
        let there = row(&chooser, &all, "QuoteBlock");
        assert!(
            there.listening
                && there.keys == "Press keys…"
                && !row(&chooser, &all, "Bold").listening
        );
        // Not yet, and not that one.
        assert_eq!(
            chooser.press(
                Key {
                    shift: true,
                    name: "shift".into(),
                    ..Key::default()
                },
                &all
            ),
            None
        );
        assert_eq!(chooser.press(key("q", system), &all), None);
        let note = row(&chooser, &all, "QuoteBlock").note;
        assert_eq!(
            note.as_deref(),
            Some("Q is for typing. Hold ⌘ or ⌃ as well.")
        );
        assert!(chooser.is_listening());
        all = chooser.press(key("cmd-j", system), &all).unwrap();
        assert!(!chooser.is_listening());
        assert_eq!(
            row(&chooser, &all, "QuoteBlock"),
            Row {
                keys: "⌘J".into(),
                listening: false,
                note: None,
                asks: false,
                changed: true
            }
        );
        // One that is in use is only taken if it is meant.
        chooser.listen("QuoteBlock");
        assert_eq!(chooser.press(key("cmd-b", system), &all), None);
        let there = row(&chooser, &all, "QuoteBlock");
        assert_eq!(
            (there.note.as_deref(), there.asks),
            (Some("⌘B is used for “Bold”."), true)
        );
        all = chooser.agree(&all).unwrap();
        assert_eq!(
            (all.shown("QuoteBlock").as_deref(), all.shown("Bold")),
            (Some("⌘B"), None)
        );
        // And so is what goes back to where it was.
        assert_eq!(chooser.reset("Bold", &all), None);
        assert!(row(&chooser, &all, "Bold").asks);
        chooser.stop();
        assert_eq!(chooser.agree(&all), None);
        chooser.listen("QuoteBlock");
        assert_eq!(chooser.press(key("escape", system), &all), None);
        assert!(!chooser.is_listening());
        chooser.listen("QuoteBlock");
        all = chooser.press(key("backspace", system), &all).unwrap();
        assert_eq!(row(&chooser, &all, "QuoteBlock").keys, "None");
        all = chooser.reset("Bold", &all).unwrap();
        assert_eq!(all, Keybinds::new(system));
        assert_eq!(chooser.told(), IMPORTS);
        assert_eq!(chooser.import("a.json", "?", system), None);
        assert_eq!(chooser.told(), "“a.json” has no shortcuts from Quire.");
        assert_eq!(all.hint("New tab", "NewTab"), "New tab (⌘T)");
        assert_eq!(all.hint("New database", "NewDatabase"), "New database");
    }
}
