//! What is chosen in the settings, and what the app remembers from one time to the next.
//!
//! The file reads the same as that of the app this one is to follow, but it is in a folder of its own, so that
//! neither can spoil anything for the other while both are around.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use quire_core::Color;
use quire_core::date::DateFormat;
use quire_core::keybinds::{Keybinds, System};
use quire_core::kitty::Scheme;
use quire_core::tabs::Place;
use serde_json::{Map, Value as Json, json};

use crate::sheet::{self, Paper, Sheet};

/// Behind code within a line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fill {
    #[default]
    Usual,
    Nothing,
    Of(Color),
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

    /// Whether there is one that says what comes up next.
    pub fn has_next(self) -> bool {
        self.overviews && self.home && self.next
    }

    /// Whether there are large buttons for Home, the calendar and the tasks, or for one of them.
    pub fn has_large(self) -> bool {
        self.overviews && self.has_any()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Prefs {
    /// `Some(true)` for dark, whichever the system has otherwise.
    pub dark: Option<bool>,
    /// For text, serif text and code, where these are not the usual families.
    pub fonts: [Option<String>; 3],
    pub code: Option<Color>,
    pub code_fill: Fill,
    /// In light and in dark, by the place in `Color::ALL`.
    pub colors: [[Option<String>; Color::ALL.len()]; 2],
    pub dates: DateFormat,
    pub opens_home: bool,
    pub tiles: Tiles,
    pub spelling: bool,
    /// What PDFs are printed on.
    pub sheet: Sheet,
    pub keybinds: Keybinds,
    /// All there was in the file, so that nothing is lost that is not known here.
    rest: Map<String, Json>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self::read(&Json::Null)
    }
}

const FONTS: [&str; 3] = ["font", "serif_font", "mono_font"];
const COLORS: [&str; 2] = ["colors", "dark_colors"];

impl Prefs {
    fn read(json: &Json) -> Self {
        let text = |key: &str| json[key].as_str().filter(|text| !text.is_empty());
        let flag = |key: &str, usual: bool| json[key].as_bool().unwrap_or(usual);
        Self {
            dark: match text("appearance") {
                Some("light") => Some(false),
                Some("dark") => Some(true),
                _ => None,
            },
            fonts: FONTS.map(|key| text(key).map(str::to_owned)),
            code: match text("inline_code_color") {
                Some("text") => None,
                name => name.and_then(Color::parse).or(Some(Color::Red)),
            },
            code_fill: match text("inline_code_background") {
                Some("none") => Fill::Nothing,
                name => name.and_then(Color::parse).map_or(Fill::Usual, Fill::Of),
            },
            colors: COLORS.map(|key| {
                let own = json.get(key).unwrap_or(&json[COLORS[0]]);
                Color::ALL.map(|color| {
                    let hex = own[color.name()].as_str()?;
                    coffee::Color::parse_hex(hex).map(|_| hex.to_owned())
                })
            }),
            dates: text("date_format").and_then(DateFormat::parse).unwrap_or_default(),
            opens_home: text("open_with") == Some("home"),
            tiles: Tiles {
                home: flag("home", false),
                calendar: flag("calendar", true),
                tasks: flag("tasks", true),
                overviews: flag("large_overviews", false),
                favorites: flag("large_favorites", false),
                style: text("large_style").and_then(TileStyle::parse).unwrap_or_default(),
                counts: flag("large_counts", true),
                next: flag("large_next", true),
            },
            spelling: flag("spelling", true),
            sheet: Sheet {
                paper: text("pdf_paper").and_then(Paper::parse),
                landscape: flag("pdf_landscape", false),
                text: json["pdf_text"].as_u64().map_or(sheet::TEXT, |text| text.clamp(4, 72) as u8),
            },
            keybinds: Keybinds::read(&json["shortcuts"], System::HERE).keybinds,
            rest: json.as_object().cloned().unwrap_or_default(),
        }
    }

    fn write(&self) -> Json {
        let mut json = Json::Object(self.rest.clone());
        json["appearance"] = json!(self.dark.map(|dark| if dark { "dark" } else { "light" }));
        json["inline_code_color"] = json!(self.code.map_or("text", Color::name));
        json["inline_code_background"] = match self.code_fill {
            Fill::Usual => Json::Null,
            Fill::Nothing => json!("none"),
            Fill::Of(color) => json!(color.name()),
        };
        for (key, font) in FONTS.into_iter().zip(&self.fonts) {
            json[key] = json!(font);
        }
        for (key, own) in COLORS.into_iter().zip(&self.colors) {
            let colors = Color::ALL.iter().zip(own);
            let colors = colors.filter_map(|(color, own)| Some((color.name().to_owned(), json!(own.as_ref()?))));
            json[key] = Json::Object(colors.collect());
        }
        json["date_format"] = json!(self.dates.name());
        json["open_with"] = json!(if self.opens_home { "home" } else { "last" });
        json["home"] = json!(self.tiles.home);
        json["calendar"] = json!(self.tiles.calendar);
        json["tasks"] = json!(self.tiles.tasks);
        json["large_overviews"] = json!(self.tiles.overviews);
        json["large_favorites"] = json!(self.tiles.favorites);
        json["large_style"] = json!(self.tiles.style.name());
        json["large_counts"] = json!(self.tiles.counts);
        json["large_next"] = json!(self.tiles.next);
        json["spelling"] = json!(self.spelling);
        json["pdf_paper"] = json!(self.sheet.paper.map(Paper::name));
        json["pdf_landscape"] = json!(self.sheet.landscape);
        json["pdf_text"] = json!(self.sheet.text);
        json["shortcuts"] = self.keybinds.write();
        json
    }

