//! What there is to spelling on Windows and on Linux.

use super::*;

pub(super) fn right() -> MutexGuard<'static, Option<HashSet<String>>> {
    RIGHT.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The words that are wrong in a text, if that is known by now. Otherwise the view is drawn again as soon
/// as it is.
pub(super) fn look_up(text: &str, view: EntityId, cx: &mut App) -> Option<Words> {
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

/// The first word that is wrong from an offset on, which is answered at once.
pub fn next_wrong(text: &RichText, from: usize) -> Option<Range<usize>> {
    let all = text.as_str();
    let (_, words) = judge(all, &dictionaries::check(all));
    words.into_iter().filter(|word| word.start >= from).find(|word| !is_exempt(text, word))
}

/// What the word could have been meant to be, the likeliest first.
pub(super) fn guesses(text: &str, word: &str) -> Vec<String> {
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
