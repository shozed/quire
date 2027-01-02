//! The workspace: a folder the user chose, full of files they can read without this app.
//!
//! ```text
//! Plans.md                  a page
//! Plans/Trip.md             a page inside it
//! Tasks.base                a database: its properties and views
//! Tasks/Buy milk.md         a row, its properties in the front matter
//! Attachments/              pictures and files
//! .quire/                   order, favourites and the trash
//! ```
//!
//! It is as much a vault of Obsidian's: links are `[[Trip]]` in the files, and by id in memory.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json, json};

use crate::base::{self, Scene, end_key};
use crate::block::{self, Block, BlockKind};
use crate::database::{
    Database, Filter, Library, Property, PropertyKind, Row, Value, View, natural,
};
use crate::date::{DateRange, Remind, Repeat, Stamp};
use crate::facts::{self, Facts, FileField};
use crate::front::Front;
use crate::icon::is_icon;
use crate::links::{self, Memo, Places, Target};
use crate::query::{self, Dialect};
use crate::tasks::{self, TaskGroup, TaskQuery};
use crate::text::RichText;
use crate::unused::Search;
use crate::watch::Change;
use crate::{Color, fresh_id, markdown};

pub(crate) const PAGE: &str = ".md";
const DATABASE: &str = ".base";
/// What databases were kept in before they were bases.
const OLD_DATABASE: &str = ".database.json";
/// Goes up when files made before have to be written anew.
const FORMAT: u32 = 2;
const HOME: &str = ".quire";
/// What it was called when the app was still Sheaf.
const OLD_HOME: &str = ".sheaf";
pub const ATTACHMENTS: &str = "Attachments";
pub const UNTITLED: &str = "Untitled";

/// Keys of the front matter that are the app's own and no property's.
const RESERVED: [&str; 10] = [
    "id",
    "title",
    "icon",
    "cover",
    COVER_AT,
    "created",
    "edited",
    "full_width",
    "small_text",
    "font",
];

/// Which part of its cover is seen.
const COVER_AT: &str = "cover_position";

/// Said of rows, in words that hardly any property of someone's own is called by.
const REPEAT: &str = "repeat_every";
const REMIND: &str = "remind_before";
const REMIND_AT: &str = "remind_at";

fn percent(value: &Json) -> Option<u8> {
    value
        .as_f64()
        .map(|share| share.clamp(0., 100.).round() as u8)
}

fn read_remind(front: &Front) -> Option<Remind> {
    [REMIND_AT, REMIND]
        .into_iter()
        .find_map(|key| Remind::parse(&front.text(key)?))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Typeface {
    #[default]
    System,
    Serif,
    Mono,
}

impl Typeface {
    pub const ALL: [Self; 3] = [Self::System, Self::Serif, Self::Mono];

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Serif => "serif",
            Self::Mono => "mono",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// An emoji, or a path in the workspace.
    pub icon: Option<String>,
    /// A path in the workspace, or `color:<name>`.
    pub cover: Option<String>,
    /// Which part of a cover is seen, in percent of the way from its top to its end. None is the middle.
    pub cover_at: Option<u8>,
    pub full_width: bool,
    pub small_text: bool,
    pub typeface: Typeface,
}

#[derive(Clone, Debug)]
pub struct Node {
    /// Id, title, times and, in a database, its values.
    pub row: Row,
    pub look: Look,
    pub parent: Option<String>,
    /// `Some` for a database.
    pub database: Option<Database>,
    /// The body of a page, as Markdown; a database's description.
    pub body: String,
    /// What links in the body looked like in the file.
    memo: Memo,
    front: Front,
    /// The path of its file without the extension: also the folder of what is inside it.
    stem: PathBuf,
    /// Where a database's rows are, if that is not in the folder with its name.
    folder: Option<PathBuf>,
    /// Whether it was made here, and its file says its id and times.
    own: bool,
    facts: Facts,
    /// The rows of a database that gathers them, once they were asked for.
    gathered: OnceLock<Vec<Row>>,
    /// What its file held when last read or written. `None` before it has a file.
    seen: Option<u64>,
}

impl Node {
    pub fn title(&self) -> &str {
        if self.row.title.is_empty() {
            UNTITLED
        } else {
            &self.row.title
        }
    }

    pub fn is_database(&self) -> bool {
        self.database.is_some()
    }

    /// Whether it is a database whose rows are notes from anywhere, and not in a folder of its own.
    pub fn gathers(&self) -> bool {
        self.database
            .as_ref()
            .is_some_and(|database| database.gathers)
    }

    /// Whether what is in `folder` are the rows of this database.
    fn holds(&self, folder: &Path) -> bool {
        self.is_database() && !self.gathers() && self.inside() == folder
    }

    fn extension(&self) -> &'static str {
        if self.is_database() { DATABASE } else { PAGE }
    }

    /// The folder that what is inside it is in.
    fn inside(&self) -> &Path {
        self.folder.as_deref().unwrap_or(&self.stem)
    }

    /// The path of its file as links have it.
    fn path(&self) -> String {
        slashed(&with_suffix(&self.stem, self.extension()))
    }

    /// The folder its links are read from.
    fn from(&self) -> String {
        slashed(self.stem.parent().unwrap_or(Path::new("")))
    }

    /// What it goes by among the ids of files that do not say their own.
    fn key(&self) -> String {
        let stem = slashed(&self.stem);
        if self.is_database() {
            stem + DATABASE
        } else {
            stem
        }
    }
}

/// A path as it is written in files, which are the same on all systems.
fn slashed(path: &Path) -> String {
    let path = path.to_string_lossy();
    // Elsewhere a name can have such a stroke in it.
    if cfg!(windows) {
        path.replace('\\', "/")
    } else {
        path.into_owned()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Trashed {
    pub id: String,
    pub title: String,
    pub parent: Option<String>,
    pub when: String,
    /// Name of its file, and of its folder, in the trash.
    name: String,
    database: bool,
    /// Whether these are attachments that nothing used, and no page.
    #[serde(default)]
    pub attachments: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    format: u32,
    /// Whether no page has a `<br>` any more where older versions wrote one for an empty line.
    plain_lines: bool,
    /// Ids in the order the sidebar has them, by parent; the top level is under the empty id.
    order: BTreeMap<String, Vec<String>>,
    favorites: Vec<String>,
    /// Pages to make others from.
    templates: Vec<String>,
    /// The databases to see together, once any were chosen.
    calendar: Option<Vec<String>>,
    tasks: Option<Vec<String>>,
    /// The pages whose to-do lists are to be seen among the tasks.
    lists: Vec<String>,
    /// The same for questions about tasks that are on pages.
    queries: Vec<String>,
    /// What tells the rows of a database from those of others there, where one was chosen.
    colors: BTreeMap<String, Color>,
    /// The property that puts the rows of a database on the calendar there, where one was chosen.
    days: BTreeMap<String, String>,
    /// The colours of large buttons in the sidebar, by what they open, where one was chosen.
    tiles: BTreeMap<String, Color>,
    /// The view whose rows are those that count in a database, where one was chosen.
    counted: BTreeMap<String, String>,
    trash: Vec<Trashed>,
    /// Ids of files that do not say their own, by path.
    ids: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct Workspace {
    root: PathBuf,
    nodes: HashMap<String, Node>,
    state: State,
    /// Files that hold a page or a database but could not be read, and why.
    unread: Vec<(PathBuf, String)>,
    /// Pictures and everything else that links can lead to.
    others: Vec<String>,
    /// The same as rows, by ids that `file_id` makes.
    files: HashMap<String, (Row, Facts)>,
    places: Places,
    /// What links to each page or file, once that was asked for.
    linked: OnceLock<HashMap<String, Vec<String>>>,
    /// The pages with something to do on them, once that was asked for.
    listed: OnceLock<Vec<String>>,
    /// The questions about tasks that are on pages, once they were asked for.
    queries: OnceLock<Vec<PageQuery>>,
    /// The path to this folder in the vault that it is part of; empty when it is the vault.
    vault: String,
    inline: HashMap<String, Inline>,
    /// Those that are about tasks, which are no databases.
    asked: HashMap<String, Asked>,
    /// Kinds of properties set in Obsidian.
    types: BTreeMap<String, String>,
    /// While files are written anew whether or not they say the same already.
    renew: bool,
    /// What new pages have for an icon, but not the rows of databases.
    pub new_icon: Option<String>,
    /// The same for new entries of databases.
    pub new_row_icon: Option<String>,
}

/// A question about notes that is a part of a page, and what it finds.
#[derive(Clone, Debug)]
struct Inline {
    /// The page that it is on.
    host: String,
    dialect: Dialect,
    source: String,
    /// The same as a database.
    node: Node,
}

/// A question about the to-do lines of notes that is a part of a page.
#[derive(Clone, Debug)]
struct Asked {
    host: String,
    source: String,
    /// What it finds, once that was asked for.
    found: OnceLock<Vec<TaskGroup>>,
}

/// The same, as something to see among other tasks.
#[derive(Clone, Debug)]
pub struct PageQuery {
    /// Made of the page's own and of which one it is there.
    pub id: String,
    pub page: String,
    /// After the page, and the heading that it is under if there are others.
    pub name: String,
    source: String,
    found: OnceLock<Vec<TaskGroup>>,
}

/// A line of a page that can be ticked off.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    /// Which of those on the page it is, from the top.
    pub index: usize,
    pub text: String,
    /// What is there to be read of it.
    pub shown: String,
    pub done: bool,
}

impl Todo {
    pub(crate) fn new(index: usize, text: &RichText, done: bool) -> Self {
        Self {
            index,
            text: text.as_str().trim().to_owned(),
            shown: text.without_comments().as_str().trim().to_owned(),
            done,
        }
    }
}

/// What shows several databases at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overview {
    /// Rows by their date.
    Calendar,
    /// Rows that can be ticked off.
    Tasks,
}

impl Overview {
    /// Whether a database has what it takes to be in there.
    fn fits(self, database: &Database) -> bool {
        match self {
            Self::Calendar => database.day_property().is_some(),
            Self::Tasks => database.done_property().is_some(),
        }
    }
}

impl Library for Workspace {
    fn database(&self, id: &str) -> Option<&Database> {
        self.node(id)?.database.as_ref()
    }

    fn row(&self, id: &str) -> Option<&Row> {
        self.nodes
            .get(id)
            .map(|node| &node.row)
            .or_else(|| self.files.get(id).map(|(row, _)| row))
    }

    fn about(&self, row: &str, field: FileField) -> Option<Value> {
        let (facts, path) = match self.nodes.get(row) {
            Some(node) => (&node.facts, node.path()),
            None => (&self.files.get(row)?.1, row.strip_prefix(FILE)?.to_owned()),
        };
        let path = self.in_vault(Path::new(&path));
        let day =
            |stamp: Option<Stamp>| stamp.map_or(Value::Empty, |on| Value::Date(DateRange::on(on)));
        let from = path.rsplit_once('/').map_or("", |(folder, _)| folder);
        let name = path.rsplit('/').next().unwrap_or(&path);
        let links = |list: &[String]| Value::Links(self.lead(row, list));
        Some(match field {
            FileField::Tags => Value::Choices(facts.tags.clone()),
            FileField::Folder => Value::Text(if from.is_empty() { "/" } else { from }.into()),
            FileField::FullName => Value::Text(name.into()),
            FileField::Extension => Value::Text(
                name.rsplit_once('.')
                    .map_or("", |(_, extension)| extension)
                    .into(),
            ),
            FileField::Path => Value::Text(path),
            FileField::Links => links(&facts.links),
            FileField::Embeds => links(&facts.embeds),
            FileField::Backlinks => {
                Value::Links(self.linked().get(row).cloned().unwrap_or_default())
            }
            FileField::Size => Value::Number(facts.size as f64),
            FileField::Created => day(facts.created),
            FileField::Edited => day(facts.edited),
            FileField::File => Value::Links(vec![row.to_owned()]),
        })
    }

    fn file_name(&self, row: &str) -> Option<String> {
        let path = match self.nodes.get(row) {
            Some(node) if node.is_database() => node.path(),
            Some(node) => slashed(&node.stem),
            None => row.strip_prefix(FILE)?.to_owned(),
        };
        Some(path.rsplit('/').next().unwrap_or(&path).to_owned())
    }

    fn note(&self, row: &str, key: &str) -> Option<Value> {
        self.nodes
            .get(row)?
            .front
            .get(key)
            .map(|json| facts::under(key, json))
    }

    fn follow_link(&self, row: &str, link: &str) -> Option<String> {
        let path = links::inner(link).unwrap_or(link);
        self.lead(row, &[path.to_owned()])
            .pop()
            .filter(|id| !id.starts_with("[["))
    }

    fn has(&self, row: &str, key: &str) -> Option<bool> {
        Some(
            self.nodes
                .get(row)
                .is_some_and(|node| node.front.exact(key).is_some()),
        )
    }
}

/// All there is, as seen from the page that a base is on, which may be about that very page.
pub struct Here<'a> {
    workspace: &'a Workspace,
    host: &'a str,
}

impl Library for Here<'_> {
    fn database(&self, id: &str) -> Option<&Database> {
        self.workspace.database(id)
    }

    fn row(&self, id: &str) -> Option<&Row> {
        self.workspace.row(id)
    }

    fn about(&self, row: &str, field: FileField) -> Option<Value> {
        self.workspace.about(row, field)
    }

    fn file_name(&self, row: &str) -> Option<String> {
        self.workspace.file_name(row)
    }

    fn note(&self, row: &str, key: &str) -> Option<Value> {
        self.workspace.note(row, key)
    }

    fn has(&self, row: &str, key: &str) -> Option<bool> {
        self.workspace.has(row, key)
    }

    fn follow_link(&self, row: &str, link: &str) -> Option<String> {
        self.workspace.follow_link(row, link)
    }

    fn host(&self) -> Option<&str> {
        Some(self.host)
    }
}

/// What the ids of files start with that are no pages and no databases.
const FILE: &str = "file:";

/// The path within the workspace of a file that is no page, from the id it has as a row.
pub fn file_of(id: &str) -> Option<&str> {
    id.strip_prefix(FILE)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub id: String,
    /// The text around what was found in the body; empty when it was the title that matched.
    pub excerpt: String,
}

/// Where Obsidian keeps the types of properties, if the folder is in a vault of it.
pub(crate) fn types_file(root: &Path) -> Option<PathBuf> {
    let mut folders = root.ancestors().take(8);
    let vault = folders.find(|folder| folder.join(".obsidian").is_dir())?;
    Some(vault.join(".obsidian/types.json"))
}

fn missing(id: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, format!("there is no page {id}"))
}

/// Whether a text may have to-do lines. Most have none, which is soon seen.
fn has_todos(body: &str) -> bool {
    ["[ ]", "[x]", "[X]"].iter().any(|mark| body.contains(mark))
}

