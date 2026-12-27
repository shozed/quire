//! Spelling, as macOS checks it for all apps: with the dictionaries and languages that are set up there,
//! and with the words that were learnt elsewhere.
//!
//! AppKit checks in the background. Until it has answered about a text, that shows what is known of how
//! it was before.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::ops::Range;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Mutex;

use block2::RcBlock;
use futures::channel::oneshot;
use gpui::{App, EntityId, Pixels, Point};
use native_gpui::MenuEntry;
use objc2::rc::Retained;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{
    NSArray, NSInteger, NSOrthography, NSRange, NSString, NSTextCheckingResult, NSTextCheckingType,
};
use quire_core::RichText;

use crate::field::{from_utf16, to_utf16};
use crate::line::Laid;
use crate::menu::Menu;
use crate::prefs;

type Words = Rc<[Range<usize>]>;

/// Texts that are asked about at once.
const BATCH: usize = 48;
/// Texts to know about at most. A long page has far fewer.
const MOST: usize = 20_000;
/// How many corrections are offered.
const GUESSES: usize = 6;
/// Fewer words than this do not say for sure which language they are in.
const FEW: usize = 5;

#[derive(Default)]
struct Checker {
    /// The document that ignored words are ignored in, which is all of the app until it quits.
    tag: Cell<Option<NSInteger>>,
    /// The words that are wrong in each text.
    known: RefCell<HashMap<String, Words>>,
    asked: RefCell<HashSet<String>>,
    queue: RefCell<VecDeque<String>>,
    /// The views to draw again once there are answers.
    views: RefCell<HashSet<EntityId>>,
    busy: Cell<bool>,
}

thread_local! {
    static CHECKER: Checker = Checker::default();
}

fn tag() -> NSInteger {
    CHECKER.with(|checker| {
        let tag = checker.tag.get().unwrap_or_else(NSSpellChecker::uniqueSpellDocumentTag);
        checker.tag.set(Some(tag));
        tag
    })
}

/// The words that are wrong in a text, if that is known by now. Otherwise the view is drawn again as soon
/// as it is.
fn look_up(text: &str, view: EntityId, cx: &mut App) -> Option<Words> {
    CHECKER.with(|checker| {
        if let Some(known) = checker.known.borrow().get(text) {
            return Some(known.clone());
        }
        checker.views.borrow_mut().insert(view);
        if checker.asked.borrow_mut().insert(text.to_owned()) {
            checker.queue.borrow_mut().push_back(text.to_owned());
        }
        if !checker.busy.replace(true) {
            cx.spawn(async move |cx| {
                while let Some(texts) = next() {
                    let answers = texts.into_iter().map(|text| (ask(&text), text)).collect::<Vec<_>>();
                    for (answer, text) in answers {
                        let words = answer.await.unwrap_or_default();
                        keep(text, words);
                    }
                    let views = CHECKER.with(|checker| checker.views.take());
                    cx.update(|cx| views.into_iter().for_each(|view| cx.notify(view)));
                }
            })
            .detach();
        }
        None
    })
}

fn next() -> Option<Vec<String>> {
    CHECKER.with(|checker| {
        let mut queue = checker.queue.borrow_mut();
        // What was typed last is what is looked at.
        let count = queue.len().min(BATCH);
        let texts: Vec<String> = queue.drain(..count).collect();
        checker.busy.set(!texts.is_empty());
        (!texts.is_empty()).then_some(texts)
    })
}

fn keep(text: String, words: Vec<Range<usize>>) {
    CHECKER.with(|checker| {
        // A word may have been learnt since this was asked, and all of it be asked again.
        if checker.asked.borrow_mut().remove(&text) {
            let mut known = checker.known.borrow_mut();
            if known.len() >= MOST {
                known.clear();
            }
            known.insert(text, words.into());
        }
    });
}

/// Has everything checked anew.
fn forget() {
    CHECKER.with(|checker| {
        checker.known.borrow_mut().clear();
        checker.asked.borrow_mut().clear();
        checker.queue.borrow_mut().clear();
    });
}

/// Has AppKit check a text, which answers from another thread.
fn ask(text: &str) -> oneshot::Receiver<Vec<Range<usize>>> {
    let (told, answer) = oneshot::channel();
    let told = Mutex::new(Some(told));
    let own = text.to_owned();
    let done = RcBlock::new(
        move |_: NSInteger,
              results: NonNull<NSArray<NSTextCheckingResult>>,
              _: NonNull<NSOrthography>,
              _: NSInteger| {
            // SAFETY: AppKit gives it for the length of the call.
            let results = unsafe { results.as_ref() };
            let words = results
                .iter()
                .filter(|result| result.resultType() == NSTextCheckingType::Spelling)
                .map(|result| {
                    let NSRange { location, length } = result.range();
                    from_utf16(&own, location)..from_utf16(&own, location + length)
                })
                .collect();
            if let Some(told) = told.lock().ok().and_then(|mut told| told.take()) {
                told.send(words).ok();
            }
        },
    );
    let string = NSString::from_str(text);
    let types = NSTextCheckingType::Spelling.0 | NSTextCheckingType::Orthography.0;
    // SAFETY: There are no options, and the block can be called on any thread.
    unsafe {
        NSSpellChecker::sharedSpellChecker()
            .requestCheckingOfString_range_types_options_inSpellDocumentWithTag_completionHandler(
                &string,
                NSRange::new(0, string.length()),
                types,
                None,
                tag(),
                Some(&done),
            );
    }
    answer
}

