//! What there is to spelling in all three apps. What knows the words is in the `spelling.rs` of each.

use super::*;

pub(super) fn next() -> Option<Vec<String>> {
    CHECKER.with(|checker| {
        let mut queue = checker.queue.borrow_mut();
        // What was typed last is what is looked at.
        let count = queue.len().min(BATCH);
        let texts: Vec<String> = queue.drain(..count).collect();
        checker.busy.set(!texts.is_empty());
        (!texts.is_empty()).then_some(texts)
    })
}

pub(super) fn keep(text: String, words: Vec<Range<usize>>) {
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
pub(super) fn forget() {
    CHECKER.with(|checker| {
        checker.known.borrow_mut().clear();
        checker.asked.borrow_mut().clear();
        checker.queue.borrow_mut().clear();
    });
}

/// Whether a word is none that a dictionary could have: code, an equation, a link, or part of an address.
pub(super) fn is_exempt(text: &RichText, word: &Range<usize>) -> bool {
    let styled = text.ranges().any(|(range, style)| {
        let within = range.start < word.end && word.start < range.end;
        within && (style.code || style.math || style.link.is_some())
    });
    let all = text.as_str();
    let start = all[..word.start]
        .rfind(char::is_whitespace)
        .map_or(0, |at| at + 1);
    let end = all[word.end..]
        .find(char::is_whitespace)
        .map_or(all.len(), |at| word.end + at);
    let around = all.get(start..end).unwrap_or_default();
    styled || around.contains("://") || around.contains('@') || around.starts_with("www.")
}

/// What is left of the words of a text after it has been changed: those before and after the change.
pub(super) fn carry(old: &str, words: &[Range<usize>], new: &str) -> Vec<Range<usize>> {
    let same = |(a, b): &(char, char)| a == b;
    let ahead: usize = old
        .chars()
        .zip(new.chars())
        .take_while(same)
        .map(|(letter, _)| letter.len_utf8())
        .sum();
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
        let is_typed =
            |word: &&Range<usize>| typed.is_some_and(|at| word.start <= at && at <= word.end);
        let words = words
            .iter()
            .filter(|word| !is_typed(word) && !is_exempt(text, word));
        words.cloned().collect()
    }
}

/// The word at an offset, if that is known to be wrong.
pub(super) fn wrong_at(text: &RichText, at: usize) -> Option<Range<usize>> {
    if !prefs::get().spelling {
        return None;
    }
    let known = CHECKER.with(|checker| checker.known.borrow().get(text.as_str()).cloned())?;
    let mut words = known.iter().filter(|word| !is_exempt(text, word));
    words
        .find(|word| word.start <= at && at <= word.end)
        .cloned()
}

/// The same for the word under the pointer, in a text that is drawn there.
pub fn wrong_under(text: &RichText, laid: &Laid, place: Point<Pixels>) -> Option<Range<usize>> {
    let word = wrong_at(text, laid.offset_at(place))?;
    laid.boxes(word.clone())
        .iter()
        .any(|row| row.contains(&place))
        .then_some(word)
}

#[cfg(test)]
mod tests {
    use super::*;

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
