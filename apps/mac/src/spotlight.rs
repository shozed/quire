//! Has Spotlight find pages by their titles and by what is in them.
//!
//! It is given all pages of the folder that is open, and then only those that changed. A click on one
//! that it found comes to the app's delegate as an activity to go on with, which GPUI does not listen
//! for, so its class is taught to here.

use std::collections::HashMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use block2::RcBlock;
use chrono::{Local, NaiveDate};
use gpui::{Context, Task};
use objc2::ffi::class_addMethod;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{AnyThread, sel};
use objc2_core_spotlight::{
    CSSearchableIndex, CSSearchableItem, CSSearchableItemActionType,
    CSSearchableItemActivityIdentifier, CSSearchableItemAttributeSet,
};
use objc2_foundation::{NSArray, NSBundle, NSError, NSString, NSUserActivity};
use objc2_uniform_type_identifiers::UTTypeText;
use quire_core::store::{Node, Workspace};
use quire_core::{Block, BlockKind};
use serde_json::{Value as Json, json};

use crate::calendar::moment;
use crate::library::Library;

const SOON: Duration = Duration::from_secs(3);
/// How many pages it is given at once, and how long the app then has for other things.
const MOST: usize = 50;
const PAUSE: Duration = Duration::from_millis(100);
/// How long it may take to answer. After that it counts as having refused.
const ANSWER: Duration = Duration::from_secs(30);
/// How long it is left alone after it refused something. Each time in a row doubles it, up to the longest.
const REST: Duration = Duration::from_secs(10);
const LONGEST: Duration = Duration::from_secs(60 * 60);
/// How much of a page is looked through, in letters, and how much of it is shown.
const TEXT: usize = 50_000;
const LINE: usize = 200;
/// Another number has every page handed over again.
const FORM: u8 = 1;
/// The system may lose what it was given, so it is given everything again after so many days.
const DAYS: i64 = 7;

// ---------------------------------------------------------------- what it is told

pub struct Spotlight {
    index: Retained<CSSearchableIndex>,
    book: Book,
    /// What the system knows this app by, as each app has pages of its own there.
    app: String,
    /// The day on which giving it everything was last begun.
    whole: NaiveDate,
    soon: Option<Task<()>>,
}

/// Keeps track of what Spotlight has taken.
#[derive(Default)]
struct Book {
    /// The pages that the system has, each with what stands for its content as it was then.
    known: HashMap<String, u64>,
    /// Set when `known` is not as it was saved.
    changed: bool,
    given: Option<Given>,
    /// How often in a row it has refused, and until when it is left alone for that.
    refused: u32,
    rest: Option<Instant>,
}

/// What was handed over last, for as long as there is no answer.
struct Given {
    /// Pages with what stands for their content, or with nothing if they are to go.
    pages: Vec<(String, Option<u64>)>,
    at: Instant,
    /// Whether it was taken.
    answer: Arc<OnceLock<bool>>,
}

impl Book {
    /// Looks at the answer to what was given last. Says how long to wait before more is given, if at all.
    fn wait(&mut self, now: Instant) -> Option<Duration> {
        if let Some(given) = self.given.take() {
            let late = now.duration_since(given.at) >= ANSWER;
            match given.answer.get() {
                None if !late => {
                    self.given = Some(given);
                    return Some(PAUSE);
                }
                Some(true) => {
                    for (page, mark) in given.pages {
                        match mark {
                            Some(mark) => self.known.insert(page, mark),
                            None => self.known.remove(&page),
                        };
                    }
                    self.changed = true;
                    self.refused = 0;
                }
                // What was refused is not written down, so it is given again after the rest.
                _ => {
                    let rest = REST.saturating_mul(2_u32.saturating_pow(self.refused));
                    self.refused += 1;
                    self.rest = Some(now + rest.min(LONGEST));
                }
            }
        }
        let left = self.rest?.saturating_duration_since(now);
        if left.is_zero() {
            self.rest = None;
            return None;
        }
        Some(left)
    }
}

fn file() -> Option<PathBuf> {
    Some(quire_core::system::home()?.join("spotlight.json"))
}

