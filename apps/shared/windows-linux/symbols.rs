//! The symbols that pages can have for an icon, and finding them by name.

use crate::glyphs::OFFERED;
use quire_core::emoji::words;

const MOST: usize = 200;

/// The symbols that `typed` names or describes, best first.
pub fn find(typed: &str) -> Vec<&'static str> {
    let typed = typed.to_lowercase();
    let wanted: Vec<&str> = words(&typed).collect();
    if wanted.is_empty() {
        return OFFERED.iter().map(|(name, ..)| *name).collect();
    }
    let mut found: Vec<((usize, usize), &'static str)> = OFFERED
        .iter()
        .filter_map(|&(name, _, about)| {
            let mut score = 0;
            for wanted in &wanted {
                // Best is a whole word of the name, then one that describes it, then a beginning.
                score += if words(name).any(|word| word == *wanted) {
                    0
                } else if words(about).any(|word| word == *wanted) {
                    1
                } else if words(name).any(|word| word.starts_with(wanted)) {
                    2
                } else {
                    words(about).find(|word| word.starts_with(wanted))?;
                    3
                };
            }
            Some(((score, name.len()), name))
        })
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found.truncate(MOST);
    found.into_iter().map(|(_, name)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_find_symbols() {
        assert_eq!(find("book")[0], "book");
        assert!(find("aeroplane").contains(&"airplane"));
        assert!(find("house fil").contains(&"house.fill"));
        assert!(find("weather").contains(&"sun.max.fill"));
        assert!(find("qwxz").is_empty());
        assert_eq!(find(""), find(" / "));
    }
}
