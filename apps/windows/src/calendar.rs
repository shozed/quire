//! Keeps the rows of a database view in a calendar file, which Outlook and all other calendar apps can read.
//!
//! It goes one way: the file follows the view, and what is changed in it is lost. An event leads to its
//! page by its address. Which views are kept is remembered on this computer and not in the folder, as two
//! computers that share it would otherwise both write a file.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{Days, Local, NaiveDateTime, NaiveTime, TimeDelta, TimeZone, Utc};
use gpui::{AppContext, Context, Task};
use quire_core::database::value_of;
use quire_core::date::{DateRange, Stamp};
use quire_core::store::Workspace;
use serde_json::{Value as Json, json};

use crate::ask::Trouble;
use crate::library::Library;

const LINK: &str = "quire://page/";
/// Changes come in bursts, and are passed on together.
const SOON: Duration = Duration::from_secs(2);
/// Filters such as “due today” change without anyone changing anything.
const AGAIN: Duration = Duration::from_secs(600);

// ---------------------------------------------------------------- what to show

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    page: String,
    title: String,
    all_day: bool,
    start: NaiveDateTime,
    /// For whole days, some time on the last of them.
    end: NaiveDateTime,
}

#[derive(Clone, Debug, PartialEq)]
struct Content {
    title: String,
    entries: Vec<Entry>,
}

impl Entry {
    fn new(page: &str, title: &str, range: DateRange) -> Self {
        let noon = NaiveTime::from_hms_opt(12, 0, 0).unwrap_or_default();
        let (start, end) = match range.start.time {
            None => (range.start.date.and_time(NaiveTime::MIN), range.last_day().and_time(noon)),
            Some(time) => {
                let start = range.start.date.and_time(time);
                let end = match range.end {
                    None => start + TimeDelta::hours(1),
                    Some(Stamp { date, time: Some(time) }) => date.and_time(time),
                    Some(Stamp { date, time: None }) => {
                        date.and_time(NaiveTime::from_hms_opt(23, 59, 0).unwrap_or_default())
                    }
                };
                (start, end.max(start))
            }
        };
        Self {
            page: page.to_owned(),
            title: title.to_owned(),
            all_day: range.start.time.is_none(),
            start,
            end,
        }
    }
}

/// What a view has to show. `None` if there is no such view.
fn content(workspace: &Workspace, database: &str, view: &str) -> Option<Content> {
    let node = workspace.node(database)?;
    let data = node.database.as_ref()?;
    let view = data.view(view)?;
    let mut entries = Vec::new();
    if let Some(property) = data.date_property(view) {
        for row in data.arrange(workspace, view, workspace.rows(database), Stamp::today().date) {
            if let Some(range) = value_of(workspace, data, row, property).date() {
                let title = workspace.node(&row.id).map_or(row.title.as_str(), |node| node.title());
                entries.push(Entry::new(&row.id, title, range));
            }
        }
    }
    // Rows in another order are the same events.
    entries.sort_by(|a, b| a.page.cmp(&b.page));
    let title = match view.name.as_str() {
        "Calendar" => format!("Quire – {}", node.title()),
        name => format!("Quire – {}: {name}", node.title()),
    };
    Some(Content { title, entries })
}

/// The page that a link made here leads to.
pub fn page_of(link: &str) -> Option<String> {
    let mut bytes = link.strip_prefix(LINK)?.bytes();
    let mut out = Vec::new();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let code = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&code).ok()?, 16).ok()?);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

pub fn link_to(page: &str) -> String {
    page.bytes().fold(LINK.to_owned(), |link, byte| match byte {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' => link + &char::from(byte).to_string(),
        _ => format!("{link}%{byte:02X}"),
    })
}

// ---------------------------------------------------------------- which views

#[derive(Clone, Debug, PartialEq)]
struct Link {
    database: String,
    view: String,
    /// Where its file is.
    calendar: String,
}

type Key = (String, String);

impl Link {
    fn key(&self) -> Key {
        (self.database.clone(), self.view.clone())
    }
}

#[derive(Default)]
pub struct Calendars {
    folder: String,
    links: Vec<Link>,
    /// Views being turned on or off.
    pending: HashSet<Key>,
    /// What the calendars were last told to hold.
    sent: HashMap<Key, Content>,
    /// Databases that were there since the folder was opened.
    seen: HashSet<String>,
    /// What has been said to have gone wrong, so as not to say it over and over.
    told: Option<String>,
    soon: Option<Task<()>>,
}

