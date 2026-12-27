//! The dictionaries of Hunspell that are installed, which other apps check spelling with too, and the words
//! that people have added to them there: what GNOME, KDE and others ask, Enchant, keeps them in files.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{LazyLock, PoisonError, RwLock};

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use futures::channel::oneshot;
use spellbook::Dictionary;
use unicode_segmentation::UnicodeSegmentation;

use crate::linux;

/// The words that are wrong in a text, for each language.
pub type Answers = Vec<Vec<Range<usize>>>;

/// What is written in most texts of computers, whatever else the person speaks.
const ENGLISH: &str = "en_US";

/// The names of those for the languages of the person, in their order, and where they are.
static CHOSEN: LazyLock<Vec<(String, PathBuf)>> = LazyLock::new(|| {
    let there = installed();
    let names: Vec<&str> = there.keys().map(String::as_str).collect();
    let chosen = choose(&linux::languages(), names);
    chosen.into_iter().map(|name| (name.clone(), there[&name].clone())).collect()
});

/// The same once they have been read, which takes a moment.
static OWN: LazyLock<Vec<Dictionary>> = LazyLock::new(|| {
    let read = |(name, path): &(String, PathBuf)| {
        read(path).inspect_err(|error| eprintln!("could not read the dictionary {name}: {error}")).ok()
    };
    CHOSEN.iter().filter_map(read).collect()
});

/// Words that people have added.
static LEARNT: LazyLock<RwLock<HashSet<String>>> = LazyLock::new(|| {
    let files = CHOSEN.iter().filter_map(|(name, _)| added(name));
    let texts = files.filter_map(|file| fs::read_to_string(file).ok());
    let words = texts.flat_map(|text| text.lines().map(|word| word.trim().to_owned()).collect::<Vec<_>>());
    RwLock::new(words.filter(|word| !word.is_empty()).collect())
});

/// A thread for texts that can wait. It is there until the app ends.
static ASIDE: LazyLock<Sender<(Vec<String>, oneshot::Sender<Vec<Answers>>)>> = LazyLock::new(|| {
    let (ask, asked) = mpsc::channel::<(Vec<String>, oneshot::Sender<Vec<Answers>>)>();
    std::thread::spawn(move || {
        for (texts, tell) in asked {
            tell.send(texts.iter().map(|text| check(text)).collect()).ok();
        }
    });
    ask
});

/// All that there are, by the language that each is for.
fn installed() -> HashMap<String, PathBuf> {
    let own = linux::folder("XDG_DATA_HOME", ".local/share").map(|data| data.join("hunspell"));
    let enchant = linux::folder("XDG_CONFIG_HOME", ".config").map(|config| config.join("enchant/hunspell"));
    let shared = ["/usr/local/share/hunspell", "/usr/share/hunspell", "/usr/share/myspell/dicts", "/usr/share/myspell"];
    let mut all = HashMap::new();
    for folder in own.into_iter().chain(enchant).chain(shared.map(PathBuf::from)) {
        for file in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_some_and(|kind| kind == "dic")
                && path.with_extension("aff").is_file()
                && let Some(name) = path.file_stem().and_then(|name| name.to_str())
            {
                all.entry(name.replace('-', "_")).or_insert(path);
            }
        }
    }
    all
}

/// Which of these dictionaries are for the languages of the person, and for English if there is one.
fn choose(languages: &[String], mut there: Vec<&str>) -> Vec<String> {
    there.sort_unstable();
    let mut all: Vec<String> = Vec::new();
    for language in languages.iter().map(String::as_str).chain([ENGLISH]) {
        let base = |name: &str| name.split('_').next().unwrap_or_default().to_owned();
        let own = base(language);
        if language == ENGLISH && all.iter().any(|name| base(name) == own) {
            continue;
        }
        // Where there is none for the country, that of the country the language is called after is nearest.
        let main = format!("{own}_{}", if own == "en" { "US".to_owned() } else { own.to_uppercase() });
        let find = |is: &dyn Fn(&str) -> bool| there.iter().copied().find(|name| is(name));
        let found = find(&|name| name == language)
            .or_else(|| find(&|name| name == main))
            .or_else(|| find(&|name| name == own))
            .or_else(|| find(&|name| base(name) == own));
        if let Some(name) = found.filter(|name| !all.iter().any(|other| other == name)) {
            all.push(name.to_owned());
        }
    }
    all
}

/// The text of a file, which says itself what it is written in.
fn decode(bytes: &[u8], encoding: &'static Encoding) -> String {
    encoding.decode(bytes).0.into_owned()
}

fn encoding(aff: &[u8]) -> &'static Encoding {
    let named = aff.split(|byte| *byte == b'\n').find_map(|line| line.strip_prefix(b"SET "));
    let Some(name) = named.map(|name| String::from_utf8_lossy(name).trim().to_lowercase()) else {
        return WINDOWS_1252;
    };
    // They are written in ways of their own, such as `ISO8859-15` and `microsoft-cp1251`.
    let name = name.replace("iso8859", "iso-8859").replace("microsoft-cp", "windows-");
    Encoding::for_label(name.as_bytes()).unwrap_or(UTF_8)
}

fn read(dic: &Path) -> Result<Dictionary, String> {
    let file = |path: &Path| fs::read(path).map_err(|error| error.to_string());
    let (aff, dic) = (file(&dic.with_extension("aff"))?, file(dic)?);
    let encoding = encoding(&aff);
    Dictionary::new(&decode(&aff, encoding), &decode(&dic, encoding)).map_err(|error| error.to_string())
}