fn fingerprint(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Gives a new file the birthday of the one it takes the place of, which Obsidian shows.
fn keep_birthday(old: &Path, new: &Path) {
    #[cfg(any(target_os = "macos", windows))]
    {
        #[cfg(target_os = "macos")]
        use std::os::macos::fs::FileTimesExt;
        #[cfg(windows)]
        use std::os::windows::fs::FileTimesExt;
        if let Ok(born) = fs::metadata(old).and_then(|about| about.created())
            && let Ok(file) = fs::File::options().write(true).open(new)
        {
            file.set_times(fs::FileTimes::new().set_created(born)).ok();
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (old, new);
}

/// Writes beside the file and then swaps it in, so a crash never leaves half a page.
fn write_whole(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let draft = path.with_file_name(format!(".{name}.{}", fresh_id()));
    let written = fs::write(&draft, text).and_then(|()| {
        keep_birthday(path, &draft);
        fs::rename(&draft, path)
    });
    if written.is_err() {
        fs::remove_file(&draft).ok();
    }
    written
}

/// Names that Windows keeps for devices, whatever comes after a full stop.
const DEVICES: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

fn is_device(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    let numbered =
        port.is_some_and(|port| port.len() == 1 && port.bytes().all(|byte| byte.is_ascii_digit()));
    DEVICES.contains(&stem.as_str()) || numbered
}

/// A title as a file name that Windows, Finder, iCloud, links in Obsidian and other systems all accept.
pub fn file_name(title: &str) -> String {
    let mut name: String = title.chars().map(in_file_name).collect();
    // File names end at 255 bytes; this leaves room for a number and an extension.
    while name.len() > 180 {
        name.pop();
    }
    let name = name
        .trim()
        .trim_start_matches('.')
        .trim_end_matches('.')
        .trim();
    if name.is_empty() {
        UNTITLED.into()
    } else if is_device(name) {
        format!("{name}_")
    } else {
        name.into()
    }
}

/// What stands for a letter of a title in the name of its file.
pub(crate) fn in_file_name(letter: char) -> char {
    match letter {
        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']' => '-',
        c if c.is_control() => ' ',
        c => c,
    }
}

fn with_suffix(stem: &Path, suffix: &str) -> PathBuf {
    let mut path = stem.as_os_str().to_owned();
    path.push(suffix);
    path.into()
}

/// Whether a file with this name may have been given it for its title.
fn fits(title: &str, name: &str) -> bool {
    let (title, name) = (file_name(title), file_name(name));
    let number = name
        .strip_prefix(&title)
        .map(|rest| rest.strip_prefix(' ').unwrap_or(rest));
    number.is_some_and(|number| number.bytes().all(|byte| byte.is_ascii_digit()))
}

pub(crate) fn property_key(name: &str) -> String {
    if RESERVED.iter().any(|key| key.eq_ignore_ascii_case(name)) {
        format!("{name} (property)")
    } else {
        name.to_owned()
    }
}

/// The key of a property as it once was, when only names spelled just so were set apart.
fn old_key(name: &str) -> Option<&str> {
    (property_key(name) != name && !RESERVED.contains(&name)).then_some(name)
}

/// The path from the vault of Obsidian's that `root` is in, if any, to `root`.
fn path_in_vault(root: &Path) -> String {
    let vault = root
        .ancestors()
        .take(8)
        .find(|folder| folder.join(".obsidian").is_dir());
    let inner = vault.and_then(|vault| root.strip_prefix(vault).ok());
    inner.map(slashed).unwrap_or_default()
}

/// A base found on disk, before it is known what is in its folder.
struct Found {
    stem: PathBuf,
    node: Node,
}

/// What a walk through all folders goes by.
struct Walk<'a> {
    known: &'a BTreeMap<String, String>,
    /// The bases that show the pages of each folder, by their ids.
    claims: BTreeMap<PathBuf, String>,
    /// Those it has come by.
    met: HashSet<String>,
}

fn invalid(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.into())
}

impl Workspace {
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        if root.join(OLD_HOME).is_dir() && !root.join(HOME).exists() {
            fs::rename(root.join(OLD_HOME), root.join(HOME))?;
        }
        fs::create_dir_all(root.join(HOME))?;
        let state = match fs::read_to_string(root.join(HOME).join("state.json")) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => State {
                format: FORMAT,
                // What there is was written by others, who may have meant it.
                plain_lines: true,
                ..State::default()
            },
            Err(error) => return Err(error),
        };
        let mut workspace = Self {
            root,
            nodes: HashMap::new(),
            state,
            unread: Vec::new(),
            others: Vec::new(),
            files: HashMap::new(),
            places: Places::default(),
            linked: OnceLock::new(),
            listed: OnceLock::new(),
            queries: OnceLock::new(),
            vault: String::new(),
            inline: HashMap::new(),
            asked: HashMap::new(),
            types: BTreeMap::new(),
            renew: false,
            new_icon: None,
            new_row_icon: None,
        };
        let mut old = Vec::new();
        workspace.find_old(&workspace.root.clone(), &mut old)?;
        if workspace.state.format < FORMAT || !old.is_empty() {
            workspace.upgrade(&old)?;
        } else {
            workspace.scan()?;
        }
        // A base finds its rows by the path of their folder, which may have changed meanwhile.
        let lost: Vec<String> = workspace
            .nodes
            .values()
            .filter(|node| node.own && !node.gathers())
            .filter_map(|node| {
                let says = base::folder_of(&node.database.as_ref()?.raw)?;
                (says != workspace.in_vault(node.inside())).then(|| node.row.id.clone())
            })
            .collect();
        for id in lost {
            workspace.save(&id)?;
        }
        if !workspace.state.plain_lines {
            workspace.clear_tags();
        }
        Ok(workspace)
    }

    /// Writes empty lines as such in all pages where they are still tags. What does not work out is
    /// tried again next time, and is no reason not to open the folder.
    fn clear_tags(&mut self) {
        let when = Stamp::now().to_string().replace([':', 'T'], ".");
        let backup = self.root.join(HOME).join(format!("before empty lines {when}"));
        let tagged = |node: &&Node| !node.is_database() && node.body.contains("<br>");
        let pages: Vec<String> = self
            .nodes
            .values()
            .filter(tagged)
            .map(|node| node.row.id.clone())
            .collect();
        let mut all = self.unread.is_empty();
        for id in pages {
            all &= self.clear_tags_in(&id, &backup).is_ok();
        }
        if all {
            self.state.plain_lines = true;
            self.save_state().ok();
        }
    }

    /// Changes nothing else in the file, nor when it was changed. It is copied to `backup` first.
    fn clear_tags_in(&mut self, id: &str, backup: &Path) -> io::Result<()> {
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        let path = self.file(id).ok_or_else(|| missing(id))?;
        let source = fs::read_to_string(&path)?;
        let old = Front::split(&source).1;
        let mut body = node.body.clone();
        markdown::tidy(&mut body);
        let tags = |text: &str| text.matches("<br>").count();
        let (was, is) = (markdown::read(&node.body), markdown::read(&body));
        let was = block::written(&was);
        let same = was.len() == is.len() && was.iter().zip(&is).all(|(a, b)| a.same_as(b));
        let known = node.seen == Some(fingerprint(&source))
            && self.markdown(id).as_deref() == Some(old);
        if !known || !same || tags(&body) >= tags(&node.body) {
            // It will be when someone changes the page.
            return Ok(());
        }
        let new = self.with_links(node, |context| links::write(&body, &node.memo, context));
        let text = source[..source.len() - old.len()].to_owned() + &new;
        let changed = fs::metadata(&path)?.modified()?;
        let copy = backup.join(path.strip_prefix(&self.root).unwrap_or(&path));
        write_whole(&copy, &source)?;
        write_whole(&path, &text)?;
        let file = fs::OpenOptions::new().write(true).open(&path);
        file.and_then(|file| file.set_modified(changed)).ok();
        self.outdate();
        if let Some(node) = self.nodes.get_mut(id) {
            node.body = body;
            node.seen = Some(fingerprint(&text));
            node.facts.size = text.len() as u64;
        }
        Ok(())
    }

    // ------------------------------------------------------------ files made before

    fn find_old(&self, folder: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(folder)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry.file_type()?;
            let trash = folder == self.root.join(HOME) && name == "trash";
            let own = !name.starts_with('.') || (folder == self.root && name == HOME);
            if kind.is_dir() && own && (folder != self.root.join(HOME) || trash) {
                self.find_old(&entry.path(), out)?;
            } else if kind.is_file() && name.ends_with(OLD_DATABASE) && !name.starts_with('.') {
                out.push(entry.path());
            }
        }
        Ok(())
    }

    /// Turns databases kept as JSON into bases, and links by id into links by name. Every file
    /// is copied to a folder in `.quire` first.
    fn upgrade(&mut self, old: &[PathBuf]) -> io::Result<()> {
        fn copy(from: &Path, to: &Path) -> io::Result<()> {
            for entry in fs::read_dir(from)?.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let (path, to) = (entry.path(), to.join(&name));
                let kind = entry.file_type()?;
                if kind.is_dir() && !name.starts_with('.') {
                    copy(&path, &to)?;
                } else if kind.is_file()
                    && [PAGE, DATABASE, ".json"]
                        .iter()
                        .any(|end| name.ends_with(end))
                {
                    fs::create_dir_all(to.parent().unwrap_or(&to))?;
                    fs::copy(&path, &to)?;
                }
            }
            Ok(())
        }
        let when = Stamp::now().to_string().replace([':', 'T'], ".");
        let home = self.root.join(HOME);
        let backup = home.join(format!("before Obsidian {when}"));
        copy(&self.root, &backup)?;
        fs::create_dir_all(backup.join("quire"))?;
        if home.join("state.json").exists() {
            fs::copy(home.join("state.json"), backup.join("quire/state.json"))?;
        }
        if home.join("trash").is_dir() {
            copy(&home.join("trash"), &backup.join("quire/trash"))?;
        }
        for path in old {
            let name = slashed(path);
            let new = PathBuf::from(format!("{}{DATABASE}", name.trim_end_matches(OLD_DATABASE)));
            let source = fs::read_to_string(path)?;
            // One that makes no sense stays, and is told of as before.
            let Ok(whole) = serde_json::from_str::<Map<String, Json>>(&source) else {
                continue;
            };
            if new.exists() {
                continue;
            }
            let whole = Map::from_iter([(base::OWN.to_owned(), Json::Object(whole))]);
            let text = serde_yaml_ng::to_string(&whole).map_err(io::Error::other)?;
            write_whole(&new, &text)?;
            fs::remove_file(path)?;
        }
        self.scan()?;
        let own = self
            .nodes
            .values()
            .filter(|node| node.own && node.seen.is_some());
        let own: Vec<String> = own.map(|node| node.row.id.clone()).collect();
        self.renew = true;
        let written = own.iter().try_for_each(|id| self.save(id));
        self.renew = false;
        written?;
        self.state.format = FORMAT;
        self.save_state()
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What was left out when the folder was last read. Those files stay as they are.
    pub fn unread(&self) -> &[(PathBuf, String)] {
        &self.unread
    }

    fn scan(&mut self) -> io::Result<()> {
        let known = std::mem::take(&mut self.state.ids);
        self.vault = path_in_vault(&self.root);
        self.types = self.read_types();
        // Bases that cannot have the folder they show to themselves.
        let mut homeless: HashSet<PathBuf> = HashSet::new();
        loop {
            self.nodes.clear();
            self.unread.clear();
            self.others.clear();
            self.state.ids.clear();
            let mut found = Vec::new();
            self.find_bases(Path::new(""), &mut found)?;
            let mut walk = Walk {
                known: &known,
                claims: self.take_bases(found, &homeless, &known),
                met: HashSet::new(),
            };
            self.scan_folder(Path::new(""), None, &mut walk)?;
            // Two bases may each be in what the other holds. Then one has to let go of it.
            let astray = walk.claims.values().find(|id| !walk.met.contains(*id));
            let astray = astray
                .and_then(|id| self.nodes.get(id))
                .map(|node| node.stem.clone());
            let Some(stem) = astray else {
                break;
            };
            homeless.insert(stem);
        }
        if !self.unread.is_empty() {
            // Nor are the ids of what is in a database that cannot be read right now lost.
            for (path, id) in &known {
                if !self.nodes.contains_key(id) {
                    self.state
                        .ids
                        .entry(path.clone())
                        .or_insert_with(|| id.clone());
                }
            }
        }
        self.reindex();
        self.connect();
        let renamed = self.state.ids != known;
        // What is on disk decides what there is; the saved order only sorts it.
        let mut found: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for node in self.nodes.values() {
            let parent = node.parent.clone().unwrap_or_default();
            let entry = (node.title().to_lowercase(), node.row.id.clone());
            found.entry(parent).or_default().push(entry);
        }
        let mut order = std::mem::take(&mut self.state.order);
        for (parent, mut children) in found {
            children.sort();
            let there: HashSet<&String> = children.iter().map(|(_, id)| id).collect();
            let mut ids = order.remove(&parent).unwrap_or_default();
            ids.retain(|id| there.contains(id));
            let placed: HashSet<String> = ids.iter().cloned().collect();
            let new = children.iter().filter(|(_, id)| !placed.contains(id));
            ids.extend(new.map(|(_, id)| id.clone()));
            self.state.order.insert(parent, ids);
        }
        if !self.unread.is_empty() {
            // What is in a database that cannot be read right now may well come back.
            self.state.order.append(&mut order);
        }
        if renamed {
            // Files made elsewhere say no id of their own, and must have the same one next time.
            self.save_state()?;
        }
        Ok(())
    }

    fn read_types(&self) -> BTreeMap<String, String> {
        let text = types_file(&self.root).and_then(|file| fs::read_to_string(file).ok());
        let json: Json = text
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let types = json
            .get("types")
            .and_then(Json::as_object)
            .into_iter()
            .flatten();
        types
            .filter_map(|(name, kind)| Some((name.to_lowercase(), kind.as_str()?.to_owned())))
            .collect()
    }

    /// The folder here that Obsidian calls `says`, if it is in here.
    fn from_vault(&self, says: &str) -> Option<PathBuf> {
        let inner = match self.vault.as_str() {
            "" => Some(says),
            vault if says == vault => Some(""),
            vault => says
                .strip_prefix(vault)
                .and_then(|rest| rest.strip_prefix('/')),
        };
        inner.map(PathBuf::from)
    }

    /// A folder as Obsidian names it.
    fn in_vault(&self, folder: &Path) -> String {
        match (self.vault.as_str(), slashed(folder)) {
            ("", folder) => folder,
            (vault, folder) if folder.is_empty() => vault.to_owned(),
            (vault, folder) => format!("{vault}/{folder}"),
        }
    }

    fn find_bases(&mut self, folder: &Path, out: &mut Vec<Found>) -> io::Result<()> {
        for entry in fs::read_dir(self.root.join(folder))?.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let top = folder.as_os_str().is_empty();
            if name.starts_with('.') || (top && name == ATTACHMENTS) {
                continue;
            }
            // `file_type` does not follow links, which could lead round in circles.
            let kind = entry.file_type()?;
            if kind.is_dir() {
                self.find_bases(&folder.join(&name), out)?;
                continue;
            }
            let Some(stem) = name.strip_suffix(DATABASE) else {
                if name.ends_with(OLD_DATABASE) {
                    self.unread
                        .push((folder.join(&name), "it is not a database".into()));
                }
                continue;
            };
            let read = fs::read_to_string(entry.path()).map_err(|error| error.to_string());
            match read.and_then(|source| read_database(&source, stem, &entry.path())) {
                Ok(node) => out.push(Found {
                    stem: folder.join(stem),
                    node,
                }),
                // One file that cannot be read must not hide all the others.
                Err(error) => self.unread.push((folder.join(&name), error)),
            }
        }
        Ok(())
    }

    /// Finds the folder of each base, and says which base each such folder belongs to. Those that
    /// show anything else than the pages of one folder gather what they show.
    fn take_bases(
        &mut self,
        mut found: Vec<Found>,
        homeless: &HashSet<PathBuf>,
        known: &BTreeMap<String, String>,
    ) -> BTreeMap<PathBuf, String> {
        for found in &mut found {
            let Some(database) = &found.node.database else {
                continue;
            };
            let raw = &database.raw;
            let folder = base::folder_of(raw).map(|says| {
                // The vault may have been another one when it was made.
                let stem = slashed(&found.stem);
                let inner = self.from_vault(&says);
                let same =
                    inner.as_deref() == Some(&found.stem) || says.ends_with(&format!("/{stem}"));
                if same {
                    found.stem.clone()
                } else {
                    inner.unwrap_or_default()
                }
            });
            let own = found.node.own;
            let is_there = |folder: &Path| {
                !folder.as_os_str().is_empty()
                    && self.root.join(folder).is_dir()
                    // What is further in would be missing among its rows.
                    && (own || !base::goes_deep(raw) || !self.holds_folders(folder))
            };
            let mut gathers = homeless.contains(&found.stem) || database.gathers;
            found.node.folder = match folder {
                _ if gathers => None,
                Some(folder) if is_there(&folder) => (folder != found.stem).then_some(folder),
                // One of ours was moved along with its folder, or has no rows yet.
                Some(_) if own => None,
                None if own && base::is_bare(raw) => None,
                _ => {
                    gathers = true;
                    None
                }
            };
            if let Some(database) = &mut found.node.database {
                database.gathers = gathers;
            }
        }
        // Those with a folder of their own name come first.
        found.sort_by_key(|found| {
            (
                found.node.folder.is_some(),
                !found.node.own,
                found.stem.clone(),
            )
        });
        let mut claims = BTreeMap::new();
        for mut found in found {
            let folder = found
                .node
                .folder
                .clone()
                .unwrap_or_else(|| found.stem.clone());
            found.node.stem = found.stem;
            self.give_id(&mut found.node, known);
            let id = found.node.row.id.clone();
            if claims.contains_key(&folder) && !found.node.gathers() {
                // Another shows that folder already.
                found.node.folder = None;
                if let Some(database) = &mut found.node.database {
                    database.gathers = true;
                }
            }
            if !found.node.gathers() {
                claims.insert(folder, id.clone());
            }
            self.nodes.insert(id, found.node);
        }
        claims
    }

    /// Whether there are pages in folders within this one.
    fn holds_folders(&self, folder: &Path) -> bool {
        let entries = fs::read_dir(self.root.join(folder))
            .into_iter()
            .flatten()
            .flatten();
        entries
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .any(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                !name.starts_with('.') && self.holds_pages(&folder.join(name))
            })
    }

    fn give_id(&mut self, node: &mut Node, known: &BTreeMap<String, String>) {
        if node.row.id.is_empty() || self.nodes.contains_key(&node.row.id) {
            // A file made elsewhere, or a copy of one of ours.
            let key = node.key();
            let id = known.get(&key).filter(|id| !self.nodes.contains_key(*id));
            node.row.id = id.cloned().unwrap_or_else(fresh_id);
            self.state.ids.insert(key, node.row.id.clone());
        }
    }

    fn scan_folder(
        &mut self,
        folder: &Path,
        parent: Option<&str>,
        walk: &mut Walk,
    ) -> io::Result<()> {
        // Each name, and whether there is a page, a base and a folder of it.
        let mut stems: BTreeMap<String, [bool; 3]> = BTreeMap::new();
        for entry in fs::read_dir(self.root.join(folder))? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            let kind = entry.file_type()?;
            if folder.as_os_str().is_empty() && name == ATTACHMENTS && kind.is_dir() {
                self.find_others(Path::new(ATTACHMENTS));
            } else if kind.is_dir() {
                stems.entry(name).or_default()[2] = true;
            } else if let Some(stem) = name.strip_suffix(DATABASE) {
                stems.entry(stem.to_owned()).or_default()[1] = true;
            } else if let Some(stem) = name.strip_suffix(PAGE) {
                stems.entry(stem.to_owned()).or_default()[0] = true;
            } else {
                self.others.push(slashed(&folder.join(name)));
            }
        }
        for (name, [page, base, directory]) in stems {
            let stem = folder.join(&name);
            let owner = walk.claims.get(&stem).cloned();
            let mut inner = parent.map(str::to_owned);
            // A folder with no page of its own shows as an empty one, if it holds any pages. What
            // is in that of a base that cannot be read right now are its rows, and wait for it.
            let read = self
                .nodes
                .values()
                .any(|node| node.is_database() && node.stem == stem);
            let bare = directory && !page && (!base || read) && owner.is_none();
            let bare = bare && {
                let holds = self.holds_pages(&stem);
                if !holds {
                    self.find_others(&stem);
                }
                holds
            };
            if page || bare {
                let path = self.root.join(with_suffix(&stem, PAGE));
                let source = match page.then(|| fs::read_to_string(&path)).transpose() {
                    Ok(source) => source,
                    Err(error) => {
                        self.unread
                            .push((with_suffix(&stem, PAGE), error.to_string()));
                        continue;
                    }
                };
                let mut node = read_page(source.as_deref().unwrap_or(""), &name, &path);
                node.seen = source.as_deref().map(fingerprint);
                node.stem = stem.clone();
                node.parent = parent.map(str::to_owned);
                self.give_id(&mut node, walk.known);
                let id = node.row.id.clone();
                self.nodes.insert(id.clone(), node);
                if directory && owner.is_none() {
                    self.scan_folder(&stem, Some(&id), walk)?;
                }
                inner = Some(id);
            }
            if base {
                let id = self
                    .nodes
                    .values()
                    .find(|node| node.is_database() && node.stem == stem);
                match id.map(|node| node.row.id.clone()) {
                    Some(id) => self.scan_base(&id, parent, walk)?,
                    None => self.others.push(slashed(&with_suffix(&stem, DATABASE))),
                }
            }
            // A base that shows the very folder it is in stands where that would.
            if let Some(id) = owner
                && self
                    .nodes
                    .get(&id)
                    .is_some_and(|node| node.stem.parent() == Some(&stem))
            {
                self.scan_base(&id, inner.as_deref(), walk)?;
            }
        }
        Ok(())
    }

    fn scan_base(&mut self, id: &str, parent: Option<&str>, walk: &mut Walk) -> io::Result<()> {
        if !walk.met.insert(id.to_owned()) {
            return Ok(());
        }
        let Some(node) = self.nodes.get_mut(id) else {
            return Ok(());
        };
        node.parent = parent.map(str::to_owned);
        let folder = node.inside().to_owned();
        if !node.gathers() && self.root.join(&folder).is_dir() {
            self.scan_folder(&folder, Some(id), walk)?;
        }
        Ok(())
    }

    fn find_others(&mut self, folder: &Path) {
        for entry in fs::read_dir(self.root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = folder.join(&name);
            if name.starts_with('.') {
                continue;
            }
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => self.find_others(&path),
                _ => self.others.push(slashed(&path)),
            }
        }
    }

    /// Forgets what was worked out from files that are now others.
    fn outdate(&mut self) {
        self.linked = OnceLock::new();
        self.listed = OnceLock::new();
        self.ask_again();
    }

    /// Has queries asked anew once they are next shown, as what they find can depend on the time.
    pub fn ask_again(&mut self) {
        self.queries = OnceLock::new();
        for asked in self.asked.values_mut() {
            asked.found = OnceLock::new();
        }
        let inline = self.inline.values_mut().map(|inline| &mut inline.node);
        for node in self
            .nodes
            .values_mut()
            .filter(|node| node.is_database())
            .chain(inline)
        {
            node.gathered = OnceLock::new();
        }
    }

    fn reindex(&mut self) {
        self.outdate();
        self.places = Places::default();
        for node in self.nodes.values().filter(|node| node.seen.is_some()) {
            self.places.add(node.path(), Some(node.row.id.clone()));
        }
        for other in &self.others {
            self.places.add(other.clone(), None);
        }
    }

    /// Works out what everything that was read means, now that all of it is there to refer to.
    fn connect(&mut self) {
        let files = self.others.iter().map(|path| {
            let place = self.root.join(path);
            let (created, edited) = times(&place);
            let facts = Facts {
                size: fs::metadata(&place).map_or(0, |about| about.len()),
                created: Some(created),
                edited: Some(edited),
                ..Facts::default()
            };
            let id = format!("{FILE}{path}");
            let title = path.rsplit('/').next().unwrap_or(path).to_owned();
            (id.clone(), (Row::new(id, title, created, edited), facts))
        });
        self.files = files.collect();
        let databases = self
            .nodes
            .values()
            .filter_map(|node| Some((node.row.id.clone(), self.merged(node)?)));
        let databases: Vec<(String, Database)> = databases.collect();
        for (id, database) in databases {
            if let Some(node) = self.nodes.get_mut(&id) {
                node.database = Some(database);
                node.gathered = OnceLock::new();
            }
        }
        let pages = self
            .nodes
            .values()
            .filter(|node| !node.is_database())
            .map(|node| (node.row.id.clone(), self.made_out(node)));
        for (id, (values, look, body, memo)) in pages.collect::<Vec<_>>() {
            if let Some(node) = self.nodes.get_mut(&id) {
                node.row.values = values;
                (node.look, node.body, node.memo) = (look, body, memo);
            }
        }
        for (id, old) in std::mem::take(&mut self.inline) {
            let node = self.read_inline(&id, &old.host, old.dialect, &old.source);
            let node = node.unwrap_or(old.node);
            self.inline.insert(id, Inline { node, ..old });
        }
    }

    /// A database along with what was done to it in Obsidian.
    fn merged(&self, node: &Node) -> Option<Database> {
        let database = node.database.as_ref()?;
        let stored = node.own.then(|| database.clone());
        let rows = self.fronts(node, true);
        Some(self.in_scene_of(node, &rows, |scene| {
            base::merge(stored, &database.raw, database.gathers, scene)
        }))
    }

    /// What a page that was only just read means.
    fn made_out(&self, node: &Node) -> (BTreeMap<String, Value>, Look, String, Memo) {
        let database = node
            .parent
            .as_deref()
            .and_then(|parent| self.database(parent));
        let values = database.map(|database| self.read_values(database, &node.front, &node.from()));
        let look = self.read_look(&node.front, &node.from());
        let (body, memo) = self.with_links(node, |context| links::read(&node.body, context));
        (values.unwrap_or_default(), look, body, memo)
    }

    /// Whether reading everything again after a change would bring nothing new, as when it was made
    /// from here.
    pub fn knows(&self, change: &Change) -> bool {
        let Change::Pages(pages) = change else {
            return false;
        };
        let inline = |(id, inline): (&String, &Inline)| {
            let read = self.read_inline(id, &inline.host, inline.dialect, &inline.source);
            read.is_ok_and(|read| read.database == inline.node.database)
        };
        pages.iter().all(|(path, source)| self.knows_page(path, source))
            // What the pages say may give a column another type, or another option.
            && self.nodes.values().all(|node| self.merged(node) == node.database)
            && self.inline.iter().all(inline)
    }

    fn knows_page(&self, path: &Path, source: &str) -> bool {
        let stem = path
            .to_str()
            .and_then(|path| path.strip_suffix(PAGE))
            .map(Path::new);
        let node = self
            .nodes
            .values()
            .find(|node| !node.is_database() && Some(node.stem.as_path()) == stem);
        let Some(node) = node.filter(|node| node.seen == Some(fingerprint(source))) else {
            return false;
        };
        let name = node.stem.file_name().unwrap_or_default().to_string_lossy();
        let mut read = read_page(source, &name, &self.root.join(path));
        if read.row.id.is_empty() {
            read.row.id.clone_from(&node.row.id);
        }
        read.stem.clone_from(&node.stem);
        read.parent.clone_from(&node.parent);
        let (values, look, body, _) = self.made_out(&read);
        let (read, known) = (&read.row, &node.row);
        (&read.id, &read.title, read.repeat, read.remind)
            == (&known.id, &known.title, known.repeat, known.remind)
            && (&values, &look, &body) == (&known.values, &node.look, &node.body)
    }

    // ------------------------------------------------------------ links

    fn target(&self, id: &str) -> Option<Target> {
        if let Some(node) = self.nodes.get(id) {
            let views = |database: &Database| {
                let views = database.views.iter();
                views
                    .map(|view| (view.id.clone(), view.name.clone()))
                    .collect()
            };
            return Some(Target {
                title: node.title().to_owned(),
                path: node.path(),
                parent: node.parent.clone(),
                views: node.database.as_ref().map(views),
            });
        }
        // What is in the trash is still called what it was.
        let entry = self.state.trash.iter().find(|entry| entry.id == id)?;
        let extension = if entry.database { DATABASE } else { PAGE };
        Some(Target {
            title: entry.title.clone(),
            path: entry.name.clone() + extension,
            parent: None,
            views: None,
        })
    }

    fn with_links<T>(&self, node: &Node, act: impl FnOnce(&links::Context) -> T) -> T {
        act(&links::Context {
            places: &self.places,
            own: &node.row.id,
            from: &node.from(),
            target: &|id| self.target(id),
        })
    }

    /// The front matter of the rows of a database. While that is only being read, those that it
    /// gathers are found by what its file says.
    fn fronts(&self, node: &Node, reading: bool) -> Vec<&Front> {
        let id = node.row.id.as_str();
        let mut rows: Vec<&Node> = match &node.database {
            Some(database) if database.gathers && reading => {
                let filter = base::as_written(&database.raw);
                let rows = self.notes(database, &filter, id);
                rows.iter()
                    .filter_map(|row| self.nodes.get(&row.id))
                    .collect()
            }
            Some(database) if database.gathers => self
                .gather(node)
                .iter()
                .filter_map(|row| self.nodes.get(&row.id))
                .collect(),
            _ => self
                .nodes
                .values()
                .filter(|row| row.parent.as_deref() == Some(id))
                .collect(),
        };
        rows.sort_by(|a, b| a.stem.cmp(&b.stem));
        rows.into_iter().map(|row| &row.front).collect()
    }

    fn in_scene<T>(&self, node: &Node, act: impl FnOnce(&Scene) -> T) -> T {
        self.in_scene_of(node, &self.fronts(node, false), act)
    }

    fn in_scene_of<T>(&self, node: &Node, rows: &[&Front], act: impl FnOnce(&Scene) -> T) -> T {
        let from = node.from();
        act(&Scene {
            folder: &self.in_vault(node.inside()),
            name: &|id| {
                let target = self.target(id)?;
                self.places.name(&target.path, &from)
            },
            find: &|name| self.places.find(name, &from)?.id.clone(),
            home: &|id| {
                let parent = self.nodes.get(id)?.parent.clone()?;
                self.database(&parent).map(|_| parent)
            },
            database: &|id| self.database(id),
            rows,
            types: &self.types,
        })
    }

    // ------------------------------------------------------------ gathering

    /// All files that a filter lets through, by name, with their values as a database has them.
    fn notes(&self, database: &Database, filter: &Filter, host: &str) -> Vec<Row> {
        let here = Here {
            workspace: self,
            host,
        };
        // Where it depends on the page that it is on, that has to wait until this is known.
        let all = base::asks_for_this(filter);
        let today = Stamp::today().date;
        let pages = self.nodes.values().filter(|node| node.seen.is_some());
        let pages = pages.filter(|node| !self.is_template(&node.row.id));
        let pages = pages.map(|node| self.row_for(database, node));
        let rows = pages.chain(self.files.values().map(|(row, _)| row.clone()));
        let rows = rows.filter(|row| all || filter.passes(&here, database, row, today));
        let mut found: Vec<(String, String, Row)> = rows
            .map(|row| {
                let name = self
                    .about(&row.id, FileField::FullName)
                    .unwrap_or_default()
                    .plain();
                let path = self
                    .about(&row.id, FileField::Path)
                    .unwrap_or_default()
                    .plain();
                (name, path, row)
            })
            .collect();
        found.sort_by(|a, b| natural(&a.0, &b.0).then_with(|| a.1.cmp(&b.1)));
        found.into_iter().map(|(_, _, row)| row).collect()
    }

    fn row_for(&self, database: &Database, node: &Node) -> Row {
        let mut row = node.row.clone();
        row.values = match node.is_database() {
            true => BTreeMap::new(),
            false => self.read_values(database, &node.front, &node.from()),
        };
        row
    }

    /// The rows of a database that gathers them.
    fn gather<'a>(&'a self, node: &'a Node) -> &'a [Row] {
        match node.database.as_ref().filter(|database| database.gathers) {
            Some(database) => node
                .gathered
                .get_or_init(|| self.notes(database, &database.filter, &node.row.id)),
            None => &[],
        }
    }

    /// Every row that a database could show, whether its filters let it or not, with its values.
    pub(crate) fn within_reach(&self, id: &str) -> Vec<Row> {
        let Some(node) = self.node(id).filter(|node| node.gathers()) else {
            return self.all_rows(id).cloned().collect();
        };
        let pages = self
            .nodes
            .values()
            .filter(|page| !page.is_database() && page.seen.is_some());
        let database = node.database.iter();
        let rows =
            database.flat_map(|database| pages.clone().map(|page| self.row_for(database, page)));
        let mut rows: Vec<Row> = rows.collect();
        rows.sort_by(|a, b| a.id.cmp(&b.id));
        rows
    }

    // ------------------------------------------------------------ queries in pages

    /// The names of all properties that notes have.
    fn keys_of_notes(&self) -> Vec<String> {
        let mut keys: BTreeMap<&str, usize> = BTreeMap::new();
        for entry in self.nodes.values().flat_map(|node| &node.front.entries) {
            *keys.entry(&entry.key).or_default() += 1;
        }
        // Of two that differ only a little, the usual one.
        let mut names: Vec<(&str, usize)> = keys.into_iter().collect();
        names.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        names.into_iter().map(|(key, _)| key.to_owned()).collect()
    }

    /// A piece of code as a question about tasks. `None` if it is none.
    fn read_asked(&self, dialect: Dialect, source: &str) -> Option<Result<TaskQuery, String>> {
        query::read_tasks(dialect, source, &[])?.err().map(Err).or_else(|| {
            query::read_tasks(dialect, source, &self.keys_of_notes())
        })
    }

    /// The to-do lines that a question on the page `host` finds, by the notes they are in.
    fn ask_tasks(&self, host: &str, query: &TaskQuery) -> Vec<TaskGroup> {
        let pages = self.nodes.values().filter(|node| {
            let there = node.seen.is_some() && !node.is_database();
            there && has_todos(&node.body) && !self.is_template(&node.row.id)
        });
        let mut pages: Vec<(String, &Node)> = pages
            .map(|node| {
                let path = self.about(&node.row.id, FileField::Path);
                (path.unwrap_or_default().plain(), node)
            })
            .collect();
        pages.sort_by(|(a, _), (b, _)| natural(a, b));
        let pages: Vec<_> = pages
            .into_iter()
            .map(|(_, node)| (&node.row, tasks::lines(markdown::read(&node.body))))
            .collect();
        let here = Here {
            workspace: self,
            host,
        };
        tasks::find(query, &pages, &here)
    }

    /// What a question about tasks on the page `host` finds, for once. `None` if it is another.
    pub fn query_tasks(
        &self,
        host: &str,
        language: &str,
        source: &str,
    ) -> Option<Result<Vec<TaskGroup>, String>> {
        let query = self.read_asked(Dialect::of(language)?, source)?;
        Some(query.map(|query| self.ask_tasks(host, &query)))
    }

    /// The same for one that `set_inline` was given.
    pub fn found_tasks(&self, id: &str) -> Option<&[TaskGroup]> {
        let asked = self.asked.get(id)?;
        let found = asked.found.get_or_init(|| {
            let query = self.read_asked(Dialect::Dataview, &asked.source);
            let query = query.and_then(Result::ok).unwrap_or_default();
            self.ask_tasks(&asked.host, &query)
        });
        Some(found)
    }

    /// A piece of code in the page `host` as a database, if it is a query that makes sense.
    fn read_inline(
        &self,
        id: &str,
        host: &str,
        dialect: Dialect,
        source: &str,
    ) -> Result<Node, String> {
        let names = match dialect {
            Dialect::Base => Vec::new(),
            _ => self.keys_of_notes(),
        };
        let mut query = query::read(dialect, source, &names)?;
        query.whole.shift_remove(base::OWN);
        if query.all {
            let mut fields: Vec<String> = vec!["file.name".into()];
            let filter = base::as_written(&query.whole);
            let database = Database {
                gathers: true,
                ..Database::default()
            };
            let found = self
                .notes(&database, &filter, host)
                .into_iter()
                .map(|row| row.id);
            let found: HashSet<String> = found.collect();
            let has = |key: &str| {
                let mut notes = self
                    .nodes
                    .values()
                    .filter(|node| found.contains(&node.row.id));
                notes.any(|node| node.front.exact(key).is_some())
            };
            let own = |key: &str| RESERVED.contains(&key);
            fields.extend(
                names
                    .iter()
                    .filter(|key| !own(key) && has(key))
                    .map(|key| format!("note.{key}")),
            );
            query.whole["views"][0]["order"] = json!(fields);
        }
        let now = Stamp::now();
        let mut node = Node {
            row: Row::new(id.to_owned(), dialect.label().to_owned(), now, now),
            look: Look::default(),
            parent: None,
            database: Some(Database {
                gathers: true,
                ..Database::default()
            }),
            body: String::new(),
            memo: Memo::new(),
            front: Front::default(),
            stem: self
                .nodes
                .get(host)
                .map(|node| node.stem.clone())
                .unwrap_or_default(),
            folder: None,
            own: false,
            facts: Facts::default(),
            gathered: OnceLock::new(),
            seen: None,
        };
        if let Some(database) = &mut node.database {
            database.raw = query.whole;
        }
        let database = {
            let rows = self.fronts(&node, true);
            let raw = node.database.as_ref().map(|database| &database.raw);
            let empty = Map::new();
            self.in_scene_of(&node, &rows, |scene| {
                base::merge(None, raw.unwrap_or(&empty), true, scene)
            })
        };
        node.database = Some(database);
        Ok(node)
    }

    /// What a query on the page `host` finds, as a database, for once.
    pub fn query(&self, host: &str, language: &str, source: &str) -> Result<Node, String> {
        self.read_inline(
            "",
            host,
            Dialect::of(language).ok_or("This is no query")?,
            source,
        )
    }

    /// Has a query in a page be there as a database under an id of its own.
    pub fn set_inline(
        &mut self,
        id: &str,
        host: &str,
        language: &str,
        source: &str,
    ) -> Result<(), String> {
        let dialect = Dialect::of(language).ok_or("This is no query")?;
        self.asked.remove(id);
        if let Some(query) = self.read_asked(dialect, source) {
            self.inline.remove(id);
            query?;
            let asked = Asked {
                host: host.to_owned(),
                source: source.to_owned(),
                found: OnceLock::new(),
            };
            self.asked.insert(id.to_owned(), asked);
            return Ok(());
        }
        let node = self
            .read_inline(id, host, dialect, source)
            .inspect_err(|_| {
                self.inline.remove(id);
            })?;
        let (host, source) = (host.to_owned(), source.to_owned());
        self.inline.insert(
            id.to_owned(),
            Inline {
                host,
                dialect,
                source,
                node,
            },
        );
        Ok(())
    }

    pub fn drop_inline(&mut self, id: &str) {
        self.asked.remove(id);
        self.inline.remove(id);
    }

    /// What a query in a page now reads, after its database was changed.
    pub fn inline_source(&self, id: &str) -> Option<&str> {
        self.inline.get(id).map(|inline| inline.source.as_str())
    }

    /// Whether something about a database can be changed other than by writing its query anew.
    pub fn is_fixed(&self, id: &str) -> bool {
        self.inline
            .get(id)
            .is_some_and(|inline| inline.dialect != Dialect::Base)
    }

    fn update_inline(&mut self, id: &str, change: impl FnOnce(&mut Node)) -> io::Result<()> {
        if self.is_fixed(id) {
            return Err(invalid(
                "this is a query, and what it says has to be changed in its text",
            ));
        }
        let mut node = self.inline.get(id).ok_or_else(|| missing(id))?.node.clone();
        change(&mut node);
        node.gathered = OnceLock::new();
        if let Some(database) = &node.database {
            let written = self.in_scene(&node, |scene| base::plain(database, scene));
            let (source, whole) = written.map_err(io::Error::other)?;
            if let Some(database) = &mut node.database {
                base::remember(database, whole);
            }
            if let Some(inline) = self.inline.get_mut(id) {
                (inline.source, inline.node) = (source, node);
            }
        }
        Ok(())
    }

    /// The library as the page `host` sees it, or a database that is not on any.
    pub fn seen_from<'a>(&'a self, host: &'a str) -> Here<'a> {
        Here {
            workspace: self,
            host,
        }
    }

    /// A row as a database has it, with the values that it goes by there.
    pub fn row_in(&self, database: &str, row: &str) -> Option<&Row> {
        match self.node(database) {
            Some(node) if node.gathers() => self.gather(node).iter().find(|one| one.id == row),
            _ => self.nodes.get(row).map(|node| &node.row),
        }
    }

    /// What the notes in a database that gathers them have that it does not show yet, what most
    /// of them have first.
    pub fn further_keys(&self, id: &str) -> Vec<String> {
        let Some((node, database)) = self
            .node(id)
            .and_then(|node| Some((node, node.database.as_ref()?)))
        else {
            return Vec::new();
        };
        // These say something of the page, not of what it is about.
        let own = [
            "id",
            "title",
            "icon",
            "font",
            "full_width",
            "small_text",
            COVER_AT,
        ];
        let known: HashSet<String> = database
            .properties
            .iter()
            .filter(|property| is_typed(property))
            .map(|property| base::key_of(property).to_lowercase())
            .collect();
        let mut counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for front in self.fronts(node, false) {
            for key in front
                .entries
                .iter()
                .map(|entry| &entry.key)
                .filter(|key| !key.is_empty())
            {
                let lower = key.to_lowercase();
                if !known.contains(&lower) && !own.contains(&lower.as_str()) {
                    counts.entry(lower).or_insert_with(|| (key.clone(), 0)).1 += 1;
                }
            }
        }
        let mut found: Vec<(String, usize)> = counts.into_values().collect();
        found.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        found.into_iter().map(|(key, _)| key).collect()
    }

    /// The property that would show what notes have under a key, of the kind that fits it.
    pub fn property_for(&self, id: &str, key: &str) -> Option<Property> {
        let node = self.node(id)?;
        let mut database = node.database.clone()?;
        let new = self.in_scene(node, |scene| {
            base::add_key(&mut database, key, false, scene)
        })?;
        database.property(&new).cloned()
    }

    /// The ids of what links of a page lead to; what leads nowhere stays a link.
    fn lead(&self, row: &str, links: &[String]) -> Vec<String> {
        let from = self.nodes.get(row).map(Node::from).unwrap_or_default();
        let mut out: Vec<String> = Vec::new();
        for link in links {
            let id = match self.places.find(link, &from) {
                Some(entry) => entry
                    .id
                    .clone()
                    .unwrap_or_else(|| format!("{FILE}{}", entry.path)),
                None => format!("[[{link}]]"),
            };
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    fn linked(&self) -> &HashMap<String, Vec<String>> {
        self.linked.get_or_init(|| {
            let mut out: HashMap<String, Vec<String>> = HashMap::new();
            let mut nodes: Vec<&Node> = self.nodes.values().collect();
            nodes.sort_by(|a, b| a.stem.cmp(&b.stem));
            for node in nodes {
                for to in self.lead(&node.row.id, &node.facts.links) {
                    out.entry(to).or_default().push(node.row.id.clone());
                }
            }
            out
        })
    }

    /// Makes a row for a database: in its folder or, if it gathers them, where its filters and
    /// those of `view` ask for one.
    pub fn add_row(&mut self, id: &str, view: Option<&str>, title: &str) -> io::Result<String> {
        let database = self.database(id).ok_or_else(|| missing(id))?;
        if !database.gathers {
            return self.add_page(Some(id), title);
        }
        let filters = [
            Some(&database.filter),
            view.and_then(|view| database.view(view))
                .map(|view| &view.filter),
        ];
        let mut folder = base::new_folder(&database.raw).map(str::to_owned);
        let mut tags: Vec<String> = Vec::new();
        for (inside, more) in filters.into_iter().flatten().map(base::needs) {
            folder = folder.or(inside);
            tags.extend(
                more.into_iter()
                    .filter(|tag| !tags.contains(tag))
                    .collect::<Vec<_>>(),
            );
        }
        let folder = self
            .from_vault(folder.as_deref().unwrap_or(&self.vault))
            .unwrap_or_default();
        // It must not lead out of the workspace.
        let inner = folder
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        let folder = if inner { folder } else { PathBuf::new() };
        let stem = self.free_stem(&folder, title, None);
        let new = fresh_id();
        let now = Stamp::now().to_string();
        let mut front = Front::default();
        front.set("id", json!(new));
        if stem.file_name().is_none_or(|name| name != title) {
            front.set("title", json!(title));
        }
        if let Some(icon) = &self.new_row_icon {
            front.set("icon", json!(icon));
        }
        if !tags.is_empty() {
            front.set("tags", json!(tags));
        }
        front.set("created", json!(now));
        front.set("edited", json!(now));
        write_whole(&self.root.join(with_suffix(&stem, PAGE)), &front.write())?;
        self.scan()?;
        self.save_state()?;
        Ok(new)
    }

    /// Sets a value of a row as a database has it. One that gathers its rows writes it to the note.
    pub fn set_value_in(
        &mut self,
        database: &str,
        row: &str,
        property: &str,
        value: Value,
    ) -> io::Result<()> {
        let Some(gathering) = self.database(database).filter(|database| database.gathers) else {
            return self.set_value(row, property, value);
        };
        let property = gathering
            .property(property)
            .ok_or_else(|| missing(property))?
            .clone();
        let node = self.nodes.get(row).filter(|node| !node.is_database());
        let node =
            node.ok_or_else(|| invalid("only notes have properties, and this is another file"))?;
        let key = base::key_of(&property);
        if !is_typed(&property) || key == "id" {
            return Err(invalid(format!(
                "“{}” cannot be changed here",
                property.name
            )));
        }
        let was_done = self.is_done(row);
        let from = node.from();
        let mut front = node.front.clone();
        let [new, end] = self.write_value(&value, &from);
        front.set(&key, new);
        if property.kind == PropertyKind::Date {
            front.set(&end_key(&key), end);
        }
        // It may be one of the few that say something of the page itself.
        let name = node
            .stem
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let path = self.root.join(with_suffix(&node.stem, PAGE));
        let fresh = read_page(&front.write(), &name, &path);
        let look = self.read_look(&front, &from);
        let own = node
            .parent
            .as_deref()
            .and_then(|parent| self.database(parent));
        let values = own
            .map(|database| self.read_values(database, &front, &from))
            .unwrap_or_default();
        self.update(row, |node| {
            node.front = front;
            node.look = look;
            (node.row.title, node.row.created) = (fresh.row.title, fresh.row.created);
            node.row.values = values;
        })?;
        if !was_done && self.is_done(row) {
            self.come_round(row, Stamp::today().date)?;
        }
        Ok(())
    }

    /// The path of a file that a value names, whether as a link or plainly.
    fn read_path(&self, text: &str, from: &str) -> String {
        let Some(path) = links::inner(text) else {
            return text.to_owned();
        };
        self.places
            .find(path, from)
            .map_or(path, |entry| &entry.path)
            .to_owned()
    }

    fn read_look(&self, front: &Front, from: &str) -> Look {
        let typeface = front.text("font").unwrap_or_default();
        Look {
            icon: front.text("icon").filter(|icon| is_icon(icon)),
            cover: front
                .text("cover")
                .map(|cover| self.read_path(&cover, from)),
            cover_at: front.get(COVER_AT).and_then(percent),
            full_width: front.flag("full_width"),
            small_text: front.flag("small_text"),
            typeface: Typeface::ALL
                .into_iter()
                .find(|face| face.name() == typeface)
                .unwrap_or_default(),
        }
    }

    fn read_values(
        &self,
        database: &Database,
        front: &Front,
        from: &str,
    ) -> BTreeMap<String, Value> {
        let typed = database
            .properties
            .iter()
            .filter(|property| is_typed(property));
        typed
            .map(|property| (property.id.clone(), self.read_value(property, front, from)))
            .filter(|(_, value)| *value != Value::Empty)
            .collect()
    }

    fn read_value(&self, property: &Property, front: &Front, from: &str) -> Value {
        let key = base::key_of(property);
        let old = || front.exact(old_key(&property.name)?);
        let Some(json) = front.get(&key).or_else(old) else {
            return Value::Empty;
        };
        match Value::from_json(&property.kind, json) {
            Value::Links(items) => {
                let find = |item: String| {
                    let found = links::inner(&item).and_then(|path| self.places.find(path, from));
                    found.and_then(|entry| entry.id.clone()).unwrap_or(item)
                };
                Value::Links(items.into_iter().map(find).collect())
            }
            Value::Files(items) => {
                let read = |item: &String| {
                    let path = self.read_path(item, from);
                    // What it is called, if the file is not.
                    let label = links::inner(item).and_then(|_| links::dangling(item));
                    let label = label.filter(|label| item.contains('|') && !label.is_empty());
                    label.map_or(path.clone(), |label| format!("{path}|{label}"))
                };
                Value::Files(items.iter().map(read).collect())
            }
            Value::Date(date) if date.end.is_none() => {
                let end = front
                    .text(&end_key(&key))
                    .and_then(|text| Stamp::parse(&text));
                Value::Date(DateRange { end, ..date })
            }
            value => value,
        }
    }

    /// A value as a file has it. The second is the end of a date.
    fn write_value(&self, value: &Value, from: &str) -> [Json; 2] {
        let file = |path: &String| {
            if path.contains("://") || path.starts_with("[[") {
                json!(path)
            } else {
                json!(format!("[[{path}]]"))
            }
        };
        let row = |id: &String| {
            let target = self.target(id);
            let name = target.and_then(|target| {
                let name = self.places.name(&target.path, from)?;
                Some(if name.contains('/') {
                    format!("{name}|{}", target.title)
                } else {
                    name
                })
            });
            name.map_or_else(|| json!(id), |name| json!(format!("[[{name}]]")))
        };
        match value {
            Value::Links(ids) => [ids.iter().map(row).collect(), Json::Null],
            Value::Files(paths) => [paths.iter().map(file).collect(), Json::Null],
            Value::Date(date) => {
                let end = date.end.map_or(Json::Null, |end| json!(end.to_string()));
                [json!(date.start.to_string()), end]
            }
            value => [value.to_json(), Json::Null],
        }
    }

    /// Writes what the names of files that are new or have moved make different elsewhere. These
    /// are the pages that did, and the names that are no longer or newly taken.
    fn relink(&mut self, moved: &[String], names: &HashSet<String>) -> io::Result<()> {
        let mut meant: HashSet<&str> = moved.iter().map(String::as_str).collect();
        for node in self.nodes.values() {
            if names.contains(&last_name(&node.path())) {
                meant.insert(&node.row.id);
            }
        }
        let refers = |node: &Node| {
            let links = || {
                let parts = node.body.split("page:").skip(1);
                parts
                    .filter_map(|part| part.split([')', '#']).next())
                    .any(|id| meant.contains(id))
            };
            let values = || {
                node.row.values.values().any(|value| match value {
                    Value::Links(ids) => ids.iter().any(|id| meant.contains(id.as_str())),
                    _ => false,
                })
            };
            let base = |database: &Database| {
                let folder =
                    || base::folder_of(&database.raw) != Some(self.in_vault(node.inside()));
                node.own || (!node.gathers() && folder())
            };
            node.seen.is_some()
                && node
                    .database
                    .as_ref()
                    .map_or_else(|| links() || values(), base)
        };
        let ids = |test: &dyn Fn(&Node) -> bool| -> Vec<String> {
            let nodes = self.nodes.values().filter(|node| test(node));
            nodes.map(|node| node.row.id.clone()).collect()
        };
        let referring = ids(&refers);
        // Links that led nowhere may now lead somewhere.
        let hoping = ids(&|node| node.body.contains("(wiki:"));
        for id in referring {
            let node = &self.nodes[&id];
            if node.seen != Some(fingerprint(&self.compose(node)?.text)) {
                self.save(&id)?;
            }
        }
        for id in hoping {
            let node = &self.nodes[&id];
            let read = self.with_links(node, |context| {
                links::read(&links::write(&node.body, &node.memo, context), context)
            });
            if let Some(node) = self.nodes.get_mut(&id) {
                (node.body, node.memo) = read;
            }
        }
        Ok(())
    }

    fn holds_pages(&self, folder: &Path) -> bool {
        let Ok(entries) = fs::read_dir(self.root.join(folder)) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let directory = entry.file_type().is_ok_and(|kind| kind.is_dir());
            !name.starts_with('.')
                && (name.ends_with(PAGE)
                    || name.ends_with(DATABASE)
                    || (directory && self.holds_pages(&folder.join(&name))))
        })
    }

    // ------------------------------------------------------------ looking

    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes
            .get(id)
            .or_else(|| self.inline.get(id).map(|inline| &inline.node))
    }

    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values()
    }

    /// What is inside a page, or at the top level, in order.
    pub fn children(&self, parent: Option<&str>) -> impl Iterator<Item = &Node> {
        self.state
            .order
            .get(parent.unwrap_or_default())
            .into_iter()
            .flatten()
            .filter_map(|id| self.nodes.get(id))
    }

    /// What a database shows: its pages but for those that are there to make others from.
    pub fn rows(&self, database: &str) -> impl Iterator<Item = &Row> {
        self.all_rows(database)
            .filter(|row| !self.is_template(&row.id))
    }

    /// The same for a database that may be none of those in the workspace.
    pub fn rows_of<'a>(&'a self, node: &'a Node) -> impl Iterator<Item = &'a Row> {
        let own = if node.gathers() { "" } else { &node.row.id };
        self.gather(node)
            .iter()
            .chain(self.rows(own).filter(|_| !node.gathers()))
    }

    /// All pages of a database, with its templates.
    pub fn all_rows(&self, database: &str) -> impl Iterator<Item = &Row> {
        let gathered = self
            .node(database)
            .map_or(&[][..], |node| self.gather(node));
        let children = self
            .children(Some(database))
            .filter(|node| !node.is_database());
        gathered.iter().chain(children.map(|node| &node.row))
    }

    /// The pages a page is in, outermost first, without itself.
    pub fn ancestors(&self, id: &str) -> Vec<&Node> {
        let mut out = Vec::new();
        let mut at = self.nodes.get(id);
        while let Some(parent) = at.and_then(|node| node.parent.as_deref()) {
            at = self.nodes.get(parent);
            out.extend(at);
        }
        out.reverse();
        out
    }

    pub fn file(&self, id: &str) -> Option<PathBuf> {
        let node = self.nodes.get(id)?;
        Some(self.root.join(with_suffix(&node.stem, node.extension())))
    }

    /// Markdown as it is in memory, put as in a file; in that of `page`, if that is known.
    pub fn markdown_of(&self, page: Option<&str>, text: &str) -> String {
        let from = page
            .and_then(|id| self.nodes.get(id))
            .map(Node::from)
            .unwrap_or_default();
        links::write(
            text,
            &Memo::new(),
            &links::Context {
                places: &self.places,
                own: page.unwrap_or_default(),
                from: &from,
                target: &|id| self.target(id),
            },
        )
    }

    /// Markdown from elsewhere as it is in memory, for `page`.
    pub fn understand(&self, page: &str, text: &str) -> String {
        let read = |node| self.with_links(node, |context| links::read(text, context).0);
        self.nodes.get(page).map_or_else(|| text.to_owned(), read)
    }

    /// Makes the page that a link in `page` leads to in vain.
    pub fn make_wanted(&mut self, page: &str, link: &str) -> io::Result<String> {
        let title = links::wanted(link).unwrap_or(UNTITLED).to_owned();
        let id = self.add_page(None, &title)?;
        // One that names a folder as well does not find it by itself.
        let old = format!("({})", markdown::write_target(link));
        let new = format!("(page:{id})");
        if self
            .nodes
            .get(page)
            .is_some_and(|node| node.body.contains(&old))
        {
            self.update(page, |node| node.body = node.body.replace(&old, &new))?;
        }
        Ok(id)
    }

    /// The body of a page as its file has it.
    pub fn markdown(&self, id: &str) -> Option<String> {
        let node = self.nodes.get(id)?;
        Some(self.with_links(node, |context| {
            links::write(&node.body, &node.memo, context)
        }))
    }

    /// A page as a file of Markdown for other apps, with its title.
    pub fn exported(&self, id: &str) -> Option<String> {
        let node = self.nodes.get(id)?;
        let body = markdown::portable(&node.body);
        let body = self.with_links(node, |context| links::write(&body, &node.memo, context));
        Some(format!("# {}\n\n{body}", node.title()))
    }

    pub fn blocks(&self, id: &str) -> Vec<Block> {
        let body = self.nodes.get(id).map_or("", |node| &node.body);
        let mut blocks = markdown::read(body);
        for block in &mut blocks {
            // The title kept in the file may be an old one.
            if let BlockKind::Page { id } | BlockKind::Database { id, .. } = &block.kind
                && let Some(node) = self.nodes.get(id)
            {
                block.text = node.title().into();
            }
        }
        blocks
    }

    pub fn favorites(&self) -> impl Iterator<Item = &Node> {
        self.state
            .favorites
            .iter()
            .filter_map(|id| self.nodes.get(id))
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.state.favorites.iter().any(|favorite| favorite == id)
    }

    pub fn trash(&self) -> &[Trashed] {
        &self.state.trash
    }

    /// Pages that link to this one, whether by a mention or as a page within them.
    pub fn backlinks(&self, id: &str) -> Vec<&Node> {
        let links = [format!("(page:{id})"), format!("(page:{id}#")];
        let mut found: Vec<&Node> = self
            .nodes
            .values()
            .filter(|node| node.row.id != id && links.iter().any(|link| node.body.contains(link)))
            .collect();
        found.sort_by_key(|node| node.title().to_lowercase());
        found
    }

    /// Pages with every word of `query` in them, those with it in their title first, and no more than
    /// `most` of them.
    pub fn search(&self, query: &str, most: usize) -> Vec<Hit> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(u32, bool, &Node)> = self
            .nodes
            .values()
            .filter_map(|node| {
                let title = node.title().to_lowercase();
                let values = node.row.values.values().map(Value::plain);
                let values = values.collect::<Vec<_>>().join(" ").to_lowercase();
                let body = node.body.to_lowercase();
                let mut score: u32 = 0;
                for word in &words {
                    score += if title.starts_with(word) {
                        8
                    } else if title.contains(word) {
                        5
                    } else if values.contains(word) {
                        2
                    } else if body.contains(word) {
                        1
                    } else {
                        return None;
                    };
                }
                if title.contains(query.trim()) {
                    score += 10;
                }
                let titled = words.iter().all(|word| title.contains(word));
                Some((score, titled, node))
            })
            .collect();
        hits.sort_by(|(a_score, _, a), (b_score, _, b)| {
            (b_score, b.row.edited, &a.row.id).cmp(&(a_score, a.row.edited, &b.row.id))
        });
        // Finding the place in a page takes longer than finding the page.
        let hits = hits.into_iter().take(most);
        hits.map(|(_, titled, node)| Hit {
            id: node.row.id.clone(),
            excerpt: match titled {
                true => String::new(),
                false => excerpt(&node.body, &words),
            },
        })
        .collect()
    }

    // ------------------------------------------------------------ writing

    fn save_state(&self) -> io::Result<()> {
        let text = serde_json::to_string_pretty(&self.state)?;
        write_whole(&self.root.join(HOME).join("state.json"), &text)
    }

    fn compose(&self, node: &Node) -> io::Result<Composed> {
        let name = node.stem.file_name().unwrap_or_default().to_string_lossy();
        let title = if name == node.row.title {
            Json::Null
        } else {
            json!(node.row.title)
        };
        let from = node.from();
        if let Some(database) = &node.database {
            let about = Map::from_iter([
                ("id".to_owned(), json!(node.row.id)),
                ("title".to_owned(), title),
                ("icon".to_owned(), json!(node.look.icon)),
                ("cover".to_owned(), json!(node.look.cover)),
                (COVER_AT.to_owned(), json!(node.look.cover_at)),
                ("description".to_owned(), json!(node.body)),
                ("created".to_owned(), json!(node.row.created.to_string())),
                ("edited".to_owned(), json!(node.row.edited.to_string())),
            ]);
            let written = self.in_scene(node, |scene| base::write(database, about, scene));
            let (text, whole) = written.map_err(io::Error::other)?;
            return Ok(Composed {
                text,
                front: Front::default(),
                whole,
            });
        }
        let mut front = node.front.clone();
        let optional = |on: bool| if on { Json::Bool(true) } else { Json::Null };
        let parent = node.parent.as_deref().and_then(|id| self.database(id));
        let dated = parent.is_some_and(|database| {
            let dates = [PropertyKind::Created, PropertyKind::Edited];
            database
                .properties
                .iter()
                .any(|property| dates.contains(&property.kind))
        });
        if node.own {
            front.set("id", json!(node.row.id));
        }
        if front.text("title").as_ref() != Some(&node.row.title) {
            front.set("title", title);
        }
        // What was not changed stays as it is, in case it means something else elsewhere.
        let was = self.read_look(&front, &from);
        let look = &node.look;
        if was.icon != look.icon {
            front.set("icon", json!(look.icon));
        }
        if was.cover != look.cover || (self.renew && node.own) {
            let cover = look.cover.as_ref().map(|cover| {
                let plain = cover.contains(':') || cover.starts_with("[[");
                if plain {
                    cover.clone()
                } else {
                    format!("[[{cover}]]")
                }
            });
            front.set("cover", json!(cover));
        }
        if was.cover_at != look.cover_at {
            front.set(COVER_AT, json!(look.cover_at));
        }
        if was.full_width != look.full_width {
            front.set("full_width", optional(look.full_width));
        }
        if was.small_text != look.small_text {
            front.set("small_text", optional(look.small_text));
        }
        if was.typeface != look.typeface {
            front.set(
                "font",
                match look.typeface {
                    Typeface::System => Json::Null,
                    face => json!(face.name()),
                },
            );
        }
        if front.text(REPEAT).and_then(|text| Repeat::parse(&text)) != node.row.repeat {
            front.set(
                REPEAT,
                json!(node.row.repeat.map(|repeat| repeat.to_string())),
            );
        }
        let remind = node.row.remind;
        if read_remind(&front) != remind {
            let text = |own: bool| json!(remind.filter(|_| own).map(|remind| remind.to_string()));
            let fixed = matches!(remind, Some(Remind::At(_)));
            front.set(REMIND, text(!fixed));
            front.set(REMIND_AT, text(fixed));
        }
        if node.own || dated {
            front.set("created", json!(node.row.created.to_string()));
            front.set("edited", json!(node.row.edited.to_string()));
        }
        for property in parent.into_iter().flat_map(|database| &database.properties) {
            if !is_typed(property) {
                continue;
            }
            let value = node
                .row
                .values
                .get(&property.id)
                .cloned()
                .unwrap_or_default();
            if self.read_value(property, &front, &from) == value && !(self.renew && node.own) {
                continue;
            }
            let key = property_key(&property.name);
            if let Some(old) = old_key(&property.name).filter(|old| front.exact(old).is_some()) {
                front.set(old, Json::Null);
            }
            let [value, end] = self.write_value(&value, &from);
            front.set(&key, value);
            if property.kind == PropertyKind::Date {
                front.set(&end_key(&key), end);
            }
        }
        let body = self.with_links(node, |context| {
            links::write(&node.body, &node.memo, context)
        });
        Ok(Composed {
            text: front.write() + &body,
            front,
            whole: Map::new(),
        })
    }

    /// Writes a page's file. If it was changed elsewhere since, that version is kept beside it.
    fn save(&mut self, id: &str) -> io::Result<()> {
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        let path = self.file(id).ok_or_else(|| missing(id))?;
        let Composed { text, front, whole } = self.compose(node)?;
        let on_disk = fs::read_to_string(&path).ok();
        let foreign = on_disk
            .as_deref()
            .filter(|source| node.seen != Some(fingerprint(source)) && *source != text);
        if let Some(source) = foreign {
            let when = Stamp::now().to_string().replace([':', 'T'], ".");
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let (name, extension) = match name.strip_suffix(DATABASE) {
                Some(name) => (name.to_owned(), DATABASE),
                None => (name.trim_end_matches(PAGE).to_owned(), PAGE),
            };
            let kept = format!("{name} (other version {when}){extension}");
            write_whole(&path.with_file_name(kept), source)?;
        }
        if on_disk.as_deref() != Some(text.as_str()) {
            write_whole(&path, &text)?;
        }
        let (key, new) = (node.key(), node.seen.is_none());
        let (created, edited) = times(&path);
        let body = Front::split(&text).1;
        let known = if node.is_database() {
            Facts::default()
        } else {
            Facts::read(&front, body)
        };
        let facts = Facts {
            size: text.len() as u64,
            created: Some(created),
            edited: Some(edited),
            ..known
        };
        self.outdate();
        if let Some(node) = self.nodes.get_mut(id) {
            node.seen = Some(fingerprint(&text));
            node.facts = facts;
            node.front = front;
            if let Some(database) = &mut node.database {
                base::remember(database, whole);
                node.own = true;
            }
            if new {
                let path = node.path();
                self.places.add(path, Some(id.to_owned()));
            }
            // Its file says its id from now on.
            if node.own && self.state.ids.remove(&key).is_some() {
                return self.save_state();
            }
        }
        Ok(())
    }

    /// Writes a database anew if its rows changed what it has to say, such as its options.
    fn follow(&mut self, id: Option<&str>) -> io::Result<()> {
        let Some(node) = id.and_then(|id| self.nodes.get(id)) else {
            return Ok(());
        };
        if node.own
            && node.is_database()
            && node.seen != Some(fingerprint(&self.compose(node)?.text))
        {
            let id = node.row.id.clone();
            return self.save(&id);
        }
        Ok(())
    }

    /// Changes a page and writes it. The change is kept in memory even if writing fails.
    pub fn update(&mut self, id: &str, change: impl FnOnce(&mut Node)) -> io::Result<()> {
        if self.inline.contains_key(id) {
            return self.update_inline(id, change);
        }
        self.outdate();
        let node = self.nodes.get_mut(id).ok_or_else(|| missing(id))?;
        change(node);
        if !node.is_database() {
            markdown::tidy(&mut node.body);
        }
        node.row.edited = Stamp::now();
        let parent = node.parent.clone();
        self.save(id)?;
        self.follow(parent.as_deref())
    }

    pub fn save_blocks(&mut self, id: &str, blocks: &[Block]) -> io::Result<()> {
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        let body = markdown::patch(&node.body, &block::written(blocks));
        if node.body == body {
            return Ok(());
        }
        let before = node.body.clone();
        let saved = self.update(id, |node| node.body = body);
        // Or it would seem to be saved when it is tried again.
        if saved.is_err()
            && let Some(node) = self.nodes.get_mut(id)
        {
            node.body = before;
        }
        saved
    }

    /// Sets a value of a row. If the row is done with that and is to be done again some day, there
    /// is another one for then.
    pub fn set_value(&mut self, row: &str, property: &str, value: Value) -> io::Result<()> {
        let was_done = self.is_done(row);
        self.update(row, |node| {
            if value == Value::Empty {
                node.row.values.remove(property);
            } else {
                node.row.values.insert(property.to_owned(), value);
            }
        })?;
        if !was_done && self.is_done(row) {
            self.come_round(row, Stamp::today().date)?;
        }
        Ok(())
    }

    /// The database that a page is a row of.
    pub fn database_of(&self, row: &str) -> Option<(&str, &Database)> {
        let parent = self.nodes.get(row)?.parent.as_deref()?;
        Some((parent, self.database(parent)?))
    }

    pub fn is_done(&self, row: &str) -> bool {
        self.database_of(row)
            .is_some_and(|(_, database)| database.is_done(&self.nodes[row].row))
    }

    /// Makes the next of a row that repeats, just below the one that is done. That one is not to
    /// repeat any more, or it would do so again if it was done once more.
    fn come_round(&mut self, id: &str, today: NaiveDate) -> io::Result<()> {
        let Some((parent, database)) = self.database_of(id) else {
            return Ok(());
        };
        let row = &self.nodes[id].row;
        let day = database
            .day_property()
            .filter(|day| day.kind == PropertyKind::Date);
        let due = day.and_then(|day| Some((day.id.clone(), row.values.get(&day.id)?.date()?)));
        let (Some(repeat), Some((day, range)), Some((mark, todo))) =
            (row.repeat, due, database.done_value(false))
        else {
            return Ok(());
        };
        let Some(next) = repeat.next(range, today) else {
            return Ok(());
        };
        let (parent, title) = (parent.to_owned(), row.title.clone());
        let new = self.copy_below(id, &title)?;
        let mut blocks = self.blocks(&new);
        for block in &mut blocks {
            if let BlockKind::Todo { checked } = &mut block.kind {
                *checked = false;
            }
        }
        self.save_blocks(&new, &blocks)?;
        self.update(&new, |node| {
            node.row.values.insert(day, Value::Date(next));
            let later = next.start.date - range.start.date;
            node.row.remind = node.row.remind.map(|remind| remind.moved(later));
            match todo {
                Value::Empty => node.row.values.remove(&mark),
                todo => node.row.values.insert(mark, todo),
            };
        })?;
        self.update(id, |node| node.row.repeat = None)?;
        self.follow(Some(&parent))
    }

    pub fn set_repeat(&mut self, row: &str, repeat: Option<Repeat>) -> io::Result<()> {
        self.update(row, |node| node.row.repeat = repeat)
    }

    pub fn set_remind(&mut self, row: &str, remind: Option<Remind>) -> io::Result<()> {
        self.update(row, |node| node.row.remind = remind)
    }

    fn folder_of(&self, parent: Option<&str>) -> io::Result<PathBuf> {
        match parent {
            Some(id) if self.nodes.get(id).is_some_and(Node::gathers) => {
                let title = self.nodes.get(id).map_or(UNTITLED, Node::title);
                Err(invalid(format!(
                    "“{title}” only shows notes that are elsewhere"
                )))
            }
            Some(id) if !self.owns_folder(id) => {
                let title = self.nodes.get(id).map_or(UNTITLED, Node::title);
                let what = format!("the folder “{title}” belongs to a database");
                Err(io::Error::new(io::ErrorKind::InvalidInput, what))
            }
            Some(id) => Ok(self
                .nodes
                .get(id)
                .ok_or_else(|| missing(id))?
                .inside()
                .to_owned()),
            None => Ok(PathBuf::new()),
        }
    }

    /// Whether what is in the folder with its name is inside a page. In a vault there may be a
    /// base that shows that folder.
    fn owns_folder(&self, id: &str) -> bool {
        self.nodes.get(id).is_none_or(|node| {
            !node.gathers()
                && (node.is_database() || !self.nodes.values().any(|other| other.holds(&node.stem)))
        })
    }

    /// A path for a title that nothing is using, other than `own`.
    fn free_stem(&self, folder: &Path, title: &str, own: Option<&Path>) -> PathBuf {
        let name = file_name(title);
        let taken = |stem: &Path| {
            // Most Macs hold `a` and `A` to be the same file.
            let same = own.is_some_and(|own| {
                own.to_string_lossy().to_lowercase() == stem.to_string_lossy().to_lowercase()
            });
            let reserved = folder.as_os_str().is_empty()
                && stem.to_string_lossy().eq_ignore_ascii_case(ATTACHMENTS);
            let exists = ["", PAGE, DATABASE, OLD_DATABASE]
                .iter()
                .any(|suffix| self.root.join(with_suffix(stem, suffix)).exists());
            reserved || (exists && !same)
        };
        let first = folder.join(&name);
        if !taken(&first) {
            return first;
        }
        (2..)
            .map(|number| folder.join(format!("{name} {number}")))
            .find(|stem| !taken(stem))
            .unwrap_or(first)
    }

    fn add(
        &mut self,
        parent: Option<&str>,
        title: &str,
        database: Option<Database>,
        body: String,
    ) -> io::Result<String> {
        let folder = self.folder_of(parent)?;
        let now = Stamp::now();
        let id = fresh_id();
        let is_row = parent.is_some_and(|parent| self.database(parent).is_some());
        let icon = if is_row {
            &self.new_row_icon
        } else {
            &self.new_icon
        };
        let icon = icon.clone().filter(|_| database.is_none());
        let node = Node {
            row: Row {
                id: id.clone(),
                title: title.to_owned(),
                created: now,
                edited: now,
                values: BTreeMap::new(),
                repeat: None,
                remind: None,
            },
            look: Look {
                icon,
                ..Look::default()
            },
            parent: parent.map(str::to_owned),
            database,
            body,
            memo: Memo::new(),
            front: Front::default(),
            stem: self.free_stem(&folder, title, None),
            folder: None,
            own: true,
            facts: Facts::default(),
            gathered: OnceLock::new(),
            seen: None,
        };
        let name = last_name(&node.path());
        self.nodes.insert(id.clone(), node);
        if let Err(error) = self.save(&id) {
            self.nodes.remove(&id);
            return Err(error);
        }
        let siblings = self
            .state
            .order
            .entry(parent.unwrap_or_default().to_owned())
            .or_default();
        siblings.push(id.clone());
        self.save_state()?;
        self.relink(&[], &HashSet::from([name]))?;
        Ok(id)
    }

    pub fn add_page(&mut self, parent: Option<&str>, title: &str) -> io::Result<String> {
        self.add(parent, title, None, String::new())
    }

    pub fn add_database(&mut self, parent: Option<&str>, title: &str) -> io::Result<String> {
        self.may_hold_database(parent)?;
        self.add(parent, title, Some(Database::default()), String::new())
    }

    /// What is in a database are its rows, and a database is none.
    fn may_hold_database(&self, parent: Option<&str>) -> io::Result<()> {
        if parent.is_some_and(|parent| self.database(parent).is_some()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a database cannot go inside another",
            ));
        }
        Ok(())
    }

    /// Copies a page and all in it, to just below it.
    pub fn duplicate(&mut self, id: &str) -> io::Result<String> {
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        let title = format!("{} copy", node.title());
        self.copy_below(id, &title)
    }

    fn copy_below(&mut self, id: &str, title: &str) -> io::Result<String> {
        let parent = self
            .nodes
            .get(id)
            .ok_or_else(|| missing(id))?
            .parent
            .clone();
        let copy = self.copy_into(id, parent.as_deref(), title)?;
        let siblings = self.state.order.get(parent.as_deref().unwrap_or_default());
        let below = siblings
            .and_then(|ids| ids.iter().position(|sibling| sibling == id))
            .map_or(0, |index| index + 1);
        self.move_to(&copy, parent.as_deref(), below)?;
        Ok(copy)
    }

    fn copy_into(&mut self, id: &str, parent: Option<&str>, title: &str) -> io::Result<String> {
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?.clone();
        let children: Vec<(String, String)> = self
            .children(Some(id))
            .map(|child| (child.row.id.clone(), child.row.title.clone()))
            .collect();
        let copy = self.add(parent, title, node.database, node.body)?;
        if let Some(copy) = self.nodes.get_mut(&copy) {
            copy.memo = node.memo;
        }
        let mut renamed = Vec::new();
        for (child, title) in children {
            let new = self.copy_into(&child, Some(&copy), &title)?;
            if self.is_template(&child) {
                self.set_template(&new, true)?;
            }
            for end in [')', '#'] {
                renamed.push((format!("(page:{child}{end}"), format!("(page:{new}{end}")));
            }
        }
        self.update(&copy, |copy| {
            copy.look = node.look;
            copy.row.values = node.row.values;
            (copy.row.repeat, copy.row.remind) = (node.row.repeat, node.row.remind);
            // The copy holds its own children, not links to the originals.
            for (from, to) in &renamed {
                copy.body = copy.body.replace(from, to);
            }
        })?;
        Ok(copy)
    }

    /// Moves files on disk so that `id` is at `stem`, and notes it for all that is in it.
    fn relocate(&mut self, id: &str, stem: PathBuf) -> io::Result<()> {
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        let old = node.stem.clone();
        if old == stem {
            return Ok(());
        }
        let extension = node.extension();
        let key = node.key();
        // Not when another shows what is in it, or when it shows what is somewhere else.
        let along = node.folder.is_none() && self.owns_folder(id);
        let file = |stem: &Path| self.root.join(with_suffix(stem, extension));
        if let Some(folder) = file(&stem).parent() {
            fs::create_dir_all(folder)?;
        }
        let has_file = file(&old).exists();
        if has_file {
            fs::rename(file(&old), file(&stem))?;
        }
        if along
            && self.root.join(&old).is_dir()
            && let Err(error) = fs::rename(self.root.join(&old), self.root.join(&stem))
        {
            // Both or neither: a page must not part from what is in it.
            if has_file {
                fs::rename(file(&stem), file(&old)).ok();
            }
            return Err(error);
        }
        let place = |path: &Path| {
            let rest = path.strip_prefix(&old).ok().filter(|_| along)?;
            (!rest.as_os_str().is_empty()).then(|| stem.join(rest))
        };
        for node in self.nodes.values_mut() {
            if node.row.id == id {
                node.stem.clone_from(&stem);
            } else if let Some(stem) = place(&node.stem) {
                node.stem = stem;
            }
            if let Some(folder) = node.folder.as_deref().and_then(place) {
                node.folder = Some(folder);
            }
        }
        let ids = std::mem::take(&mut self.state.ids);
        let new = self.nodes.get(id).map(Node::key).unwrap_or_default();
        self.state.ids = ids
            .into_iter()
            .map(|(path, id)| match place(Path::new(&path)) {
                _ if path == key => (new.clone(), id),
                Some(stem) => (slashed(&stem), id),
                None => (path, id),
            })
            .collect();
        self.reindex();
        Ok(())
    }

    /// A page and all in it, and the names of their files.
    fn whereabouts(&self, id: &str) -> (Vec<String>, HashSet<String>) {
        let inside = self
            .nodes
            .values()
            .filter(|node| self.is_inside(&node.row.id, id));
        inside
            .map(|node| (node.row.id.clone(), last_name(&node.path())))
            .unzip()
    }

    pub fn rename(&mut self, id: &str, title: &str) -> io::Result<()> {
        if file_of(id).is_some() {
            return Err(invalid(
                "only notes can be renamed here, and this is another file",
            ));
        }
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        if node.row.title == title {
            return Ok(());
        }
        let folder = node.stem.parent().unwrap_or(Path::new("")).to_owned();
        let stem = self.free_stem(&folder, title, Some(&node.stem.clone()));
        let old = node.title().to_owned();
        let (moved, mut names) = self.whereabouts(id);
        self.relocate(id, stem)?;
        if let Some(node) = self.nodes.get_mut(id) {
            node.row.title = title.to_owned();
        }
        let new = self.nodes.get(id).map_or(title, Node::title).to_owned();
        for node in self.nodes.values_mut().filter(|node| !node.is_database()) {
            if node.body.contains(id) {
                node.body = links::relabel(&node.body, id, &old, &new);
            }
        }
        self.update(id, |_| {})?;
        names.extend(self.whereabouts(id).1);
        self.relink(&moved, &names)
    }

    pub fn is_inside(&self, id: &str, outer: &str) -> bool {
        id == outer
            || self
                .ancestors(id)
                .iter()
                .any(|ancestor| ancestor.row.id == outer)
    }

    /// Puts a page into another, or at the top level, before the child now at `index`.
    pub fn move_to(&mut self, id: &str, parent: Option<&str>, index: usize) -> io::Result<()> {
        if parent.is_some_and(|parent| self.is_inside(parent, id)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a page cannot go inside itself",
            ));
        }
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        let old = node.parent.clone();
        let mut index = index;
        if old.as_deref() != parent {
            if node.is_database() {
                self.may_hold_database(parent)?;
            }
            let folder = self.folder_of(parent)?;
            let stem = self.free_stem(&folder, node.title(), None);
            let (moved, mut names) = self.whereabouts(id);
            self.relocate(id, stem)?;
            // Properties belong to a database, but the file keeps what the page had, by name.
            let values = parent
                .and_then(|parent| self.database(parent))
                .zip(self.nodes.get(id))
                .map(|(database, node)| self.read_values(database, &node.front, &node.from()))
                .unwrap_or_default();
            if let Some(node) = self.nodes.get_mut(id) {
                node.parent = parent.map(str::to_owned);
                node.row.values = values;
            }
            self.save(id)?;
            names.extend(self.whereabouts(id).1);
            self.relink(&moved, &names)?;
            self.follow(parent)?;
        }
        if let Some(siblings) = self.state.order.get_mut(old.as_deref().unwrap_or_default())
            && let Some(was) = siblings.iter().position(|sibling| sibling == id)
        {
            siblings.remove(was);
            if old.as_deref() == parent && was < index {
                index -= 1;
            }
        }
        let siblings = self
            .state
            .order
            .entry(parent.unwrap_or_default().to_owned())
            .or_default();
        siblings.insert(index.min(siblings.len()), id.to_owned());
        self.save_state()
    }

    pub fn set_favorite(&mut self, id: &str, on: bool) -> io::Result<()> {
        self.state.favorites.retain(|favorite| favorite != id);
        if on {
            self.state.favorites.push(id.to_owned());
        }
        self.save_state()
    }

    // ------------------------------------------------------------ templates

    pub fn is_template(&self, id: &str) -> bool {
        self.state.templates.iter().any(|template| template == id)
    }

    pub fn set_template(&mut self, id: &str, on: bool) -> io::Result<()> {
        self.state.templates.retain(|template| template != id);
        if on {
            self.state.templates.push(id.to_owned());
        }
        self.outdate();
        self.save_state()
    }

    /// The templates for the rows of a database, or those for pages anywhere else, by title.
    pub fn templates(&self, database: Option<&str>) -> Vec<&Node> {
        let all = self
            .state
            .templates
            .iter()
            .filter_map(|id| self.nodes.get(id));
        let mut fitting: Vec<&Node> = all
            .filter(|node| self.database_of(&node.row.id).map(|(id, _)| id) == database)
            .collect();
        fitting.sort_by_key(|node| (node.title().to_lowercase(), node.row.id.clone()));
        fitting
    }

    /// Makes a page like a template, with all that is in it. A row goes into the same database.
    pub fn make_from(&mut self, template: &str) -> io::Result<String> {
        let node = self.nodes.get(template).ok_or_else(|| missing(template))?;
        let title = node.row.title.clone();
        let database = self.database_of(template).map(|(id, _)| id.to_owned());
        self.copy_into(template, database.as_deref(), &title)
    }

    // ------------------------------------------------------------ several databases at once

    /// The databases that can be in there, by title.
    pub fn fitting(&self, overview: Overview) -> Vec<&Node> {
        // What gathers its rows shows those of others once more.
        let fits = |node: &&Node| {
            node.database
                .as_ref()
                .is_some_and(|own| overview.fits(own) && !own.gathers)
        };
        let mut all: Vec<&Node> = self.nodes.values().filter(fits).collect();
        all.sort_by_key(|node| (node.title().to_lowercase(), node.row.id.clone()));
        all
    }

    /// Those that are, by title: the chosen ones or, as long as none were ever chosen, all.
    pub fn chosen(&self, overview: Overview) -> Vec<&Node> {
        let chosen = match overview {
            Overview::Calendar => &self.state.calendar,
            Overview::Tasks => &self.state.tasks,
        };
        let mut all = self.fitting(overview);
        if let Some(chosen) = chosen {
            all.retain(|node| chosen.contains(&node.row.id));
        }
        all
    }

    pub fn choose(&mut self, overview: Overview, id: &str, on: bool) -> io::Result<()> {
        let shown = self
            .chosen(overview)
            .into_iter()
            .map(|node| node.row.id.clone());
        let shown: Vec<String> = shown.collect();
        let chosen = match overview {
            Overview::Calendar => &mut self.state.calendar,
            Overview::Tasks => &mut self.state.tasks,
        };
        // Those that do not fit just now stay chosen, for when they do again.
        let chosen = chosen.get_or_insert(shown);
        chosen.retain(|other| other != id);
        if on {
            chosen.push(id.to_owned());
        }
        self.save_state()
    }

    /// What there is to do on a page, but for lines that say nothing yet.
    pub fn todos(&self, page: &str) -> Vec<Todo> {
        let page = self.nodes.get(page).filter(|node| !node.is_database());
        let Some(node) = page.filter(|node| has_todos(&node.body)) else {
            return Vec::new();
        };
        let blocks = markdown::read(&node.body)
            .into_iter()
            .filter_map(|block| match block.kind {
                BlockKind::Todo { checked } => Some((checked, block.text)),
                _ => None,
            });
        let todos = blocks
            .enumerate()
            .map(|(index, (done, text))| Todo::new(index, &text, done));
        todos.filter(|todo| !todo.shown.is_empty()).collect()
    }

    /// The pages with a to-do list, by title.
    pub fn lists(&self) -> Vec<&Node> {
        let listed = self.listed.get_or_init(|| {
            let pages = self
                .nodes
                .keys()
                .filter(|id| !self.is_template(id) && !self.todos(id).is_empty());
            pages.cloned().collect()
        });
        self.by_title(listed)
    }

    /// Those of them that are to be seen among the tasks. Unlike databases, none are until they are chosen.
    pub fn chosen_lists(&self) -> Vec<&Node> {
        let mut chosen = self.by_title(&self.state.lists);
        chosen
            .retain(|node| !self.is_template(&node.row.id) && !self.todos(&node.row.id).is_empty());
        chosen
    }

    fn by_title(&self, ids: &[String]) -> Vec<&Node> {
        let mut all: Vec<&Node> = ids.iter().filter_map(|id| self.nodes.get(id)).collect();
        all.sort_by_key(|node| (node.title().to_lowercase(), node.row.id.clone()));
        all
    }

    /// All questions about tasks that are on pages, by name.
    pub fn task_queries(&self) -> &[PageQuery] {
        self.queries.get_or_init(|| {
            let pages = self.nodes.values().filter(|node| {
                let there = node.seen.is_some() && !node.is_database();
                there && node.body.contains("```") && !self.is_template(&node.row.id)
            });
            let mut all: Vec<PageQuery> = pages.flat_map(|node| self.queries_on(node)).collect();
            all.sort_by(|a, b| natural(&a.name, &b.name).then_with(|| a.id.cmp(&b.id)));
            all
        })
    }

    fn queries_on(&self, node: &Node) -> Vec<PageQuery> {
        let mut section = String::new();
        let mut found: Vec<(String, String)> = Vec::new();
        for block in markdown::read(&node.body) {
            let text = block.text.as_str();
            match &block.kind {
                BlockKind::Heading { .. } => section = text.trim().to_owned(),
                BlockKind::Code { language } => {
                    let dialect = Dialect::of(language);
                    let query = dialect.and_then(|dialect| query::read_tasks(dialect, text, &[]));
                    if query.is_some_and(|query| query.is_ok()) {
                        found.push((section.clone(), text.to_owned()));
                    }
                }
                _ => {}
            }
        }
        let title = node.title();
        let several = found.len() > 1;
        let named = |section: &str| match section {
            section if several && !section.is_empty() => format!("{title} › {section}"),
            _ => title.to_owned(),
        };
        let mut seen: HashMap<String, usize> = HashMap::new();
        let queries = found.into_iter().enumerate().map(|(index, (section, source))| {
            let mut name = named(&section);
            let count = seen.entry(name.clone()).or_default();
            *count += 1;
            if *count > 1 {
                name = format!("{name} {count}");
            }
            PageQuery {
                id: format!("{}?{index}", node.row.id),
                page: node.row.id.clone(),
                name,
                source,
                found: OnceLock::new(),
            }
        });
        queries.collect()
    }

    /// What one of them finds.
    pub fn found_by<'a>(&self, query: &'a PageQuery) -> &'a [TaskGroup] {
        query.found.get_or_init(|| {
            let read = self.read_asked(Dialect::Dataview, &query.source);
            let read = read.and_then(Result::ok).unwrap_or_default();
            self.ask_tasks(&query.page, &read)
        })
    }

    /// Whether one of them is to be seen among the tasks. As with pages, none is until it is chosen.
    pub fn is_query_chosen(&self, id: &str) -> bool {
        self.state.queries.iter().any(|other| other == id)
    }

    pub fn chosen_queries(&self) -> Vec<&PageQuery> {
        // Looking for them takes a moment, which is for nothing where none is chosen.
        if self.state.queries.is_empty() {
            return Vec::new();
        }
        let all = self.task_queries().iter();
        all.filter(|query| self.is_query_chosen(&query.id)).collect()
    }

    pub fn choose_query(&mut self, id: &str, on: bool) -> io::Result<()> {
        self.state.queries.retain(|other| other != id);
        if on {
            self.state.queries.push(id.to_owned());
        }
        self.save_state()
    }

    pub fn choose_list(&mut self, page: &str, on: bool) -> io::Result<()> {
        self.state.lists.retain(|other| other != page);
        if on {
            self.state.lists.push(page.to_owned());
        }
        self.save_state()
    }

    /// Ticks a line of a page off, or no longer. Nothing happens if another has come in its place.
    pub fn tick(&mut self, page: &str, todo: &Todo, done: bool) -> io::Result<()> {
        let mut blocks = self.blocks(page);
        let mut lines = blocks
            .iter_mut()
            .filter(|block| matches!(block.kind, BlockKind::Todo { .. }));
        let line = lines
            .nth(todo.index)
            .filter(|block| block.text.as_str().trim() == todo.text);
        let Some(line) = line else {
            return Ok(());
        };
        line.kind = BlockKind::Todo { checked: done };
        self.save_blocks(page, &blocks)
    }

    /// The colour that was chosen for a database among others, whichever way they are seen.
    pub fn color(&self, id: &str) -> Option<Color> {
        self.state.colors.get(id).copied()
    }

    pub fn set_color(&mut self, id: &str, color: Option<Color>) -> io::Result<()> {
        match color {
            Some(color) => self.state.colors.insert(id.to_owned(), color),
            None => self.state.colors.remove(id),
        };
        self.save_state()
    }

    /// What says when the rows of a database are, on the calendar that shows several: the property that
    /// was chosen for it, as long as there is one, or what it goes by elsewhere.
    pub fn calendar_day(&self, id: &str) -> Option<&Property> {
        let data = self.database(id)?;
        let chosen = self.state.days.get(id).and_then(|day| data.property(day));
        chosen
            .filter(|day| day.kind.is_date())
            .or_else(|| data.day_property())
    }

    pub fn set_calendar_day(&mut self, id: &str, property: &str) -> io::Result<()> {
        self.state.days.insert(id.to_owned(), property.to_owned());
        self.save_state()
    }

    /// The colour that was chosen for a large button in the sidebar. That need not open a page.
    pub fn tile_color(&self, id: &str) -> Option<Color> {
        self.state.tiles.get(id).copied()
    }

    pub fn set_tile_color(&mut self, id: &str, color: Option<Color>) -> io::Result<()> {
        match color {
            Some(color) => self.state.tiles.insert(id.to_owned(), color),
            None => self.state.tiles.remove(id),
        };
        self.save_state()
    }

    /// The view that says how many rows a database has in the sidebar, if one was chosen and is still there.
    pub fn counted_view(&self, id: &str) -> Option<&View> {
        self.database(id)?.view(self.state.counted.get(id)?)
    }

    pub fn set_counted_view(&mut self, id: &str, view: Option<&str>) -> io::Result<()> {
        match view {
            Some(view) => self.state.counted.insert(id.to_owned(), view.to_owned()),
            None => self.state.counted.remove(id),
        };
        self.save_state()
    }

    // ------------------------------------------------------------ databases

    /// Changes a database's properties or views. Rows follow when a property gets a new name.
    pub fn update_database(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut Database),
    ) -> io::Result<()> {
        let before = self.database(id).ok_or_else(|| missing(id))?.clone();
        if before.gathers {
            // The notes are not its own. What it calls their properties is for it alone to know.
            let used: HashSet<String> = self
                .fronts(self.node(id).ok_or_else(|| missing(id))?, false)
                .into_iter()
                .flat_map(|front| front.entries.iter().map(|entry| entry.key.to_lowercase()))
                .collect();
            return self.update(id, |node| {
                if let Some(database) = &mut node.database {
                    change(database);
                    keep_names(&before, database, &used);
                }
            });
        }
        self.update(id, |node| {
            if let Some(database) = &mut node.database {
                change(database);
            }
        })?;
        let after = self.database(id).ok_or_else(|| missing(id))?.clone();
        let mut renamed = Vec::new();
        let mut removed = Vec::new();
        let mut retyped = Vec::new();
        for old in &before.properties {
            match after.property(&old.id) {
                None => removed.push(old.clone()),
                Some(new) => {
                    if new.name != old.name {
                        let (from, to) = (property_key(&old.name), property_key(&new.name));
                        if old.kind == PropertyKind::Date {
                            renamed.push((end_key(&from), end_key(&to)));
                        }
                        renamed.push((from, to));
                    }
                    if std::mem::discriminant(&new.kind) != std::mem::discriminant(&old.kind) {
                        retyped.push(new.clone());
                    }
                }
            }
        }
        if renamed.is_empty() && removed.is_empty() && retyped.is_empty() {
            return Ok(());
        }
        let rows: Vec<String> = self.all_rows(id).map(|row| row.id.clone()).collect();
        for row in rows {
            if let Some(node) = self.nodes.get_mut(&row) {
                // Two names may have been swapped, so take all the old ones out first.
                let moved: Vec<(String, Json)> = renamed
                    .iter()
                    .filter_map(|(from, to)| Some((to.clone(), node.front.get(from)?.clone())))
                    .collect();
                for (from, _) in &renamed {
                    node.front.set(from, Json::Null);
                }
                for (to, value) in moved {
                    node.front.set(&to, value);
                }
                for property in &removed {
                    if is_typed(property) {
                        let key = property_key(&property.name);
                        node.front.set(&key, Json::Null);
                        if property.kind == PropertyKind::Date {
                            node.front.set(&end_key(&key), Json::Null);
                        }
                    }
                    node.row.values.remove(&property.id);
                }
            }
            for property in retyped.iter().filter(|property| is_typed(property)) {
                let node = &self.nodes[&row];
                let value = self.read_value(property, &node.front, &node.from());
                let Some(node) = self.nodes.get_mut(&row) else {
                    continue;
                };
                node.row.values.remove(&property.id);
                // What makes no sense as the new kind stays in the file, should it change back.
                if value != Value::Empty {
                    node.front.set(&property_key(&property.name), Json::Null);
                    node.row.values.insert(property.id.clone(), value);
                }
            }
            self.save(&row)?;
        }
        self.follow(Some(id))
    }

    /// Renames one choice of a property, in the property and in every row that has it.
    pub fn rename_choice(
        &mut self,
        id: &str,
        property: &str,
        from: &str,
        to: &str,
    ) -> io::Result<()> {
        self.update_database(id, |database| {
            let options = database
                .property_mut(property)
                .and_then(|property| property.kind.options_mut());
            for choice in options.into_iter().flatten() {
                if choice.name == from {
                    choice.name = to.to_owned();
                }
            }
        })?;
        if self.database(id).is_some_and(|database| database.gathers) {
            let has = |row: &&Row| {
                row.values
                    .get(property)
                    .is_some_and(|value| value.items().iter().any(|one| one == from))
            };
            let rows: Vec<Row> = self.all_rows(id).filter(has).cloned().collect();
            for row in rows {
                let new = |name: &String| {
                    if name == from {
                        to.to_owned()
                    } else {
                        name.clone()
                    }
                };
                let value = match &row.values[property] {
                    Value::Choices(names) => Value::Choices(names.iter().map(new).collect()),
                    _ => Value::Choice(to.to_owned()),
                };
                self.set_value_in(id, &row.id, property, value)?;
            }
            return Ok(());
        }
        let rows: Vec<String> = self.all_rows(id).map(|row| row.id.clone()).collect();
        for row in rows {
            let Some(node) = self.nodes.get_mut(&row) else {
                continue;
            };
            let changed = match node.row.values.get_mut(property) {
                Some(Value::Choice(name)) if name == from => {
                    *name = to.to_owned();
                    true
                }
                Some(Value::Choices(names)) if names.iter().any(|name| name == from) => {
                    for name in names.iter_mut().filter(|name| *name == from) {
                        *name = to.to_owned();
                    }
                    true
                }
                _ => false,
            };
            if changed {
                self.save(&row)?;
            }
        }
        self.follow(Some(id))
    }

    /// Puts the rows of a database in this order. Those that it does not name go to the end.
    pub(crate) fn arrange_rows(&mut self, id: &str, order: &[String]) -> io::Result<()> {
        if let Some(rows) = self.state.order.get_mut(id) {
            let places: HashMap<&String, usize> = order
                .iter()
                .enumerate()
                .map(|(place, row)| (row, place))
                .collect();
            rows.sort_by_key(|row| places.get(row).copied().unwrap_or(usize::MAX));
        }
        self.save_state()
    }

    // ------------------------------------------------------------ trash

    fn trash_folder(&self) -> PathBuf {
        self.root.join(HOME).join("trash")
    }

    /// Moves a page and all in it to the workspace's own trash.
    pub fn move_to_trash(&mut self, id: &str) -> io::Result<()> {
        let node = self.nodes.get(id).ok_or_else(|| missing(id))?;
        let name = node.stem.file_name().unwrap_or_default().to_string_lossy();
        let entry = Trashed {
            id: id.to_owned(),
            title: node.title().to_owned(),
            parent: node.parent.clone(),
            when: Stamp::now().to_string(),
            name: name.into_owned(),
            database: node.is_database(),
            attachments: false,
        };
        let extension = node.extension();
        let along = node.folder.is_none() && self.owns_folder(id);
        let from = self.root.join(&node.stem);
        let to = self.trash_folder().join(id).join(&entry.name);
        fs::create_dir_all(self.trash_folder().join(id))?;
        let has_file = with_suffix(&from, extension).exists();
        if has_file {
            fs::rename(with_suffix(&from, extension), with_suffix(&to, extension))?;
        }
        if along
            && from.is_dir()
            && let Err(error) = fs::rename(&from, &to)
        {
            if has_file {
                fs::rename(with_suffix(&to, extension), with_suffix(&from, extension)).ok();
            }
            return Err(error);
        }
        for siblings in self.state.order.values_mut() {
            siblings.retain(|sibling| sibling != id);
        }
        self.state.trash.insert(0, entry);
        self.save_state()?;
        // Links to it lead nowhere now, and pages that a base only showed are on their own.
        self.scan()
    }

    /// Puts a page back where it was, or at the top level if that is gone too.
    pub fn restore(&mut self, id: &str) -> io::Result<()> {
        let index = self
            .state
            .trash
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| missing(id))?;
        let entry = self.state.trash[index].clone();
        if entry.attachments {
            return self.put_back(id);
        }
        let parent = entry
            .parent
            .as_deref()
            .filter(|id| self.nodes.contains_key(*id));
        let folder = self.folder_of(parent)?;
        let stem = self.root.join(self.free_stem(&folder, &entry.title, None));
        let extension = if entry.database { DATABASE } else { PAGE };
        let from = self.trash_folder().join(id).join(&entry.name);
        if let Some(folder) = stem.parent() {
            fs::create_dir_all(folder)?;
        }
        if with_suffix(&from, extension).exists() {
            fs::rename(with_suffix(&from, extension), with_suffix(&stem, extension))?;
        }
        if from.is_dir() {
            fs::rename(&from, &stem)?;
        }
        // Only ever an empty folder by now; anything else stays.
        fs::remove_dir(self.trash_folder().join(id)).ok();
        self.state.trash.remove(index);
        self.scan()?;
        // It may have been in there since before links were by name.
        for inner in self.whereabouts(id).0 {
            if self.nodes[&inner].own && self.nodes[&inner].seen.is_some() {
                self.save(&inner)?;
            }
        }
        // A file that had to take another name would otherwise pass that on as its title.
        if self
            .nodes
            .get(id)
            .is_some_and(|node| node.title() != entry.title)
        {
            self.update(id, |node| node.row.title = entry.title)?;
        }
        self.save_state()
    }

    /// For finding the attachments that nothing uses. `also` are texts from elsewhere that may name some.
    pub fn look_for_unused(&self, also: Vec<String>) -> Search {
        let mut folders = self.root.ancestors().take(8);
        let vault = folders.find(|folder| folder.join(".obsidian").is_dir());
        Search {
            vault: vault.unwrap_or(&self.root).to_owned(),
            attachments: self.root.join(ATTACHMENTS),
            also,
        }
    }

    /// Moves attachments to the trash, where they are one entry. They are given by their paths among the
    /// others.
    pub fn throw_out(&mut self, files: &[PathBuf]) -> io::Result<()> {
        let id = fresh_id();
        let (from, to) = (
            self.root.join(ATTACHMENTS),
            self.trash_folder().join(&id).join(ATTACHMENTS),
        );
        let (mut moved, mut trouble) = (0, None);
        for file in files {
            match move_file(&from.join(file), &to.join(file)) {
                Ok(()) => moved += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    trouble = Some(error);
                    break;
                }
            }
        }
        // Those that are there already must be found again, whatever became of the rest.
        if moved > 0 {
            let title = match moved {
                1 => "1 Unused Attachment".to_owned(),
                _ => format!("{moved} Unused Attachments"),
            };
            let entry = Trashed {
                id,
                title,
                parent: None,
                when: Stamp::now().to_string(),
                name: ATTACHMENTS.to_owned(),
                database: false,
                attachments: true,
            };
            self.state.trash.insert(0, entry);
            self.save_state()?;
            self.scan()?;
        }
        trouble.map_or(Ok(()), Err)
    }

    /// Puts attachments back where they were. One whose place was taken since gets a number.
    fn put_back(&mut self, id: &str) -> io::Result<()> {
        fn walk(from: &Path, to: &Path) -> io::Result<()> {
            for entry in fs::read_dir(from)? {
                let entry = entry?;
                let new = to.join(entry.file_name());
                if entry.file_type()?.is_dir() {
                    walk(&entry.path(), &new)?;
                    fs::remove_dir(entry.path())?;
                    continue;
                }
                let stem = new.file_stem().unwrap_or_default().to_string_lossy();
                let end = new.extension().map(|end| format!(".{}", end.to_string_lossy()));
                let end = end.unwrap_or_default();
                let numbered = (2..).map(|number| to.join(format!("{stem}-{number}{end}")));
                let mut places = std::iter::once(new.clone()).chain(numbered);
                if let Some(free) = places.find(|place| !place.exists()) {
                    move_file(&entry.path(), &free)?;
                }
            }
            Ok(())
        }
        let folder = self.trash_folder().join(id);
        let kept = folder.join(ATTACHMENTS);
        if kept.is_dir() {
            walk(&kept, &self.root.join(ATTACHMENTS))?;
            fs::remove_dir(&kept)?;
        }
        fs::remove_dir(folder).ok();
        self.state.trash.retain(|entry| entry.id != id);
        self.save_state()?;
        self.scan()
    }

    /// Deletes for good what is in the trash under this id.
    pub fn erase(&mut self, id: &str) -> io::Result<()> {
        if !self.state.trash.iter().any(|entry| entry.id == id) {
            return Err(missing(id));
        }
        match fs::remove_dir_all(self.trash_folder().join(id)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        self.state.trash.retain(|entry| entry.id != id);
        self.state.favorites.retain(|favorite| favorite != id);
        self.state.templates.retain(|template| template != id);
        self.state.lists.retain(|list| list != id);
        let own = |other: &str| {
            let rest = other.strip_prefix(id);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('?'))
        };
        self.state.queries.retain(|query| !own(query));
        self.state.colors.retain(|other, _| !own(other));
        self.state.days.remove(id);
        self.state.tiles.remove(id);
        self.state.counted.remove(id);
        self.save_state()
    }

    // ------------------------------------------------------------ the world outside

    /// Copies a file into the workspace and says where, relative to it.
    /// Copies a file that is added to `page` in among the attachments. Says where it is there.
    pub fn attach(&self, file: &Path, page: &str) -> io::Result<String> {
        let extension = file.extension().unwrap_or_default().to_string_lossy();
        self.attach_as(page, &extension, |to| fs::copy(file, to).map(drop))
    }

    pub fn attach_bytes(&self, extension: &str, bytes: &[u8], page: &str) -> io::Result<String> {
        self.attach_as(page, extension, |to| fs::write(to, bytes))
    }

    /// An attachment is called by when it was added, and to which page.
    fn attach_as(
        &self,
        page: &str,
        extension: &str,
        put: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<String> {
        let folder = self.root.join(ATTACHMENTS);
        fs::create_dir_all(&folder)?;
        let stem = file_name(&format!(
            "{}_{page}",
            Local::now().format("%Y-%m-%d-%H%M%S")
        ));
        let extension = match extension {
            "" => String::new(),
            extension => format!(".{}", file_name(extension)),
        };
        let mut free = format!("{stem}{extension}");
        let mut number = 2;
        while folder.join(&free).exists() {
            free = format!("{stem}-{number}{extension}");
            number += 1;
        }
        put(&folder.join(&free))?;
        Ok(format!("{ATTACHMENTS}/{free}"))
    }

    /// Reads again what other apps or a sync service changed. Says whether anything had.
    pub fn refresh(&mut self) -> io::Result<bool> {
        // Not only the files count, but also what their links lead to.
        let picture = |workspace: &Self| -> BTreeMap<String, (PathBuf, Option<u64>, u64)> {
            let nodes = workspace.nodes.iter();
            nodes
                .map(|(id, node)| {
                    let what = format!(
                        "{}{:?}{:?}{:?}",
                        node.body, node.row.values, node.look, node.database
                    );
                    (
                        id.clone(),
                        (node.stem.clone(), node.seen, fingerprint(&what)),
                    )
                })
                .collect()
        };
        let files = |workspace: &Self| fingerprint(&workspace.others.join("\n"));
        let before = (picture(self), files(self));
        self.scan()?;
        Ok((picture(self), files(self)) != before)
    }
}

