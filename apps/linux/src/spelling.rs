//! Spelling, checked with the dictionaries of the languages of the person, and with the words that were added
//! to them elsewhere.
//!
//! This goes on in the background. Until there is an answer about a text, that shows what is known of how
//! it was before.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard, PoisonError};

use gpui::{App, EntityId, Pixels, Point};
use quire_core::RichText;

use crate::dictionaries;
use crate::line::Laid;
use crate::menu::{Menu, MenuEntry};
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

/// What is known so far, and still to be asked.
#[derive(Default)]
struct Checker {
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

/// Words that are right after all, until the app is closed. Those that were learnt are in a dictionary from
/// then on.
static RIGHT: Mutex<Option<HashSet<String>>> = Mutex::new(None);

fn right() -> MutexGuard<'static, Option<HashSet<String>>> {
    RIGHT.lock().unwrap_or_else(PoisonError::into_inner)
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
                    let answers = dictionaries::ask(texts.clone()).await.unwrap_or_default();
                    for (text, answers) in texts.into_iter().zip(answers) {
                        let words = judge(&text, &answers).1;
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

/// What there is to say about a text, from what the dictionary of each language finds wrong in it: which
/// language it is in, by its place, and the words that are wrong. Nothing else tells the languages apart.
fn judge(text: &str, answers: &[Vec<Range<usize>>]) -> (usize, Vec<Range<usize>>) {
    let right = right();
    let is_right = |word: &str| right.as_ref().is_some_and(|right| right.contains(word));
    let wrong: Vec<Vec<Range<usize>>> = answers
        .iter()
        .map(|words| {
            words.iter().filter(|word| !is_right(&text[(*word).clone()])).cloned().collect()
        })
        .collect();
    // The language that it fits best. Of several, that which comes first for the user.
    let Some((own, words)) = wrong.iter().enumerate().min_by_key(|(_, words)| words.len()) else {
        return (0, Vec::new());
    };
    if text.split_whitespace().count() >= FEW {
        return (own, words.clone());
    }
    let everywhere = |word: &Range<usize>| {
        wrong.iter().all(|words| words.iter().any(|other| other.start < word.end && word.start < other.end))
    };
    (own, words.iter().filter(|word| everywhere(word)).cloned().collect())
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

/// The first word that is wrong from an offset on, which is answered at once.
pub fn next_wrong(text: &RichText, from: usize) -> Option<Range<usize>> {
    let all = text.as_str();
    let (_, words) = judge(all, &dictionaries::check(all));
    words.into_iter().filter(|word| word.start >= from).find(|word| !is_exempt(text, word))
}

/// What the word could have been meant to be, the likeliest first.
fn guesses(text: &str, word: &str) -> Vec<String> {
    let answers = dictionaries::check(text);
    let (found, _) = judge(text, &answers);
    // Of a few words, it cannot be told for sure which language they are in.
    let short = text.split_whitespace().count() < FEW;
    let languages = match found {
        found if short && found > 0 => vec![0, found],
        _ if short && answers.len() > 1 => vec![0, 1],
        found => vec![found],
    };
    let most = GUESSES / languages.len();
    let mut all: Vec<String> = Vec::new();
    for language in languages {
        for guess in dictionaries::guesses(language, word).into_iter().take(most) {
            if guess != word && !all.contains(&guess) {
                all.push(guess);
            }
        }
    }
    all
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
        match self {
            Self::Replace(..) => return,
            Self::Ignore(word) => _ = right().get_or_insert_default().insert(word.clone()),
            Self::Learn(word) => {
                right().get_or_insert_default().insert(word.clone());
                dictionaries::learn(word);
            }
        }
        forget();
        cx.refresh_windows();
    }
}

/// The rows that a menu starts with on a word that is wrong.
pub fn menu<T>(text: &RichText, word: Range<usize>, pick: impl Fn(Mend) -> T) -> Menu<T> {
    let all = text.as_str();
    let own = all[word.clone()].to_owned();
    let guesses = guesses(all, &own);
    let none = guesses.is_empty();
    guesses
        .into_iter()
        .fold(Menu::new(), |menu, guess| {
            let entry = MenuEntry::item(guess.clone());
            menu.entry(entry, pick(Mend::Replace(word.clone(), guess)))
        })
        .when(none, |menu| menu.note("No Suggestions"))
        .separator()
        .item("Ignore", "", pick(Mend::Ignore(own.clone())))
        .item("Add to Dictionary", "", pick(Mend::Learn(own)))
        .separator()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_in_the_language_that_it_fits_best() {
        let long = "das ist ein ganzer Satz";
        let english = vec![0..3, 8..11, 12..18];
        assert_eq!(judge(long, &[english.clone(), vec![19..23]]), (1, vec![19..23]));
        // Both fit as well, so it is in the first.
        assert_eq!(judge(long, &[vec![0..3], vec![19..23]]), (0, vec![0..3]));
        // Of a few words, those are wrong that are in no language.
        assert_eq!(judge("Satz teh", &[vec![0..4, 5..8], vec![5..8]]).1, [5..8]);
        assert!(judge("Satz the", &[vec![0..4], vec![5..8]]).1.is_empty());
        assert_eq!(judge("teh", &[]), (0, Vec::new()));
    }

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
