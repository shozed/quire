//! The pages of the settings, and finding a setting on them.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    General,
    Sidebar,
    Fonts,
    Colors,
    Permissions,
    About,
}

impl Page {
    /// In the order of the sidebar.
    const ALL: [Self; 6] =
        [Self::General, Self::Sidebar, Self::Fonts, Self::Colors, Self::Permissions, Self::About];

    /// Those that there are. In apps of GNOME, what the app is has a dialog of its own.
    pub fn all(about: bool) -> &'static [Self] {
        &Self::ALL[..Self::ALL.len() - usize::from(!about)]
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Sidebar => "Sidebar",
            Self::Fonts => "Fonts",
            Self::Colors => "Colours",
            Self::Permissions => "Permissions",
            Self::About => "About",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::General => "gearshape",
            Self::Sidebar => "sidebar.leading",
            Self::Fonts => "textformat",
            Self::Colors => "paintpalette",
            Self::Permissions => "checkmark.shield.fill",
            Self::About => "info.circle",
        }
    }

    /// What else one may look for it by.
    fn words(self) -> &'static str {
        match self {
            Self::General => "",
            Self::Sidebar => "navigation pane",
            Self::Fonts => "typeface text",
            Self::Colors => "colors",
            Self::Permissions => "allow privacy access",
            Self::About => "version quire",
        }
    }

    /// The one before or after it. It stops at the ends.
    pub fn beside(self, down: bool, about: bool) -> Self {
        let all = Self::all(about);
        let here = all.iter().position(|page| *page == self).unwrap_or_default();
        let there = if down { here + 1 } else { here.saturating_sub(1) };
        all[there.min(all.len() - 1)]
    }
}

/// What can be set, or read, on a page.
struct Setting {
    page: Page,
    title: &'static str,
    /// What else one may look for it by, also as Americans spell it.
    words: &'static str,
}

const fn setting(page: Page, title: &'static str, words: &'static str) -> Setting {
    Setting { page, title, words }
}

/// Those of a page are in the order of its rows, which is how the row is known that was looked for.
const SETTINGS: [Setting; 27] = [
    setting(Page::General, "Theme", "appearance look light dark mode system"),
    setting(Page::General, "Icon of New Pages", "emoji symbol default"),
    setting(Page::General, "Icon of New Database Entries", "emoji symbol default rows pages"),
    setting(Page::General, "Check Spelling", "spellcheck writing typing errors mistakes misspelled dictionary"),
    setting(Page::General, "Check for Updates", "new release upgrade latest"),
    setting(Page::General, "Check Automatically", "updates upgrade"),
    setting(Page::General, "Check When Opened", "updates upgrade launch start opening"),
    setting(Page::General, "Install Automatically", "updates upgrade download"),
    setting(Page::Sidebar, "Calendar and Tasks", "large big buttons tiles"),
    setting(Page::Sidebar, "Favourites", "large big buttons tiles favorites"),
    setting(Page::Sidebar, "Numbers on Buttons", "large big tiles counts badges"),
    setting(Page::Fonts, "System Font", "typeface sans"),
    setting(Page::Fonts, "Serif Font", "typeface"),
    setting(Page::Fonts, "Mono Font", "typeface monospace monospaced code"),
    setting(
        Page::Colors,
        "Text and Tag Colours",
        "colors backgrounds icons reset light dark mode grey gray brown orange yellow green blue purple pink red",
    ),
    setting(Page::Colors, "Inline Code", "color text red"),
    setting(Page::Colors, "Inline Code Background", "color fill none"),
    setting(Page::Colors, "Kitty Themes", "color scheme import terminal conf"),
    setting(Page::Permissions, "Notifications", "reminders alerts remind"),
    setting(Page::About, "ben", "made by maker author developer credits website shoze"),
    setting(Page::About, "GPUI", "made with github zed open source"),
    setting(Page::About, "gpui-component", "made with github open source controls widgets"),
    setting(Page::About, "native-theme", "made with github open source look desktop"),
    setting(Page::About, "Alex", TESTER),
    setting(Page::About, "Ben", TESTER),
    setting(Page::About, "Laura", TESTER),
    setting(Page::About, "Luiggi", TESTER),
];
const TESTER: &str = "early beta testers thanks credits website";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Found {
    Page(Page),
    /// The index of a setting.
    Setting(usize),
    /// Says that there is nothing to be found.
    Nothing,
}

impl Found {
    /// What it is called.
    pub fn title(self) -> String {
        match self {
            Self::Page(page) => page.title().to_owned(),
            Self::Setting(index) => SETTINGS[index].title.to_owned(),
            Self::Nothing => "No results".to_owned(),
        }
    }