/// Moves a file to a folder that need not be there yet.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    fs::symlink_metadata(from)?;
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::rename(from, to)
}

/// What a node's file is to hold.
struct Composed {
    text: String,
    front: Front,
    /// For a database, the same as `text`.
    whole: Map<String, Json>,
}

/// Has a database that gathers notes call a property something else without the notes changing.
fn keep_names(before: &Database, after: &mut Database, used: &HashSet<String>) {
    for old in &before.properties {
        let Some(new) = after.properties.iter_mut().find(|new| new.id == old.id) else {
            continue;
        };
        let formula = !is_typed(old);
        // One that no note has yet is only getting its name.
        let free = !formula && !used.contains(&base::key_of(old).to_lowercase());
        if new.name == old.name || old.kind == PropertyKind::Title || free {
            continue;
        }
        let shown = std::mem::replace(&mut new.name, old.name.clone());
        after.labels.insert(old.id.clone(), shown);
    }
}

/// The name of a file as links find it.
fn last_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_lowercase()
}

/// Whether a property has values of its own in the files of rows.
fn is_typed(property: &Property) -> bool {
    !property.kind.is_computed() && property.kind != PropertyKind::Title
}

/// When a file was made and last changed.
fn times(path: &Path) -> (Stamp, Stamp) {
    let about = fs::metadata(path).ok();
    let edited = about
        .as_ref()
        .and_then(|about| about.modified().ok())
        .map(Stamp::of);
    let created = about.and_then(|about| about.created().ok()).map(Stamp::of);
    let edited = edited.unwrap_or_else(Stamp::now);
    (created.unwrap_or(edited), edited)
}

