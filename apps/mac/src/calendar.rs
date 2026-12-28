//! Shows the rows of a database view in Apple Calendar, in a calendar made for it or in one that is
//! there already, of any account that Apple Calendar has.
//!
//! It goes one way: that calendar follows the view, and what is changed there is put back. An event
//! leads to its page by its address, which is also how it is known to be one of ours; others are
//! never touched. Google keeps no addresses and has no calendars made from here, so in a calendar
//! that was there already the notes of an event say it too. Which views are shown is remembered on
//! this Mac and not in the folder, as two Macs that share it would otherwise both fill a calendar.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, TimeZone};
use futures::channel::oneshot;
use futures::executor::block_on;
use gpui::{AsyncApp, Context, Task};
use objc2::rc::{Retained, autoreleasepool};
use objc2_event_kit::{
    EKCalendar, EKEntityType, EKEvent, EKEventStore, EKSourceType,
    EKSpan,
};
use objc2_foundation::{NSArray, NSDate, NSError, NSString, NSURL};
use quire_core::database::value_of;
use quire_core::date::{DateRange, Stamp};
use quire_core::store::Workspace;
use serde_json::{Value as Json, json};

use crate::ask::{self, Trouble, sentence};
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

/// What the calendars made here begin with.
const NAME: &str = "Quire – ";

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
        "Calendar" => format!("{NAME}{}", node.title()),
        name => format!("{NAME}{}: {name}", node.title()),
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
    /// Whether it was made for the view, and so goes with it.
    made: bool,
}

type Key = (String, String);

impl Link {
    fn key(&self) -> Key {
        (self.database.clone(), self.view.clone())
    }

