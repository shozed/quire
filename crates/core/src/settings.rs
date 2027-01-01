//! The pages of the settings, what is on them, and finding it.

use crate::keybinds::{self, System};

/// A page of the settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    General,
    Pages,
    Sidebar,
    Fonts,
    Colors,
    Shortcuts,
    Permissions,
    Updates,
    About,
}

impl Page {
    /// In the order of the sidebar.
    pub const ALL: [Self; 9] = [
        Self::General,
        Self::Pages,
        Self::Sidebar,
        Self::Fonts,
        Self::Colors,
        Self::Shortcuts,
        Self::Permissions,
        Self::Updates,
        Self::About,
    ];

    /// Those that there are. In apps of GNOME, what the app is has a dialog of its own.
    pub fn all(about: bool) -> &'static [Self] {
        &Self::ALL[..Self::ALL.len() - usize::from(!about)]
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Pages => "Pages",
            Self::Sidebar => "Sidebar",
            Self::Fonts => "Fonts",
            Self::Colors => "Colours",
            Self::Shortcuts => "Shortcuts",
            Self::Permissions => "Permissions",
            Self::Updates => "Updates",
            Self::About => "About",
        }
    }

    /// What else one may look for it by.
    fn words(self) -> &'static str {
        match self {
            Self::General => "",
            Self::Pages => "notes",
            Self::Sidebar => "navigation pane",
            Self::Fonts => "typeface text",
            Self::Colors => "colors",
            Self::Shortcuts => "keybinds keybindings keyboard keys hotkeys",
            Self::Permissions => "allow privacy access",
            Self::Updates => "upgrade",
            Self::About => "version quire",
        }
    }

    /// The one before or after it. It stops at the ends.
    pub fn beside(self, down: bool, about: bool) -> Self {
        let all = Self::all(about);
        let here = all
            .iter()
            .position(|page| *page == self)
            .unwrap_or_default();
        let there = if down {
            here + 1
        } else {
            here.saturating_sub(1)
        };
        all[there.min(all.len() - 1)]
    }
}

/// What can be set, or read, on a page: its name, and what else one may look for it by, also as Americans
/// spell it.
type Setting = (Page, &'static str, &'static str);

const TESTER: &str = "early beta testers thanks credits website";
const KEYS: &str = "shortcuts keybinds keybindings keyboard keys hotkeys";