/// A page by its file alone. Its body is as in the file, and what depends on others is missing.
fn read_page(source: &str, name: &str, path: &Path) -> Node {
    let (front, body) = Front::split(source);
    let stamp = |key| front.text(key).and_then(|text| Stamp::parse(&text));
    let (made, changed) = times(path);
    let id = front.text("id").unwrap_or_default();
    let own = !id.is_empty() && stamp("created").is_some() && stamp("edited").is_some();
    // After a file of ours was renamed elsewhere, a title kept beside it is an old one.
    let title = front
        .text("title")
        .filter(|title| !own || fits(title, name));
    Node {
        row: Row {
            id,
            title: title.unwrap_or_else(|| name.to_owned()),
            created: stamp("created").unwrap_or(made),
            edited: stamp("edited").unwrap_or(changed),
            values: BTreeMap::new(),
            repeat: front.text(REPEAT).and_then(|text| Repeat::parse(&text)),
            remind: read_remind(&front),
        },
        look: Look::default(),
        parent: None,
        database: None,
        body: body.to_owned(),
        memo: Memo::new(),
        own,
        facts: Facts {
            size: source.len() as u64,
            created: Some(made),
            edited: Some(changed),
            ..Facts::read(&front, body)
        },
        gathered: OnceLock::new(),
        front,
        stem: PathBuf::new(),
        folder: None,
        seen: None,
    }
}

