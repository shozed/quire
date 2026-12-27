//! Shows the rows of a database view in Apple Calendar, in a calendar made for it.
//!
//! It goes one way: that calendar follows the view, and what is changed there is put back. An event
//! leads to its page by its address, which is also how it is known to be one of ours; others are
//! never touched. Which views are shown is remembered on this Mac and not in the folder, as two
//! Macs that share it would otherwise both fill a calendar.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use chrono::{Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};
use futures::channel::oneshot;
use futures::executor::block_on;
use gpui::{Context, Task};
use objc2::rc::{Retained, autoreleasepool};
use objc2_event_kit::{
    EKCalendar, EKEntityType, EKEvent, EKEventStore, EKSource, EKSourceType,
    EKSpan,
};
use objc2_foundation::{NSArray, NSDate, NSError, NSString, NSURL};
use quire_core::database::value_of;
use quire_core::date::{DateRange, Stamp};
use quire_core::store::Workspace;
use serde_json::{Value as Json, json};

use crate::ask::Trouble;
use crate::library::Library;
use crate::permissions::Permission;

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
    /// What Apple Calendar calls the calendar.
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
    told: Option<Fault>,
    worker: Option<mpsc::Sender<Job>>,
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

    fn ask(&mut self, task: Work) -> oneshot::Receiver<Result<Answer, Fault>> {
        let (reply, answer) = oneshot::channel();
        let worker = self.worker.get_or_insert_with(|| {
            let (jobs, waiting) = mpsc::channel::<Job>();
            // EventKit takes its time, and asking for access waits for the person.
            std::thread::spawn(move || {
                for job in waiting {
                    job.reply.send(autoreleasepool(|_| work(job.task))).ok();
                }
            });
            jobs
        });
        worker.send(Job { task, reply }).ok();
        answer
    }
}