/// Whether a word is none that a dictionary could have: code, an equation, a link, or part of an address.
fn is_exempt(text: &RichText, word: &Range<usize>) -> bool {
    let styled = text.ranges().any(|(range, style)| {
        let within = range.start < word.end && word.start < range.end;
        within && (style.code || style.math || style.link.is_some())
    });
    let all = text.as_str();
    let start = all[..word.start].rfind(char::is_whitespace).map_or(0, |at| at + 1);
    let end = all[word.end..].find(char::is_whitespace).map_or(all.len(), |at| word.end + at);
    let around = all.get(start..end).unwrap_or_default();
    styled || around.contains("://") || around.contains('@') || around.starts_with("www.")
}

/// What is left of the words of a text after it has been changed: those before and after the change.
fn carry(old: &str, words: &[Range<usize>], new: &str) -> Vec<Range<usize>> {
    let same = |(a, b): &(char, char)| a == b;
    let ahead: usize =
        old.chars().zip(new.chars()).take_while(same).map(|(letter, _)| letter.len_utf8()).sum();
    let most = old.len().min(new.len()) - ahead;
    let mut behind = 0;
    for (letter, _) in old.chars().rev().zip(new.chars().rev()).take_while(same) {
        if behind + letter.len_utf8() > most {
            break;
        }
        behind += letter.len_utf8();
    }
    let end = old.len() - behind;
    let moved = |at: usize| at + new.len() - old.len();
    words
        .iter()
        .filter_map(|word| match word {
            _ if word.end < ahead || (word.end <= ahead && old == new) => Some(word.clone()),
            _ if word.start > end => Some(moved(word.start)..moved(word.end)),
            _ => None,
        })
        .collect()
}

/// What is known of the spelling of the texts in a view.
pub struct Spelling<K>(RefCell<HashMap<K, (String, Words)>>);

impl<K> Default for Spelling<K> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<K: Eq + Hash> Spelling<K> {
    /// The words that are wrong in a text, for the view that shows it. `typed` is where the caret is if
    /// something was just typed there: the word that it is at may well not be finished.
    pub fn wrong(
        &self,
        key: K,
        text: &RichText,
        typed: Option<usize>,
        view: EntityId,
        cx: &mut App,
    ) -> Vec<Range<usize>> {
        let all = text.as_str();
        if !prefs::get().spelling || all.trim().is_empty() {
            return Vec::new();
        }
        let mut before = self.0.borrow_mut();
        let words = match look_up(all, view, cx) {
            Some(words) => {
                before.insert(key, (all.to_owned(), words.clone()));
                words
            }
            None => match before.get(&key) {
                Some((old, words)) => carry(old, words, all).into(),
                None => return Vec::new(),
            },
        };
        let is_typed = |word: &&Range<usize>| typed.is_some_and(|at| word.start <= at && at <= word.end);
        let words = words.iter().filter(|word| !is_typed(word) && !is_exempt(text, word));
        words.cloned().collect()
    }
}

/// The word at an offset, if that is known to be wrong.
fn wrong_at(text: &RichText, at: usize) -> Option<Range<usize>> {
    if !prefs::get().spelling {
        return None;
    }
    let known = CHECKER.with(|checker| checker.known.borrow().get(text.as_str()).cloned())?;
    let mut words = known.iter().filter(|word| !is_exempt(text, word));
    words.find(|word| word.start <= at && at <= word.end).cloned()
}

/// The same for the word under the pointer, in a text that is drawn there.
pub fn wrong_under(text: &RichText, laid: &Laid, place: Point<Pixels>) -> Option<Range<usize>> {
    let word = wrong_at(text, laid.offset_at(place))?;
    laid.boxes(word.clone()).iter().any(|row| row.contains(&place)).then_some(word)
}

/// The first word that is wrong from an offset on, as AppKit answers it at once.
pub fn next_wrong(text: &RichText, from: usize) -> Option<Range<usize>> {
    let all = text.as_str();
    let string = NSString::from_str(all);
    let types = NSTextCheckingType::Spelling.0 | NSTextCheckingType::Orthography.0;
    // SAFETY: There are no options, and nothing is asked back but the result.
    let results = unsafe {
        NSSpellChecker::sharedSpellChecker()
            .checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
                &string,
                NSRange::new(0, string.length()),
                types,
                None,
                tag(),
                None,
                std::ptr::null_mut(),
            )
    };
    let words = results.iter().filter(|result| result.resultType() == NSTextCheckingType::Spelling);
    let words = words.map(|result| {
        let NSRange { location, length } = result.range();
        from_utf16(all, location)..from_utf16(all, location + length)
    });
    words.filter(|word| word.start >= from).find(|word| !is_exempt(text, word))
}

