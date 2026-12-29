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

#[path = "../../shared/windows-linux/spelling.rs"]
mod paired;
pub use paired::*;

#[path = "../../shared/spelling.rs"]
mod alike;
pub use alike::*;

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

/// What there is to say about a text, from what the dictionary of each language finds wrong in it: which
/// language it is in, by its place, and the words that are wrong. Nothing else tells the languages apart.
fn judge(text: &str, answers: &[Vec<Range<usize>>]) -> (usize, Vec<Range<usize>>) {
    let right = right();
    let is_right = |word: &str| right.as_ref().is_some_and(|right| right.contains(word));
    let wrong: Vec<Vec<Range<usize>>> = answers
        .iter()
        .map(|words| {
            words
                .iter()
                .filter(|word| !is_right(&text[(*word).clone()]))
                .cloned()
                .collect()
        })
        .collect();
    // The language that it fits best. Of several, that which comes first for the user.
    let Some((own, words)) = wrong
        .iter()
        .enumerate()
        .min_by_key(|(_, words)| words.len())
    else {
        return (0, Vec::new());
    };
    if text.split_whitespace().count() >= FEW {
        return (own, words.clone());
    }
    let everywhere = |word: &Range<usize>| {
        wrong.iter().all(|words| {
            words
                .iter()
                .any(|other| other.start < word.end && word.start < other.end)
        })
    };
    (
        own,
        words
            .iter()
            .filter(|word| everywhere(word))
            .cloned()
            .collect(),
    )
}

/// What is known of the spelling of the texts in a view.
pub struct Spelling<K>(RefCell<HashMap<K, (String, Words)>>);

impl<K> Default for Spelling<K> {
    fn default() -> Self {
        Self(RefCell::default())
    }
}

impl<K: Eq + Hash> Spelling<K> {}

/// What can be done about a word that is wrong.
#[derive(Clone, Debug, PartialEq)]
pub enum Mend {
    /// Puts this in the place of a part of the text.
    Replace(Range<usize>, String),
    Ignore(String),
    Learn(String),
}

impl Mend {}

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
        assert_eq!(
            judge(long, &[english.clone(), vec![19..23]]),
            (1, vec![19..23])
        );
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
        assert_eq!(
            carry(old, &words, "teh cat stay on teh mat"),
            [0..3, 16..19]
        );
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
