//! What people choose in the Settings window. It holds for every folder, so it is kept apart from
//! what the app remembers of the one that is open.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, Hsla, Rgba, SharedString};
use quire_core::date::DateFormat;
use quire_core::keybinds::{Keybinds, System};
use quire_core::kitty::Scheme;
use quire_core::tabs::Place;
use quire_core::{icon, Color};
use serde_json::{json, Value as Json};

pub use crate::fonts::families;
use crate::keys;
use crate::line::Face;
use crate::sheet::{self, Paper, Sheet};
use crate::system;
use crate::theme::{dress, Appearance};

/// Behind code within a line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fill {
    /// A little darker or lighter than the page.
    #[default]
    Usual,
    Nothing,
    Of(Color),
}

impl Fill {
    pub fn label(self) -> &'static str {
        match self {
            Self::Usual => "Default",
            Self::Nothing => "None",
            Self::Of(color) => color.label(),
        }
    }
}

/// Colours that stand in for those of the system, by their place in `Color::ALL`.
pub type Palette = [Option<Hsla>; Color::ALL.len()];

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// Light or dark, whichever the system has otherwise.
    pub appearance: Option<Appearance>,
    /// The families to write in, by `Face`, where they are not the usual ones.
    pub fonts: [Option<SharedString>; 3],
    /// Code within a line. Without one it has that of the text around it.
    pub code: Option<Color>,
    pub code_fill: Fill,
    /// In light and in dark, by `side`.
    pub colors: [Palette; 2],
    /// What new pages have for an icon.
    pub icon: Option<String>,
    /// The same for new entries of databases.
    pub row_icon: Option<String>,
    pub dates: DateFormat,
    pub opening: Opening,
    /// What the sidebar has above the pages, and whether it has large buttons for that, and for favourites.
    pub tiles: Tiles,
    /// Whether words that are wrong are marked.
    pub spelling: bool,
    pub updates: Updates,
    /// What was chosen for the last PDF.
    pub sheet: Sheet,
    pub keybinds: Keybinds,
}

/// What there is to see when Quire is opened.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Opening {
    /// The tabs that were there last.
    #[default]
    Last,
    /// Only that, also while the sidebar does not have it.
    Home,
}

impl Opening {
    pub const ALL: [Self; 2] = [Self::Last, Self::Home];

    /// What it is called in files.
    fn name(self) -> &'static str {
        match self {
            Self::Last => "last",
            Self::Home => "home",
        }
    }

    /// What people read.
    pub fn label(self) -> &'static str {
        match self {
            Self::Last => "Where you left off",
            Self::Home => "Home",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|opening| opening.name() == name)
    }
}

/// How large buttons look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TileStyle {
    /// Grey, with their colour behind the icon. The one that is open is filled with it.
    Cards,
    /// All filled with their colour.
    #[default]
    Colored,
}

impl TileStyle {
    pub const ALL: [Self; 2] = [Self::Cards, Self::Colored];