    /// Takes over the colours of a theme of kitty's, for where the app is as light or dark as that.
    pub fn dress(&mut self, theme: &Scheme) {
        let hex = |[red, green, blue]: [u8; 3]| Some(format!("#{red:02x}{green:02x}{blue:02x}"));
        self.colors[usize::from(theme.dark)] = theme.colors.map(hex);
    }
}

/// What the window was like when it was left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    pub folder: Option<PathBuf>,
    pub tabs: Vec<String>,
    pub tab: usize,
    pub expanded: Vec<String>,
    pub hidden: bool,
    pub pane: Option<f32>,
    /// The pages that were open last, and when that was in seconds since 1970.
    pub visits: Vec<(String, i64)>,
}

/// How many pages it remembers a visit to.
const VISITS: usize = 30;

impl Memory {
    pub fn load() -> Self {
        let json = read("window.json");
        let list = |key: &str| -> Vec<String> {
            let all = json[key].as_array().into_iter().flatten();
            all.filter_map(|one| Some(one.as_str()?.to_owned())).collect()
        };
        let visits = json["visits"].as_array().into_iter().flatten();
        Self {
            folder: json["folder"].as_str().map(PathBuf::from),
            tabs: list("tabs"),
            tab: json["tab"].as_u64().unwrap_or_default() as usize,
            expanded: list("expanded"),
            hidden: json["hidden"].as_bool().unwrap_or_default(),
            pane: json["pane"].as_f64().map(|width| width as f32),
            visits: visits
                .filter_map(|visit| Some((visit[0].as_str()?.to_owned(), visit[1].as_i64()?)))
                .collect(),
        }
    }

    pub fn visit(&mut self, page: &str) {
        self.visits.retain(|(other, _)| other != page);
        self.visits.insert(0, (page.to_owned(), chrono::Local::now().timestamp()));
        self.visits.truncate(VISITS);
    }

    pub fn save(&self) {
        write(
            "window.json",
            &json!({
                "folder": self.folder.as_ref().map(|folder| folder.to_string_lossy()),
                "tabs": self.tabs,
                "tab": self.tab,
                "expanded": self.expanded,
                "hidden": self.hidden,
                "pane": self.pane,
                "visits": self.visits,
            }),
        );
    }
}

thread_local! {
    static PREFS: RefCell<Rc<Prefs>> = RefCell::default();
}

pub fn get() -> Rc<Prefs> {
    PREFS.with_borrow(Rc::clone)
}

pub fn load() {
    let prefs = Prefs::read(&read("preferences.json"));
    prefs.dates.choose();
    PREFS.set(Rc::new(prefs));
}

pub fn change(cx: &mut coffee::Cx, change: impl FnOnce(&mut Prefs)) {
    let before = get();
    let mut prefs = (*before).clone();
    change(&mut prefs);
    if prefs == *before {
        return;
    }
    write("preferences.json", &prefs.write());
    prefs.dates.choose();
    PREFS.set(Rc::new(prefs));
    crate::look::dress();
    cx.refresh_windows();
}

fn folder() -> Option<PathBuf> {
    // Tests have one of their own.
    if let Some(own) = std::env::var_os("QUIRE_COFFEE_HOME") {
        return Some(own.into());
    }
    Some(quire_core::system::home()?.with_file_name("Quire Coffee"))
}

fn read(name: &str) -> Json {
    let text = folder().and_then(|folder| fs::read_to_string(folder.join(name)).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Failing to remember these loses no notes, so it passes in silence.
fn write(name: &str, json: &Json) {
    if let Some(folder) = folder() {
        fs::create_dir_all(&folder).ok();
        fs::write(folder.join(name), format!("{json:#}\n")).ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let mut prefs = Prefs { dark: Some(true), code: None, code_fill: Fill::Of(Color::Blue), ..Prefs::default() };
        prefs.colors[1][0] = Some("#112233".into());
        prefs.fonts[2] = Some("Monaco".into());
        let again = Prefs::read(&prefs.write());
        assert_eq!((again.dark, again.code, again.code_fill), (prefs.dark, None, prefs.code_fill));
        assert_eq!((&again.colors, &again.fonts), (&prefs.colors, &prefs.fonts));
    }

    #[test]
    fn what_is_not_known_here_stays() {
        let prefs = Prefs::read(&json!({"split_width": 0.4}));
        assert_eq!(prefs.write()["split_width"], json!(0.4));
    }
}