impl Library {
    /// Starts or stops showing a view in Apple Calendar.
    pub fn toggle_calendar(&mut self, database: &str, view: &str, cx: &mut Context<Self>) {
        let key = (database.to_owned(), view.to_owned());
        if self.calendars.pending.contains(&key) {
            return;
        }
        let link = self.calendars.links.iter().find(|link| link.key() == key).cloned();
        if let Some(link) = link {
            return self.drop_calendar(link, cx);
        }
        let Some(content) = content(&self.workspace, database, view) else {
            return;
        };
        self.calendars.pending.insert(key.clone());
        let answer = self.calendars.ask(Work::Start(content.clone()));
        cx.spawn(async move |library, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("it gave no answer".into()));
            library
                .update(cx, |library, cx| {
                    library.calendars.pending.remove(&key);
                    match answer {
                        Ok(Answer::Made(calendar)) => {
                            let (database, view) = key.clone();
                            library.calendars.links.push(Link { database, view, calendar });
                            library.calendars.sent.insert(key, content);
                            library.calendars.told = None;
                            library.save_calendars();
                        }
                        Ok(_) => {}
                        Err(error) => {
                            library.trouble =
                                Some(error.trouble("Quire could not show this in Apple Calendar."));
                        }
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
                Some(Trouble::new("Quire could not remember what is in Apple Calendar.", error));
        }
    }

    fn drop_calendar(&mut self, link: Link, cx: &mut Context<Self>) {
        let key = link.key();
        if !self.calendars.pending.insert(key.clone()) {
            return;
        }
        let answer = self.calendars.ask(Work::Stop(link.calendar));
        cx.spawn(async move |library, cx| {
            let answer = answer.await.unwrap_or_else(|_| Err("it gave no answer".into()));
            library
                .update(cx, |library, cx| {
                    library.calendars.pending.remove(&key);
                    match answer {
                        Ok(_) => {
                            library.calendars.links.retain(|link| link.key() != key);
                            library.calendars.sent.remove(&key);
                            library.save_calendars();
                        }
                        Err(error) => library.tell_calendar(error),
                    }
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }

    fn tell_calendar(&mut self, error: Fault) {
        if self.calendars.told.as_ref() != Some(&error) {
            self.trouble = Some(error.trouble("Quire could not bring Apple Calendar up to date."));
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
                    self.drop_calendar(link, cx);
                }
                continue;
            };
            if self.calendars.sent.get(&key) == Some(&content) {
                continue;
            }
            self.calendars.sent.insert(key.clone(), content.clone());
            let answer = self.calendars.ask(Work::Follow(link.calendar, content));
            cx.spawn(async move |library, cx| {
                let answer = answer.await.unwrap_or_else(|_| Err("it gave no answer".into()));
                library
                    .update(cx, |library, cx| match answer {
                        Ok(Answer::Gone) if library.calendars.shows(&key.0, &key.1) => {
                            library.calendars.links.retain(|link| link.key() != key);
                            library.calendars.sent.remove(&key);
                            library.save_calendars();
                            library.trouble = Some(Trouble::new(
                                "A calendar made by Quire is no longer in Apple Calendar.",
                                "Its view is not shown there any more.",
                            ));
                            cx.notify();
                        }
                        Ok(_) => library.calendars.told = None,
                        Err(error) => {
                            library.calendars.sent.remove(&key);
                            library.tell_calendar(error);
                            cx.notify();
                        }
                    })
                    .ok();
            })
            .detach();
        }
    }
}

// ---------------------------------------------------------------- Apple Calendar

struct Job {
    task: Work,
    reply: oneshot::Sender<Result<Answer, Fault>>,
}

enum Work {
    Start(Content),
    Follow(String, Content),
    Stop(String),
}

enum Answer {
    Made(String),
    Done,
    /// Someone removed the calendar.
    Gone,
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq)]
enum Fault {
    Refused,
    Other(String),
}

impl Fault {
    fn trouble(&self, title: &str) -> Trouble {
        match self {
            Self::Refused => Trouble::refused(Permission::Calendars),
            Self::Other(error) => Trouble::new(title, error),
        }
    }
}

impl From<String> for Fault {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

impl From<&str> for Fault {
    fn from(error: &str) -> Self {
        Self::Other(error.into())
    }
}

fn say(error: Retained<NSError>) -> String {
    error.localizedDescription().to_string()
}

fn work(task: Work) -> Result<Answer, Fault> {
    allowed()?;
    // A new one each time, as an old one may not know what has changed since.
    let store = unsafe { EKEventStore::new() };
    let find = |id: &str| unsafe { store.calendarWithIdentifier(&NSString::from_str(id)) };
    match task {
        Work::Start(content) => {
            let calendar = make(&store, &content.title)?;
            let id = unsafe { calendar.calendarIdentifier() }.to_string();
            if let Err(error) = follow(&store, &calendar, &content) {
                // An empty calendar that nobody knows of must not stay behind.
                unsafe { store.reset() };
                if let Some(calendar) = find(&id) {
                    unsafe { store.removeCalendar_commit_error(&calendar, true) }.ok();
                }
                return Err(error.into());
            }
            Ok(Answer::Made(id))
        }
        Work::Follow(id, content) => match find(&id) {
            Some(calendar) => {
                follow(&store, &calendar, &content)?;
                Ok(Answer::Done)
            }
            None => Ok(Answer::Gone),
        },
        Work::Stop(id) => {
            let Some(calendar) = find(&id) else {
                return Ok(Answer::Gone);
            };
            let (ours, others) = events(&store, &calendar);
            if others {
                for event in ours.values().flatten() {
                    unsafe { store.removeEvent_span_commit_error(event, EKSpan::FutureEvents, false) }
                        .map_err(say)?;
                }
                unsafe { store.commit() }.map_err(say)?;
            } else {
                unsafe { store.removeCalendar_commit_error(&calendar, true) }.map_err(say)?;
            }
            Ok(Answer::Done)
        }
    }
}

/// Asks for access if that was never done.
fn allowed() -> Result<(), Fault> {
    if block_on(Permission::Calendars.ask()) {
        return Ok(());
    }
    Err(Fault::Refused)
}

/// Makes a calendar where new events go, or else wherever one can be made.
fn make(store: &EKEventStore, title: &str) -> Result<Retained<EKCalendar>, String> {
    let usual = unsafe { store.defaultCalendarForNewEvents().and_then(|calendar| calendar.source()) };
    let all = unsafe { store.sources() };
    let of = |kind: EKSourceType| all.iter().filter(move |source| unsafe { source.sourceType() } == kind);
    let sources: Vec<Retained<EKSource>> =
        usual.into_iter().chain(of(EKSourceType::CalDAV)).chain(of(EKSourceType::Local)).collect();
    let mut trouble = "there is no account to make a calendar in".to_owned();
    for source in sources {
        let calendar =
            unsafe { EKCalendar::calendarForEntityType_eventStore(EKEntityType::Event, store) };
        unsafe {
            calendar.setTitle(&NSString::from_str(title));
            calendar.setSource(Some(&source));
        }
        match unsafe { store.saveCalendar_commit_error(&calendar, true) } {
            Ok(()) => return Ok(calendar),
            Err(error) => trouble = say(error),
        }
    }
    Err(trouble)
}

type Ours = HashMap<String, Vec<Retained<EKEvent>>>;

/// The events of a calendar that lead to pages, by page, and whether there are any others.
fn events(store: &EKEventStore, calendar: &Retained<EKCalendar>) -> (Ours, bool) {
    let calendars = NSArray::from_retained_slice(std::slice::from_ref(calendar));
    let day = |year| moment(NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or_default().and_time(NaiveTime::MIN));
    let mut ours = Ours::new();
    let mut others = false;
    let mut known = HashSet::new();
    // EventKit looks through no more than four years at once.
    for year in (FIRST_YEAR..LAST_YEAR).step_by(3) {
        let found = unsafe {
            let span = store.predicateForEventsWithStartDate_endDate_calendars(
                &day(year),
                &day(year + 3),
                Some(&calendars),
            );
            store.eventsMatchingPredicate(&span)
        };
        for event in found.iter() {
            let id = unsafe { event.eventIdentifier() }.map(|id| id.to_string());
            if id.is_some_and(|id| !known.insert(id)) {
                continue;
            }
            match page_of_event(&event) {
                Some(page) => ours.entry(page).or_default().push(event),
                None => others = true,
            }
        }
    }
    (ours, others)
}

const FIRST_YEAR: i32 = 1970;
const LAST_YEAR: i32 = 2102;

fn page_of_event(event: &EKEvent) -> Option<String> {
    page_of(&unsafe { event.URL() }?.absoluteString()?.to_string())
}

/// Brings a calendar in line with a view, touching only what differs.
fn follow(
    store: &EKEventStore,
    calendar: &Retained<EKCalendar>,
    content: &Content,
) -> Result<(), String> {
    if unsafe { calendar.title() }.to_string() != content.title {
        unsafe { calendar.setTitle(&NSString::from_str(&content.title)) };
        unsafe { store.saveCalendar_commit_error(calendar, false) }.map_err(say)?;
    }
    let (mut ours, _) = events(store, calendar);
    for entry in &content.entries {
        use chrono::Datelike;
        // Out of what `events` finds, and so not to be kept track of.
        if entry.start.year() < FIRST_YEAR || entry.start.year() >= LAST_YEAR {
            continue;
        }
        let event = ours.get_mut(&entry.page).and_then(Vec::pop);
        if event.as_ref().is_some_and(|event| same(event, entry)) {
            continue;
        }
        let event = event.unwrap_or_else(|| unsafe {
            let event = EKEvent::eventWithEventStore(store);
            event.setCalendar(Some(calendar));
            event
        });
        fill(&event, entry);
        unsafe { store.saveEvent_span_commit_error(&event, EKSpan::ThisEvent, false) }.map_err(say)?;
    }
    // Those of rows that are gone, and copies.
    for event in ours.values().flatten() {
        unsafe { store.removeEvent_span_commit_error(event, EKSpan::FutureEvents, false) }.map_err(say)?;
    }
    unsafe { store.commit() }.map_err(say)
}

fn fill(event: &EKEvent, entry: &Entry) {
    unsafe {
        event.setTitle(Some(&NSString::from_str(&entry.title)));
        event.setURL(NSURL::URLWithString(&NSString::from_str(&link_to(&entry.page))).as_deref());
        event.setAllDay(entry.all_day);
        event.setStartDate(Some(&moment(entry.start)));
        event.setEndDate(Some(&moment(entry.end)));
    }
}

fn same(event: &EKEvent, entry: &Entry) -> bool {
    let (title, all_day, start, end) =
        unsafe { (event.title(), event.isAllDay(), event.startDate(), event.endDate()) };
    if title.to_string() != entry.title || all_day != entry.all_day {
        return false;
    }
    let near = |date: &NSDate, wanted: NaiveDateTime| {
        let apart = date.timeIntervalSince1970() - moment(wanted).timeIntervalSince1970();
        apart.abs() < 1.
    };
    if entry.all_day {
        // Which moment of the last day it ends at is up to EventKit.
        local(&start).date() == entry.start.date() && local(&end).date() == entry.end.date()
    } else {
        near(&start, entry.start) && near(&end, entry.end)
    }
}

pub fn moment(local: NaiveDateTime) -> Retained<NSDate> {
    // An hour that a change of the clocks skips is taken for the next one.
    let there = Local.from_local_datetime(&local).earliest();
    let there = there.or_else(|| Local.from_local_datetime(&(local + TimeDelta::hours(1))).earliest());
    let seconds = there.map_or(local.and_utc().timestamp(), |there| there.timestamp());
    NSDate::dateWithTimeIntervalSince1970(seconds as f64)
}

/// What the clocks here show at a moment, to the second.
pub fn local(moment: &NSDate) -> NaiveDateTime {
    let seconds = moment.timeIntervalSince1970().floor() as i64;
    let there = Local.timestamp_opt(seconds, 0).earliest();
    there.map(|there| there.naive_local()).unwrap_or_default()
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

    /// Without access, events can still be made, only not kept.
    #[test]
    fn an_event_is_the_same_until_something_changes() {
        let store = unsafe { EKEventStore::new() };
        for text in ["2026-12-24", "2026-12-24/2027-01-02", "2026-12-24T18:00", "2026-03-29T02:30", "2026-12-24T18:00/2026-12-25"] {
            let entry = Entry::new("a:b", "Dinner", range(text));
            let event = unsafe { EKEvent::eventWithEventStore(&store) };
            fill(&event, &entry);
            assert!(same(&event, &entry), "{text}");
            assert_eq!(page_of_event(&event).as_deref(), Some("a:b"));
            for other in [
                Entry { title: "Lunch".into(), ..entry.clone() },
                Entry { end: entry.end + TimeDelta::days(1), ..entry.clone() },
                Entry { all_day: !entry.all_day, ..entry.clone() },
            ] {
                assert!(!same(&event, &other), "{text}");
                fill(&event, &other);
                assert!(same(&event, &other), "{text}");
                fill(&event, &entry);
                assert!(same(&event, &entry), "{text}");
            }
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
