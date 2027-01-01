//! Spelling, as macOS checks it for all apps. It answers from another thread, and until then what is known
//! of nearly the same text is shown.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::ptr::NonNull;
use std::rc::Rc;

use block2::RcBlock;
use coffee::Cx;
use objc2_app_kit::NSSpellChecker;
use objc2_foundation::{
    NSArray, NSInteger, NSOrthography, NSRange, NSString, NSTextCheckingResult, NSTextCheckingType,
};
use quire_core::RichText;

use crate::typing::from_utf16;

type Words = Rc<[Range<usize>]>;

/// Texts to know about at most.
const MOST: usize = 20_000;
/// The latest of them, among which that is looked for from before a change.
const LATEST: usize = 40;
const GUESSES: usize = 6;

thread_local! {
    static KNOWN: RefCell<HashMap<String, Words>> = RefCell::default();
    static ASKED: RefCell<HashSet<String>> = RefCell::default();
    static LAST: RefCell<VecDeque<(String, Words)>> = RefCell::default();
    static TAG: Cell<Option<NSInteger>> = const { Cell::new(None) };
}

/// The document that ignored words are ignored in, which is all of the app until it quits.
fn tag() -> NSInteger {
    TAG.with(|tag| {
        let own = tag.get().unwrap_or_else(NSSpellChecker::uniqueSpellDocumentTag);
        tag.set(Some(own));
        own
    })
}

pub fn wrong(text: &RichText, _: &mut Cx) -> Vec<Range<usize>> {
    let all = text.as_str();
    if all.trim().is_empty() {
        return Vec::new();
    }
    let words = KNOWN.with_borrow(|known| known.get(all).cloned());
    let words = words.unwrap_or_else(|| {
        if ASKED.with_borrow_mut(|asked| asked.insert(all.to_owned())) {
            ask(all);
        }
        LAST.with_borrow(|last| {
            let near = last.iter().find_map(|(old, words)| carry(old, words, all));
            near.unwrap_or_default().into()
        })
    });
    words.iter().filter(|word| !is_exempt(text, word)).cloned().collect()
}

fn ask(text: &str) {
    let own = text.to_owned();
    let done = RcBlock::new(
        move |_: NSInteger, results: NonNull<NSArray<NSTextCheckingResult>>, _: NonNull<NSOrthography>, _: NSInteger| {
            // SAFETY: AppKit gives it for the length of the call.
            let results = unsafe { results.as_ref() };
            let wrong = results.iter().filter(|result| result.resultType() == NSTextCheckingType::Spelling);
            let words: Vec<Range<usize>> = wrong
                .map(|result| {
                    let NSRange { location, length } = result.range();
                    from_utf16(&own, location)..from_utf16(&own, location + length)
                })
                .collect();
            let text = own.clone();
            coffee::post(move |cx| keep(text, words, cx));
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
}

fn keep(text: String, words: Vec<Range<usize>>, cx: &mut Cx) {
    // A word may have been learnt since this was asked, and all of it be asked again.
    if !ASKED.with_borrow_mut(|asked| asked.remove(&text)) {
        return;
    }
    let words: Words = words.into();
    let news = !words.is_empty();
    LAST.with_borrow_mut(|last| {
        last.push_front((text.clone(), words.clone()));
        last.truncate(LATEST);
    });
    KNOWN.with_borrow_mut(|known| {
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(text, words);
    });
    // Where nothing is wrong, nothing looks different.
    if news {
        cx.refresh_windows();
    }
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

/// What is left of the words of a text after a small change: those before and after that. `None` if the two
/// texts are not nearly the same.
fn carry(old: &str, words: &[Range<usize>], new: &str) -> Option<Vec<Range<usize>>> {
    let same = |(a, b): &(char, char)| a == b;
    let ahead: usize = old.chars().zip(new.chars()).take_while(same).map(|(letter, _)| letter.len_utf8()).sum();
    let most = old.len().min(new.len()) - ahead;
    let mut behind = 0;
    for (letter, _) in old.chars().rev().zip(new.chars().rev()).take_while(same) {
        if behind + letter.len_utf8() > most {
            break;
        }
        behind += letter.len_utf8();
    }
    if ahead + behind + 24 < old.len().max(new.len()) || ahead + behind == 0 {
        return None;
    }
    let end = old.len() - behind;
    let moved = |at: usize| at + new.len() - old.len();
    let left = words.iter().filter_map(|word| match word {
        _ if word.end < ahead => Some(word.clone()),
        _ if word.start > end => Some(moved(word.start)..moved(word.end)),
        _ => None,
    });
    Some(left.collect())
}

pub fn guesses(word: &str) -> Vec<String> {
    let string = NSString::from_str(word);
    let range = NSRange::new(0, string.length());
    let checker = NSSpellChecker::sharedSpellChecker();
    let guesses = checker.guessesForWordRange_inString_language_inSpellDocumentWithTag(range, &string, None, tag());
    let guesses = guesses.iter().flat_map(|all| all.iter());
    guesses.take(GUESSES).map(|guess| guess.to_string()).collect()
}

pub fn ignore(word: &str) {
    NSSpellChecker::sharedSpellChecker().ignoreWord_inSpellDocumentWithTag(&NSString::from_str(word), tag());
    forget();
}

pub fn learn(word: &str) {
    NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word));
    forget();
}

/// Has everything checked anew.
fn forget() {
    KNOWN.take();
    ASKED.take();
    LAST.take();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_away_from_a_change_stay_wrong() {
        let old = "teh cat sta on teh mat";
        let words = [0..3, 8..11, 15..18];
        assert_eq!(carry(old, &words, "teh cat stay on teh mat"), Some(vec![0..3, 16..19]));
        assert_eq!(carry("é teh", &[3..6], "éé teh"), Some(vec![5..8]));
        assert_eq!(carry(old, &words, "Something that is of no kin at all to that"), None);
    }

    #[test]
    fn addresses_are_not_words() {
        let text = RichText::from("see https://exmple.com/teh or me@exmple.com for teh");
        assert!(is_exempt(&text, &(12..18)));
        assert!(is_exempt(&text, &(32..38)));
        assert!(!is_exempt(&text, &(47..50)));
    }
}