impl Spotlight {
    /// `None` for a program that is not in an app, such as while it is being worked on.
    pub fn load() -> Option<Self> {
        let app = NSBundle::mainBundle().bundleIdentifier()?.to_string();
        if !unsafe { CSSearchableIndex::isIndexingAvailable() } {
            return None;
        }
        let text = file()
            .and_then(|file| fs::read_to_string(file).ok())
            .unwrap_or_default();
        let json: Json = serde_json::from_str(&text).unwrap_or_default();
        // Until 27.2 Quire was known by another name, and what it has given by that is not there for this one.
        let json = if json["app"] == app.as_str() { json } else { Json::Null };
        let whole = json["whole"]
            .as_str()
            .and_then(|day| day.parse::<NaiveDate>().ok());
        let today = Local::now().date_naive();
        let whole = whole.filter(|day| (0..DAYS).contains(&(today - *day).num_days()));
        let pages = json["pages"].as_object().into_iter().flatten();
        // Those that are too old are still known to be there, for when they are to go.
        let mark = |mark: &Json| {
            if whole.is_some() {
                mark.as_u64().unwrap_or(0)
            } else {
                0
            }
        };
        Some(Self {
            index: unsafe { CSSearchableIndex::defaultSearchableIndex() },
            book: Book {
                known: pages.map(|(page, own)| (page.clone(), mark(own))).collect(),
                ..Book::default()
            },
            app,
            whole: whole.unwrap_or(today),
            soon: None,
        })
    }

    /// Writes down what it has, if that is not written down yet.
    fn save(&mut self) {
        if !std::mem::take(&mut self.book.changed) {
            return;
        }
        let day = self.whole.to_string();
        let json = json!({ "app": self.app, "whole": day, "pages": self.book.known });
        // If this fails, it is given again what it has.
        if let Some(file) = file() {
            fs::write(file, format!("{json:#}\n")).ok();
        }
    }

    /// Notes what is being handed over, and gives what is to be called with the answer.
    fn give(&mut self, pages: Vec<(String, Option<u64>)>) -> RcBlock<dyn Fn(*mut NSError)> {
        let answer = Arc::new(OnceLock::new());
        self.book.given = Some(Given {
            pages,
            at: Instant::now(),
            answer: answer.clone(),
        });
        RcBlock::new(move |error: *mut NSError| {
            answer.set(error.is_null()).ok();
        })
    }

    /// Hands over some of what changed. Says when to go on, or nothing once it has everything.
    fn update(&mut self, workspace: &Workspace) -> Option<Duration> {
        if let Some(wait) = self.book.wait(Instant::now()) {
            if self.book.rest.is_some() {
                self.save();
            }
            return Some(wait);
        }
        let marks: HashMap<&str, u64> = workspace
            .nodes()
            .filter(|node| !workspace.is_template(&node.row.id))
            .map(|node| (node.row.id.as_str(), mark(node, workspace)))
            .collect();
        let known = &self.book.known;
        let gone: Vec<String> = known
            .keys()
            .filter(|page| !marks.contains_key(page.as_str()))
            .cloned()
            .collect();
        if !gone.is_empty() {
            let names: Vec<_> = gone.iter().map(|page| NSString::from_str(page)).collect();
            let names = NSArray::from_retained_slice(&names);
            let done = self.give(gone.into_iter().map(|page| (page, None)).collect());
            unsafe {
                self.index
                    .deleteSearchableItemsWithIdentifiers_completionHandler(&names, Some(&done));
            }
            return Some(PAUSE);
        }
        let some: Vec<(&str, u64)> = marks
            .into_iter()
            .filter(|(page, mark)| known.get(*page) != Some(mark))
            .take(MOST)
            .collect();
        if some.is_empty() {
            self.save();
            return None;
        }
        let nodes = some.iter().filter_map(|(page, _)| workspace.node(page));
        let items: Vec<_> = nodes.map(|node| item(node, workspace)).collect();
        let items = NSArray::from_retained_slice(&items);
        let pages = some.iter().map(|(page, mark)| ((*page).to_owned(), Some(*mark)));
        let done = self.give(pages.collect());
        unsafe {
            self.index
                .indexSearchableItems_completionHandler(&items, Some(&done));
        }
        Some(PAUSE)
    }
}