    /// What it is called in files.
    fn name(self) -> &'static str {
        match self {
            Self::Cards => "cards",
            Self::Colored => "colored",
        }
    }

    /// What people read.
    pub fn label(self) -> &'static str {
        match self {
            Self::Cards => "Cards",
            Self::Colored => "Coloured",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tiles {
    pub home: bool,
    pub calendar: bool,
    pub tasks: bool,
    /// Whether the buttons for Home, the calendar and the tasks are large.
    pub overviews: bool,
    pub favorites: bool,
    pub style: TileStyle,
    /// Whether they say how much there is.
    pub counts: bool,
    /// Whether that of Home says what comes up next.
    pub next: bool,
    /// Whether plain rows say all this too, where there are no large buttons.
    pub details: bool,
}

impl Default for Tiles {
    fn default() -> Self {
        Self {
            home: false,
            calendar: true,
            tasks: true,
            overviews: false,
            favorites: false,
            style: TileStyle::default(),
            counts: true,
            next: true,
            details: false,
        }
    }
}

impl Tiles {
    /// Whether any of the places has not been turned off.
    pub fn has_any(self) -> bool {
        self.home || self.calendar || self.tasks
    }

    /// Whether a place has not been turned off.
    pub fn has(self, place: &Place) -> bool {
        match place {
            Place::Home => self.home,
            Place::Calendar => self.calendar,
            Place::Tasks => self.tasks,
            _ => true,
        }
    }

    /// Whether Home says what comes up next.
    pub fn has_next(self) -> bool {
        (self.overviews || self.details) && self.home && self.next
    }

    /// Whether anything in the sidebar changes with the time.
    pub fn has_time(self) -> bool {
        // The filters of a view that counts can be about today.
        let favorites = self.counts && (self.favorites || self.details);
        self.has_large() || favorites || (self.details && self.has_any())
    }

    /// Whether there are large buttons for Home, the calendar and the tasks, or for one of them.
    pub fn has_large(self) -> bool {
        self.overviews && self.has_any()
    }
}

/// What is done about new versions without being asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Updates {
    pub check: bool,
    /// Whether to look for them each time Quire is opened, and not only once a day.
    pub on_open: bool,
    pub install: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            check: true,
            on_open: false,
            install: true,
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            appearance: None,
            fonts: Default::default(),
            code: Some(Color::Red),
            code_fill: Fill::default(),
            colors: Default::default(),
            icon: None,
            row_icon: None,
            dates: DateFormat::default(),
            opening: Opening::default(),
            tiles: Tiles::default(),
            spelling: true,
            updates: Updates::default(),
            sheet: Sheet::default(),
            keybinds: Keybinds::default(),
        }
    }
}

thread_local! {
    static PREFS: RefCell<Rc<Prefs>> = RefCell::default();
}

pub fn get() -> Rc<Prefs> {
    PREFS.with_borrow(Rc::clone)
}

/// The family that a face stands for.
pub fn font(face: Face) -> SharedString {
    let own = PREFS.with_borrow(|prefs| prefs.fonts.get(face as usize).cloned().flatten());
    own.unwrap_or_else(|| face.usual())
}

/// Which of the two palettes is that of light, or of dark.
pub fn side(appearance: Appearance) -> usize {
    match appearance {
        Appearance::Light => 0,
        Appearance::Dark => 1,
    }
}

/// What was chosen for a colour, if it is not to be the system's.
pub fn color(color: Color, appearance: Appearance) -> Option<Hsla> {
    PREFS.with_borrow(|prefs| prefs.colors[side(appearance)][color as usize])
}

/// Reads what was chosen before. To be called once there is an app to look it.
pub fn load(cx: &mut App) {
    let text = file()
        .and_then(|file| fs::read_to_string(file).ok())
        .unwrap_or_default();
    let mut prefs = Prefs::read(&serde_json::from_str(&text).unwrap_or_default());
    // Of a font that has been removed, GPUI would make one of its own choice.
    let all = families(false, cx);
    for font in &mut prefs.fonts {
        font.take_if(|font| !all.iter().any(|family| **family == **font));
    }
    dress(prefs.appearance, cx);
    prefs.dates.choose();
    PREFS.set(Rc::new(prefs));
}

pub fn change(cx: &mut App, change: impl FnOnce(&mut Prefs)) {
    let before = get();
    let mut prefs = (*before).clone();
    change(&mut prefs);
    if prefs == *before {
        return;
    }
    // Failing to remember these loses no notes, so it passes in silence.
    if let Some(file) = file() {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).ok();
        }
        fs::write(file, format!("{:#}\n", prefs.write())).ok();
    }
    if prefs.appearance != before.appearance {
        dress(prefs.appearance, cx);
    }
    prefs.dates.choose();
    let rebind = prefs.keybinds != before.keybinds;
    PREFS.set(Rc::new(prefs));
    if rebind {
        keys::bind(cx);
        system::keys_changed();
    }
    cx.refresh_windows();
}

fn file() -> Option<PathBuf> {
    Some(quire_core::system::home()?.join("preferences.json"))
}

/// For inline code that has the colour of the text.
const PLAIN: &str = "text";

