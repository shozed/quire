//! Has Spotlight find pages by their titles and by what is in them.
//!
//! It is given all pages of the folder that is open, and then only those that changed. A click on one
//! that it found comes to the app's delegate as an activity to go on with, which GPUI does not listen
//! for, so its class is taught to here.

use std::collections::HashMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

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
    /// The pages that the system has, each with what stands for its content as it was then.
    known: HashMap<String, u64>,
    /// What the system knows this app by, as each app has pages of its own there.
    app: String,
    /// The day on which it was last given everything.
    whole: Option<NaiveDate>,
    /// Set when it would not take something.
    failed: Arc<AtomicBool>,
    soon: Option<Task<()>>,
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
        let whole =
            whole.filter(|day| (0..DAYS).contains(&(Local::now().date_naive() - *day).num_days()));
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
            known: pages.map(|(page, own)| (page.clone(), mark(own))).collect(),
            app,
            whole,
            failed: Arc::default(),
            soon: None,
        })
    }

    fn save(&self) {
        let day = self.whole.map(|day| day.to_string());
        let json = json!({ "app": self.app, "whole": day, "pages": self.known });
        // If this fails, it is given again what it has.
        if let Some(file) = file() {
            fs::write(file, format!("{json:#}\n")).ok();
        }
    }

    fn done(&self) -> RcBlock<dyn Fn(*mut NSError)> {
        let failed = self.failed.clone();
        RcBlock::new(move |error: *mut NSError| {
            if !error.is_null() {
                failed.store(true, Ordering::Relaxed);
            }
        })
    }

    /// Hands over some of what changed. Says whether there is more.
    fn update(&mut self, workspace: &Workspace) -> bool {
        if self.failed.swap(false, Ordering::Relaxed) {
            self.known.values_mut().for_each(|mark| *mark = 0);
        }
        let marks: HashMap<&str, u64> = workspace
            .nodes()
            .filter(|node| !workspace.is_template(&node.row.id))
            .map(|node| (node.row.id.as_str(), mark(node, workspace)))
            .collect();
        let gone: Vec<String> = self
            .known
            .keys()
            .filter(|page| !marks.contains_key(page.as_str()))
            .cloned()
            .collect();
        if !gone.is_empty() {
            let names: Vec<_> = gone.iter().map(|page| NSString::from_str(page)).collect();
            let names = NSArray::from_retained_slice(&names);
            unsafe {
                self.index
                    .deleteSearchableItemsWithIdentifiers_completionHandler(
                        &names,
                        Some(&self.done()),
                    );
            }
            self.known.retain(|page, _| !gone.contains(page));
        }
        let mut new = marks
            .into_iter()
            .filter(|(page, mark)| self.known.get(*page) != Some(mark));
        let some: Vec<(&str, u64)> = new.by_ref().take(MOST).collect();
        let more = new.next().is_some();
        if !some.is_empty() {
            let nodes = some.iter().filter_map(|(page, _)| workspace.node(page));
            let items: Vec<_> = nodes.map(|node| item(node, workspace)).collect();
            let items = NSArray::from_retained_slice(&items);
            unsafe {
                self.index
                    .indexSearchableItems_completionHandler(&items, Some(&self.done()));
            }
            self.known
                .extend(some.iter().map(|(page, mark)| ((*page).to_owned(), *mark)));
        }
        if !more && !(some.is_empty() && gone.is_empty()) {
            self.whole = self.whole.or_else(|| Some(Local::now().date_naive()));
            self.save();
        }
        more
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
                    .is_some_and(|spotlight| spotlight.update(&library.workspace))
            };
            while library.update(cx, update).unwrap_or(false) {
                cx.background_executor().timer(PAUSE).await;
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
