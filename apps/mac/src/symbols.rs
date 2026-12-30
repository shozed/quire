//! The symbols of the system that pages can have for an icon, and finding them by name. The system
//! has lists of them, with words that describe them, which also have those that are new in it.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSArray, NSDictionary, NSString, NSURL};

use quire_core::emoji::words;

const LISTS: &str = "/System/Library/CoreServices/CoreGlyphs.bundle/Contents/Resources";

/// Those offered before anything is typed.
const FIRST: &str = "doc.text.fill book.fill book.closed.fill books.vertical.fill bookmark.fill \
    note.text newspaper.fill folder.fill tray.fill archivebox.fill paperclip pin.fill tag.fill \
    calendar clock.fill hourglass bell.fill checkmark.circle.fill checklist list.bullet target \
    trophy.fill medal.fill flag.fill star.fill heart.fill bolt.fill flame.fill sparkles \
    lightbulb.fill sun.max.fill moon.fill cloud.fill snowflake drop.fill leaf.fill tree.fill \
    camera.macro mountain.2.fill globe.europe.africa.fill map.fill mappin.and.ellipse \
    location.fill airplane car.fill bicycle tram.fill ferry.fill suitcase.fill house.fill \
    building.2.fill building.columns.fill graduationcap.fill studentdesk pencil highlighter \
    paintbrush.fill paintpalette.fill photo.fill camera.fill film.fill music.note headphones \
    guitars.fill theatermasks.fill gamecontroller.fill puzzlepiece.fill dice.fill sportscourt.fill \
    soccerball figure.run figure.hiking dumbbell.fill fork.knife cup.and.saucer.fill \
    birthday.cake.fill carrot.fill wineglass.fill cart.fill bag.fill gift.fill creditcard.fill \
    banknote.fill chart.bar.fill chart.pie.fill chart.line.uptrend.xyaxis function sum percent \
    briefcase.fill person.fill person.2.fill person.3.fill message.fill envelope.fill phone.fill \
    brain.head.profile atom flask.fill testtube.2 stethoscope pills.fill cross.case.fill \
    pawprint.fill dog.fill cat.fill bird.fill fish.fill ladybug.fill hammer.fill \
    wrench.and.screwdriver.fill gearshape.fill lock.fill key.fill shield.fill desktopcomputer \
    laptopcomputer iphone terminal.fill chevron.left.forwardslash.chevron.right cpu.fill \
    server.rack network link cube.fill shippingbox.fill square.stack.3d.up.fill tablecells.fill \
    eye.fill hand.wave.fill face.smiling.fill questionmark.circle.fill infinity peacesign";

/// Words that people look for and that the system does not have for them, by how their names begin.
const ALSO: &[(&str, &str)] = &[
    ("airplane", "aeroplane travel trip"),
    ("archivebox", "archive"),
    ("banknote", "money finance budget"),
    ("birthday.cake", "party"),
    ("book", "reading library"),
    ("brain", "mind think"),
    ("building.columns", "museum bank university"),
    ("cart", "trolley shopping groceries"),
    ("checklist", "todo tasks"),
    ("checkmark", "done todo task"),
    ("creditcard", "money budget"),
    ("cross.case", "doctor medicine first aid"),
    ("cup.and.saucer", "coffee tea"),
    ("doc", "page document file"),
    ("dumbbell", "gym fitness sport"),
    ("flask", "science chemistry"),
    ("fork.knife", "food restaurant recipe"),
    ("function", "maths"),
    ("gamecontroller", "games play"),
    ("gearshape", "settings"),
    ("graduationcap", "school university study"),
    ("house", "home"),
    ("lightbulb", "idea"),
    ("lock", "private secret"),
    ("message", "chat"),
    ("newspaper", "news article"),
    ("paintpalette", "colour art"),
    ("soccerball", "football"),
    ("suitcase", "travel trip holiday"),
    ("sum", "maths"),
    ("target", "goal aim"),
    ("trash", "bin rubbish"),
    ("trophy", "win"),
    ("wrench", "spanner tools"),
];

/// How the names of symbols end that are drawn for one language or script.
const SCRIPTS: &str = "ar bn el gu he hi ja km kn ko ml mni mr my or pa ru rtl sat si ta te th zh";
const MOST: usize = 200;

struct Entry {
    name: String,
    /// Words that describe it, apart from its name.
    about: String,
}