/// For inline code with nothing behind it.
const NOTHING: &str = "none";

/// The parts of a colour, as menus and files want them.
pub fn bytes(color: Hsla) -> (u8, u8, u8) {
    let color = Rgba::from(color);
    let byte = |part: f32| (part.clamp(0., 1.) * 255.).round() as u8;
    (byte(color.r), byte(color.g), byte(color.b))
}

const COLORS: [&str; 2] = ["colors", "dark_colors"];

fn hex(color: Hsla) -> String {
    let (red, green, blue) = bytes(color);
    format!("#{red:02x}{green:02x}{blue:02x}")
}

fn unhex(json: &Json) -> Option<Hsla> {
    Rgba::try_from(json.as_str()?).ok().map(Hsla::from)
}

const FONTS: [&str; 3] = ["font", "serif_font", "mono_font"];

impl Prefs {
    /// Takes over the colours of a theme of kitty's, for where the app is as light or dark as that.
    pub fn dress(&mut self, theme: &Scheme) {
        let appearance = if theme.dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        let color = |[red, green, blue]: [u8; 3]| {
            let [r, g, b] = [red, green, blue].map(|part| f32::from(part) / 255.);
            Hsla::from(Rgba { r, g, b, a: 1. })
        };
        self.colors[side(appearance)] = theme.colors.map(|own| Some(color(own)));
    }

    fn read(json: &Json) -> Self {
        let text = |key: &str| json[key].as_str().filter(|text| !text.is_empty());
        let sign = |key: &str| {
            let icon = text(key).filter(|icon| icon::is_icon(icon) && !icon.contains('/'));
            icon.map(str::to_owned)
        };
        Self {
            appearance: match text("appearance") {
                Some("light") => Some(Appearance::Light),
                Some("dark") => Some(Appearance::Dark),
                _ => None,
            },
            fonts: FONTS.map(|key| text(key).map(|font| font.to_owned().into())),
            code: match text("inline_code_color") {
                Some(PLAIN) => None,
                name => name.and_then(Color::parse).or(Some(Color::Red)),
            },
            code_fill: match text("inline_code_background") {
                Some(NOTHING) => Fill::Nothing,
                name => name.and_then(Color::parse).map_or(Fill::Usual, Fill::Of),
            },
            colors: COLORS.map(|key| {
                // Before there were two, the one was for both.
                let own = json.get(key).unwrap_or(&json[COLORS[0]]);
                Color::ALL.map(|color| unhex(&own[color.name()]))
            }),
            // A picture belongs to one folder.
            icon: sign("icon"),
            row_icon: sign("entry_icon"),
            dates: text("date_format")
                .and_then(DateFormat::parse)
                .unwrap_or_default(),
            opening: text("open_with")
                .and_then(Opening::parse)
                .unwrap_or_default(),
            tiles: Tiles {
                home: json["home"].as_bool().unwrap_or_default(),
                calendar: json["calendar"].as_bool().unwrap_or(true),
                tasks: json["tasks"].as_bool().unwrap_or(true),
                overviews: json["large_overviews"].as_bool().unwrap_or_default(),
                favorites: json["large_favorites"].as_bool().unwrap_or_default(),
                style: text("large_style")
                    .and_then(TileStyle::parse)
                    .unwrap_or_default(),
                counts: json["large_counts"].as_bool().unwrap_or(true),
                next: json["large_next"].as_bool().unwrap_or(true),
                details: json["row_details"].as_bool().unwrap_or_default(),
            },
            spelling: json["spelling"].as_bool().unwrap_or(true),
            updates: Updates {
                check: json["check_for_updates"].as_bool().unwrap_or(true),
                on_open: json["updates_on_open"].as_bool().unwrap_or_default(),
                install: json["install_updates"].as_bool().unwrap_or(true),
            },
            sheet: Sheet {
                paper: text("pdf_paper").and_then(Paper::parse),
                landscape: json["pdf_landscape"].as_bool().unwrap_or_default(),
                text: json["pdf_text"]
                    .as_u64()
                    .map_or(sheet::TEXT, |text| text.clamp(4, 72) as u8),
            },
            keybinds: Keybinds::read(&json["shortcuts"], System::HERE).keybinds,
        }
    }