/// Those of a page are in the order of its rows, which is how the row is known that was looked for.
fn settings(system: System) -> Vec<Setting> {
    use Page::*;
    let of = |mac, windows, linux| match system {
        System::Mac => mac,
        System::Windows => windows,
        System::Linux => linux,
    };
    let mut all = vec![
        (
            General,
            of("Look", "Theme", "Theme"),
            "appearance look light dark mode theme system",
        ),
        (
            General,
            "Date Format",
            "dates day month year american european iso",
        ),
        (
            General,
            "Open With",
            "opening launch start startup home homepage last left off tabs window",
        ),
        (Pages, "Icon of New Pages", "emoji symbol default"),
        (
            Pages,
            "Icon of New Database Entries",
            "emoji symbol default rows pages",
        ),
        (
            Pages,
            "Check Spelling",
            "spellcheck writing typing errors mistakes misspelled dictionary",
        ),
        (
            Pages,
            "Clean Up Attachments",
            "unused files pictures images storage space free orphaned bin",
        ),
        (Sidebar, "Home", "homepage start greeting recent show hide"),
        (Sidebar, "Calendar", "events show hide"),
        (Sidebar, "Tasks", "to-do show hide"),
        (
            Sidebar,
            "Large Home, Calendar and Tasks",
            "big buttons tiles",
        ),
        (Sidebar, "Favourites", "large big buttons tiles favorites"),
        (
            Sidebar,
            "Style of Large Buttons",
            "big tiles cards grey gray look",
        ),
        (
            Sidebar,
            "Details without Large Buttons",
            "numbers counts badges next event upcoming plain small rows",
        ),
        (
            Sidebar,
            "Numbers",
            "large big buttons tiles details counts badges",
        ),
        (
            Sidebar,
            "Next Event on Home",
            "large big button tile details upcoming",
        ),
        (
            Fonts,
            "System Font",
            of(
                "typeface sans san francisco",
                "typeface sans segoe",
                "typeface sans",
            ),
        ),
        (
            Fonts,
            "Serif Font",
            of("typeface new york", "typeface cambria", "typeface"),
        ),
        (
            Fonts,
            "Mono Font",
            of(
                "typeface monospace monospaced code menlo",
                "typeface monospace monospaced code cascadia",
                "typeface monospace monospaced code",
            ),
        ),
        (
            Colors,
            "Text and Tag Colours",
            "colors backgrounds icons reset light dark mode grey gray brown orange yellow green blue purple pink red",
        ),
        (Colors, "Inline Code", "color text red"),
        (Colors, "Inline Code Background", "color fill none"),
        (Colors, "Kitty Themes", "color scheme import terminal conf"),
        (
            Shortcuts,
            "Reset Shortcuts",
            "usual default keybinds keybindings keyboard keys hotkeys",
        ),
        (
            Shortcuts,
            "Import and Export Shortcuts",
            "file share keybinds keybindings keyboard keys hotkeys",
        ),
    ];
    all.extend(keybinds::commands(system).map(|command| (Shortcuts, command.title(system), KEYS)));
    all.push((Permissions, "Notifications", "reminders alerts remind"));
    if system == System::Mac {
        all.push((Permissions, "Calendars", "apple calendar events"));
    }
    all.extend([
        (Updates, "Check for Updates", "new release upgrade latest"),
        (Updates, "Check Automatically", "updates upgrade"),
        (
            Updates,
            "Check When Opened",
            "updates upgrade launch start opening",
        ),
        (Updates, "Install Automatically", "updates upgrade download"),
    ]);
    all.push((
        About,
        "ben",
        "made by maker author developer credits website shoze",
    ));
    all.push((About, "GPUI", "made with github zed open source"));
    match system {
        System::Mac => all.extend([
            (About, "NativeGPUI", "made with github open source"),
            (About, "Sparkle", "made with github open source updates"),
        ]),
        System::Windows => all.push((
            About,
            "gpui-winui",
            "made with github open source winui controls",
        )),
        System::Linux => all.extend([
            (
                About,
                "gpui-component",
                "made with github open source controls widgets",
            ),
            (
                About,
                "native-theme",
                "made with github open source look desktop",
            ),
        ]),
    }
    all.extend(["Alex", "Ben", "Laura", "Luiggi"].map(|name| (About, name, TESTER)));
    all
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Page(Page),
    /// The page that it is on, its name, and which of the rows there it is.
    Setting(Page, &'static str, usize),
    /// Says that there is nothing to be found.
    Nothing,
}

impl Found {
    /// What it is called.
    pub fn title(self) -> &'static str {
        match self {
            Self::Page(page) => page.title(),
            Self::Setting(_, title, _) => title,
            Self::Nothing if System::HERE == System::Mac => "No Results",
            Self::Nothing => "No results",
        }
    }

    /// The page that it is on, if it is not one.
    pub fn place(self) -> Option<Page> {
        match self {
            Self::Setting(page, ..) => Some(page),
            _ => None,
        }
    }

    /// Where it leads to: a page, and which of its rows.
    pub fn goal(self) -> Option<(Page, Option<usize>)> {
        match self {
            Self::Page(page) => Some((page, None)),
            Self::Setting(page, _, row) => Some((page, Some(row))),
            Self::Nothing => None,
        }
    }
}

/// What there is for what was typed. Those come first that have it in their name, pages before settings.
pub fn find(typed: &str, about: bool) -> Vec<Found> {
    find_on(typed, about, System::HERE)
}