/// The pages that a page is in, as `Quire › Release Notes`.
fn place(node: &Node, workspace: &Workspace) -> String {
    let above = workspace.ancestors(&node.row.id);
    above
        .iter()
        .map(|node| node.title())
        .collect::<Vec<_>>()
        .join(" › ")
}

/// Stands for all that Spotlight is told of a page.
fn mark(node: &Node, workspace: &Workspace) -> u64 {
    let mut hasher = DefaultHasher::new();
    (FORM, node.title(), place(node, workspace), &node.body).hash(&mut hasher);
    // Nought is for those to be given again.
    hasher.finish().max(1)
}

/// The words of a page, a block to a line.
fn words(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        if out.len() > TEXT {
            break;
        }
        let texts: Vec<&str> = match &block.kind {
            BlockKind::Table(table) => table
                .rows
                .iter()
                .flatten()
                .map(|cell| cell.as_str())
                .collect(),
            _ => vec![block.text.as_str()],
        };
        for text in texts
            .into_iter()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(text);
        }
    }
    out.chars().take(TEXT).collect()
}

/// What is under a title in the list: where the page is, and how it starts.
fn line(place: &str, words: &str) -> String {
    let start: String = words.replace('\n', " ").chars().take(LINE).collect();
    let parts = [place, start.trim()];
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" — ")
}

fn item(node: &Node, workspace: &Workspace) -> Retained<CSSearchableItem> {
    let words = if node.is_database() {
        node.body.clone()
    } else {
        words(&workspace.blocks(&node.row.id))
    };
    let title = NSString::from_str(node.title());
    let edited = node.row.edited;
    // SAFETY: These only set what the item says, all of the types that it declares.
    unsafe {
        let about = CSSearchableItemAttributeSet::initWithContentType(
            CSSearchableItemAttributeSet::alloc(),
            UTTypeText,
        );
        about.setTitle(Some(&title));
        about.setDisplayName(Some(&title));
        about.setContentDescription(Some(&NSString::from_str(&line(
            &place(node, workspace),
            &words,
        ))));
        about.setTextContent(Some(&NSString::from_str(&words)));
        about.setContentModificationDate(Some(&moment(
            edited.date.and_time(edited.time.unwrap_or_default()),
        )));
        let item = CSSearchableItem::initWithUniqueIdentifier_domainIdentifier_attributeSet(
            CSSearchableItem::alloc(),
            Some(&NSString::from_str(&node.row.id)),
            Some(&NSString::from_str("pages")),
            &about,
        );
        // Or it would forget them after a month.
        item.setExpirationDate(Some(&objc2_foundation::NSDate::distantFuture()));
        item
    }
}

impl Library {
    /// Has Spotlight follow what has changed, in a moment.
    pub fn spotlight_soon(&mut self, cx: &mut Context<Self>) {
        let Some(spotlight) = &mut self.spotlight else {
            return;
        };
        spotlight.soon = Some(cx.spawn(async move |library, cx| {
            cx.background_executor().timer(SOON).await;
            let update = |library: &mut Library, _: &mut Context<Library>| {
                library
                    .spotlight
                    .as_mut()
                    .and_then(|spotlight| spotlight.update(&library.workspace))
            };
            while let Ok(Some(wait)) = library.update(cx, update) {
                cx.background_executor().timer(wait).await;
            }
        }));
    }
}

// ---------------------------------------------------------------- what was clicked

type Tell = Box<dyn Fn(&str) + Send + Sync>;
type Continue = unsafe extern "C-unwind" fn(
    &AnyObject,
    Sel,
    *mut AnyObject,
    &NSUserActivity,
    *mut AnyObject,
) -> Bool;

static TELL: OnceLock<Tell> = OnceLock::new();

/// Has `tell` hear of the pages that are chosen in Spotlight. To be called before the app runs, as
/// that may be what it is opened for.
pub fn listen(tell: impl Fn(&str) + Send + Sync + 'static) {
    let Some(class) = AnyClass::get(c"GPUIApplicationDelegate") else {
        return;
    };
    if TELL.set(Box::new(tell)).is_err() {
        return;
    }
    // SAFETY: It is of the type that AppKit declares for this method, which the class does not have.
    unsafe {
        class_addMethod(
            std::ptr::from_ref(class).cast_mut(),
            sel!(application:continueUserActivity:restorationHandler:),
            std::mem::transmute::<Continue, Imp>(go_on),
            c"B@:@@@?".as_ptr(),
        );
    }
}

