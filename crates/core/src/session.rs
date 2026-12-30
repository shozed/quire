//! What the app itself remembers from one time to the next, apart from the notes: which folder they are in,
//! mostly.

use std::fs;
use std::path::PathBuf;

use serde_json::{Value as Json, json};

use crate::system::home;
use crate::tabs::Place;

const FILE: &str = "settings.json";
/// How many pages it remembers a visit to.
const VISITS: usize = 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub folder: Option<PathBuf>,
    /// The page that was open last.
    pub page: Option<String>,
    /// The pages in the tabs, and which of them was shown.
    pub tabs: Vec<String>,
    pub tab: usize,
    /// The page beside those, and how much of the width it leaves to them if that is not half of it.
    pub beside: Option<String>,
    pub share: Option<f32>,
    /// The pages that were open last, the latest first, and when that was in seconds since 1970.
    pub visits: Vec<(String, i64)>,
    /// Pages unfolded in the sidebar.
    pub expanded: Vec<String>,
    /// Whether the sidebar has been hidden.
    pub hidden: bool,
    /// How wide it is, if it has been changed.
    pub pane: Option<f32>,
    /// Where the window was: left, top, width and height, and whether it filled the screen.
    pub frame: Option<([f32; 4], bool)>,
    /// Set for a folder given on the command line, which is not to be remembered.
    pub fleeting: bool,
}

fn file() -> Option<PathBuf> {
    Some(home()?.join(FILE))
}

fn frame(json: &Json) -> Option<[f32; 4]> {
    let sides: Vec<f32> = json
        .as_array()?
        .iter()
        .filter_map(|side| Some(side.as_f64()? as f32))
        .collect();
    sides.try_into().ok()
}

impl Session {
    pub fn load() -> Self {
        // Where that was when the app was still called Sheaf, which it was on the Mac only.
        let old = file().filter(|_| cfg!(target_os = "macos"));
        let old = old.and_then(|file| Some(file.parent()?.with_file_name("Sheaf").join(FILE)));
        let read = [file(), old]
            .into_iter()
            .flatten()
            .find_map(|file| fs::read_to_string(file).ok());
        read.and_then(|text| serde_json::from_str(&text).ok())
            .map(|json| Self::read(&json))
            .unwrap_or_default()
    }

    fn read(json: &Json) -> Self {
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
            visits: json["visits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|visit| Some((visit[0].as_str()?.to_owned(), visit[1].as_i64()?)))
                .take(VISITS)
                .collect(),
            expanded: list("expanded"),
            hidden: json["hidden"].as_bool().unwrap_or_default(),
            pane: json["pane"].as_f64().map(|width| width as f32),
            frame: frame(&json["frame"]).map(|frame| (frame, json["maximized"] == true)),
            fleeting: false,
        }
    }

    /// Goes to a folder. What was visited in another one is not in there.
    pub fn enter(&mut self, folder: PathBuf) {
        if self.folder.as_ref() != Some(&folder) {
            self.visits.clear();
        }
        self.folder = Some(folder);
    }

    /// Forgets what was open last, so that Home is all there is to see at first.
    pub fn go_home(&mut self) {
        self.tabs = Place::Home.id().map(str::to_owned).into_iter().collect();
        self.tab = 0;
        self.beside = None;
    }

    /// Notes that a page is open now.
    pub fn visit(&mut self, page: &str) {
        self.visits.retain(|(other, _)| other != page);
        let now = chrono::Local::now().timestamp();
        self.visits.insert(0, (page.to_owned(), now));
        self.visits.truncate(VISITS);
    }

    /// Failing to remember these loses no notes, so it passes in silence.
    pub fn save(&self) {
        if self.fleeting {
            return;
        }
        let Some(file) = file() else {
            return;
        };
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder).ok();
        }
        fs::write(file, format!("{:#}\n", self.write())).ok();
    }

    fn write(&self) -> Json {
        json!({
            "folder": self.folder.as_ref().map(|folder| folder.to_string_lossy()),
            "page": self.page,
            "tabs": self.tabs,
            "tab": self.tab,
            "beside": self.beside,
            "share": self.share,
            "visits": self.visits,
            "expanded": self.expanded,
            "hidden": self.hidden,
            "pane": self.pane,
            "frame": self.frame.map(|(frame, _)| frame),
            "maximized": self.frame.is_some_and(|(_, maximized)| maximized),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let session = Session {
            folder: Some("notes".into()),
            page: Some("a".into()),
            tabs: vec!["a".into(), "b".into()],
            tab: 1,
            beside: Some("c".into()),
            share: Some(0.25),
            visits: vec![("b".into(), 20), ("a".into(), 10)],
            expanded: vec!["b".into()],
            hidden: true,
            pane: Some(240.),
            frame: Some(([1., 2., 300., 400.], true)),
            fleeting: false,
        };
        assert_eq!(Session::read(&session.write()), session);
    }

    #[test]
    fn only_home_is_left_of_what_was_open() {
        let mut session = Session {
            tabs: vec!["a".into(), "b".into()],
            tab: 1,
            beside: Some("c".into()),
            visits: vec![("b".into(), 20)],
            ..Session::default()
        };
        session.go_home();
        assert_eq!(session.tabs, ["place:home"]);
        assert_eq!((session.tab, session.beside.as_deref()), (0, None));
        assert_eq!(session.visits.len(), 1);
    }

    #[test]
    fn a_page_is_among_the_visits_once() {
        let mut session = Session::default();
        for page in ["a", "b", "a"] {
            session.visit(page);
        }
        let pages = |session: &Session| -> Vec<String> {
            session.visits.iter().map(|(page, _)| page.clone()).collect()
        };
        assert_eq!(pages(&session), ["a", "b"]);
        for page in 0..2 * VISITS {
            session.visit(&page.to_string());
        }
        assert_eq!(session.visits.len(), VISITS);
        assert_eq!(pages(&session)[0], (2 * VISITS - 1).to_string());
        session.enter("notes".into());
        session.visit("a");
        session.enter("notes".into());
        assert_eq!(pages(&session), ["a"]);
        session.enter("others".into());
        assert!(session.visits.is_empty());
    }

    #[test]
    fn nonsense_is_passed_over() {
        let json = json!({"folder": 3, "tabs": ["a", 1], "tab": -1, "frame": [1, 2], "page": null, "visits": [["a"], 3, ["b", 5]]});
        let read = Session {
            tabs: vec!["a".into()],
            visits: vec![("b".into(), 5)],
            ..Session::default()
        };
        assert_eq!(Session::read(&json), read);
        assert_eq!(Session::read(&Json::Null), Session::default());
    }
}