/// A database by its file alone, before what was done to it in Obsidian is taken in.
fn read_database(source: &str, name: &str, path: &Path) -> Result<Node, String> {
    let whole = base::parse(source)?;
    let stored = base::stored(&whole)?;
    let about = whole.get(base::OWN).cloned().unwrap_or_default();
    let text = |key: &str| about.get(key).and_then(Json::as_str).map(str::to_owned);
    let stamp = |key: &str| text(key).and_then(|text| Stamp::parse(&text));
    let (made, changed) = times(path);
    let own = stored.is_some();
    let mut database = stored.unwrap_or_default();
    database.raw = whole;
    Ok(Node {
        row: Row {
            id: text("id").unwrap_or_default(),
            title: text("title")
                .filter(|title| fits(title, name))
                .unwrap_or_else(|| name.to_owned()),
            created: stamp("created").unwrap_or(made),
            edited: stamp("edited").unwrap_or(changed),
            values: BTreeMap::new(),
            repeat: None,
            remind: None,
        },
        look: Look {
            icon: text("icon").filter(|icon| is_icon(icon)),
            cover: text("cover"),
            cover_at: about.get(COVER_AT).and_then(percent),
            ..Look::default()
        },
        parent: None,
        database: Some(database),
        body: text("description").unwrap_or_default(),
        memo: Memo::new(),
        own,
        facts: Facts {
            size: source.len() as u64,
            created: Some(made),
            edited: Some(changed),
            ..Facts::default()
        },
        gathered: OnceLock::new(),
        front: Front::default(),
        stem: PathBuf::new(),
        folder: None,
        seen: Some(fingerprint(source)),
    })
}