fn find_on(typed: &str, about: bool, system: System) -> Vec<Found> {
    fn words(text: &str) -> Vec<String> {
        let words = text.split(|letter: char| !letter.is_alphanumeric());
        words
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect()
    }
    if typed.trim().is_empty() {
        return Vec::new();
    }
    let sought = words(typed);
    let has = |texts: &[&str]| {
        let there: Vec<String> = texts.iter().flat_map(|text| words(text)).collect();
        !sought.is_empty()
            && sought
                .iter()
                .all(|word| there.iter().any(|other| other.starts_with(word)))
    };
    let there = Page::all(about);
    let pages = there
        .iter()
        .copied()
        .filter(|page| has(&[page.title(), page.words()]))
        .map(Found::Page);
    let (mut named, mut others) = (Vec::new(), Vec::new());
    let all = settings(system);
    for page in there {
        for (row, (_, title, more)) in all.iter().filter(|(own, ..)| own == page).enumerate() {
            let found = Found::Setting(*page, title, row);
            if has(&[title]) {
                named.push(found);
            } else if has(&[title, more, page.title()]) {
                others.push(found);
            }
        }
    }
    let mut found: Vec<Found> = pages.chain(named).chain(others).collect();
    if found.is_empty() {
        found.push(Found::Nothing);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [System; 3] = [System::Mac, System::Windows, System::Linux];

    fn titles(typed: &str, system: System) -> Vec<String> {
        let title = |found: Found| match found.place() {
            Some(page) => format!("{} · {}", found.title(), page.title()),
            None => found.title().to_owned(),
        };
        find_on(typed, true, system)
            .into_iter()
            .map(title)
            .collect()
    }

    #[test]
    fn nothing_is_offered_without_anything_typed() {
        assert_eq!(find("", true), []);
        assert_eq!(find("  ", true), []);
        assert_eq!(find("testers", false), [Found::Nothing]);
    }

    #[test]
    fn pages_come_first_and_then_what_has_it_in_its_name() {
        for system in ALL {
            let fonts = [
                "Fonts",
                "System Font · Fonts",
                "Serif Font · Fonts",
                "Mono Font · Fonts",
            ];
            assert_eq!(titles("font", system)[..4], fonts);
            assert_eq!(titles("Sidebar", system)[0], "Sidebar");
            assert_eq!(titles("big num", system), ["Numbers · Sidebar"]);
        }
        let calendar = [
            "Calendar · Sidebar",
            "Large Home, Calendar and Tasks · Sidebar",
            "Show Calendar · Shortcuts",
            "Calendars · Permissions",
        ];
        assert_eq!(titles("calendar", System::Mac), calendar);
        assert_eq!(titles("calendar", System::Linux), calendar[..3]);
    }

    #[test]
    fn other_words_and_american_spelling_find_it_too() {
        for system in ALL {
            let look = if system == System::Mac {
                "Look · General"
            } else {
                "Theme · General"
            };
            assert_eq!(
                titles("dark", system),
                [look, "Text and Tag Colours · Colours"]
            );
            assert_eq!(titles("favorites", system), ["Favourites · Sidebar"]);
            let colors = [
                "Colours",
                "Text and Tag Colours · Colours",
                "Inline Code · Colours",
            ];
            let others = ["Inline Code Background · Colours", "Kitty Themes · Colours"];
            assert_eq!(titles("color", system), [&colors[..], &others[..]].concat());
            assert_eq!(titles("version", system), ["About"]);
            assert_eq!(titles("spellcheck", system), ["Check Spelling · Pages"]);
        }
        assert_eq!(find("xyz", true), [Found::Nothing]);
        assert_eq!(find("?", true), [Found::Nothing]);
    }

    #[test]
    fn shortcuts_are_found_by_what_they_do() {
        for system in ALL {
            assert_eq!(titles("keybinds", system)[0], "Shortcuts");
            assert_eq!(titles("bold", system), ["Bold · Shortcuts"]);
            assert_eq!(
                titles("export short", system)[0],
                "Import and Export Shortcuts · Shortcuts"
            );
            // Two rows are above the commands.
            assert_eq!(
                find_on("new page inside", true, system)[0].goal(),
                Some((Page::Shortcuts, Some(3)))
            );
        }
        assert_eq!(
            titles("finder", System::Mac),
            ["Show in Finder · Shortcuts"]
        );
        assert_eq!(
            titles("explorer", System::Windows),
            ["Show in File Explorer · Shortcuts"]
        );
    }

    #[test]
    fn a_setting_leads_to_its_row() {
        let goal = |typed: &str, system| find_on(typed, true, system)[0].goal();
        for system in ALL {
            assert_eq!(goal("cards", system), Some((Page::Sidebar, Some(5))));
            assert_eq!(goal("details", system), Some((Page::Sidebar, Some(6))));
            assert_eq!(goal("numbers", system), Some((Page::Sidebar, Some(7))));
            assert_eq!(goal("next event", system), Some((Page::Sidebar, Some(8))));
            assert_eq!(goal("inline", system), Some((Page::Colors, Some(1))));
            assert_eq!(goal("startup", system), Some((Page::General, Some(2))));
            assert_eq!(goal("spellcheck", system), Some((Page::Pages, Some(2))));
            assert_eq!(goal("unused", system), Some((Page::Pages, Some(3))));
            assert_eq!(goal("upgrade", system), Some((Page::Updates, None)));
            assert_eq!(goal("latest", system), Some((Page::Updates, Some(0))));
        }
        assert_eq!(
            goal("testers", System::Windows),
            Some((Page::About, Some(3)))
        );
        assert_eq!(goal("testers", System::Linux), Some((Page::About, Some(4))));
        assert_eq!(goal("testers", System::Mac), Some((Page::About, Some(4))));
        assert_eq!(Found::Page(Page::Fonts).goal(), Some((Page::Fonts, None)));
        assert_eq!(Found::Nothing.goal(), None);
    }

    #[test]
    fn going_through_the_pages_stops_at_the_ends() {
        assert_eq!(Page::General.beside(false, true), Page::General);
        assert_eq!(Page::General.beside(true, true), Page::Pages);
        assert_eq!(Page::About.beside(true, true), Page::About);
        assert_eq!(Page::Updates.beside(true, false), Page::Updates);
    }
}