    /// The page that it is on, if it is not one.
    pub fn place(self) -> Option<Page> {
        match self {
            Self::Setting(index) => Some(SETTINGS[index].page),
            _ => None,
        }
    }

    /// Where it leads to: a page, and which of its rows.
    pub fn goal(self) -> Option<(Page, Option<usize>)> {
        match self {
            Self::Page(page) => Some((page, None)),
            Self::Setting(index) => {
                let page = SETTINGS[index].page;
                let before = SETTINGS[..index].iter().filter(|other| other.page == page);
                Some((page, Some(before.count())))
            }
            Self::Nothing => None,
        }
    }
}

/// What there is for what was typed. Those come first that have it in their name, pages before settings.
pub fn find(typed: &str, about: bool) -> Vec<Found> {
    fn words(text: &str) -> Vec<String> {
        let words = text.split(|letter: char| !letter.is_alphanumeric());
        words.filter(|word| !word.is_empty()).map(str::to_lowercase).collect()
    }
    if typed.trim().is_empty() {
        return Vec::new();
    }
    let sought = words(typed);
    let has = |texts: &[&str]| {
        let there: Vec<String> = texts.iter().flat_map(|text| words(text)).collect();
        !sought.is_empty() && sought.iter().all(|word| there.iter().any(|other| other.starts_with(word)))
    };
    let there = Page::all(about);
    let pages = there.iter().copied().filter(|page| has(&[page.title(), page.words()])).map(Found::Page);
    let (named, others): (Vec<usize>, Vec<usize>) =
        (0..SETTINGS.len())
            .filter(|index| there.contains(&SETTINGS[*index].page))
            .partition(|index| has(&[SETTINGS[*index].title]));
    let others = others.into_iter().filter(|index| {
        let Setting { page, title, words } = SETTINGS[*index];
        has(&[title, words, page.title()])
    });
    let mut found: Vec<Found> = pages.chain(named.into_iter().chain(others).map(Found::Setting)).collect();
    if found.is_empty() {
        found.push(Found::Nothing);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(typed: &str) -> Vec<String> {
        let title = |found: Found| match found.place() {
            Some(page) => format!("{} · {}", found.title(), page.title()),
            None => found.title(),
        };
        find(typed, true).into_iter().map(title).collect()
    }

    #[test]
    fn nothing_is_offered_without_anything_typed() {
        assert_eq!(find("", true), []);
        assert_eq!(find("  ", true), []);
        assert_eq!(find("testers", false), [Found::Nothing]);
    }

    #[test]
    fn pages_come_first_and_then_what_has_it_in_its_name() {
        assert_eq!(titles("font"), ["Fonts", "System Font · Fonts", "Serif Font · Fonts", "Mono Font · Fonts"]);
        assert_eq!(titles("calendar"), ["Calendar and Tasks · Sidebar"]);
        assert_eq!(titles("Sidebar")[0], "Sidebar");
        assert_eq!(titles("Sidebar").len(), 4);
    }

    #[test]
    fn other_words_and_american_spelling_find_it_too() {
        assert_eq!(titles("dark"), ["Theme · General", "Text and Tag Colours · Colours"]);
        assert_eq!(titles("favorites"), ["Favourites · Sidebar"]);
        let colors = ["Colours", "Text and Tag Colours · Colours", "Inline Code · Colours"];
        let others = ["Inline Code Background · Colours", "Kitty Themes · Colours"];
        assert_eq!(titles("color"), [&colors[..], &others[..]].concat());
        assert_eq!(titles("big num"), ["Numbers on Buttons · Sidebar"]);
        assert_eq!(titles("version"), ["About"]);
        assert_eq!(titles("xyz"), ["No results"]);
        assert_eq!(titles("?"), ["No results"]);
    }

    #[test]
    fn a_setting_leads_to_its_row() {
        assert_eq!(find("numbers", true)[0].goal(), Some((Page::Sidebar, Some(2))));
        assert_eq!(find("inline", true)[0].goal(), Some((Page::Colors, Some(1))));
        assert_eq!(find("spellcheck", true)[0].goal(), Some((Page::General, Some(3))));
        assert_eq!(find("testers", true)[0].goal(), Some((Page::About, Some(4))));
        assert_eq!(Found::Page(Page::Fonts).goal(), Some((Page::Fonts, None)));
        assert_eq!(Found::Nothing.goal(), None);
    }

    #[test]
    fn going_through_the_pages_stops_at_the_ends() {
        assert_eq!(Page::General.beside(false, true), Page::General);
        assert_eq!(Page::General.beside(true, true), Page::Sidebar);
        assert_eq!(Page::About.beside(true, true), Page::About);
        assert_eq!(Page::Permissions.beside(true, false), Page::Permissions);
    }
}