/// The line of a page where the first of `words` is, cut to a length that fits a list.
fn excerpt(body: &str, words: &[&str]) -> String {
    const LENGTH: usize = 120;
    let found = markdown::read(body).into_iter().find_map(|block| {
        let text = block.text.as_str().replace('\n', " ");
        let lower = text.to_lowercase();
        let at = words.iter().filter_map(|word| lower.find(word)).min()?;
        // Lowercasing can change lengths, so count characters and not bytes.
        let before = lower[..at].chars().count();
        let skip = before.saturating_sub(LENGTH / 3);
        let cut: String = text.chars().skip(skip).take(LENGTH).collect();
        let more = text.chars().count() > skip + LENGTH;
        Some(format!(
            "{}{}{}",
            if skip > 0 { "…" } else { "" },
            cut.trim(),
            if more { "…" } else { "" }
        ))
    });
    found.unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::{Choice, NumberFormat};

    /// A folder of its own for each test, gone when the test is.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("quire-test-{}", fresh_id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn open(&self) -> Workspace {
            Workspace::open(&self.0).unwrap()
        }

        fn files(&self) -> Vec<String> {
            fn walk(root: &Path, folder: &Path, out: &mut Vec<String>) {
                for entry in fs::read_dir(folder).unwrap().flatten() {
                    let path = entry.path();
                    if entry.file_name().to_string_lossy().starts_with('.') {
                        continue;
                    }
                    if path.is_dir() {
                        walk(root, &path, out);
                    } else {
                        let path = path.strip_prefix(root).unwrap();
                        out.push(slashed(path));
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.0, &self.0, &mut out);
            out.sort();
            out
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    fn titles<'a>(nodes: impl Iterator<Item = &'a Node>) -> Vec<String> {
        nodes.map(|node| node.title().to_owned()).collect()
    }

    /// Keeps a page from being written until what this gives is dropped.
    #[cfg(unix)]
    fn lock(folder: &Folder, _: &str) -> impl Drop {
        use std::os::unix::fs::PermissionsExt;
        struct Lock(PathBuf);
        impl Drop for Lock {
            fn drop(&mut self) {
                fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700)).unwrap();
            }
        }
        fs::set_permissions(&folder.0, fs::Permissions::from_mode(0o500)).unwrap();
        Lock(folder.0.clone())
    }

    /// As another program does that has the file open for itself.
    #[cfg(windows)]
    fn lock(folder: &Folder, file: &str) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(folder.0.join(file))
            .unwrap()
    }

    #[test]
    fn what_could_not_be_saved_is_saved_later() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Page").unwrap();
        let words = [Block::paragraph("words")];
        let lock = lock(&folder, "Page.md");
        let first = workspace.save_blocks(&page, &words);
        let second = workspace.save_blocks(&page, &words);
        drop(lock);
        assert!(first.is_err() && second.is_err());
        workspace.save_blocks(&page, &words).unwrap();
        assert!(folder.open().markdown(&page).unwrap().contains("words"));
    }

    #[test]
    fn what_older_versions_left_goes_when_a_page_is_saved() {
        let folder = Folder::new();
        for (left, tidy) in [
            ("words\n\n<br>\n", "words"),
            (
                "*  words\n\n[[Page]]&#32;\n\nmore\n\n<br>\n\n<br>\n",
                "*  words\n\n[[Page]]\n\nmore",
            ),
            ("- ![](a.png)\n\n    <br>\n", "- ![](a.png)"),
            ("# words<br>\n", "# words"),
            ("one\n\n<br>\n\ntwo\n", "one\n\n\n\ntwo"),
            ("*one*\n\n<br>\n\n<br>\n<br>\n\n__two__\n", "*one*\n\n\n\n\n\n\n\n__two__"),
            ("- one\n\n<br>\n\n- two\n", "- one\n\n\n\n- two"),
            ("```\n<br>\n```\n", "```\n<br>\n```"),
            ("<br>\n", ""),
        ] {
            fs::write(folder.0.join("Page.md"), left).unwrap();
            let mut workspace = folder.open();
            let page = workspace.nodes().next().unwrap().row.id.clone();
            assert_eq!(
                workspace.markdown(&page).unwrap().trim_end(),
                left.trim_end()
            );
            workspace
                .update(&page, |node| node.look.icon = Some("📚".into()))
                .unwrap();
            assert_eq!(workspace.markdown(&page).unwrap().trim_end(), tidy);
        }
    }

    #[test]
    fn tags_for_empty_lines_go_from_all_pages_once() {
        let folder = Folder::new();
        let own = {
            let mut workspace = folder.open();
            let page = workspace.add_page(None, "Own").unwrap();
            workspace.save_blocks(&page, &[Block::paragraph("a")]).unwrap();
            page
        };
        let path = |name: &str| folder.0.join(name);
        let read = |name: &str| fs::read_to_string(path(name)).unwrap();
        let tagged = read("Own.md").replace("a\n", "a\n\n<br>\n\n[[Theirs]] and *b*\n");
        let theirs = "---\ntags: [x,  y]\nodd:   'yes'\n---\n*  a\n\n<br>\n\n| c<br>d |\n|---|\n";
        let code = "```\n<br>\n```\n";
        fs::create_dir_all(path("Sub")).unwrap();
        fs::write(path("Own.md"), &tagged).unwrap();
        fs::write(path("Sub/Theirs.md"), theirs).unwrap();
        fs::write(path("Code.md"), code).unwrap();
        let then = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        for name in ["Own.md", "Sub/Theirs.md"] {
            let file = fs::OpenOptions::new().write(true).open(path(name)).unwrap();
            file.set_modified(then).unwrap();
        }
        // As the version before left it, which knew nothing of this.
        let state = read(".quire/state.json").replace("\"plain_lines\": true", "\"plain_lines\": false");
        fs::write(path(".quire/state.json"), state).unwrap();

        let workspace = folder.open();
        assert_eq!(read("Own.md"), tagged.replace("<br>\n", "\n"));
        assert_eq!(read("Sub/Theirs.md"), theirs.replace("\n<br>\n", "\n\n"));
        assert_eq!(read("Code.md"), code);
        for name in ["Own.md", "Sub/Theirs.md"] {
            assert_eq!(fs::metadata(path(name)).unwrap().modified().unwrap(), then);
        }
        assert_eq!(workspace.blocks(&own).len(), 3);
        let kept: Vec<PathBuf> = fs::read_dir(path(".quire"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(kept[0].join("Own.md")).unwrap(), tagged);
        assert_eq!(fs::read_to_string(kept[0].join("Sub/Theirs.md")).unwrap(), theirs);
        assert!(!kept[0].join("Code.md").exists());

        // What comes from elsewhere later is left as it is, and so is a folder new to Quire.
        fs::write(path("Later.md"), "a\n\n<br>\n\nb\n").unwrap();
        folder.open();
        assert!(read("Later.md").contains("<br>"));
        fs::remove_dir_all(path(".quire")).unwrap();
        folder.open();
        assert!(read("Later.md").contains("<br>"));
    }

    #[test]
    fn a_column_at_the_end_keeps_a_line_only_if_it_has_nothing_else() {
        let column = || Block::new(BlockKind::Column { share: 1. }, "").indented(1);
        let words = |text: &str| Block::paragraph(text).indented(2);
        let list = Block::new(BlockKind::Columns, "");
        let mut blocks = vec![
            list,
            column(),
            words("one "),
            column(),
            words("two"),
            words(""),
        ];
        assert_eq!(block::written(&blocks).len(), 5);
        assert_eq!(block::written(&blocks)[2].text.as_str(), "one");
        blocks.remove(4);
        assert_eq!(block::written(&blocks).len(), 5);
    }

    #[test]
    fn empty_lines_at_the_end_of_a_page_are_not_written() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Page").unwrap();
        let [words, more, empty] = ["words", "more", ""].map(Block::paragraph);
        let blocks = [
            words.clone(),
            empty.clone(),
            more,
            empty.clone(),
            empty.clone(),
        ];
        workspace.save_blocks(&page, &blocks).unwrap();
        let written = folder.open().markdown(&page).unwrap();
        // Those in between are, as nothing else would say that they are there.
        assert_eq!(written.trim(), "words\n\n\n\nmore");
        assert_eq!(folder.open().blocks(&page).len(), 3);
        assert!(written.trim_end().ends_with("more"), "{written}");
        assert_eq!(workspace.exported(&page).unwrap(), "# Page\n\nwords\n\n\n\nmore\n");
        workspace
            .save_blocks(&page, &[words, empty.clone()])
            .unwrap();
        assert_eq!(folder.open().markdown(&page).unwrap().trim(), "words");
        workspace
            .save_blocks(&page, &[empty.clone(), empty])
            .unwrap();
        assert_eq!(folder.open().markdown(&page).unwrap().trim(), "");
    }

    #[test]
    fn the_place_of_a_cover_is_kept() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Page").unwrap();
        let database = workspace.add_database(None, "List").unwrap();
        for id in [&page, &database] {
            let change = |at| {
                move |node: &mut Node| {
                    node.look.cover = Some("Attachments/a.png".into());
                    node.look.cover_at = at;
                }
            };
            workspace.update(id, change(Some(20))).unwrap();
            assert_eq!(folder.open().node(id).unwrap().look.cover_at, Some(20));
            workspace.update(id, change(None)).unwrap();
            assert_eq!(folder.open().node(id).unwrap().look.cover_at, None);
        }
        for file in folder.files() {
            assert!(
                !fs::read_to_string(folder.0.join(&file))
                    .unwrap()
                    .contains(COVER_AT),
                "{file}"
            );
        }
    }

    #[test]
    fn a_file_made_elsewhere_keeps_its_id_from_one_opening_to_the_next() {
        let folder = Folder::new();
        fs::write(folder.0.join("Outside.md"), "hello").unwrap();
        let id = |workspace: &Workspace| workspace.nodes().next().unwrap().row.id.clone();
        let mut first = folder.open();
        assert_eq!(id(&first), id(&folder.open()));
        fs::write(folder.0.join("Outside.md"), "changed").unwrap();
        first.refresh().unwrap();
        assert_eq!(id(&first), id(&folder.open()));
        // Reading alone leaves the file as its maker wrote it.
        let text = fs::read_to_string(folder.0.join("Outside.md")).unwrap();
        assert_eq!(text, "changed");
    }

    #[test]
    fn lines_may_end_as_they_do_on_windows() {
        let source = "---\nicon: \"x\"\nWords: a\n---\n\n# Top\n\none\ntwo  \nthree\n\n- a\n  - b\n- [ ] c\n\n```rust\nx\n\ny\n```\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n> [!note] n\n> m\n\n$$\nx\n$$\n\nEnd\n";
        let read = |source: &str| {
            let folder = Folder::new();
            fs::write(folder.0.join("Page.md"), source).unwrap();
            let workspace = folder.open();
            let id = workspace.nodes().next().unwrap().row.id.clone();
            workspace
                .blocks(&id)
                .into_iter()
                .map(|block| format!("{:?} {:?}", block.kind, block.text))
                .collect::<Vec<_>>()
        };
        let plain = read(source);
        assert!(plain.len() > 8 && plain.iter().all(|block| !block.contains("\\r")));
        assert_eq!(read(&source.replace('\n', "\r\n")), plain);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_told_and_left_alone() {
        let folder = Folder::new();
        let order = |workspace: &Workspace, id: &str| -> Vec<String> {
            workspace.rows(id).map(|row| row.title.clone()).collect()
        };
        {
            let mut workspace = folder.open();
            let id = workspace.add_database(None, "List").unwrap();
            workspace.add_page(Some(&id), "z").unwrap();
            workspace.add_page(Some(&id), "a").unwrap();
            assert_eq!(order(&workspace, &id), ["z", "a"]);
            let file = folder.0.join("List.base");
            let whole = fs::read_to_string(&file).unwrap();
            fs::write(&file, "{").unwrap();
            workspace.refresh().unwrap();
            assert!(workspace.node(&id).is_none());
            fs::write(&file, whole).unwrap();
            workspace.refresh().unwrap();
            assert_eq!(order(&workspace, &id), ["z", "a"]);
        }
        fs::write(folder.0.join("Bad.base"), "{ not json").unwrap();
        fs::write(folder.0.join("Good.md"), "fine").unwrap();
        let mut workspace = folder.open();
        assert_eq!(workspace.unread().len(), 1);
        assert_eq!(workspace.unread()[0].0, Path::new("Bad.base"));
        // Nor does something new with its name take its place.
        workspace.add_database(None, "Bad").unwrap();
        let bad = fs::read_to_string(folder.0.join("Bad.base")).unwrap();
        assert_eq!(bad, "{ not json");
        fs::remove_file(folder.0.join("Bad.base")).unwrap();
        workspace.refresh().unwrap();
        assert!(workspace.unread().is_empty());
    }

    #[test]
    fn pages_are_files_in_folders_and_read_back() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let plans = workspace.add_page(None, "Plans").unwrap();
        let trip = workspace
            .add_page(Some(&plans), "Trip: Rome/Paris?")
            .unwrap();
        workspace
            .add_page(Some(&plans), "Trip: Rome/Paris?")
            .unwrap();
        workspace
            .save_blocks(&trip, &[Block::paragraph("Pack")])
            .unwrap();
        assert_eq!(
            folder.files(),
            [
                "Plans.md",
                "Plans/Trip- Rome-Paris- 2.md",
                "Plans/Trip- Rome-Paris-.md"
            ]
        );

        let again = folder.open();
        let node = again.node(&trip).unwrap();
        assert_eq!(node.title(), "Trip: Rome/Paris?");
        assert_eq!(node.parent.as_deref(), Some(plans.as_str()));
        assert_eq!(again.blocks(&trip)[0].text.as_str(), "Pack");
        assert_eq!(titles(again.ancestors(&trip).into_iter()), ["Plans"]);
    }

    #[test]
    fn databases_go_into_pages_but_not_into_databases() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Page").unwrap();
        let one = workspace.add_database(None, "One").unwrap();
        let two = workspace.add_database(None, "Two").unwrap();
        assert!(workspace.move_to(&two, Some(&one), 0).is_err());
        assert!(workspace.add_database(Some(&one), "Three").is_err());
        assert_eq!(folder.files(), ["One.base", "Page.md", "Two.base"]);
        workspace.move_to(&two, Some(&page), 0).unwrap();
        assert_eq!(folder.files(), ["One.base", "Page.md", "Page/Two.base"]);
        // One that is in there already, from elsewhere, comes out again.
        drop(workspace);
        fs::create_dir_all(folder.0.join("One")).unwrap();
        fs::rename(
            folder.0.join("Page/Two.base"),
            folder.0.join("One/Two.base"),
        )
        .unwrap();
        let mut workspace = folder.open();
        let two = workspace
            .nodes()
            .find(|node| node.title() == "Two")
            .unwrap()
            .row
            .id
            .clone();
        let one = workspace.node(&two).unwrap().parent.clone().unwrap();
        assert_eq!(workspace.node(&one).unwrap().title(), "One");
        workspace.move_to(&two, None, 0).unwrap();
        assert_eq!(folder.files(), ["One.base", "Page.md", "Two.base"]);
    }

    #[test]
    fn renaming_and_moving_take_what_is_inside_along() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let a = workspace.add_page(None, "A").unwrap();
        let b = workspace.add_page(Some(&a), "B").unwrap();
        let c = workspace.add_page(Some(&b), "C").unwrap();
        let d = workspace.add_page(None, "D").unwrap();
        workspace.rename(&a, "Alpha").unwrap();
        assert_eq!(
            folder.files(),
            ["Alpha.md", "Alpha/B.md", "Alpha/B/C.md", "D.md"]
        );
        workspace.move_to(&b, Some(&d), 0).unwrap();
        workspace
            .save_blocks(&c, &[Block::paragraph("hi")])
            .unwrap();
        assert_eq!(folder.files(), ["Alpha.md", "D.md", "D/B.md", "D/B/C.md"]);
        assert!(workspace.move_to(&d, Some(&c), 0).is_err());
        // Only the case differs, which is the same file on most Macs.
        workspace.rename(&d, "d").unwrap();
        assert_eq!(folder.open().node(&d).unwrap().title(), "d");
        assert_eq!(folder.open().ancestors(&c).len(), 2);
    }

    #[test]
    fn order_is_kept_and_new_files_join_at_the_end() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let ids: Vec<_> = ["One", "Two", "Three"]
            .map(|title| workspace.add_page(None, title).unwrap())
            .into();
        workspace.move_to(&ids[2], None, 0).unwrap();
        workspace.move_to(&ids[0], None, 3).unwrap();
        fs::write(folder.0.join("Added.md"), "# From elsewhere\n").unwrap();
        let again = folder.open();
        assert_eq!(
            titles(again.children(None)),
            ["Three", "Two", "One", "Added"]
        );
    }

    #[test]
    fn a_folder_of_plain_markdown_opens_without_touching_it() {
        let folder = Folder::new();
        fs::create_dir_all(folder.0.join("Notes/Deep")).unwrap();
        fs::write(
            folder.0.join("Notes/Deep/x.md"),
            "---\nmine: 1\n---\n\ntext\n",
        )
        .unwrap();
        fs::write(folder.0.join("picture.png"), "").unwrap();
        fs::create_dir_all(folder.0.join("Empty")).unwrap();
        let mut workspace = folder.open();
        assert_eq!(titles(workspace.children(None)), ["Notes"]);
        let page = workspace
            .nodes()
            .find(|node| node.title() == "x")
            .unwrap()
            .row
            .id
            .clone();
        let source = || fs::read_to_string(folder.0.join("Notes/Deep/x.md")).unwrap();
        assert_eq!(source(), "---\nmine: 1\n---\n\ntext\n");
        workspace
            .save_blocks(&page, &[Block::paragraph("new")])
            .unwrap();
        assert!(source().contains("mine: 1\n"));
        assert!(folder.open().node(&page).is_some());
    }

    #[test]
    fn rows_keep_values_through_renames_and_new_types() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let row = workspace.add_page(Some(&tasks), "Milk").unwrap();
        let mut ids = Vec::new();
        workspace
            .update_database(&tasks, |database| {
                ids.push(database.add_property("Cost", PropertyKind::Text));
                ids.push(database.add_property("icon", PropertyKind::Text));
                let options = vec![Choice::new("Soon", None)];
                ids.push(database.add_property("When", PropertyKind::Select { options }));
            })
            .unwrap();
        let text = |text: &str| Value::Text(text.into());
        workspace.set_value(&row, &ids[0], text("2.5")).unwrap();
        workspace
            .set_value(&row, &ids[1], text("not an icon"))
            .unwrap();
        workspace
            .set_value(&row, &ids[2], Value::Choice("Soon".into()))
            .unwrap();
        workspace
            .update_database(&tasks, |database| {
                // Swap two names, and turn text into a number.
                let format = NumberFormat::Euro;
                let cost = database.property_mut(&ids[0]).unwrap();
                cost.name = "When".into();
                cost.kind = PropertyKind::Number { format };
                database.property_mut(&ids[2]).unwrap().name = "Cost".into();
            })
            .unwrap();
        workspace
            .rename_choice(&tasks, &ids[2], "Soon", "Now")
            .unwrap();

        let again = folder.open();
        let node = again.node(&row).unwrap();
        assert_eq!(node.row.values[&ids[0]], Value::Number(2.5));
        assert_eq!(node.row.values[&ids[1]], text("not an icon"));
        assert_eq!(node.row.values[&ids[2]], Value::Choice("Now".into()));
        assert_eq!(node.look.icon, None);
        let source = fs::read_to_string(folder.0.join("Tasks/Milk.md")).unwrap();
        assert!(source.contains("\nWhen: 2.5\n"), "{source}");
        assert!(source.contains("\nCost: \"Now\"\n"), "{source}");
    }

    #[test]
    fn a_change_made_elsewhere_is_never_lost() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Shared").unwrap();
        let path = workspace.file(&page).unwrap();
        let theirs = fs::read_to_string(&path).unwrap() + "their words\n";
        fs::write(&path, &theirs).unwrap();
        workspace
            .save_blocks(&page, &[Block::paragraph("my words")])
            .unwrap();
        assert_eq!(folder.files().len(), 2);
        workspace.refresh().unwrap();
        let bodies: Vec<_> = workspace.nodes().map(|node| node.body.clone()).collect();
        assert!(bodies.iter().any(|body| body.contains("their words")));
        assert!(bodies.iter().any(|body| body.contains("my words")));
        // Both have the same id in their files, yet are two pages.
        assert_eq!(workspace.nodes().count(), 2);
    }

    #[test]
    fn refreshing_picks_up_edits_and_says_so() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Page").unwrap();
        assert!(!workspace.refresh().unwrap());
        let path = workspace.file(&page).unwrap();
        fs::write(&path, fs::read_to_string(&path).unwrap() + "more\n").unwrap();
        assert!(workspace.refresh().unwrap());
        assert_eq!(workspace.blocks(&page)[0].text.as_str(), "more");
    }

    #[test]
    fn the_trash_gives_back_all_that_went_in() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let a = workspace.add_page(None, "A").unwrap();
        let b = workspace.add_page(Some(&a), "B").unwrap();
        let c = workspace.add_page(Some(&b), "C").unwrap();
        workspace
            .save_blocks(&c, &[Block::paragraph("kept")])
            .unwrap();
        workspace.move_to_trash(&b).unwrap();
        assert_eq!(folder.files(), ["A.md"]);
        assert!(workspace.node(&c).is_none());
        // Its place has been taken since.
        workspace.add_page(Some(&a), "B").unwrap();
        let mut workspace = folder.open();
        workspace.restore(&b).unwrap();
        assert_eq!(folder.files(), ["A.md", "A/B 2.md", "A/B 2/C.md", "A/B.md"]);
        assert_eq!(folder.open().node(&b).unwrap().title(), "B");
        assert_eq!(workspace.blocks(&c)[0].text.as_str(), "kept");
        assert!(workspace.trash().is_empty());

        workspace.move_to_trash(&b).unwrap();
        workspace.move_to_trash(&a).unwrap();
        workspace.restore(&b).unwrap();
        assert_eq!(folder.files(), ["B.md", "B/C.md"]);
        workspace.erase(&a).unwrap();
        assert!(workspace.trash().is_empty());
        assert!(workspace.erase(&b).is_err());
    }

    #[test]
    fn a_copy_has_its_own_rows_and_links() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Page").unwrap();
        let inner = workspace.add_page(Some(&page), "Inner").unwrap();
        let link = BlockKind::Page { id: inner.clone() };
        workspace
            .save_blocks(&page, &[Block::new(link, "Inner")])
            .unwrap();
        workspace.add_page(None, "After").unwrap();
        let copy = workspace.duplicate(&page).unwrap();
        assert_eq!(
            titles(workspace.children(None)),
            ["Page", "Page copy", "After"]
        );
        let child = workspace
            .children(Some(&copy))
            .next()
            .unwrap()
            .row
            .id
            .clone();
        assert_ne!(child, inner);
        assert!(workspace.node(&copy).unwrap().body.contains(&child));
        assert_eq!(workspace.backlinks(&inner).len(), 1);
    }

    #[test]
    fn what_repeats_comes_round_once_it_is_done() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let (mut done, mut due) = (String::new(), String::new());
        workspace
            .update_database(&tasks, |data| {
                done = data.add_property("Done", PropertyKind::Checkbox);
                due = data.add_property("Due", PropertyKind::Date);
            })
            .unwrap();
        let day = |text: &str| Value::Date(DateRange::parse(text).unwrap());
        let bins = workspace.add_page(Some(&tasks), "Bins").unwrap();
        workspace.add_page(Some(&tasks), "Last").unwrap();
        workspace
            .update(&bins, |node| {
                node.body = "- [x] glass\n- [ ] paper\n".into()
            })
            .unwrap();
        workspace
            .set_value(&bins, &due, day("2999-01-31T18:00"))
            .unwrap();
        workspace.set_repeat(&bins, Repeat::parse("month")).unwrap();
        workspace
            .set_remind(&bins, Remind::parse("1 hour"))
            .unwrap();
        assert!(
            read(&folder, "Tasks/Bins.md")
                .contains("\nrepeat_every: \"month\"\nremind_before: \"1 hour\"\n")
        );

        let mut workspace = folder.open();
        assert_eq!(
            workspace.node(&bins).unwrap().row.repeat,
            Repeat::parse("1 month")
        );
        workspace
            .set_value(&bins, &done, Value::Checked(true))
            .unwrap();
        for workspace in [&workspace, &folder.open()] {
            let rows: Vec<&Row> = workspace.rows(&tasks).collect();
            assert_eq!(
                rows.iter()
                    .map(|row| row.title.as_str())
                    .collect::<Vec<_>>(),
                ["Bins", "Bins", "Last"]
            );
            assert!(workspace.is_done(&rows[0].id) && !workspace.is_done(&rows[1].id));
            assert_eq!(rows[0].values[&due], day("2999-01-31T18:00"));
            assert_eq!(rows[1].values[&due], day("2999-02-28T18:00"));
            assert_eq!(
                (rows[0].repeat, rows[1].repeat),
                (None, Repeat::parse("month"))
            );
            assert_eq!(rows[1].remind, Some(Remind::Before(60)));
            assert_eq!(
                workspace.node(&rows[1].id).unwrap().body,
                "- [ ] glass\n- [ ] paper\n"
            );
        }
        // Only getting done counts, and only once.
        workspace
            .set_value(&bins, &done, Value::Checked(false))
            .unwrap();
        workspace
            .set_value(&bins, &done, Value::Checked(true))
            .unwrap();
        assert_eq!(workspace.rows(&tasks).count(), 3);
    }

    #[test]
    fn a_reminder_on_a_day_of_its_own_is_kept_and_comes_round_as_well() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let (mut done, mut due) = (String::new(), String::new());
        workspace
            .update_database(&tasks, |data| {
                done = data.add_property("Done", PropertyKind::Checkbox);
                due = data.add_property("Due", PropertyKind::Date);
            })
            .unwrap();
        let bins = workspace.add_page(Some(&tasks), "Bins").unwrap();
        let day = Value::Date(DateRange::parse("2999-01-10").unwrap());
        workspace.set_value(&bins, &due, day).unwrap();
        workspace.set_repeat(&bins, Repeat::parse("week")).unwrap();
        workspace.set_remind(&bins, Remind::parse("1 day")).unwrap();
        let then = Remind::parse("2999-01-08T18:30");
        workspace.set_remind(&bins, then).unwrap();
        let file = read(&folder, "Tasks/Bins.md");
        assert!(
            file.contains("\nremind_at: \"2999-01-08T18:30\"\n") && !file.contains("remind_before")
        );

        let mut workspace = folder.open();
        assert_eq!(workspace.node(&bins).unwrap().row.remind, then);
        workspace
            .set_value(&bins, &done, Value::Checked(true))
            .unwrap();
        let next = workspace
            .rows(&tasks)
            .find(|row| row.id != bins)
            .unwrap()
            .clone();
        assert_eq!(next.remind, Remind::parse("2999-01-15T18:30"));
        workspace.set_remind(&next.id, None).unwrap();
        assert_eq!(folder.open().node(&next.id).unwrap().row.remind, None);
    }

    #[test]
    fn templates_make_pages_and_are_no_rows_themselves() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let plan = workspace.add_page(None, "Plan").unwrap();
        workspace.add_page(Some(&plan), "Inside").unwrap();
        workspace
            .update(&plan, |node| node.body = "Words\n".into())
            .unwrap();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let mut note = String::new();
        workspace
            .update_database(&tasks, |data| {
                note = data.add_property("Note", PropertyKind::Text)
            })
            .unwrap();
        let usual = workspace.add_page(Some(&tasks), "Usual").unwrap();
        workspace
            .set_value(&usual, &note, Value::Text("hello".into()))
            .unwrap();
        workspace.set_template(&plan, true).unwrap();
        workspace.set_template(&usual, true).unwrap();

        let mut workspace = folder.open();
        assert_eq!(titles(workspace.templates(None).into_iter()), ["Plan"]);
        assert_eq!(
            titles(workspace.templates(Some(&tasks)).into_iter()),
            ["Usual"]
        );
        assert_eq!(workspace.rows(&tasks).count(), 0);
        let made = workspace.make_from(&plan).unwrap();
        assert_eq!(workspace.node(&made).unwrap().body, "Words\n");
        assert_eq!(titles(workspace.children(Some(&made))), ["Inside"]);
        let row = workspace.make_from(&usual).unwrap();
        let rows: Vec<&Row> = workspace.rows(&tasks).collect();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].id.as_str(), rows[0].title.as_str()),
            (row.as_str(), "Usual")
        );
        assert_eq!(rows[0].values[&note], Value::Text("hello".into()));
        // A property that is gone is gone from templates too.
        workspace
            .update_database(&tasks, |data| {
                data.properties.retain(|property| property.id != note)
            })
            .unwrap();
        assert!(!read(&folder, "Tasks/Usual.md").contains("Note"));
        // One in the bin makes nothing, and is one again when it is back.
        workspace.move_to_trash(&plan).unwrap();
        assert!(workspace.templates(None).is_empty());
        workspace.restore(&plan).unwrap();
        assert_eq!(workspace.templates(None).len(), 1);
    }

    #[test]
    fn search_wants_every_word_and_prefers_titles() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let title = workspace.add_page(None, "Rome trip").unwrap();
        let body = workspace.add_page(None, "Diary").unwrap();
        let text = Block::paragraph("İstanbul first, then the trip to ROME by train");
        workspace.save_blocks(&body, &[text]).unwrap();
        workspace.add_page(None, "Rome").unwrap();
        let hits = workspace.search("trip rome", 50);
        let ids: Vec<_> = hits.iter().map(|hit| hit.id.clone()).collect();
        assert_eq!(ids, [title, body]);
        assert_eq!(hits[0].excerpt, "");
        assert!(hits[1].excerpt.contains("trip to ROME"));
        assert_eq!(workspace.search("trip rome", 1).len(), 1);
        assert!(workspace.search("  ", 50).is_empty());
    }

    #[test]
    fn attachments_are_called_by_when_and_where_they_were_added() {
        let folder = Folder::new();
        let workspace = folder.open();
        let paths: Vec<_> = [b"1", b"2", b"3"]
            .map(|bytes| workspace.attach_bytes("png", bytes, "ab12").unwrap())
            .into();
        for (path, bytes) in paths.iter().zip([b"1", b"2", b"3"]) {
            assert_eq!(fs::read(folder.0.join(path)).unwrap(), bytes);
            // Such as `2026-12-28-140533_ab12.png`.
            let name = path.strip_prefix("Attachments/").unwrap();
            let (when, rest) = name.split_once('_').unwrap();
            assert!(
                when.len() == 17 && when.bytes().all(|b| b == b'-' || b.is_ascii_digit()),
                "{name}"
            );
            assert!(rest.starts_with("ab12") && rest.ends_with(".png"), "{name}");
        }
        let plain = folder.0.join("LICENSE");
        fs::write(&plain, "x").unwrap();
        assert!(workspace.attach(&plain, "ab12").unwrap().ends_with("_ab12"));
    }

    /// What nothing uses in this workspace.
    fn unused(workspace: &Workspace) -> Vec<String> {
        let found = workspace.look_for_unused(Vec::new()).run().unwrap();
        found.files.iter().map(|path| slashed(path)).collect()
    }

    #[test]
    fn what_anything_names_is_in_use() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let page = workspace.add_page(None, "Trip").unwrap();
        let gone = workspace.add_page(None, "Gone").unwrap();
        let ways = ["a.png", "b.png", "c.png", "d.pdf", "e.png", "f.png", "g h.png", "i.png"];
        for name in ways.iter().chain(&["old.png", "in/old.png", "LICENSE", "note.md", ".hidden"]) {
            write(&folder, &format!("Attachments/{name}"), "12345");
        }
        workspace
            .update(&page, |node| {
                node.look.icon = Some("Attachments/a.png".into());
                node.look.cover = Some("Attachments/b.png".into());
                node.body = "![](Attachments/c.png)\n\n[d](Attachments/d.pdf)".into();
            })
            .unwrap();
        // In the trash, in something that makes no sense, in a drawing, and in a page that was made elsewhere.
        workspace.update(&gone, |node| node.body = "![](Attachments/e.png)".into()).unwrap();
        workspace.move_to_trash(&gone).unwrap();
        write(&folder, "Broken.base", "[: Attachments/f.png");
        write(&folder, "Plan.canvas", r#"{"nodes":[{"file":"Attachments/g h.png"}]}"#);
        write(&folder, "Trip/Else.md", "![[i.png]]");
        workspace.refresh().unwrap();
        assert_eq!(unused(&workspace), ["LICENSE", "in/old.png", "old.png"]);
        // What was thrown out does not keep anything, nor is it found again.
        let found = workspace.look_for_unused(vec!["Attachments/LICENSE".into()]).run().unwrap();
        assert_eq!(found.summary(), "2 files, 10 bytes");
        workspace.throw_out(&found.files).unwrap();
        assert_eq!(unused(&workspace), ["LICENSE"]);
        // Obsidian remembers what was open last. The rest of the vault can use what is in here.
        let (outer, inner) = (Folder::new(), "Quire/Attachments");
        for name in ["x.png", "y.png", "z.png"] {
            write(&outer, &format!("{inner}/{name}"), "1");
        }
        write(&outer, ".obsidian/workspace.json", "[\"Quire/Attachments/x.png\"]");
        write(&outer, ".obsidian/plugins/home/data.json", "\"Quire/Attachments/y.png\"");
        write(&outer, "Diary.md", "![[z.png]]");
        let workspace = Workspace::open(outer.0.join("Quire")).unwrap();
        assert_eq!(unused(&workspace), ["x.png"]);
    }

    #[test]
    fn nothing_is_called_unused_while_a_page_is_away() {
        let folder = Folder::new();
        write(&folder, "Attachments/a.png", "1");
        write(&folder, ".Trip.md.icloud", "");
        let workspace = folder.open();
        let error = workspace.look_for_unused(Vec::new()).run().unwrap_err();
        assert!(error.to_string().contains("Trip.md"), "{error}");
        fs::remove_file(folder.0.join(".Trip.md.icloud")).unwrap();
        write(&folder, ".b.png.icloud", "");
        assert_eq!(unused(&workspace), ["a.png"]);
    }

    #[test]
    fn unused_attachments_come_back_from_the_trash() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let files = ["Attachments/a.png", "Attachments/in/b.png"];
        for file in files {
            write(&folder, file, file);
        }
        let found = workspace.look_for_unused(Vec::new()).run().unwrap();
        workspace.throw_out(&found.files).unwrap();
        assert_eq!(folder.files(), [""; 0]);
        // It is still known after a restart.
        let mut workspace = folder.open();
        let entry = workspace.trash()[0].clone();
        assert_eq!((entry.title.as_str(), entry.attachments), ("2 Unused Attachments", true));
        write(&folder, files[0], "new");
        workspace.restore(&entry.id).unwrap();
        assert!(workspace.trash().is_empty());
        assert_eq!(folder.files(), ["Attachments/a-2.png", files[0], files[1]]);
        assert_eq!(read(&folder, files[0]), "new");
        assert_eq!(read(&folder, "Attachments/a-2.png"), files[0]);
        // Deleting it for good leaves nothing.
        let found = workspace.look_for_unused(Vec::new()).run().unwrap();
        workspace.throw_out(&found.files).unwrap();
        let id = workspace.trash()[0].id.clone();
        workspace.erase(&id).unwrap();
        assert!(!workspace.trash_folder().join(&id).exists() && folder.files().is_empty());
    }

    #[test]
    fn a_file_in_a_cell_keeps_its_name() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let list = workspace.add_database(None, "List").unwrap();
        workspace
            .update_database(&list, |database| {
                database
                    .properties
                    .push(Property::new("f", "Papers", PropertyKind::Files));
            })
            .unwrap();
        let row = workspace.add_row(&list, None, "A").unwrap();
        let source = workspace.attach_bytes("pdf", b"1", &row).unwrap();
        let value = Value::Files(vec![
            format!("{source}|My trip.pdf"),
            "https://a.b/c|d".into(),
        ]);
        workspace
            .set_value_in(&list, &row, "f", value.clone())
            .unwrap();
        let text = read(&folder, "List/A.md");
        assert!(
            text.contains(&format!("[[{source}|My trip.pdf]]")),
            "{text}"
        );
        assert_eq!(folder.open().node(&row).unwrap().row.values["f"], value);
        assert_eq!(value.plain(), "My trip.pdf, c|d");
    }

    #[test]
    fn a_column_keeps_the_icon_chosen_for_it() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let list = workspace.add_database(None, "List").unwrap();
        workspace
            .update_database(&list, |database| {
                assert_eq!(database.properties[0].symbol(), "textformat");
                database.properties[0].icon = Some("symbol:book".into());
            })
            .unwrap();
        let workspace = folder.open();
        assert_eq!(
            workspace.database(&list).unwrap().properties[0].symbol(),
            "book"
        );
    }

    fn write(folder: &Folder, path: &str, text: &str) {
        let path = folder.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(folder: &Folder, path: &str) -> String {
        fs::read_to_string(folder.0.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
    }

    fn id(workspace: &Workspace, title: &str) -> String {
        let mut nodes = workspace.nodes();
        let found = nodes.find(|node| node.title() == title);
        found.unwrap_or_else(|| panic!("no {title}")).row.id.clone()
    }

    #[test]
    fn links_are_by_name_in_files_and_follow_what_they_lead_to() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let home = workspace.add_page(None, "Home").unwrap();
        let trip = workspace.add_page(Some(&home), "Trip").unwrap();
        let link = |id: &str, text: &str| {
            let link = Some(format!("page:{id}"));
            let mut out = RichText::from("to ");
            out.push_str(
                text,
                crate::text::Style {
                    link,
                    ..Default::default()
                },
            );
            Block::paragraph(out)
        };
        let page = Block::new(BlockKind::Page { id: trip.clone() }, "Trip");
        workspace
            .save_blocks(
                &home,
                &[page.clone(), link(&trip, "Trip"), link(&trip, "there")],
            )
            .unwrap();
        let body = |folder: &Folder| {
            read(folder, "Home.md")
                .split("---\n\n")
                .nth(1)
                .unwrap()
                .to_owned()
        };
        assert_eq!(
            body(&folder),
            "[[Trip]]\n\nto [[Trip]]\n\nto [[Trip|there]]\n"
        );
        let same = folder.open();
        assert!(same.blocks(&home)[0].same_as(&page));
        assert_eq!(same.backlinks(&trip).len(), 1);

        workspace.rename(&trip, "Rome: 2027").unwrap();
        assert_eq!(
            body(&folder),
            "[[Rome- 2027|Rome: 2027]]\n\nto [[Rome- 2027|Rome: 2027]]\n\nto [[Rome- 2027|there]]\n"
        );
        assert_eq!(workspace.blocks(&home)[1].text.as_str(), "to Rome: 2027");
        workspace.rename(&trip, "Rome").unwrap();
        assert_eq!(
            body(&folder),
            "[[Rome]]\n\nto [[Rome]]\n\nto [[Rome|there]]\n"
        );
        // Another page takes the short name, so the long one is needed.
        let other = workspace.add_page(None, "Other").unwrap();
        let double = workspace.add_page(Some(&other), "Rome").unwrap();
        workspace
            .save_blocks(&other, &[link(&trip, "a"), link(&double, "b")])
            .unwrap();
        for workspace in [&workspace, &folder.open()] {
            let links = |id: &str| -> Vec<_> {
                let blocks = workspace.blocks(id);
                blocks
                    .iter()
                    .filter_map(|block| block.text.runs().get(1)?.style.link.clone())
                    .collect()
            };
            assert_eq!(
                links(&other),
                [format!("page:{trip}"), format!("page:{double}")]
            );
            assert_eq!(links(&home), vec![format!("page:{trip}"); 2]);
        }
        // Into the trash and back.
        workspace.move_to_trash(&trip).unwrap();
        assert!(!body(&folder).contains("page:"), "{}", body(&folder));
        workspace.restore(&trip).unwrap();
        assert_eq!(workspace.backlinks(&trip).len(), 2);
        assert!(!workspace.refresh().unwrap());
    }

    #[test]
    fn a_note_made_in_obsidian_keeps_its_look() {
        let folder = Folder::new();
        let source = "---\ntitle: Something\naliases:\n  - S\nicon: LiHome\n---\n# Top\n* one [[Two|2]]\n* [[Not yet]]\n\n> [!warning]- Careful\n> - a ==b==\n\nEnd ![[pic.png|200]] #tag ^x\n";
        write(&folder, "Note.md", source);
        write(&folder, "Sub/Two.md", "[[Note#Top]] and ![[Note]]\n");
        write(&folder, "Files/pic.png", "");
        write(&folder, ".obsidian/app.json", "{}");
        let mut workspace = folder.open();
        let note = id(&workspace, "Something");
        assert_eq!(workspace.backlinks(&note).len(), 1);
        assert_eq!(workspace.node(&note).unwrap().look.icon, None);
        // Nothing is written by reading, nor by saving what is the same.
        let blocks = workspace.blocks(&note);
        workspace.save_blocks(&note, &blocks).unwrap();
        assert_eq!(read(&folder, "Note.md"), source);
        let mut blocks = workspace.blocks(&note);
        blocks[1].text.push_str("!", crate::text::Style::default());
        workspace.save_blocks(&note, &blocks).unwrap();
        assert_eq!(
            read(&folder, "Note.md"),
            source.replace("* one [[Two|2]]", "- one [[Two|2]]!")
        );
        // A page made for a link that led nowhere.
        workspace.add_page(None, "Not yet").unwrap();
        let blocks = workspace.blocks(&note);
        let link = blocks[2].text.runs()[0].style.link.clone().unwrap();
        assert_eq!(
            links::page_of(&link),
            Some(id(&workspace, "Not yet").as_str())
        );
        workspace.rename(&note, "Better").unwrap();
        assert_eq!(
            read(&folder, "Sub/Two.md"),
            "[[Better#Top]] and ![[Better]]\n"
        );
        assert!(
            read(&folder, "Better.md")
                .starts_with("---\naliases:\n  - S\nicon: LiHome\n---\n# Top\n")
        );
    }

    #[test]
    fn what_was_written_from_here_need_not_be_read_again() {
        use crate::watch::Sight;

        let folder = Folder::new();
        write(&folder, "One.md", "words\n");
        write(&folder, "Two.md", "---\nstatus: open\n---\nsee [[One]]\n");
        write(
            &folder,
            "All.base",
            "filters:\n  and:\n  - status\nviews:\n- type: table\n  name: All\n  order: [file.name, status]\n",
        );
        let mut workspace = folder.open();
        let (one, two) = (id(&workspace, "One"), id(&workspace, "Two"));
        let mut before = Sight::of(&folder.0);
        let mut change = || {
            let now = Sight::of(&folder.0);
            let change = now.since(&before, &folder.0);
            before = now;
            change
        };
        assert_eq!(change(), None);

        // Written from here.
        workspace
            .save_blocks(&two, &[Block::paragraph("other words, and more")])
            .unwrap();
        let own = change().unwrap();
        assert!(matches!(&own, Change::Pages(pages) if pages.len() == 1));
        assert!(workspace.knows(&own));
        assert!(!workspace.refresh().unwrap());

        // What Obsidian says of properties counts too, although it is in a hidden folder.
        fs::create_dir(folder.0.join(".obsidian")).unwrap();
        write(&folder, ".obsidian/types.json", "{}");
        assert_eq!(change(), Some(Change::More));
        assert_eq!(change(), None);

        // Written elsewhere, also when that is a page that was just written from here.
        write(&folder, "Two.md", "---\nstatus: open\n---\nfrom Obsidian\n");
        assert!(!workspace.knows(&change().unwrap()));
        assert!(workspace.refresh().unwrap());
        workspace
            .save_blocks(&one, &[Block::paragraph("mine")])
            .unwrap();
        write(
            &folder,
            "Two.md",
            "---\nstatus: open\n---\nfrom Obsidian again\n",
        );
        assert!(!workspace.knows(&change().unwrap()));
        assert!(workspace.refresh().unwrap());
        assert_eq!(workspace.blocks(&one)[0].text.as_str(), "mine");

        // It was the only one with a status, so the column is of another kind now.
        let status = workspace
            .node(&id(&workspace, "All"))
            .unwrap()
            .database
            .as_ref()
            .unwrap();
        let status = status
            .properties
            .iter()
            .find(|property| property.name == "status")
            .unwrap()
            .id
            .clone();
        workspace
            .set_value_in(&id(&workspace, "All"), &two, &status, Value::Empty)
            .unwrap();
        let known = workspace.knows(&change().unwrap());
        assert_eq!(known, !workspace.refresh().unwrap());

        // Files that come, go or are no pages.
        workspace.add_page(None, "Three").unwrap();
        assert_eq!(change(), Some(Change::More));
        fs::remove_file(folder.0.join("One.md")).unwrap();
        assert_eq!(change(), Some(Change::More));
        write(&folder, "All.base", "views: []\n");
        assert_eq!(change(), Some(Change::More));
        assert!(!workspace.knows(&Change::More));
    }

    #[test]
    fn a_base_made_in_obsidian_opens_as_a_database() {
        let folder = Folder::new();
        write(
            &folder,
            ".obsidian/types.json",
            "{\"types\":{\"Due\":\"date\"}}",
        );
        write(
            &folder,
            "Work/Projects/Boat.md",
            "---\nstatus: Open\nCost: 12.5\nTags: [a, b]\nOwner: \"[[Ann]]\"\nPaid: true\n---\nText\n",
        );
        write(
            &folder,
            "Work/Projects/Shed.md",
            "---\nstatus: Closed\nCost: 3\nTags:\n  - b\n---\n",
        );
        write(&folder, "Ann.md", "");
        let base = "\
filters:
  and:
    - file.inFolder(\"Work/Projects\")
    - Cost > 1
formulas:
  Twice: Cost * 2
  Shout: file.name.lower() + \"!\"
properties:
  file.name:
    displayName: Project
  note.Cost:
    displayName: Price
views:
  - type: kanban
    name: By Status
    order: [file.name, Cost, file.size, formula.Twice]
    groupBy:
      property: status
      direction: DESC
  - type: table
    name: Big
    filters:
      or:
        - Tags.containsAny(\"a\", \"z\")
        - Due == today()
        - status != \"Open\"
    order:
      - Tags
      - file.name
      - Due
      - formula.Shout
      - Paid
      - Owner
    sort:
      - property: file.mtime
        direction: DESC
      - property: Cost
        direction: DESC
    limit: 5
    columnSize:
      note.Tags: 120
  - type: map
    name: Map
    zoom: 3
note: mine
";
        write(&folder, "Bases/Projects.base", base);
        write(
            &folder,
            "Bases/All.base",
            "views:\n  - type: table\n    name: All\n",
        );
        let mut workspace = folder.open();
        assert!(workspace.unread().is_empty(), "{:?}", workspace.unread());
        // One without filters shows every file there is, and has no folder of its own.
        let all: Vec<&str> = workspace
            .rows(&id(&workspace, "All"))
            .map(|row| row.title.as_str())
            .collect();
        assert_eq!(all, ["All", "Ann", "Boat", "Projects", "Shed"]);
        let projects = id(&workspace, "Projects");
        let mut rows: Vec<_> = workspace
            .rows(&projects)
            .map(|row| row.title.clone())
            .collect();
        rows.sort();
        assert_eq!(rows, ["Boat", "Shed"]);
        assert_eq!(titles(workspace.children(None)), ["Ann", "Bases", "Work"]);
        assert_eq!(
            titles(workspace.children(Some(&id(&workspace, "Bases")))),
            ["All", "Projects"]
        );
        let database = workspace.database(&projects).unwrap().clone();
        let kinds: Vec<(&str, &str)> = database
            .properties
            .iter()
            .map(|p| (p.name.as_str(), p.kind.label()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("Project", "Title"),
                ("Twice", "Formula"),
                ("Shout", "Formula"),
                ("File Size", "File Information"),
                ("File Modified", "File Information"),
                ("Cost", "Number"),
                ("status", "Select"),
                ("Tags", "Multi-Select"),
                ("Due", "Date"),
                ("Paid", "Checkbox"),
                ("Owner", "Text"),
            ]
        );
        use crate::database::{Filter, Layout, Test};
        let find = |name: &str| {
            database
                .properties
                .iter()
                .find(|p| p.name == name)
                .unwrap()
                .id
                .clone()
        };
        let rule = |name: &str, test, operand: &str| Filter::Rule {
            property: find(name),
            test,
            operand: operand.into(),
        };
        assert_eq!(
            database.filter,
            Filter::All(vec![rule("Cost", Test::Greater, "1")])
        );
        let layouts: Vec<Layout> = database.views.iter().map(|view| view.layout).collect();
        assert_eq!(layouts, [Layout::Board, Layout::Table, Layout::Table]);
        let big = &database.views[1];
        assert_eq!(
            big.filter,
            Filter::Any(vec![
                rule("Tags", Test::Contains, "a\nz"),
                rule("Due", Test::Is, "today"),
                rule("status", Test::IsNot, "Open"),
            ])
        );
        let shown: Vec<&str> = database.shown(big).map(|p| p.name.as_str()).collect();
        assert_eq!(shown, ["Project", "Tags", "Due", "Shout", "Paid", "Owner"]);
        let today = Stamp::today().date;
        let order = |workspace: &Workspace| -> Vec<String> {
            let database = workspace.database(&projects).unwrap();
            let rows = database.arrange(
                workspace,
                &database.views[1],
                workspace.rows(&projects),
                today,
            );
            rows.iter().map(|row| row.title.clone()).collect()
        };
        assert_eq!(order(&workspace), ["Boat", "Shed"]);
        assert_eq!(read(&folder, "Bases/Projects.base"), base);

        // A change here leaves all the rest as it was.
        let cost = find("Cost");
        workspace
            .update_database(&projects, |database| {
                let sorts = &mut database.views[1].sorts;
                sorts.remove(0);
                sorts[0].descending = false;
            })
            .unwrap();
        assert_eq!(order(&workspace), ["Shed", "Boat"]);
        let parse = |text: &str| -> Json { serde_yaml_ng::from_str(text).unwrap() };
        let (mut now, was) = (parse(&read(&folder, "Bases/Projects.base")), parse(base));
        assert!(now.as_object_mut().unwrap().remove("quire").is_some());
        assert_eq!(
            now["views"][1]["sort"],
            json!([{ "property": "Cost", "direction": "ASC" }])
        );
        now["views"][1]["sort"] = was["views"][1]["sort"].clone();
        now.as_object_mut().unwrap().remove("newItemFolder");
        now["views"][0]
            .as_object_mut()
            .unwrap()
            .remove("groupOrder");
        now["views"][2].as_object_mut().unwrap().remove("order");
        assert_eq!(now, was);
        // Rows made elsewhere get only what was set.
        let shed = id(&workspace, "Shed");
        workspace
            .set_value(&shed, &cost, Value::Number(4.))
            .unwrap();
        assert_eq!(
            read(&folder, "Work/Projects/Shed.md"),
            "---\nstatus: Closed\nCost: 4\nTags:\n  - b\n---\n"
        );
        let again = folder.open();
        assert_eq!(again.rows(&projects).count(), 2);
        assert_eq!(
            again.database(&projects).unwrap().properties,
            database.properties
        );
    }

    #[test]
    fn a_base_gathers_notes_from_anywhere() {
        use crate::database::Filter;
        let folder = Folder::new();
        write(&folder, ".obsidian/app.json", "{}");
        write(
            &folder,
            "Books/Dune.md",
            "---\ntags: [book]\nrating: 4\nstatus: reading\n---\n[[Emma]]\n",
        );
        write(
            &folder,
            "Books/Old/Emma.md",
            "---\nrating: 5\n---\nSome #book text\n",
        );
        write(&folder, "Loose.md", "See [[Dune]] and [[Emma]].\n");
        write(&folder, "pic.png", "");
        let base = "\
filters:
  and:
    - file.hasTag(\"book\")
properties:
  rating:
    displayName: Stars
views:
  - type: table
    name: All
    order: [file.name, rating, status, file.folder]
  - type: table
    name: This
    filters: file.hasLink(this.file)
";
        write(&folder, "Books.base", base);
        write(&folder, "Books.md", "About them\n");
        let mut workspace = folder.open();
        let books = workspace
            .nodes()
            .find(|node| node.is_database())
            .unwrap()
            .row
            .id
            .clone();
        let shown = |workspace: &Workspace, view: usize, host: &str| -> Vec<String> {
            let database = workspace.database(&books).unwrap();
            let here = workspace.seen_from(host);
            let rows = workspace.rows(&books);
            let rows = database.arrange(&here, &database.views[view], rows, Stamp::today().date);
            rows.iter().map(|row| row.title.clone()).collect()
        };
        assert_eq!(shown(&workspace, 0, &books), ["Dune", "Emma"]);
        assert!(shown(&workspace, 1, &books).is_empty());
        assert_eq!(shown(&workspace, 1, &id(&workspace, "Emma")), ["Dune"]);
        // The folder with its name is that of the page beside it, and what is in there is shown.
        assert_eq!(
            titles(workspace.children(None)),
            ["Books", "Books", "Loose"]
        );
        let database = workspace.database(&books).unwrap();
        let stars = database
            .properties
            .iter()
            .find(|one| one.name == "rating")
            .unwrap();
        assert_eq!(database.label(stars), "Stars");
        let (stars, dune) = (stars.id.clone(), id(&workspace, "Dune"));
        assert_eq!(
            workspace.row_in(&books, &dune).unwrap().values[&stars],
            Value::Number(4.)
        );

        // A value is set in the note, which stays as it was otherwise and gets no id.
        workspace
            .set_value_in(&books, &dune, &stars, Value::Number(3.))
            .unwrap();
        let text = read(&folder, "Books/Dune.md");
        assert_eq!(
            text,
            "---\ntags: [book]\nrating: 3\nstatus: reading\n---\n[[Emma]]\n"
        );
        assert_eq!(
            workspace.row_in(&books, &dune).unwrap().values[&stars],
            Value::Number(3.)
        );
        // Another name for a property, or none of it, is a matter of the base alone.
        workspace
            .update_database(&books, |database| {
                database.property_mut(&stars).unwrap().name = "Marks".into();
            })
            .unwrap();
        let parse = |text: &str| -> Json { serde_yaml_ng::from_str(text).unwrap() };
        let now = parse(&read(&folder, "Books.base"));
        assert_eq!(now["properties"]["rating"]["displayName"], "Marks");
        assert_eq!(now["filters"], parse(base)["filters"]);
        assert_eq!(now["views"][1], parse(base)["views"][1]);
        assert_eq!(now["views"][0], parse(base)["views"][0]);
        workspace
            .update_database(&books, |database| database.remove_property(&stars))
            .unwrap();
        assert_eq!(read(&folder, "Books/Dune.md"), text);
        let mut workspace = folder.open();
        assert!(workspace.node(&books).unwrap().gathers());
        assert_eq!(shown(&workspace, 0, &books), ["Dune", "Emma"]);

        // Nothing can be put into it, but a new note is one that it shows.
        assert!(workspace.move_to(&dune, Some(&books), 0).is_err());
        let new = workspace.add_row(&books, None, "Ulysses").unwrap();
        assert_eq!(workspace.node(&new).unwrap().parent, None);
        assert_eq!(shown(&workspace, 0, &books), ["Dune", "Emma", "Ulysses"]);
        workspace
            .update_database(&books, |database| {
                let inside = Filter::Expression("file.inFolder(\"Books/New\")".into());
                database.filter = Filter::All(vec![inside]);
            })
            .unwrap();
        assert!(shown(&workspace, 0, &books).is_empty());
        workspace.add_row(&books, None, "Iliad").unwrap();
        assert!(folder.files().contains(&"Books/New/Iliad.md".to_owned()));
        assert_eq!(shown(&workspace, 0, &books), ["Iliad"]);
        // And neither does it take along what it shows.
        workspace.rename(&books, "Library").unwrap();
        workspace.move_to_trash(&books).unwrap();
        assert!(folder.files().contains(&"Books/Dune.md".to_owned()));
        workspace.restore(&books).unwrap();
        assert_eq!(shown(&workspace, 0, &books), ["Iliad"]);
    }

    #[test]
    fn queries_in_pages_find_notes() {
        let folder = Folder::new();
        write(
            &folder,
            "Books/Dune.md",
            "---\nrating: 4\nRead On: 2026-01-05\n---\n#book\n",
        );
        write(
            &folder,
            "Books/Emma.md",
            "---\nrating: 5\n---\n[[Page]] #book\n",
        );
        write(
            &folder,
            "Page.md",
            "```sqlseal\nSELECT * FROM files WHERE rating > 4\n```\n",
        );
        let mut workspace = folder.open();
        let page = id(&workspace, "Page");
        let names = |workspace: &Workspace, id: &str| {
            let (columns, rows) = crate::html::records(workspace, id, None);
            let columns: Vec<&str> = columns.iter().map(|one| one.name.as_str()).collect();
            let rows: Vec<&str> = rows.iter().map(|row| row.title.as_str()).collect();
            format!("{}: {}", columns.join(" "), rows.join(" "))
        };
        let mut ask = |language: &str, source: &str| {
            workspace
                .set_inline("q", &page, language, source)
                .map(|()| names(&workspace, "q"))
        };
        assert_eq!(
            ask("dataview", "TABLE rating FROM #book SORT rating DESC").unwrap(),
            "Name rating: Emma Dune"
        );
        assert_eq!(
            ask(
                "sqlseal",
                "select * from files where read_on < '2026-02-01'"
            )
            .unwrap(),
            "Name rating Read On: Dune"
        );
        assert_eq!(
            ask("base", "filters: file.hasTag(\"book\")").unwrap(),
            "Name: Dune Emma"
        );
        assert!(ask("dataview", "CALENDAR").is_err());
        assert!(workspace.node("q").is_none());
        let html = crate::html::body(&workspace, &page);
        assert!(
            html.contains("Emma") && !html.contains("Dune") && !html.contains("SELECT"),
            "{html}"
        );

        // What is changed about a base in a page goes into its text, and into no file.
        let source = "filters: file.hasTag(\"book\")\nviews:\n  - type: table\n    name: All\n    order: [file.name, rating]";
        workspace.set_inline("q", &page, "base", source).unwrap();
        let before = folder.files();
        workspace
            .update_database("q", |database| {
                let property = database.properties[1].id.clone();
                database.views[0].sorts = vec![crate::database::Sort {
                    property,
                    descending: true,
                }];
            })
            .unwrap();
        assert_eq!(names(&workspace, "q"), "Name rating: Emma Dune");
        let text = workspace.inline_source("q").unwrap();
        assert!(text.contains("DESC") && !text.contains("quire"), "{text}");
        let dune = id(&workspace, "Dune");
        let rating = workspace.database("q").unwrap().properties[1].id.clone();
        workspace
            .set_value_in("q", &dune, &rating, Value::Number(9.))
            .unwrap();
        assert_eq!(names(&workspace, "q"), "Name rating: Dune Emma");
        assert_eq!(
            read(&folder, "Books/Dune.md"),
            "---\nrating: 9\nRead On: 2026-01-05\n---\n#book\n"
        );
        write(&folder, "Books/New.md", "---\nrating: 7\n---\n#book\n");
        workspace.refresh().unwrap();
        assert_eq!(names(&workspace, "q"), "Name rating: Dune New Emma");
        assert_eq!(folder.files().len(), before.len() + 1);
        workspace
            .set_inline("q", &page, "dataview", "LIST")
            .unwrap();
        assert!(workspace.update_database("q", |_| {}).is_err());
    }

    #[test]
    fn a_query_finds_tasks_and_ticks_them_off() {
        let folder = Folder::new();
        write(
            &folder,
            "Work/Plan.md",
            "---\nprio: 1\n---\n# Now\n\n- [ ] Call **Ann** #phone 📅 2026-02-01\n- [x] Sent\n    - [ ] Wait\n- [ ] \n",
        );
        write(&folder, "Work/2020-01-05 Old.md", "- [ ] Long ago\n");
        write(&folder, "Archive/Gone.md", "- [ ] Never\n");
        write(&folder, "Home.md", "---\nprio: 2\n---\n- [ ] Water [due:: 2026-01-01]\n");
        write(&folder, "Page.md", "```dataview\nTASK WHERE completed\n```\n");
        let mut workspace = folder.open();
        let page = id(&workspace, "Page");
        let shown = |groups: &[TaskGroup]| {
            let group = |group: &TaskGroup| {
                let tasks = group.tasks.iter().map(|task| {
                    let mark = if task.todo.done { "x" } else { "o" };
                    let words = task.todo.text.split_whitespace().next();
                    format!("{}{mark}{}", ">".repeat(task.depth), words.unwrap_or("-"))
                });
                let tasks: Vec<String> = tasks.collect();
                let title = group.title.clone().unwrap_or_default();
                format!("{title}({}) {}", group.count, tasks.join(" "))
            };
            groups.iter().map(group).collect::<Vec<_>>().join(" | ")
        };
        let ask = |workspace: &Workspace, source: &str| {
            let found = workspace.query_tasks(&page, "dataview", source);
            shown(&found.unwrap().unwrap())
        };
        // As a tester wrote it.
        let wanted = "TASK\nFROM -\"Archive\" AND -\"99 - Meta\"\n\
            WHERE !completed AND text != \"\" AND (!file.day OR file.day >= date(today) - dur(180 days))\n\
            GROUP BY file.link";
        assert_eq!(ask(&workspace, wanted), "Home(1) oWater | Plan(2) oCall oWait");
        for (source, found) in [
            ("task", "(7) oNever oWater oLong oCall xSent >oWait o-"),
            ("TASK WHERE completed", "(1) xSent >oWait"),
            ("TASK WHERE fullyCompleted", "(0) "),
            ("TASK WHERE due SORT due", "(2) oWater oCall"),
            ("TASK WHERE due < date(2026-01-15)", "(1) oWater"),
            ("TASK WHERE contains(tags, \"#phone\")", "(1) oCall"),
            ("TASK WHERE contains(text, \"Ann\") AND prio = 1", "(1) oCall"),
            ("TASK WHERE prio SORT prio DESC LIMIT 1", "(1) oWater"),
            ("TASK WHERE parent", "(1) oWait"),
            ("TASK FROM \"Work\" WHERE text GROUP BY section", "2020-01-05 Old(1) oLong | Plan › Now(3) oCall xSent >oWait"),
            ("TASK FROM \"Work\" GROUP BY completed SORT length(rows)", "Yes(1) xSent >oWait | No(4) oLong oCall oWait o-"),
            ("TASK WHERE file.day", "(1) oLong"),
            ("TASK FROM \"Work\" GROUP BY due LIMIT 1", "2026-02-01(1) oCall"),
        ] {
            let got = ask(&workspace, source);
            // Days are written the way that was chosen.
            let got = if source.contains("BY due") { got.replacen(&got[..got.find('(').unwrap()], "2026-02-01", 1) } else { got };
            assert_eq!(got, found, "{source}");
        }
        assert!(workspace.query_tasks(&page, "dataview", "LIST").is_none());
        assert!(workspace.query_tasks(&page, "dataview", "TASK x").unwrap().is_err());

        // One in a page follows what becomes of the notes.
        workspace.set_inline("q", &page, "dataview", wanted).unwrap();
        assert!(workspace.node("q").is_none());
        let group = workspace.found_tasks("q").unwrap()[1].clone();
        assert_eq!(group.page.as_deref(), Some(id(&workspace, "Plan").as_str()));
        let wait = &group.tasks[1];
        workspace.tick(&wait.page, &wait.todo, true).unwrap();
        assert!(read(&folder, "Work/Plan.md").contains("- [x] Sent\n    - [x] Wait\n"));
        assert_eq!(shown(workspace.found_tasks("q").unwrap()), "Home(1) oWater | Plan(1) oCall");
        write(&folder, "Home.md", "- [x] Water\n- [ ] Dust\n");
        workspace.refresh().unwrap();
        assert_eq!(shown(workspace.found_tasks("q").unwrap()), "Home(1) oDust | Plan(1) oCall");
        let html = crate::html::body(&workspace, &page);
        assert!(html.contains("Sent") && !html.contains("Dust") && !html.contains("TASK"), "{html}");
        workspace.set_inline("q", &page, "dataview", "LIST").unwrap();
        assert!(workspace.found_tasks("q").is_none() && workspace.node("q").is_some());
        workspace.set_inline("q", &page, "dataview", "TASK").unwrap();
        workspace.drop_inline("q");
        assert!(workspace.found_tasks("q").is_none() && workspace.node("q").is_none());
    }

    #[test]
    fn comments_are_kept_but_not_shown_among_the_tasks() {
        let folder = Folder::new();
        let list = |mark: &str| {
            format!(
                "<!-- issues:start -->\n- [{mark}] [#68](https://x.org) Add it\n<!-- issues:end -->\n\n\
                 - [ ] Call <!-- soon --> Ann\n- [ ] <!-- none -->\n"
            )
        };
        write(&folder, "Plan.md", &list(" "));
        let mut workspace = folder.open();
        let plan = id(&workspace, "Plan");
        let shown = |todos: Vec<Todo>| todos.into_iter().map(|todo| todo.shown).collect::<Vec<_>>();
        assert_eq!(shown(workspace.todos(&plan)), ["#68 Add it", "Call Ann"]);
        let found = workspace.query_tasks(&plan, "dataview", "TASK").unwrap().unwrap();
        let texts: Vec<_> = found[0].tasks.iter().map(|task| task.text.as_str()).collect();
        assert_eq!(texts, ["#68 Add it", "Call Ann", ""]);
        // What finds the list by them still does.
        workspace.tick(&plan, &found[0].tasks[0].todo, true).unwrap();
        assert_eq!(read(&folder, "Plan.md"), list("x"));
        workspace.tick(&plan, &found[0].tasks[1].todo, true).unwrap();
        assert!(read(&folder, "Plan.md").contains("- [x] Call <!-- soon --> Ann\n"));
    }

    #[test]
    fn queries_on_pages_can_be_seen_among_the_tasks() {
        let folder = Folder::new();
        write(&folder, "Plan.md", "- [ ] Call\n    - [x] Look up\n- [x] Sent\n");
        let query = |source: &str| format!("```dataview\n{source}\n```\n\n");
        let open = query("TASK WHERE !completed");
        write(
            &folder,
            "Board.md",
            &format!(
                "{open}# Done\n\n{}{}{}{}",
                query("TASK WHERE completed"),
                query("LIST"),
                query("TASK nonsense"),
                query("task where completed limit 1"),
            ),
        );
        write(&folder, "One.md", &format!("# Now\n\n{open}"));
        let mut workspace = folder.open();
        let names = |workspace: &Workspace| -> Vec<String> {
            let all = workspace.task_queries().iter();
            all.map(|query| query.name.clone()).collect()
        };
        assert_eq!(names(&workspace), ["Board", "Board › Done", "Board › Done 2", "One"]);
        let found = |workspace: &Workspace, at: usize| -> Vec<(String, bool)> {
            let groups = workspace.found_by(&workspace.task_queries()[at]).iter();
            let tasks = groups.flat_map(|group| &group.tasks);
            tasks.map(|task| (task.todo.text.clone(), task.found)).collect()
        };
        assert_eq!(found(&workspace, 0), [("Call".into(), true), ("Look up".into(), false)]);
        assert_eq!(found(&workspace, 1), [("Look up".into(), true), ("Sent".into(), true)]);
        let second = workspace.task_queries()[1].id.clone();
        assert!(!workspace.is_query_chosen(&second));
        workspace.choose_query(&second, true).unwrap();
        workspace.set_color(&second, Some(Color::Red)).unwrap();
        // It stays chosen, and follows what becomes of the notes.
        let mut workspace = folder.open();
        assert!(workspace.is_query_chosen(&second));
        assert_eq!(workspace.chosen_queries()[0].name, "Board › Done");
        let plan = id(&workspace, "Plan");
        let sent = workspace.todos(&plan)[2].clone();
        workspace.tick(&plan, &sent, false).unwrap();
        assert_eq!(found(&workspace, 1), [("Look up".into(), true)]);
        let board = id(&workspace, "Board");
        workspace.move_to_trash(&board).unwrap();
        assert_eq!(names(&workspace), ["One"]);
        let entry = workspace.trash()[0].id.clone();
        workspace.erase(&entry).unwrap();
        assert!(!workspace.is_query_chosen(&second) && workspace.color(&second).is_none());
    }

    #[test]
    fn changes_from_both_sides_of_a_base_come_together() {
        use crate::database::{Calculation, Filter, Layout, Sort, Test, View};
        let folder = Folder::new();
        let mut workspace = folder.open();
        let people = workspace.add_database(None, "People").unwrap();
        let ann = workspace.add_page(Some(&people), "Ann").unwrap();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let milk = workspace.add_page(Some(&tasks), "Milk").unwrap();
        let mut ids: HashMap<&str, String> = HashMap::new();
        workspace
            .update_database(&tasks, |database| {
                let mut add =
                    |name: &'static str, kind| ids.insert(name, database.add_property(name, kind));
                add("Status", PropertyKind::new_status());
                add("Due", PropertyKind::Date);
                add(
                    "Who",
                    PropertyKind::Relation {
                        database: people.clone(),
                    },
                );
                add(
                    "Root",
                    PropertyKind::Formula {
                        expression: "sqrt(4)".into(),
                    },
                );
                add(
                    "Left",
                    PropertyKind::Formula {
                        expression: "dateBetween(Due, now(), \"days\")".into(),
                    },
                );
                add("Done", PropertyKind::Checkbox);
                let mut board = View::new("Board", Layout::Board);
                board.sorts = vec![Sort {
                    property: ids["Due"].clone(),
                    descending: true,
                }];
                let rule = |name: &str, test, operand: &str| Filter::Rule {
                    property: ids[name].clone(),
                    test,
                    operand: operand.into(),
                };
                board.filter = Filter::All(vec![
                    rule("Who", Test::DoesNotContain, &ann),
                    rule("Due", Test::Is, "tomorrow"),
                    rule("Done", Test::Is, "false"),
                    rule("Status", Test::NotEmpty, ""),
                ]);
                database.views.push(board);
                database.views.push(View::new("Plan", Layout::Timeline));
                database.default_view = Some(database.views[1].id.clone());
                database.views[0]
                    .calculations
                    .insert(ids["Due"].clone(), Calculation::Count);
            })
            .unwrap();
        let day = |text: &str| Stamp::parse(text).unwrap();
        let dates = DateRange {
            start: day("2026-12-22"),
            end: Some(day("2026-12-24")),
        };
        workspace
            .set_value(&milk, &ids["Due"], Value::Date(dates))
            .unwrap();
        workspace
            .set_value(&milk, &ids["Who"], Value::Links(vec![ann.clone()]))
            .unwrap();
        let row = read(&folder, "Tasks/Milk.md");
        assert!(
            row.contains("\nDue: \"2026-12-22\"\nDue (end): \"2026-12-24\"\nWho: [\"[[Ann]]\"]\n"),
            "{row}"
        );
        let base = || -> Json { serde_yaml_ng::from_str(&read(&folder, "Tasks.base")).unwrap() };
        let now = base();
        assert_eq!(
            now["filters"],
            json!({ "and": ["file.folder == \"Tasks\"", "file.ext == \"md\""] })
        );
        assert_eq!(
            now["formulas"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            ["Left"]
        );
        let board = &now["views"][1];
        assert_eq!(
            board["groupOrder"],
            json!([null, "Not started", "In progress", "Done"])
        );
        assert_eq!(
            board["filters"]["and"][0],
            "Who.contains(link(\"Ann\")) != true"
        );
        assert_eq!(
            board["filters"]["and"][1],
            "Due == today() + \"1 day\" || (Due <= today() + \"1 day\" && note[\"Due (end)\"] >= today() + \"1 day\")"
        );
        assert_eq!(
            board["order"],
            json!([
                "file.name",
                "Tags",
                "Status",
                "Due",
                "Who",
                "formula.Left",
                "Done"
            ])
        );
        assert_eq!(now["views"][2]["type"], "table");
        assert!(!workspace.refresh().unwrap());
        // Its name changes everywhere.
        workspace.rename(&ann, "Anne").unwrap();
        assert_eq!(
            base()["views"][1]["filters"]["and"][0],
            "Who.contains(link(\"Anne\")) != true"
        );
        assert!(read(&folder, "Tasks/Milk.md").contains("Who: [\"[[Anne]]\"]"));
        let before = workspace.database(&tasks).unwrap().clone();
        assert_eq!(*folder.open().database(&tasks).unwrap(), before);

        // Now someone changes it in Obsidian, which writes all of it anew.
        let mut now = base();
        let views = now["views"].as_array_mut().unwrap();
        views[1]["sort"] = json!([{ "property": "file.name", "direction": "ASC" }]);
        views[1]["filters"]["and"].as_array_mut().unwrap().remove(2);
        views[1]["groupOrder"] = json!(["Done", "Not started", null]);
        views[1]["name"] = "Lanes".into();
        views[2]["order"] = json!(["file.name", "Place", "Due"]);
        views.remove(0);
        views.push(json!({ "type": "cards", "name": "New one", "image": "note.cover" }));
        now["formulas"] = json!({ "Left": "Due - today()", "Soon": "Due < today() + \"7d\"" });
        fs::write(
            folder.0.join("Tasks.base"),
            serde_yaml_ng::to_string(&now).unwrap(),
        )
        .unwrap();
        fs::write(
            folder.0.join("Tasks/Milk.md"),
            read(&folder, "Tasks/Milk.md").replacen("---\n", "---\nPlace: 7\nStatus: Later\n", 1),
        )
        .unwrap();
        assert!(workspace.refresh().unwrap());
        for workspace in [&workspace, &folder.open()] {
            let database = workspace.database(&tasks).unwrap();
            let views: Vec<_> = database
                .views
                .iter()
                .map(|view| (view.name.as_str(), view.layout))
                .collect();
            assert_eq!(
                views,
                [
                    ("Lanes", Layout::Board),
                    ("Plan", Layout::Timeline),
                    ("New one", Layout::Gallery)
                ]
            );
            let board = &database.views[0];
            assert_eq!(board.id, before.views[1].id);
            // Still the default under its new name.
            assert_eq!(database.default_view.as_ref(), Some(&board.id));
            assert_eq!(
                board.sorts,
                [Sort {
                    property: database.title().unwrap().id.clone(),
                    descending: false
                }]
            );
            let Filter::All(rules) = &board.filter else {
                panic!()
            };
            let Filter::All(old) = &before.views[1].filter else {
                panic!()
            };
            assert_eq!(rules[..], [old[0].clone(), old[1].clone(), old[3].clone()]);
            assert_eq!(board.hidden_groups, ["In progress"]);
            let property = |name: &str| database.properties.iter().find(|p| p.name == name);
            let options: Vec<_> = property("Status")
                .unwrap()
                .kind
                .options()
                .unwrap()
                .iter()
                .map(|c| c.name.as_str())
                .collect();
            assert_eq!(options, ["Done", "Not started", "In progress", "Later"]);
            assert_eq!(
                property("Status").unwrap().kind.options().unwrap()[0].color,
                Some(crate::text::Color::Green)
            );
            assert_eq!(property("Root").unwrap().id, ids["Root"]);
            assert_eq!(
                property("Left").unwrap().kind,
                PropertyKind::Formula {
                    expression: "Due - today()".into()
                }
            );
            assert!(property("Soon").is_some());
            assert_eq!(property("Place").unwrap().kind.label(), "Number");
            let shown: Vec<_> = database
                .shown(&database.views[1])
                .map(|p| p.name.as_str())
                .collect();
            assert_eq!(shown, ["Name", "Place", "Due", "Root"]);
        }
    }

    #[test]
    fn a_word_is_no_icon_of_a_database() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let goals = workspace.add_database(None, "Goals").unwrap();
        for (icon, kept) in [
            ("🎯", true),
            ("Attachments/a.png", true),
            ("symbol:target:red", true),
            ("goal", false),
        ] {
            workspace
                .update(&goals, |node| node.look.icon = Some(icon.into()))
                .unwrap();
            let read = folder.open().node(&goals).unwrap().look.icon.clone();
            assert_eq!(read.as_deref(), kept.then_some(icon));
        }
    }

    #[test]
    fn new_pages_get_their_icon_but_rows_and_databases_do_not() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        workspace.new_icon = Some("symbol:book.fill:blue".into());
        let page = workspace.add_page(None, "Page").unwrap();
        let inner = workspace.add_page(Some(&page), "Inner").unwrap();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let row = workspace.add_page(Some(&tasks), "Milk").unwrap();
        let read = folder.open();
        let icon = |id: &str| read.node(id).unwrap().look.icon.clone();
        assert_eq!(icon(&page), workspace.new_icon);
        assert_eq!(icon(&inner), workspace.new_icon);
        assert_eq!((icon(&tasks), icon(&row)), (None, None));
    }

    #[test]
    fn databases_are_seen_together_until_only_some_are_chosen() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let mut make = |title: &str, kinds: &[PropertyKind]| {
            let id = workspace.add_database(None, title).unwrap();
            let change = |database: &mut Database| {
                database
                    .properties
                    .retain(|property| property.kind == PropertyKind::Title);
                for kind in kinds {
                    database.add_property(kind.label(), kind.clone());
                }
            };
            workspace.update_database(&id, change).unwrap();
            id
        };
        let chores = make("chores", &[PropertyKind::Checkbox, PropertyKind::Date]);
        let work = make(
            "Work",
            &[PropertyKind::Checkbox, PropertyKind::new_status()],
        );
        make("Books", &[PropertyKind::Text]);
        let titles = |workspace: &Workspace, overview| -> Vec<String> {
            let chosen = workspace.chosen(overview).into_iter();
            chosen.map(|node| node.title().to_owned()).collect()
        };
        assert_eq!(titles(&workspace, Overview::Tasks), ["chores", "Work"]);
        assert_eq!(titles(&workspace, Overview::Calendar), ["chores"]);
        workspace.choose(Overview::Tasks, &chores, false).unwrap();
        let mut workspace = folder.open();
        assert_eq!(titles(&workspace, Overview::Tasks), ["Work"]);
        assert_eq!(titles(&workspace, Overview::Calendar), ["chores"]);

        let milk = workspace.add_page(Some(&work), "Milk").unwrap();
        for done in [true, false] {
            let (property, value) = workspace.database(&work).unwrap().done_value(done).unwrap();
            assert_eq!(value.plain(), if done { "Done" } else { "Not started" });
            workspace.set_value(&milk, &property, value).unwrap();
            let node = workspace.node(&milk).unwrap();
            assert_eq!(workspace.database(&work).unwrap().is_done(&node.row), done);
        }
        workspace.choose(Overview::Tasks, &work, false).unwrap();
        assert!(workspace.chosen(Overview::Tasks).is_empty());
        assert_eq!(workspace.fitting(Overview::Tasks).len(), 2);
    }

    #[test]
    fn the_calendar_goes_by_the_date_that_was_chosen_for_it() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let notes = workspace.add_database(None, "Release Notes").unwrap();
        let change = |database: &mut Database| {
            database
                .properties
                .retain(|property| property.kind == PropertyKind::Title);
            for (name, kind) in [
                ("Created", PropertyKind::Created),
                ("Planned", PropertyKind::Date),
                ("Actual", PropertyKind::Date),
                ("Text", PropertyKind::Text),
            ] {
                database.add_property(name, kind);
            }
        };
        workspace.update_database(&notes, change).unwrap();
        let named = |workspace: &Workspace, name: &str| -> String {
            let all = &workspace.database(&notes).unwrap().properties;
            let property = all.iter().find(|property| property.name == name);
            property.unwrap().id.clone()
        };
        let day = |workspace: &Workspace| workspace.calendar_day(&notes).unwrap().name.clone();
        assert_eq!(day(&workspace), "Planned");
        let actual = named(&workspace, "Actual");
        workspace.set_calendar_day(&notes, &actual).unwrap();
        let mut workspace = folder.open();
        assert_eq!(day(&workspace), "Actual");
        // Everything else goes by the same date as before.
        let data = workspace.database(&notes).unwrap();
        assert_eq!(data.day_property().unwrap().name, "Planned");
        let rename = |database: &mut Database| {
            let property = database.properties.iter_mut();
            let mut actual = property.filter(|property| property.id == actual);
            actual.next().unwrap().name = "Released".into();
        };
        workspace.update_database(&notes, rename).unwrap();
        let mut workspace = folder.open();
        assert_eq!(day(&workspace), "Released");
        let created = named(&workspace, "Created");
        workspace.set_calendar_day(&notes, &created).unwrap();
        assert_eq!(day(&workspace), "Created");
        // One that is no date, or gone, says nothing.
        let text = named(&workspace, "Text");
        workspace.set_calendar_day(&notes, &text).unwrap();
        assert_eq!(day(&workspace), "Planned");
        workspace.set_calendar_day(&notes, &actual).unwrap();
        workspace
            .update_database(&notes, |database| database.remove_property(&actual))
            .unwrap();
        assert_eq!(day(&workspace), "Planned");
    }

    #[test]
    fn to_do_lists_are_seen_once_they_are_chosen() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let todo = |text: &str, checked| Block::new(BlockKind::Todo { checked }, text);
        let mut make = |title: &str, blocks: &[Block]| {
            let id = workspace.add_page(None, title).unwrap();
            workspace.save_blocks(&id, blocks).unwrap();
            id
        };
        let house = make(
            "House",
            &[
                todo("Sweep", false),
                todo("", false),
                Block::paragraph("Then"),
                todo("Mop", true),
            ],
        );
        make(
            "code",
            &[Block::new(
                BlockKind::Code {
                    language: String::new(),
                },
                "- [ ] no",
            )],
        );
        make("Empty", &[todo("", false)]);
        let away = make("away", &[todo("Pack", false)]);
        let titles = |nodes: Vec<&Node>| {
            nodes
                .iter()
                .map(|node| node.title().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(workspace.lists()), ["away", "House"]);
        assert!(workspace.chosen_lists().is_empty());
        workspace.choose_list(&house, true).unwrap();
        let mut workspace = folder.open();
        assert_eq!(titles(workspace.chosen_lists()), ["House"]);
        // Databases stay as they are, which is all of them.
        assert!(workspace.state.tasks.is_none());

        let todos = workspace.todos(&house);
        let told: Vec<_> = todos
            .iter()
            .map(|todo| (todo.index, todo.text.as_str(), todo.done))
            .collect();
        assert_eq!(told, [(0, "Sweep", false), (2, "Mop", true)]);
        workspace.tick(&house, &todos[0], true).unwrap();
        workspace.tick(&house, &todos[1], false).unwrap();
        // Another is there by now.
        workspace
            .tick(
                &house,
                &Todo {
                    index: 0,
                    ..todos[1].clone()
                },
                false,
            )
            .unwrap();
        let workspace = folder.open();
        assert_eq!(
            workspace
                .todos(&house)
                .iter()
                .map(|todo| todo.done)
                .collect::<Vec<_>>(),
            [true, false]
        );
        assert_eq!(workspace.blocks(&house).len(), 4);
        assert!(workspace.todos(&away).iter().all(|todo| !todo.done));
    }

    #[test]
    fn the_colour_of_a_database_stays_until_it_is_gone_for_good() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let work = workspace.add_database(None, "Work").unwrap();
        assert_eq!(workspace.color(&work), None);
        workspace.set_color(&work, Some(Color::Purple)).unwrap();
        workspace.rename(&work, "Job").unwrap();
        let mut workspace = folder.open();
        assert_eq!(workspace.color(&work), Some(Color::Purple));
        workspace.move_to_trash(&work).unwrap();
        workspace.restore(&work).unwrap();
        assert_eq!(workspace.color(&work), Some(Color::Purple));
        workspace.set_color(&work, None).unwrap();
        assert_eq!(folder.open().color(&work), None);
        workspace.set_color(&work, Some(Color::Red)).unwrap();
        workspace.move_to_trash(&work).unwrap();
        workspace.set_tile_color(&work, Some(Color::Pink)).unwrap();
        workspace
            .set_tile_color("place:tasks", Some(Color::Green))
            .unwrap();
        assert_eq!(folder.open().tile_color(&work), Some(Color::Pink));
        workspace.erase(&work).unwrap();
        let mut workspace = folder.open();
        assert_eq!(workspace.color(&work), None);
        assert_eq!(workspace.tile_color(&work), None);
        assert_eq!(workspace.tile_color("place:tasks"), Some(Color::Green));
        workspace.set_tile_color("place:tasks", None).unwrap();
        assert_eq!(folder.open().tile_color("place:tasks"), None);
    }

    #[test]
    fn a_view_can_say_how_many_rows_count() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let bugs = workspace.add_database(None, "Bugs").unwrap();
        let open = View::new("Open", crate::database::Layout::Table);
        let id = open.id.clone();
        workspace
            .update_database(&bugs, |database| database.views.push(open))
            .unwrap();
        let name = |workspace: &Workspace| Some(workspace.counted_view(&bugs)?.name.clone());
        assert_eq!(name(&workspace), None);
        workspace.set_counted_view(&bugs, Some(&id)).unwrap();
        let mut workspace = folder.open();
        assert_eq!(name(&workspace).as_deref(), Some("Open"));
        let rename = |database: &mut Database| database.views[1].name = "To Fix".into();
        workspace.update_database(&bugs, rename).unwrap();
        let mut workspace = folder.open();
        assert_eq!(name(&workspace).as_deref(), Some("To Fix"));
        // Without the view, all rows count again.
        workspace
            .update_database(&bugs, |database| database.views.retain(|view| view.id != id))
            .unwrap();
        assert_eq!(name(&workspace), None);
        let first = workspace.database(&bugs).unwrap().views[0].id.clone();
        workspace.set_counted_view(&bugs, Some(&first)).unwrap();
        assert!(name(&workspace).is_some());
        workspace.set_counted_view(&bugs, None).unwrap();
        assert_eq!(name(&folder.open()), None);
    }

    #[test]
    fn what_was_kept_under_the_old_name_comes_along() {
        let folder = Folder::new();
        let mut workspace = folder.open();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let gone = workspace.add_page(None, "Gone").unwrap();
        workspace.add_page(Some(&tasks), "Milk").unwrap();
        workspace
            .update_database(&tasks, |database| {
                database.add_property("Status", PropertyKind::new_status());
                let plan = crate::database::View::new("Plan", crate::database::Layout::Timeline);
                database.default_view = Some(plan.id.clone());
                database.views.push(plan);
            })
            .unwrap();
        workspace.move_to_trash(&gone).unwrap();
        let before = workspace.database(&tasks).unwrap().clone();
        drop(workspace);
        fs::rename(folder.0.join(".quire"), folder.0.join(".sheaf")).unwrap();
        let text = read(&folder, "Tasks.base");
        assert!(text.contains("\nquire:\n"), "{text}");
        write(
            &folder,
            "Tasks.base",
            &text.replace("\nquire:\n", "\nsheaf:\n"),
        );

        let mut workspace = folder.open();
        assert_eq!(*workspace.database(&tasks).unwrap(), before);
        assert_eq!(workspace.trash().len(), 1);
        assert!(!folder.0.join(".sheaf").exists());
        workspace
            .update_database(&tasks, |database| database.views[0].name = "All".into())
            .unwrap();
        let text = read(&folder, "Tasks.base");
        assert!(
            text.contains("\nquire:\n") && !text.contains("\nsheaf:\n"),
            "{text}"
        );
        workspace.restore(&gone).unwrap();
    }

    #[test]
    fn what_was_made_before_becomes_a_vault_once() {
        let folder = Folder::new();
        write(
            &folder,
            ".sheaf/state.json",
            "{\"order\":{\"\":[\"d1\",\"p1\"]},\"favorites\":[\"p1\"],\"trash\":[{\"id\":\"t1\",\"title\":\"Old list\",\"parent\":null,\"when\":\"2026-12-01T10:00\",\"name\":\"Old list\",\"database\":true}],\"ids\":{}}",
        );
        let database = |id: &str, title: &str| {
            json!({ "id": id, "title": title, "icon": "🛒", "cover": null, "description": "", "created": "2026-12-01T10:00", "edited": "2026-12-01T10:00",
                "properties": [
                    { "id": "n", "name": "Name", "type": "title" },
                    { "id": "w", "name": "When", "type": "date" },
                    { "id": "r", "name": "Next", "type": "relation", "database": id },
                    { "id": "i", "name": "Icon", "type": "text" },
                    { "id": "f", "name": "Files", "type": "files" }
                ],
                "views": [{ "id": "v", "name": "Table", "layout": "calendar", "widths": { "w": 90.0 } }] })
            .to_string()
        };
        write(&folder, "List.database.json", &database("d1", "List"));
        write(
            &folder,
            ".sheaf/trash/t1/Old list.database.json",
            &database("t1", "Old list"),
        );
        let row = |id: &str, more: &str| {
            format!(
                "---\nid: \"{id}\"\ncreated: \"2026-12-01T10:00\"\nedited: \"2026-12-01T10:00\"\n{more}---\n\n"
            )
        };
        write(
            &folder,
            "List/A.md",
            &row(
                "a",
                "When: \"2026-12-01/2026-12-03\"\nNext: [\"b\"]\nIcon: \"x\"\nFiles: [\"Attachments/a.pdf\"]\n",
            ),
        );
        write(&folder, "List/B.md", &row("b", ""));
        write(&folder, "Attachments/a.pdf", "");
        write(
            &folder,
            "Page.md",
            &(row("p1", "cover: \"Attachments/c.png\"\n")
                + "[A](page:a) and [List](page:d1)\n\n[List](page:d1) <!--{\"database\":\"v\"}-->\n"),
        );
        write(&folder, "Theirs.md", "[x](page:a)\n* y\n");
        let mut workspace = folder.open();
        assert!(workspace.unread().is_empty(), "{:?}", workspace.unread());
        assert_eq!(
            folder.files(),
            [
                "Attachments/a.pdf",
                "List.base",
                "List/A.md",
                "List/B.md",
                "Page.md",
                "Theirs.md"
            ]
        );
        assert_eq!(titles(workspace.children(None)), ["List", "Page", "Theirs"]);
        assert_eq!(read(&folder, "Theirs.md"), "[x](page:a)\n* y\n");
        let page = read(&folder, "Page.md");
        assert!(page.contains("cover: \"[[Attachments/c.png]]\""), "{page}");
        assert!(
            page.ends_with("[[A]] and [[List.base|List]]\n\n![[List.base#Table]]\n"),
            "{page}"
        );
        let a = read(&folder, "List/A.md");
        for line in [
            "When: \"2026-12-01\"",
            "When (end): \"2026-12-03\"",
            "Next: [\"[[B]]\"]",
            "Icon (property): \"x\"",
            "Files: [\"[[Attachments/a.pdf]]\"]",
            "edited: \"2026-12-01T10:00\"",
        ] {
            assert!(a.contains(line), "{line} in {a}");
        }
        assert!(!a.contains("\nIcon:"));
        let row = &workspace.node("a").unwrap().row;
        assert_eq!(row.values["r"], Value::Links(vec!["b".into()]));
        assert_eq!(
            row.values["w"],
            Value::Date(DateRange::parse("2026-12-01/2026-12-03").unwrap())
        );
        assert_eq!(
            workspace.database("d1").unwrap().views[0].layout,
            crate::database::Layout::Calendar
        );
        workspace.restore("t1").unwrap();
        assert!(workspace.node("t1").unwrap().is_database());
        // All as it was is still there, and it does not happen again.
        let backups = || {
            fs::read_dir(folder.0.join(".quire"))
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("before"))
                .collect::<Vec<_>>()
        };
        let [backup] = &backups()[..] else { panic!() };
        assert_eq!(
            fs::read_to_string(backup.path().join("List.database.json")).unwrap(),
            database("d1", "List")
        );
        assert!(
            backup.path().join("List/A.md").exists()
                && backup.path().join("quire/state.json").exists()
        );
        assert!(
            backup
                .path()
                .join("quire/trash/t1/Old list.database.json")
                .exists()
        );
        folder.open();
        assert_eq!(backups().len(), 1);
    }

    #[test]
    fn folders_that_bases_share_do_not_lead_round_in_circles() {
        let folder = Folder::new();
        let base = |path: &str| format!("filters: file.inFolder(\"{path}\")\n");
        write(&folder, "A/One.base", &base("B"));
        write(&folder, "B/Two.base", &base("A"));
        write(&folder, "A/a.md", "a");
        write(&folder, "B/b.md", "b");
        // One that shows the folder it is in, beside a page of the same name.
        write(&folder, "C/C.base", &base("C"));
        write(&folder, "C/c.md", "c");
        write(&folder, "C.md", "about c");
        write(&folder, "D/deep/D.base", &base("D"));
        write(&folder, "D/d.md", "d");
        let mut workspace = folder.open();
        assert!(workspace.unread().is_empty(), "{:?}", workspace.unread());
        // One of the first two lets go of its folder, and still shows what is in it.
        let gathering = workspace
            .nodes()
            .filter(|node| node.gathers())
            .map(|node| node.title());
        let gathering: HashSet<&str> = gathering.collect();
        assert!(
            gathering.contains("D") && gathering.len() == 2,
            "{gathering:?}"
        );
        for title in ["a", "b", "c", "d"] {
            id(&workspace, title);
        }
        let base = workspace
            .nodes()
            .find(|node| node.is_database() && node.title() == "C")
            .unwrap();
        let (base, page) = (base.row.id.clone(), base.parent.clone().unwrap());
        assert_eq!(
            workspace
                .rows(&base)
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>(),
            ["c"]
        );
        assert!(workspace.add_page(Some(&page), "x").is_err());
        workspace.add_page(Some(&base), "y").unwrap();
        assert!(folder.files().contains(&"C/y.md".to_owned()));
        // Only the page moves, not the folder that the base shows.
        workspace.rename(&page, "About").unwrap();
        assert!(folder.files().contains(&"About.md".to_owned()));
        assert_eq!(folder.open().rows(&base).count(), 2);
    }
}
