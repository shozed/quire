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
    /// Pages unfolded in the sidebar.
    pub expanded: Vec<String>,
    /// Whether the sidebar has been hidden.
    pub hidden: bool,
    /// Set for a folder given on the command line, which is not to be remembered.
    pub fleeting: bool,
}

/// The folder for what the app remembers on this Mac.
pub fn home() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Quire"))
}

/// Where that was when the app was still called Sheaf.
fn old_file() -> Option<PathBuf> {
    Some(home()?.with_file_name("Sheaf").join("settings.json"))
}

fn file() -> Option<PathBuf> {
    Some(home()?.join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        let read = [file(), old_file()]
            .into_iter()
            .flatten()
            .find_map(|file| fs::read_to_string(file).ok());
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
        });
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).ok();
        }
        fs::write(file, format!("{json:#}\n")).ok();
    }
}