static ALL: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    let Some(mut names) = names() else {
        // Without the lists there are at least these.
        let first = FIRST.split_whitespace();
        return first
            .map(|name| Entry {
                name: name.to_owned(),
                about: also(name),
            })
            .collect();
    };
    let known: HashSet<String> = names.iter().cloned().collect();
    names.retain(|name| match name.rsplit_once('.') {
        Some((base, end)) => {
            !(SCRIPTS.split_whitespace().any(|script| script == end) && known.contains(base))
        }
        None => true,
    });
    let mut about = about();
    let entries = names.into_iter().map(|name| {
        let words = about.remove(&name).unwrap_or_default();
        Entry {
            about: format!("{words} {}", also(&name)).to_lowercase(),
            name,
        }
    });
    entries.collect()
});

fn also(name: &str) -> String {
    let begins = |start: &str| {
        name.strip_prefix(start)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    };
    let all = ALSO
        .iter()
        .filter(|(start, _)| begins(start))
        .map(|(_, words)| *words);
    all.collect::<Vec<_>>().join(" ")
}

fn list(file: &str) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&format!("{LISTS}/{file}.plist")))
}

fn names() -> Option<Vec<String>> {
    // SAFETY: What is in the list is looked at before it is taken for text.
    let all: Retained<NSArray<AnyObject>> =
        unsafe { NSArray::arrayWithContentsOfURL_error(&list("symbol_order")) }.ok()?;
    let all = all
        .iter()
        .filter_map(|name| Some(name.downcast_ref::<NSString>()?.to_string()));
    Some(all.collect()).filter(|all: &Vec<_>| !all.is_empty())
}

fn about() -> HashMap<String, String> {
    // SAFETY: As above.
    let all: Result<Retained<NSDictionary<NSString, AnyObject>>, _> =
        unsafe { NSDictionary::dictionaryWithContentsOfURL_error(&list("symbol_search")) };
    let Ok(all) = all else {
        return HashMap::new();
    };
    let (names, words) = all.to_vecs();
    let pairs = names.iter().zip(&words).filter_map(|(name, words)| {
        let words = words.downcast_ref::<NSArray>()?;
        let words = words
            .iter()
            .filter_map(|word| Some(word.downcast_ref::<NSString>()?.to_string()));
        Some((name.to_string(), words.collect::<Vec<_>>().join(" ")))
    });
    pairs.collect()
}

/// The symbols that `typed` names or describes, best first.
pub fn find(typed: &str) -> Vec<&'static str> {
    let typed = typed.to_lowercase();
    let wanted: Vec<&str> = words(&typed).collect();
    if wanted.is_empty() {
        return FIRST.split_whitespace().collect();
    }
    let mut found: Vec<((usize, usize), &'static str)> = ALL
        .iter()
        .filter_map(|entry| {
            let mut score = 0;
            for wanted in &wanted {
                // Best is a whole word of the name, then one that describes it, then a beginning.
                score += if words(&entry.name).any(|word| word == *wanted) {
                    0
                } else if words(&entry.about).any(|word| word == *wanted) {
                    1
                } else if words(&entry.name).any(|word| word.starts_with(wanted)) {
                    2
                } else {
                    words(&entry.about).find(|word| word.starts_with(wanted))?;
                    3
                };
            }
            Some(((score, entry.name.len()), entry.name.as_str()))
        })
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found.truncate(MOST);
    found.into_iter().map(|(_, name)| name).collect()
}

#[cfg(test)]
mod tests {
    use objc2_app_kit::NSImage;

    use super::*;

    #[test]
    fn all_that_is_offered_first_is_there() {
        for name in FIRST.split_whitespace() {
            let name = NSString::from_str(name);
            let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None);
            assert!(image.is_some(), "{name}");
        }
    }

    #[test]
    fn words_find_symbols() {
        assert_eq!(find("book")[0], "book");
        assert!(find("aeroplane").contains(&"airplane"));
        assert!(find("football").contains(&"soccerball"));
        assert!(find("house fil").contains(&"house.fill"));
        assert!(find("weather").contains(&"sunrise.fill"));
        assert!(find("qwxz").is_empty());
        assert!(!find("book closed").contains(&"character.book.closed.he"));
        assert_eq!(find(""), find(" / "));
    }
}
