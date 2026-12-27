//! What the app itself remembers, apart from the notes: which folder they are in, mostly.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value as Json, json};

#[derive(Clone, Default)]
pub struct Settings {
    pub folder: Option<PathBuf>,
    /// The page that was open last.
    pub page: Option<String>,
    /// The pages in the tabs, and which of them was shown.
    pub tabs: Vec<String>,
    pub tab: usize,
    /// The page beside those, and how much of the width it leaves to them if that is not half of it.
    pub beside: Option<String>,
    pub share: Option<f32>,
    /// Pages unfolded in the pane beside the page.
    pub expanded: Vec<String>,
    /// Whether that pane has been hidden.
    pub hidden: bool,
    /// How wide it is, if it has been changed.
    pub pane: Option<f32>,
    /// Where the window was: left, top, width and height, and whether it filled the screen.
    pub frame: Option<([f32; 4], bool)>,
    /// Set for a folder given on the command line, which is not to be remembered.
    pub fleeting: bool,
}

/// What the folders of the app are called. One that is worked on has others than the one that is used.
pub const NAME: &str = if cfg!(debug_assertions) { "quire-devel" } else { "quire" };

/// The folder for what the app remembers on this computer.
pub fn home() -> Option<PathBuf> {
    Some(crate::linux::folder("XDG_CONFIG_HOME", ".config")?.join(NAME))
}

fn file() -> Option<PathBuf> {
    Some(home()?.join("settings.json"))
}

fn frame(json: &Json) -> Option<[f32; 4]> {
    let sides: Vec<f32> = json.as_array()?.iter().filter_map(|side| Some(side.as_f64()? as f32)).collect();
    sides.try_into().ok()
}

impl Settings {
    pub fn load() -> Self {
        let read = file().and_then(|file| fs::read_to_string(file).ok());
        let json: Json = read
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let text = |key: &str| json[key].as_str().map(str::to_owned);
        let list = |key: &str| {
            json[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_str().map(str::to_owned))
                .collect()
        };
        Self {
            folder: text("folder").map(PathBuf::from),
            page: text("page"),
            tabs: list("tabs"),
            tab: json["tab"].as_u64().unwrap_or_default() as usize,
            beside: text("beside"),
            share: json["share"].as_f64().map(|share| share as f32),
            expanded: list("expanded"),
            hidden: json["hidden"].as_bool().unwrap_or_default(),
            pane: json["pane"].as_f64().map(|width| width as f32),
            frame: frame(&json["frame"]).map(|frame| (frame, json["maximized"] == true)),
            fleeting: false,
        }
    }

    /// Failing to remember these loses no notes, so it passes in silence.
    pub fn save(&self) {
        if self.fleeting {
            return;
        }
        let Some(file) = file() else {
            return;
        };
        let json = json!({
            "folder": self.folder.as_ref().map(|folder| folder.to_string_lossy()),
            "page": self.page,
            "tabs": self.tabs,
            "tab": self.tab,
            "beside": self.beside,
            "share": self.share,
            "expanded": self.expanded,
            "hidden": self.hidden,
            "pane": self.pane,
            "frame": self.frame.map(|(frame, _)| frame),
            "maximized": self.frame.is_some_and(|(_, maximized)| maximized),
        });
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).ok();
        }
        fs::write(file, format!("{json:#}\n")).ok();
    }
}