fn file() -> Option<PathBuf> {
    Some(crate::settings::home()?.join("calendars.json"))
}

fn stored() -> Vec<Json> {
    let text = file().and_then(|file| fs::read_to_string(file).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

impl Calendars {
    pub fn load(folder: &std::path::Path) -> Self {
        let folder = folder.to_string_lossy().into_owned();
        let links = stored().into_iter().filter(|link| link["folder"] == folder.as_str());
        let links = links.filter_map(|link| {
            let text = |key: &str| link[key].as_str().map(str::to_owned);
            Some(Link {
                database: text("database")?,
                view: text("view")?,
                calendar: text("calendar")?,
            })
        });
        Self {
            links: links.collect(),
            folder,
            ..Self::default()
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(file) = file() else {
            return Ok(());
        };
        let mut all = stored();
        all.retain(|link| link["folder"] != self.folder.as_str());
        all.extend(self.links.iter().map(|link| {
            json!({ "folder": self.folder, "database": link.database, "view": link.view, "calendar": link.calendar })
        }));
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(file, format!("{:#}\n", Json::from(all)))
    }

    pub fn shows(&self, database: &str, view: &str) -> bool {
        self.links.iter().any(|link| link.database == database && link.view == view)
    }
}

impl Library {
    /// Starts or stops keeping a view in a calendar file. To start, it asks where that is to be.
    pub fn toggle_calendar(&mut self, database: &str, view: &str, cx: &mut Context<Self>) {
        let key = (database.to_owned(), view.to_owned());
        if self.calendars.pending.contains(&key) {
            return;
        }
        if self.calendars.shows(database, view) {
            return self.drop_calendar(&key, cx);
        }
        let Some(content) = content(&self.workspace, database, view) else {
            return;
        };
        self.calendars.pending.insert(key.clone());
        let name = format!("{}.ics", quire_core::store::file_name(&content.title));
        let asked = cx.prompt_for_new_path(&documents(), Some(&name));
        cx.spawn(async move |library, cx| {
            let path = asked.await.ok().and_then(Result::ok).flatten();
            let wrote = match &path {
                Some(path) => {
                    let (path, content) = (path.clone(), content.clone());
                    Some(cx.background_spawn(async move { write(&path, &content) }).await)
                }
                None => None,
            };
            library
                .update(cx, |library, cx| {
                    library.calendars.pending.remove(&key);
                    match (path, wrote) {
                        (Some(path), Some(Ok(()))) => {
                            let (database, view) = key.clone();
                            let calendar = path.to_string_lossy().into_owned();
                            library.calendars.links.push(Link { database, view, calendar });
                            library.calendars.sent.insert(key, content);
                            library.calendars.told = None;
                            library.save_calendars();
                            cx.reveal_path(&path);
                        }
                        (_, Some(Err(error))) => {
                            let title = "Quire could not write the calendar file.";
                            library.trouble = Some(Trouble::new(title, error));
                        }
                        _ => {}
                    }
                    library.calendars_soon(cx);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    fn save_calendars(&mut self) {
        if let Err(error) = self.calendars.save() {
            self.trouble =
                Some(Trouble::new("Quire could not remember its calendar files.", error));
        }
    }

    /// The file stays where it is, as it may be in use.
    fn drop_calendar(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.calendars.links.retain(|link| link.key() != *key);
        self.calendars.sent.remove(key);
        self.save_calendars();
        cx.notify();
    }

    fn tell_calendar(&mut self, error: String) {
        if self.calendars.told.as_ref() != Some(&error) {
            let title = "Quire could not bring a calendar file up to date.";
            self.trouble = Some(Trouble::new(title, &error));
            self.calendars.told = Some(error);
        }
    }

    /// Has the calendars follow what has changed, in a moment.
    pub fn calendars_soon(&mut self, cx: &mut Context<Self>) {
        if self.calendars.links.is_empty() {
            self.calendars.soon = None;
            return;
        }
        self.calendars.soon = Some(cx.spawn(async move |library, cx| {
            cx.background_executor().timer(SOON).await;
            while library.update(cx, |library, cx| library.update_calendars(cx)).is_ok() {
                cx.background_executor().timer(AGAIN).await;
            }
        }));
    }

    fn update_calendars(&mut self, cx: &mut Context<Self>) {
        for link in self.calendars.links.clone() {
            let key = link.key();
            if self.calendars.pending.contains(&key) {
                continue;
            }
            if self.workspace.node(&link.database).is_some() {
                self.calendars.seen.insert(link.database.clone());
            }
            let Some(content) = content(&self.workspace, &link.database, &link.view) else {
                // One never seen may only be out of reach, such as a file not downloaded yet.
                let gone = self.calendars.seen.contains(&link.database);
                if gone && self.workspace.unread().is_empty() {
                    self.drop_calendar(&key, cx);
                }
                continue;
            };
            if self.calendars.sent.get(&key) == Some(&content) {
                continue;
            }
            self.calendars.sent.insert(key.clone(), content.clone());
            let path = PathBuf::from(&link.calendar);
            // Whoever has deleted it does not want it any more.
            if !path.exists() && path.parent().is_some_and(Path::exists) {
                self.drop_calendar(&key, cx);
                continue;
            }
            let wrote = cx.background_spawn(async move { write(&path, &content) });
            cx.spawn(async move |library, cx| {
                let wrote = wrote.await;
                library
                    .update(cx, |library, cx| match wrote {
                        Ok(()) => library.calendars.told = None,
                        Err(error) => {
                            library.calendars.sent.remove(&key);
                            library.tell_calendar(error.to_string());
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        }
    }
}

// ---------------------------------------------------------------- the file

fn documents() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    PathBuf::from(home.unwrap_or_default()).join("Documents")
}

/// Puts it there whole or not at all, as a calendar app may be reading it.
fn write(path: &Path, content: &Content) -> std::io::Result<()> {
    let mut beside = path.as_os_str().to_owned();
    beside.push(".tmp");
    fs::write(&beside, calendar(content, Utc::now().naive_utc()))?;
    fs::rename(&beside, path)
}

/// A view as iCalendar (RFC 5545) has it.
fn calendar(content: &Content, now: NaiveDateTime) -> String {
    let title = escaped(&content.title);
    let mut out = String::new();
    for line in ["BEGIN:VCALENDAR", "VERSION:2.0", "PRODID:-//Quire//Quire//EN", "CALSCALE:GREGORIAN"] {
        push(&mut out, line);
    }
    push(&mut out, &format!("X-WR-CALNAME:{title}"));
    push(&mut out, &format!("NAME:{title}"));
    for entry in &content.entries {
        push(&mut out, "BEGIN:VEVENT");
        // The same at each writing, so that apps know the event again.
        push(&mut out, &format!("UID:{}@quire", link_to(&entry.page).trim_start_matches(LINK)));
        push(&mut out, &format!("DTSTAMP:{}", now.format(UTC)));
        push(&mut out, &format!("SUMMARY:{}", escaped(&entry.title)));
        push(&mut out, &format!("URL:{}", link_to(&entry.page)));
        if entry.all_day {
            // The day after is the first that it is not on.
            let after = entry.end.date() + Days::new(1);
            push(&mut out, &format!("DTSTART;VALUE=DATE:{}", entry.start.format("%Y%m%d")));
            push(&mut out, &format!("DTEND;VALUE=DATE:{}", after.format("%Y%m%d")));
        } else {
            push(&mut out, &format!("DTSTART:{}", moment(entry.start).format(UTC)));
            push(&mut out, &format!("DTEND:{}", moment(entry.end).format(UTC)));
        }
        push(&mut out, "END:VEVENT");
    }
    push(&mut out, "END:VCALENDAR");
    out
}

const UTC: &str = "%Y%m%dT%H%M%SZ";

fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace('\n', "\\n")
}

/// Adds a line, which goes on in the next one where it is longer than the 75 bytes that are allowed.
fn push(out: &mut String, line: &str) {
    let mut long = 0;
    for letter in line.chars() {
        if long + letter.len_utf8() > 75 {
            out.push_str("\r\n ");
            long = 1;
        }
        out.push(letter);
        long += letter.len_utf8();
    }
    out.push_str("\r\n");
}

/// What the clocks here show, as a moment that is the same everywhere.
fn moment(local: NaiveDateTime) -> NaiveDateTime {
    // An hour that a change of the clocks skips is taken for the next one.
    let there = Local.from_local_datetime(&local).earliest();
    let there = there.or_else(|| Local.from_local_datetime(&(local + TimeDelta::hours(1))).earliest());
    there.map_or(local, |there| there.naive_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use quire_core::database::{Filter, Layout, PropertyKind, Test, Value, View};

    fn range(text: &str) -> DateRange {
        DateRange::parse(text).unwrap()
    }

    #[test]
    fn links_lead_back_to_their_page() {
        for page in ["51144c50476fb1b7328193e8", "file:Ünter/a b%.md"] {
            assert_eq!(page_of(&link_to(page)).as_deref(), Some(page));
        }
        assert_eq!(page_of("https://example.com"), None);
        assert_eq!(page_of("quire://page/%"), None);
    }

    #[test]
    fn dates_become_events() {
        let entry = |text: &str| Entry::new("p", "T", range(text));
        let show = |entry: Entry| format!("{} {} {}", entry.all_day, entry.start, entry.end);
        assert_eq!(show(entry("2026-12-24")), "true 2026-12-24 00:00:00 2026-12-24 12:00:00");
        assert_eq!(show(entry("2026-12-24/2026-12-26")), "true 2026-12-24 00:00:00 2026-12-26 12:00:00");
        assert_eq!(show(entry("2026-12-24T18:00")), "false 2026-12-24 18:00:00 2026-12-24 19:00:00");
        assert_eq!(show(entry("2026-12-24T18:00/2026-12-24T20:30")), "false 2026-12-24 18:00:00 2026-12-24 20:30:00");
        assert_eq!(show(entry("2026-12-24T18:00/2026-12-25")), "false 2026-12-24 18:00:00 2026-12-25 23:59:00");
        // Ends before it starts.
        assert_eq!(show(entry("2026-12-24T18:00/2026-12-23T10:00")), "false 2026-12-24 18:00:00 2026-12-24 18:00:00");
    }

    #[test]
    fn a_calendar_file_has_all_that_apps_ask_for() {
        let entry = |title: &str, text: &str| Entry::new("a:b", title, range(text));
        let long = "Dinner, with a name so long that it does not fit into one line of a calendar file";
        let entries = vec![entry("Term; one", "2026-12-24/2026-12-26"), entry(long, "2026-12-24T18:00")];
        let content = Content { title: "Quire – Exams".into(), entries };
        let now = NaiveDateTime::parse_from_str("2026-12-01 08:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
        let text = calendar(&content, now);
        assert!(text.starts_with("BEGIN:VCALENDAR\r\n") && text.ends_with("END:VCALENDAR\r\n"));
        assert!(text.split("\r\n").all(|line| line.len() <= 75));
        let text = text.replace("\r\n ", "");
        for line in [
            "UID:a%3Ab@quire",
            "URL:quire://page/a%3Ab",
            "DTSTAMP:20261201T083000Z",
            "SUMMARY:Term\\; one",
            "DTSTART;VALUE=DATE:20261224",
            "DTEND;VALUE=DATE:20261227",
            &format!("SUMMARY:{}", long.replace(',', "\\,")),
        ] {
            assert!(text.contains(&format!("\r\n{line}\r\n")), "{line}");
        }
    }

    #[test]
    fn a_view_shows_its_dated_rows() {
        let folder = std::env::temp_dir().join(format!("quire-calendar-{}", quire_core::fresh_id()));
        let mut workspace = Workspace::open(&folder).unwrap();
        let exams = workspace.add_database(None, "Exams").unwrap();
        let (mut due, mut view) = (String::new(), View::new("Calendar", Layout::Calendar));
        let id = view.id.clone();
        workspace
            .update_database(&exams, |database| {
                due = database.add_property("Due", PropertyKind::Date);
                let property = database.title().unwrap().id.clone();
                let operand = "Hidden".into();
                view.filter = Filter::All(vec![Filter::Rule { property, test: Test::IsNot, operand }]);
                database.views.push(view);
            })
            .unwrap();
        for (name, date) in [("Greek", Some("2026-12-24")), ("Hidden", Some("2026-12-25")), ("Someday", None)] {
            let row = workspace.add_page(Some(&exams), name).unwrap();
            if let Some(date) = date {
                workspace.set_value(&row, &due, Value::Date(range(date))).unwrap();
            }
        }
        let shown = content(&workspace, &exams, &id).unwrap();
        assert_eq!(shown.title, "Quire – Exams");
        let titles: Vec<_> = shown.entries.iter().map(|entry| entry.title.as_str()).collect();
        assert_eq!(titles, ["Greek"]);
        workspace.update_database(&exams, |database| database.views[1].name = "Term".into()).unwrap();
        assert_eq!(content(&workspace, &exams, &id).unwrap().title, "Quire – Exams: Term");
        assert_eq!(content(&workspace, &exams, "gone"), None);
        fs::remove_dir_all(folder).unwrap();
    }
}