    fn target(&self) -> Target {
        Target { id: self.calendar.clone(), made: self.made }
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
                // There was no choice once.
                made: link["made"].as_bool().unwrap_or(true),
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
            json!({
                "folder": self.folder,
                "database": link.database,
                "view": link.view,
                "calendar": link.calendar,
                "made": link.made,
            })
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
        let accounts = self.calendars.ask(Work::Accounts);
        cx.spawn(async move |library, cx| {
            let accounts = accounts.await.unwrap_or_else(|_| Err("it gave no answer".into()));
            let goal = match accounts {
                Ok(Answer::Accounts(accounts)) => choose(accounts, &content.title, cx).await,
                Ok(_) => Ok(None),
                Err(error) => Err(error),
            };
            let started = library.update(cx, |library, _| match &goal {
                Ok(Some(goal)) => Some(library.calendars.ask(Work::Start(goal.clone(), content.clone()))),
                _ => None,
            });
            let answer = match (goal, started) {
                (Err(error), _) => Err(error),
                (_, Ok(Some(answer))) => answer.await.unwrap_or_else(|_| Err("it gave no answer".into())),
                // Thought better of.
                _ => Ok(Answer::Done),
            };
            library
                .update(cx, |library, cx| {
                    library.calendars.pending.remove(&key);
                    match answer {
                        Ok(Answer::Started(Target { id: calendar, made })) => {
                            let (database, view) = key.clone();
                            library.calendars.links.push(Link { database, view, calendar, made });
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
        let answer = self.calendars.ask(Work::Stop(link.target()));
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
            let answer = self.calendars.ask(Work::Follow(link.target(), content));
            cx.spawn(async move |library, cx| {
                let answer = answer.await.unwrap_or_else(|_| Err("it gave no answer".into()));
                library
                    .update(cx, |library, cx| match answer {
                        Ok(Answer::Gone) if library.calendars.shows(&key.0, &key.1) => {
                            library.calendars.links.retain(|link| link.key() != key);
                            library.calendars.sent.remove(&key);
                            library.save_calendars();
                            library.trouble = Some(Trouble::new(
                                "A calendar that Quire filled is no longer in Apple Calendar.",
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
    /// Tells where a view could go.
    Accounts,
    Start(Goal, Content),
    Follow(Target, Content),
    Stop(Target),
}

/// The calendar that a view goes into.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    id: String,
    made: bool,
}

/// Where a view is to go.
#[derive(Clone, Debug, PartialEq)]
enum Goal {
    /// Into a new calendar of this account.
    New(String),
    /// Into this calendar.
    Into(String),
}

/// An account that Apple Calendar has, with those of its calendars that can be written in.
#[derive(Clone, Debug, PartialEq)]
struct Account {
    id: String,
    title: String,
    /// Whether calendars can be made in it from here.
    makes: bool,
    /// Whether new events go there.
    usual: bool,
    /// By id, and what they are called.
    calendars: Vec<(String, String)>,
}

enum Answer {
    Accounts(Vec<Account>),
    Started(Target),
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
        Work::Accounts => Ok(Answer::Accounts(accounts(&store))),
        Work::Start(Goal::Into(id), content) => {
            let calendar = find(&id).ok_or("that calendar is no longer there")?;
            follow(&store, &calendar, false, &content)?;
            Ok(Answer::Started(Target { id, made: false }))
        }
        Work::Start(Goal::New(account), content) => {
            let calendar = make(&store, &account, &content.title)?;
            let id = unsafe { calendar.calendarIdentifier() }.to_string();
            if let Err(error) = follow(&store, &calendar, true, &content) {
                // An empty calendar that nobody knows of must not stay behind.
                unsafe { store.reset() };
                if let Some(calendar) = find(&id) {
                    unsafe { store.removeCalendar_commit_error(&calendar, true) }.ok();
                }
                return Err(error.into());
            }
            Ok(Answer::Started(Target { id, made: true }))
        }
        Work::Follow(Target { id, made }, content) => match find(&id) {
            Some(calendar) => {
                follow(&store, &calendar, made, &content)?;
                Ok(Answer::Done)
            }
            None => Ok(Answer::Gone),
        },
        Work::Stop(Target { id, made }) => {
            let Some(calendar) = find(&id) else {
                return Ok(Answer::Gone);
            };
            let (ours, others) = events(&store, &calendar, made, FIRST_YEAR..LAST_YEAR);
            if others || !made {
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

/// The accounts that there are, first of all the one that new events go to.
fn accounts(store: &EKEventStore) -> Vec<Account> {
    let usual = unsafe { store.defaultCalendarForNewEvents().and_then(|calendar| calendar.source()) };
    let usual = usual.map(|source| unsafe { source.sourceIdentifier() }.to_string());
    let all = unsafe { store.calendarsForEntityType(EKEntityType::Event) };
    let mut accounts: Vec<Account> = unsafe { store.sources() }
        .iter()
        .map(|source| {
            let id = unsafe { source.sourceIdentifier() }.to_string();
            let kind = unsafe { source.sourceType() };
            let title = match kind {
                // It is only called “Default” to programs.
                EKSourceType::Local => "On My Mac".to_owned(),
                _ => unsafe { source.title() }.to_string(),
            };
            let within = |calendar: &Retained<EKCalendar>| {
                let of = unsafe { calendar.source() };
                of.is_some_and(|of| unsafe { of.sourceIdentifier() }.to_string() == id)
                    && unsafe { calendar.allowsContentModifications() }
            };
            let calendars = all.iter().filter(within).map(|calendar| {
                let id = unsafe { calendar.calendarIdentifier() }.to_string();
                (id, unsafe { calendar.title() }.to_string())
            });
            let mut calendars: Vec<_> = calendars.collect();
            calendars.sort_by_cached_key(|(_, title)| title.to_lowercase());
            let holds = [EKSourceType::CalDAV, EKSourceType::Local, EKSourceType::Exchange].contains(&kind);
            let usual = usual.as_ref() == Some(&id);
            Account { makes: holds && !is_google(&title), usual, id, title, calendars }
        })
        .collect();
    accounts.sort_by_cached_key(|account| (!account.usual, account.title.to_lowercase()));
    accounts
}

/// Google takes events from here but no new calendars. EventKit does not say so beforehand, and what the
/// account is called is all there is to go by.
fn is_google(account: &str) -> bool {
    let account = account.to_lowercase();
    account.contains("google") || account.contains("gmail")
}

/// The places that a view can go to by their accounts, with what each is called. Calendars that another
/// view goes into are left out, as each would take away what the other put there.
fn places(accounts: Vec<Account>, taken: &[String]) -> Vec<(String, Vec<(String, Goal)>)> {
    let places = accounts.into_iter().map(|account| {
        let new = account.makes.then(|| ("New Calendar".to_owned(), Goal::New(account.id)));
        let calendars = account.calendars.into_iter().filter(|(id, _)| !taken.contains(id));
        let calendars = calendars.map(|(id, title)| (title, Goal::Into(id)));
        (account.title, new.into_iter().chain(calendars).collect::<Vec<_>>())
    });
    places.filter(|(_, places)| !places.is_empty()).collect()
}

/// Has the person say where a view is to go, if there is more than one place. `None` if nowhere.
async fn choose(accounts: Vec<Account>, title: &str, cx: &AsyncApp) -> Result<Option<Goal>, Fault> {
    let taken: Vec<String> =
        stored().iter().filter_map(|link| link["calendar"].as_str().map(str::to_owned)).collect();
    let google = accounts.iter().any(|account| is_google(&account.title));
    let places = places(accounts, &taken);
    let mut goals: Vec<Goal> =
        places.iter().flat_map(|(_, places)| places.iter().map(|(_, goal)| goal.clone())).collect();
    match goals.len() {
        0 => return Err("there is no account to make a calendar in".into()),
        1 => return Ok(goals.pop()),
        _ => {}
    }
    let first = goals.iter().position(|goal| matches!(goal, Goal::New(_))).unwrap_or(0);
    let names = places.into_iter().map(|(account, places)| {
        (account, places.into_iter().map(|(name, _)| name).collect())
    });
    let chosen = ask::chooses(
        format!("Where should “{}” be shown?", title.strip_prefix(NAME).unwrap_or(title)),
        if google {
            "What a calendar already has in it stays as it is. New calendars can’t be added to Google from here, but you can make one on its website and choose it."
        } else {
            "What a calendar already has in it stays as it is."
        },
        "Show",
        names.collect(),
        first,
        cx,
    );
    Ok(chosen.await.and_then(|index| goals.get(index).cloned()))
}

/// Makes a calendar in an account.
fn make(store: &EKEventStore, account: &str, title: &str) -> Result<Retained<EKCalendar>, String> {
    let source = unsafe { store.sourceWithIdentifier(&NSString::from_str(account)) };
    let source = source.ok_or("that account is no longer there")?;
    let calendar = unsafe { EKCalendar::calendarForEntityType_eventStore(EKEntityType::Event, store) };
    unsafe {
        calendar.setTitle(&NSString::from_str(title));
        calendar.setSource(Some(&source));
    }
    unsafe { store.saveCalendar_commit_error(&calendar, true) }.map_err(|error| {
        let error = sentence(&say(error));
        format!("{error} You can choose a calendar that this account already has instead.")
    })?;
    Ok(calendar)
}

type Ours = HashMap<String, Vec<Retained<EKEvent>>>;

/// The events that Quire put into a calendar in these years, by page, and whether there are any others.
fn events(
    store: &EKEventStore,
    calendar: &Retained<EKCalendar>,
    made: bool,
    years: Range<i32>,
) -> (Ours, bool) {
    let calendars = NSArray::from_retained_slice(std::slice::from_ref(calendar));
    let day = |year| moment(NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or_default().and_time(NaiveTime::MIN));
    let mut ours = Ours::new();
    let mut others = false;
    let mut known = HashSet::new();
    // EventKit looks through no more than four years at once.
    for year in years.step_by(3) {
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
            match page_of_event(&event, made) {
                Some(page) => ours.entry(page).or_default().push(event),
                None => others = true,
            }
        }
    }
    (ours, others)
}

const FIRST_YEAR: i32 = 1970;
const LAST_YEAR: i32 = 2102;

/// How far around what a view shows it is looked for what it showed before, in a calendar that may be
/// full of other things.
const NEAR: i32 = 5;

/// The years to look through for events of ours, given those that a view has and this one.
fn years(entries: &[Entry], made: bool, now: i32) -> Range<i32> {
    if made {
        return FIRST_YEAR..LAST_YEAR;
    }
    let years = || entries.iter().map(|entry| entry.start.year()).chain([now]);
    let (first, last) = (years().min().unwrap_or(now), years().max().unwrap_or(now));
    (first - NEAR).max(FIRST_YEAR)..(last + NEAR + 1).min(LAST_YEAR)
}

/// The page of an event that Quire put there. In a calendar that was there already, only the notes count:
/// someone may have given an event of their own the address of a page.
fn page_of_event(event: &EKEvent, made: bool) -> Option<String> {
    if made {
        return page_of(&unsafe { event.URL() }?.absoluteString()?.to_string());
    }
    page_of_notes(&unsafe { event.notes() }?.to_string())
}

const SIGN: &str = "Kept up to date by Quire";

fn notes_for(page: &str) -> String {
    format!("{SIGN}\n{}", link_to(page))
}

/// What notes made here lead to, also once Google has made a web page of them.
fn page_of_notes(notes: &str) -> Option<String> {
    let (_, signed) = notes.split_once(SIGN)?;
    let link = &signed[signed.find(LINK)?..];
    let end = link.find(|letter: char| letter.is_whitespace() || "\"'<>".contains(letter));
    page_of(&link[..end.unwrap_or(link.len())])
}

/// Brings a calendar in line with a view, touching only what differs.
fn follow(
    store: &EKEventStore,
    calendar: &Retained<EKCalendar>,
    made: bool,
    content: &Content,
) -> Result<(), String> {
    if made && unsafe { calendar.title() }.to_string() != content.title {
        unsafe { calendar.setTitle(&NSString::from_str(&content.title)) };
        unsafe { store.saveCalendar_commit_error(calendar, false) }.map_err(say)?;
    }
    let years = years(&content.entries, made, Local::now().year());
    let (mut ours, _) = events(store, calendar, made, years);
    for entry in &content.entries {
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
        fill(&event, entry, made);
        unsafe { store.saveEvent_span_commit_error(&event, EKSpan::ThisEvent, false) }.map_err(say)?;
    }
    // Those of rows that are gone, and copies.
    for event in ours.values().flatten() {
        unsafe { store.removeEvent_span_commit_error(event, EKSpan::FutureEvents, false) }.map_err(say)?;
    }
    unsafe { store.commit() }.map_err(say)
}

fn fill(event: &EKEvent, entry: &Entry, made: bool) {
    // Someone may have added to those of an event that is there.
    if !made && page_of_event(event, false).as_ref() != Some(&entry.page) {
        unsafe { event.setNotes(Some(&NSString::from_str(&notes_for(&entry.page)))) };
    }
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
    fn notes_lead_back_to_their_page() {
        assert_eq!(page_of_notes(&notes_for("a b/ü")).as_deref(), Some("a b/ü"));
        // As Google may hand them back, and with what someone wrote below.
        let web = "Kept up to date by Quire<br><a href=\"quire://page/4f2a\">quire://page/4f2a</a>";
        assert_eq!(page_of_notes(web).as_deref(), Some("4f2a"));
        assert_eq!(page_of_notes(&format!("{}\nBring cake", notes_for("4f2a"))).as_deref(), Some("4f2a"));
        // An event of one's own with a link to a page is not one of ours.
        assert_eq!(page_of_notes("See quire://page/4f2a"), None);
    }

    #[test]
    fn a_full_calendar_is_looked_through_only_nearby() {
        let entry = |text| Entry::new("a", "A", range(text));
        let entries = [entry("2019-03-01"), entry("2027-01-01")];
        assert_eq!(years(&entries, false, 2026), 2014..2033);
        assert_eq!(years(&[], false, 2026), 2021..2032);
        assert_eq!(years(&[], true, 2026), FIRST_YEAR..LAST_YEAR);
    }

    #[test]
    fn views_go_into_new_calendars_but_not_at_google() {
        let account = |title: &str, calendars: &[&str]| Account {
            id: title.into(),
            title: title.into(),
            makes: !is_google(title),
            usual: false,
            calendars: calendars.iter().map(|title| (title.to_lowercase(), (*title).into())).collect(),
        };
        let accounts = vec![account("iCloud", &["Home"]), account("Google", &["Work", "Quire"])];
        let found = places(accounts, &["work".into()]);
        let into = |title: &str| (title.to_owned(), Goal::Into(title.to_lowercase()));
        assert_eq!(
            found,
            [
                ("iCloud".into(), vec![("New Calendar".into(), Goal::New("iCloud".into())), into("Home")]),
                ("Google".into(), vec![into("Quire")]),
            ]
        );
        // With nothing left in it, an account is not named.
        assert!(places(vec![account("Gmail", &["Work"])], &["work".into()]).is_empty());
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
            fill(&event, &entry, true);
            assert!(same(&event, &entry), "{text}");
            assert_eq!(page_of_event(&event, true).as_deref(), Some("a:b"));
            // Among those of someone else, only what the notes say counts.
            assert_eq!(page_of_event(&event, false), None);
            fill(&event, &entry, false);
            assert_eq!(page_of_event(&event, false).as_deref(), Some("a:b"));
            for other in [
                Entry { title: "Lunch".into(), ..entry.clone() },
                Entry { end: entry.end + TimeDelta::days(1), ..entry.clone() },
                Entry { all_day: !entry.all_day, ..entry.clone() },
            ] {
                assert!(!same(&event, &other), "{text}");
                fill(&event, &other, true);
                assert!(same(&event, &other), "{text}");
                fill(&event, &entry, true);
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
