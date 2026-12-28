//! What people choose in the Settings window. It holds for every folder, so it is kept apart from
//! what the app remembers of the one that is open.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{App, Hsla, Rgba, SharedString, px};
use gpui_winui::{RequestedTheme, set_requested_theme};
use quire_core::kitty::Scheme;
use quire_core::{Color, icon};
use serde_json::{Value as Json, json};

use crate::line::Face;
use crate::sheet::{self, Paper, Sheet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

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
    /// Whether the sidebar has large buttons for the calendar and the tasks, and for favourites.
    pub tiles: Tiles,
    /// Whether words that are wrong are marked.
    pub spelling: bool,
    pub updates: Updates,
    /// What was chosen for the last PDF.
    pub sheet: Sheet,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tiles {
    pub overviews: bool,
    pub favorites: bool,
    /// Whether they say how much there is.
    pub counts: bool,
}

impl Default for Tiles {
    fn default() -> Self {
        Self { overviews: false, favorites: false, counts: true }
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
        Self { check: true, on_open: false, install: true }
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
            tiles: Tiles::default(),
            spelling: true,
            updates: Updates::default(),
            sheet: Sheet::default(),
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
    own.unwrap_or_else(|| face.usual().into())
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
    let text = file().and_then(|file| fs::read_to_string(file).ok()).unwrap_or_default();
    let mut prefs = Prefs::read(&serde_json::from_str(&text).unwrap_or_default());
    // Of a font that has been removed, GPUI would make one of its own choice.
    let all = families(false, cx);
    for font in &mut prefs.fonts {
        font.take_if(|font| !all.iter().any(|family| **family == **font));
    }
    dress(prefs.appearance, cx);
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
    PREFS.set(Rc::new(prefs));
    cx.refresh_windows();
}

fn dress(appearance: Option<Appearance>, cx: &mut App) {
    let theme = match appearance {
        None => RequestedTheme::Default,
        Some(Appearance::Light) => RequestedTheme::Light,
        Some(Appearance::Dark) => RequestedTheme::Dark,
    };
    set_requested_theme(theme, cx);
    crate::theme::refresh(cx);
}

/// The font families there are, by name, or only those with letters all of one width.
pub fn families(mono: bool, cx: &App) -> Vec<String> {
    let system = cx.text_system();
    let mut all = system.all_font_names();
    // Those that begin with a full stop or an at sign are for the system's own use.
    all.retain(|family| !family.starts_with(['.', '@']));
    if mono {
        all.retain(|family| {
            let font = system.resolve_font(&gpui::font(family.clone()));
            let wide = |letter| system.advance(font, px(100.), letter).map(|size| size.width).ok();
            // Symbols and scripts without Latin letters have neither.
            wide('i').is_some_and(|narrow| narrow > px(0.) && Some(narrow) == wide('W'))
        });
    }
    all.sort_by_key(|family| family.to_lowercase());
    all.dedup();
    all
}

fn file() -> Option<PathBuf> {
    Some(crate::settings::home()?.join("preferences.json"))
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
        let appearance = if theme.dark { Appearance::Dark } else { Appearance::Light };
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
                Color::ALL.map(|color| {
                    unhex(&own[color.name()])
                })
            }),
            // A picture belongs to one folder.
            icon: sign("icon"),
            row_icon: sign("entry_icon"),
            tiles: Tiles {
                overviews: json["large_overviews"].as_bool().unwrap_or_default(),
                favorites: json["large_favorites"].as_bool().unwrap_or_default(),
                counts: json["large_counts"].as_bool().unwrap_or(true),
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
                text: json["pdf_text"].as_u64().map_or(sheet::TEXT, |text| text.clamp(4, 72) as u8),
            },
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
            "large_overviews": self.tiles.overviews,
            "large_favorites": self.tiles.favorites,
            "large_counts": self.tiles.counts,
            "spelling": self.spelling,
            "check_for_updates": self.updates.check,
            "updates_on_open": self.updates.on_open,
            "install_updates": self.updates.install,
            "pdf_paper": self.sheet.paper.map(Paper::name),
            "pdf_landscape": self.sheet.landscape,
            "pdf_text": self.sheet.text,
        });
        for (key, own) in COLORS.into_iter().zip(&self.colors) {
            let colors = Color::ALL.iter().zip(own).filter_map(|(color, own)| {
                Some((color.name().to_owned(), json!(hex((*own)?))))
            });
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
        let all = Prefs {
            colors,
            appearance: Some(Appearance::Dark),
            fonts: [Some("Avenir Next".into()), None, Some("Monaco".into())],
            code: Some(Color::Green),
            code_fill: Fill::Of(Color::Yellow),
            icon: Some("symbol:book.fill:blue".into()),
            row_icon: Some("🍎".into()),
            tiles: Tiles { overviews: true, favorites: false, counts: false },
            spelling: false,
            updates: Updates { check: true, on_open: true, install: false },
            sheet: Sheet { paper: Some(Paper::A5), landscape: true, text: 14 },
        };
        let plain = Prefs { code: None, code_fill: Fill::Nothing, ..Prefs::default() };
        for prefs in [Prefs::default(), all, plain] {
            assert_eq!(Prefs::read(&prefs.write()), prefs);
        }
        assert_eq!(Prefs::read(&json!({"icon": "Attachments/a.png"})), Prefs::default());
        assert_eq!(Prefs::read(&Json::Null), Prefs::default());
        // From before light and dark had their own.
        let old = Prefs::read(&json!({"colors": {"blue": "#12ab9f"}}));
        assert_eq!(old.colors.map(|colors| colors[Color::Blue as usize]), [blue; 2]);
    }
}