/// What the word could have been meant to be, the likeliest first.
fn guesses(text: &str, word: NSRange) -> Vec<String> {
    let checker = NSSpellChecker::sharedSpellChecker();
    let string = NSString::from_str(text);
    let found = language_of(&checker, &string);
    let found = checker.languageForWordRange_inString_orthography(word, &string, found.as_deref());
    let own = checker.userPreferredLanguages().firstObject();
    // Of a few words, it cannot tell for sure which language they are in, or not at all.
    let short = text.split_whitespace().count() < FEW;
    let languages = match (&found, short) {
        (Some(_), false) => vec![found],
        _ if found == own => vec![own],
        _ => vec![own, found],
    };
    let most = GUESSES / languages.len();
    let mut all: Vec<String> = Vec::new();
    for language in languages.into_iter().flatten() {
        let guesses = checker.guessesForWordRange_inString_language_inSpellDocumentWithTag(
            word,
            &string,
            Some(&language),
            tag(),
        );
        for guess in guesses.iter().flat_map(|all| all.iter()).take(most) {
            let guess = guess.to_string();
            if !all.contains(&guess) {
                all.push(guess);
            }
        }
    }
    all
}

fn language_of(checker: &NSSpellChecker, text: &NSString) -> Option<Retained<NSOrthography>> {
    let mut found = None;
    let types = NSTextCheckingType::Orthography.0 | NSTextCheckingType::Spelling.0;
    // SAFETY: There are no options, and only the language is asked back.
    unsafe {
        checker.checkString_range_types_options_inSpellDocumentWithTag_orthography_wordCount(
            text,
            NSRange::new(0, text.length()),
            types,
            None,
            tag(),
            Some(&mut found),
            std::ptr::null_mut(),
        );
    }
    found
}

/// What can be done about a word that is wrong.
#[derive(Clone, Debug, PartialEq)]
pub enum Mend {
    /// Puts this in the place of a part of the text.
    Replace(Range<usize>, String),
    Ignore(String),
    Learn(String),
}

impl Mend {
    /// Does what is not about the text itself.
    pub fn apply(&self, cx: &mut App) {
        let checker = NSSpellChecker::sharedSpellChecker();
        match self {
            Self::Replace(..) => return,
            Self::Ignore(word) => {
                checker.ignoreWord_inSpellDocumentWithTag(&NSString::from_str(word), tag());
            }
            Self::Learn(word) => checker.learnWord(&NSString::from_str(word)),
        }
        forget();
        cx.refresh_windows();
    }
}

/// The rows that a menu starts with on a word that is wrong, as they are elsewhere on the Mac.
pub fn menu<T>(text: &RichText, word: Range<usize>, pick: impl Fn(Mend) -> T) -> Menu<T> {
    let all = text.as_str();
    let own = all[word.clone()].to_owned();
    let start = to_utf16(all, word.start);
    let range = NSRange::new(start, to_utf16(all, word.end) - start);
    let guesses = guesses(all, range);
    let none = guesses.is_empty();
    guesses
        .into_iter()
        .fold(Menu::new(), |menu, guess| {
            let entry = MenuEntry::item(guess.clone());
            menu.entry(entry, pick(Mend::Replace(word.clone(), guess)))
        })
        .when(none, |menu| menu.note("No Guesses Found"))
        .separator()
        .item("Ignore Spelling", "", pick(Mend::Ignore(own.clone())))
        .item("Learn Spelling", "", pick(Mend::Learn(own)))
        .separator()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_away_from_a_change_stay_wrong() {
        let old = "teh cat sta on teh mat";
        let words = [0..3, 8..11, 15..18];
        // Typed in the middle, and all after it moves along.
        assert_eq!(carry(old, &words, "teh cat stay on teh mat"), [0..3, 16..19]);
        assert_eq!(carry(old, &words, "teh cat sta on teh mat now"), words);
        assert_eq!(carry(old, &words, "cat sta on teh mat"), [4..7, 11..14]);
        assert!(carry(old, &words, "").is_empty());
        assert!(carry("aa", &[0..2], "aaa").is_empty());
        // Of letters that take several bytes, too.
        assert_eq!(carry("é teh", &[3..6], "éé teh"), [5..8]);
    }

    #[test]
    fn addresses_and_code_are_not_words() {
        let text = RichText::from("see https://exmple.com/teh or me@exmple.com for teh");
        assert!(is_exempt(&text, &(12..18)));
        assert!(is_exempt(&text, &(32..38)));
        assert!(!is_exempt(&text, &(47..50)));
    }
}