unsafe extern "C-unwind" fn go_on(
    _: &AnyObject,
    _: Sel,
    _: *mut AnyObject,
    activity: &NSUserActivity,
    _: *mut AnyObject,
) -> Bool {
    let (found, key) = unsafe {
        (
            CSSearchableItemActionType,
            CSSearchableItemActivityIdentifier,
        )
    };
    if *activity.activityType() != *found {
        return Bool::NO;
    }
    let page = activity.userInfo().and_then(|info| info.objectForKey(key));
    let page = page.and_then(|page| page.downcast::<NSString>().ok());
    if let (Some(page), Some(tell)) = (page, TELL.get()) {
        tell(&page.to_string());
        return Bool::YES;
    }
    Bool::NO
}

#[cfg(test)]
mod tests {
    use quire_core::block::Table;

    use super::*;

    fn given(page: &str, mark: Option<u64>, at: Instant, answer: Option<bool>) -> Option<Given> {
        let cell = OnceLock::new();
        if let Some(answer) = answer {
            cell.set(answer).unwrap();
        }
        Some(Given {
            pages: vec![(page.to_owned(), mark)],
            at,
            answer: Arc::new(cell),
        })
    }

    #[test]
    fn what_is_taken_is_written_down() {
        let now = Instant::now();
        let mut book = Book {
            given: given("a", Some(7), now, None),
            ..Book::default()
        };
        assert_eq!(book.wait(now), Some(PAUSE));
        assert!(book.known.is_empty() && book.given.is_some());
        book.given = given("a", Some(7), now, Some(true));
        assert_eq!(book.wait(now), None);
        assert_eq!(book.known.get("a"), Some(&7));
        book.given = given("a", None, now, Some(true));
        assert_eq!(book.wait(now), None);
        assert!(book.known.is_empty() && book.changed);
    }

    #[test]
    fn it_is_left_alone_for_longer_each_time_it_refuses() {
        let mut now = Instant::now();
        let mut book = Book::default();
        book.known.insert("kept".to_owned(), 3);
        let mut waits = Vec::new();
        for _ in 0..40 {
            book.given = given("a", Some(7), now, Some(false));
            let wait = book.wait(now).unwrap();
            // A change in between does not cut it short.
            assert_eq!(book.wait(now + wait / 2), Some(wait - wait / 2));
            now += wait;
            assert_eq!(book.wait(now), None);
            waits.push(wait.as_secs());
        }
        assert_eq!(waits[..4], [10, 20, 40, 80]);
        assert_eq!(waits[39], LONGEST.as_secs());
        // The others need not be given again.
        assert_eq!(book.known.len(), 1);
        assert!(!book.changed);
        // Once it takes something, it starts over.
        book.given = given("a", Some(7), now, Some(true));
        assert_eq!(book.wait(now), None);
        book.given = given("b", Some(7), now, Some(false));
        assert_eq!(book.wait(now), Some(REST));
    }

    #[test]
    fn no_answer_is_a_refusal_in_the_end() {
        let now = Instant::now();
        let mut book = Book {
            given: given("a", Some(7), now, None),
            ..Book::default()
        };
        assert_eq!(book.wait(now + ANSWER / 2), Some(PAUSE));
        assert_eq!(book.wait(now + ANSWER), Some(REST));
        assert!(book.given.is_none() && book.known.is_empty());
    }

    #[test]
    fn a_page_is_put_in_words() {
        let mut table = Table::new(1, 2);
        table.rows[0] = vec!["left".into(), "right".into()];
        let blocks = [
            Block::paragraph("First "),
            Block::default(),
            Block::new(BlockKind::Divider, ""),
            Block::new(BlockKind::Table(table), ""),
        ];
        assert_eq!(words(&blocks), "First\nleft\nright");
        assert_eq!(
            line("Quire › Bugs", "First\nleft"),
            "Quire › Bugs — First left"
        );
        assert_eq!(line("", "First"), "First");
        assert_eq!(line("Quire", ""), "Quire");
    }
}