/// The languages that there are dictionaries for, as `de_AT`.
pub fn languages() -> Vec<&'static str> {
    CHOSEN.iter().map(|(name, _)| name.as_str()).collect()
}

pub fn ask(texts: Vec<String>) -> oneshot::Receiver<Vec<Answers>> {
    let (tell, told) = oneshot::channel();
    ASIDE.send((texts, tell)).ok();
    told
}

/// The words of a text that a dictionary could have, and where they are.
fn words(text: &str) -> impl Iterator<Item = (Range<usize>, String)> {
    let is_word = |word: &str| {
        // Neither numbers and names of files, nor what is written without spaces between words.
        let strange = |letter: char| letter.is_numeric() || matches!(letter, '.' | '_' | ':') || letter >= '\u{2e80}';
        word.chars().any(char::is_alphabetic) && !word.chars().any(strange)
    };
    text.unicode_word_indices()
        .filter(move |(_, word)| is_word(word))
        // Dictionaries have the plain apostrophe.
        .map(|(at, word)| (at..at + word.len(), word.replace('’', "'")))
}

/// What each language has against a text.
pub fn check(text: &str) -> Answers {
    if OWN.is_empty() {
        return Vec::new();
    }
    let words: Vec<_> = words(text).collect();
    let learnt = LEARNT.read().unwrap_or_else(PoisonError::into_inner);
    let is_right = |own: &Dictionary, place: &Range<usize>, word: &str| {
        // An abbreviation can be there with its full stop only.
        let short = || text[place.end..].starts_with('.') && own.check(&format!("{word}."));
        learnt.contains(word) || own.check(word) || short()
    };
    let wrong = |own: &Dictionary| {
        let wrong = words.iter().filter(|(place, word)| !is_right(own, place, word));
        wrong.map(|(place, _)| place.clone()).collect()
    };
    OWN.iter().map(wrong).collect()
}

/// What a word could be in the language at this place.
pub fn guesses(language: usize, word: &str) -> Vec<String> {
    let mut all = Vec::new();
    if let Some(own) = OWN.get(language) {
        own.suggest(&word.replace('’', "'"), &mut all);
    }
    all
}

/// Where the words are that were added to the dictionary for a language.
fn added(name: &str) -> Option<PathBuf> {
    Some(linux::folder("XDG_CONFIG_HOME", ".config")?.join("enchant").join(format!("{name}.dic")))
}

pub fn learn(word: &str) {
    let word = word.replace('’', "'");
    let append = |file: PathBuf| {
        fs::create_dir_all(file.parent().unwrap_or(Path::new("")))?;
        // Others may have left the last line open.
        let open = fs::read(&file).is_ok_and(|text| text.last().is_some_and(|last| *last != b'\n'));
        let mut file = fs::OpenOptions::new().create(true).append(true).open(file)?;
        file.write_all(format!("{}{word}\n", if open { "\n" } else { "" }).as_bytes())
    };
    for file in CHOSEN.iter().filter_map(|(name, _)| added(name)) {
        if let Err(error) = append(file) {
            eprintln!("could not add a word to the dictionary: {error}");
        }
    }
    LEARNT.write().unwrap_or_else(PoisonError::into_inner).insert(word);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionaries_are_chosen_by_language() {
        let choose = |languages: &[&str], there: &[&str]| {
            super::choose(&languages.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>(), there.to_vec())
        };
        let there = ["en_AU", "de_CH", "en_US", "de_DE", "fr", "en_GB", "pt_BR"];
        assert_eq!(choose(&["en_GB"], &there), ["en_GB"]);
        // One that is not there gives way to the nearest, and English is always wanted.
        assert_eq!(choose(&["de_AT", "de"], &there), ["de_DE", "en_US"]);
        assert_eq!(choose(&["fr_FR", "en_CA"], &there), ["fr", "en_US"]);
        assert_eq!(choose(&["pt_PT"], &["pt_BR"]), ["pt_BR"]);
        assert!(choose(&["ja_JP"], &[]).is_empty());
    }

    #[test]
    fn dictionaries_say_what_they_are_written_in() {
        assert_eq!(decode(b"Gr\xfc\xdfe", encoding(b"# one\nSET ISO8859-1\n")), "Grüße");
        assert_eq!(decode("Grüße".as_bytes(), encoding(b"SET UTF-8\r\n")), "Grüße");
        assert_eq!(encoding(b"SET microsoft-cp1251").name(), "windows-1251");
    }

    #[test]
    fn only_words_are_looked_up() {
        let text = "Don’t é 12th well-known example.com 日本 a_b";
        let found: Vec<String> = words(text).map(|(place, word)| format!("{} {word}", &text[place])).collect();
        assert_eq!(found, ["Don’t Don't", "é é", "well well", "known known"]);
    }

    /// With the ones that are here, if there are any.
    #[test]
    fn what_is_wrong_is_found_and_put_right() {
        if !languages().iter().any(|name| name.starts_with("en")) {
            return;
        }
        let text = "the cat zzqwx on the mat";
        assert!(check(text).iter().any(|words| *words == [8..13]));
        let told = futures::executor::block_on(ask(vec![text.into(), "the cat".into()])).unwrap();
        assert_eq!(told[0], check(text));
        assert!(told[1].iter().any(Vec::is_empty));
        assert!((0..OWN.len()).any(|language| guesses(language, "sentense").contains(&"sentence".into())));
    }
}