    fn write(&self) -> Json {
        let mut json = json!({
            "appearance": self.appearance.map(|appearance| match appearance {
                Appearance::Light => "light",
                Appearance::Dark => "dark",
            }),
            "inline_code_color": self.code.map_or(PLAIN, Color::name),
            "inline_code_background": match self.code_fill {
                Fill::Usual => None,
                Fill::Nothing => Some(NOTHING),
                Fill::Of(color) => Some(color.name()),
            },
            "icon": self.icon,
            "entry_icon": self.row_icon,
            "date_format": self.dates.name(),
            "open_with": self.opening.name(),
            "home": self.tiles.home,
            "calendar": self.tiles.calendar,
            "tasks": self.tiles.tasks,
            "large_overviews": self.tiles.overviews,
            "large_favorites": self.tiles.favorites,
            "large_style": self.tiles.style.name(),
            "large_counts": self.tiles.counts,
            "large_next": self.tiles.next,
            "row_details": self.tiles.details,
            "spelling": self.spelling,
            "check_for_updates": self.updates.check,
            "updates_on_open": self.updates.on_open,
            "install_updates": self.updates.install,
            "pdf_paper": self.sheet.paper.map(Paper::name),
            "pdf_landscape": self.sheet.landscape,
            "pdf_text": self.sheet.text,
            "shortcuts": self.keybinds.write(),
        });
        for (key, own) in COLORS.into_iter().zip(&self.colors) {
            let colors = Color::ALL
                .iter()
                .zip(own)
                .filter_map(|(color, own)| Some((color.name().to_owned(), json!(hex((*own)?)))));
            json[key] = Json::Object(colors.collect());
        }
        for (key, font) in FONTS.into_iter().zip(&self.fonts) {
            json[key] = json!(font.as_ref().map(|font| font.to_string()));
        }
        json
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let mut colors = [Palette::default(); 2];
        let blue = Rgba::try_from("#12ab9f").ok().map(Hsla::from);
        colors[0][Color::Blue as usize] = blue;
        colors[1][Color::Red as usize] = Rgba::try_from("#aa1133").ok().map(Hsla::from);
        let mut keybinds = Keybinds::default();
        keybinds.give("Bold", Vec::new());
        let all = Prefs {
            colors,
            appearance: Some(Appearance::Dark),
            fonts: [Some("Avenir Next".into()), None, Some("Monaco".into())],
            code: Some(Color::Green),
            code_fill: Fill::Of(Color::Yellow),
            icon: Some("symbol:book.fill:blue".into()),
            row_icon: Some("🍎".into()),
            dates: DateFormat::Dots,
            opening: Opening::Home,
            tiles: Tiles {
                home: true,
                calendar: false,
                tasks: false,
                overviews: true,
                favorites: false,
                style: TileStyle::Cards,
                counts: false,
                next: false,
                details: true,
            },
            spelling: false,
            updates: Updates {
                check: true,
                on_open: true,
                install: false,
            },
            sheet: Sheet {
                paper: Some(Paper::A5),
                landscape: true,
                text: 14,
            },
            keybinds,
        };
        let plain = Prefs {
            code: None,
            code_fill: Fill::Nothing,
            ..Prefs::default()
        };
        for prefs in [Prefs::default(), all, plain] {
            assert_eq!(Prefs::read(&prefs.write()), prefs);
        }
        assert_eq!(
            Prefs::read(&json!({"icon": "Attachments/a.png"})),
            Prefs::default()
        );
        assert_eq!(Prefs::read(&Json::Null), Prefs::default());
        assert_eq!(Prefs::default().tiles.style, TileStyle::Colored);
        // From before light and dark had their own.
        let old = Prefs::read(&json!({"colors": {"blue": "#12ab9f"}}));
        assert_eq!(
            old.colors.map(|colors| colors[Color::Blue as usize]),
            [blue; 2]
        );
    }
}
