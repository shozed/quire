//! The emoji that pages can have for an icon, and finding them by name.

/// Those offered before anything is typed.
const ICONS: &str = "📄 📝 📓 📒 📚 📖 🔖 📎 📌 📍 🗂 📁 🗓 📅 ⏰ ⏳ ✅ ☑️ 🎯 🏆 💡 🔥 ⭐️ ✨ ⚡️ 🌈 \
    ☀️ 🌙 🌍 🗺 🧭 ✈️ 🚀 🚲 🚗 🏠 🏢 🏫 🏔 🏖 🌲 🌱 🌸 🍀 🍎 🍋 🥑 🍞 🍕 🍝 🍰 ☕️ 🍵 🍷 🎂 🎁 🎉 \
    🎨 🎬 🎧 🎸 🎹 📷 🎮 🧩 ♟ ⚽️ 🏀 🎾 🏃 🧘 🏋️ 💪 🧠 ❤️ 💙 💚 💛 💜 🐶 🐱 🐻 🦊 🐢 🦋 🐝 👋 \
    🙌 👀 👤 👥 💬 💼 💰 💳 📈 📊 🧮 🔬 🧪 🧬 🩺 💊 🔧 🔨 ⚙️ 🧰 🔒 🔑 💻 📱 🖥 🤖 🛒 📦 🧳 ♻️ 🚧";

/// Words that people look for and that are not in the names Unicode gives.
const ALSO: &[(&str, &str)] = &[
    ("🎯", "goal aim"),
    ("🏆", "win"),
    ("✅", "done todo task"),
    ("📝", "note write"),
    ("💡", "idea"),
    ("📚", "library reading study"),
    ("🎓", "study university school"),
    ("💪", "gym fitness sport"),
    ("💰", "finance budget"),
    ("✈️", "aeroplane travel trip"),
    ("🧳", "travel trip"),
    ("🏠", "home"),
    ("💼", "work job"),
    ("🎉", "party celebration"),
    ("🍝", "food pasta recipe"),
    ("🛒", "shopping groceries"),
    // What British English calls them.
    ("⚽️", "football"),
    ("🏖", "holiday"),
    ("🧮", "maths"),
    ("🗑", "bin rubbish"),
    ("🔦", "torch"),
    ("🚚", "lorry"),
    ("⛽️", "petrol"),
    ("🚇", "underground tube"),
    ("🍟", "chips"),
    ("🍪", "biscuit"),
    ("🍬", "sweets"),
    ("🍆", "aubergine"),
    ("🌽", "sweetcorn"),
    ("👖", "trousers"),
];

const MOST: usize = 100;

/// The emoji that `typed` is or describes, best first. Words that describe none find nothing.
pub fn find(typed: &str) -> Vec<&'static str> {
    if typed.is_empty() {
        return ICONS.split_whitespace().collect();
    }
    if let Some(same) = emojis::get(typed) {
        return vec![same.as_str()];
    }
    let typed = typed.to_lowercase();
    let wanted: Vec<&str> = words(&typed).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(usize, &'static str)> = emojis::iter()
        .filter_map(|emoji| {
            let also = ALSO.iter().find(|(icon, _)| emojis::get(icon) == Some(emoji));
            let also = also.map_or("", |(_, also)| also);
            let names = emoji.shortcodes().chain([emoji.name(), also]).collect::<Vec<_>>();
            let names = names.join(" ").to_lowercase();
            // How many of the words are only the beginning of one there.
            let mut part = 0;
            for wanted in &wanted {
                if words(&names).any(|word| word == *wanted) {
                    continue;
                }
                words(&names).find(|word| word.starts_with(wanted))?;
                part += 1;
            }
            Some((part * 2 + usize::from(also.is_empty()), emoji.as_str()))
        })
        .collect();
    found.sort_by_key(|(score, _)| *score);
    found.truncate(MOST);
    found.into_iter().map(|(_, emoji)| emoji).collect()
}

pub fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_find_emoji_and_are_none_themselves() {
        assert_eq!(find("goal")[0], "🎯");
        assert!(find("goal").contains(&"🥅"));
        assert!(find("Red hea").contains(&"❤️"));
        for text in ["qwxz", "/", "a/b.png", "!?", "goal qwxz"] {
            assert!(find(text).is_empty(), "{text}");
        }
        for text in ["g", "1", "goal", "ab"] {
            assert!(find(text).iter().all(|icon| emojis::get(icon).is_some()), "{text}");
        }
    }

    #[test]
    fn british_words_find_emoji_too() {
        for (word, icon) in [("aeroplane", "✈️"), ("football", "⚽️"), ("lorry", "🚚")] {
            assert!(find(word).contains(&find(icon)[0]), "{word}");
        }
    }

    #[test]
    fn any_emoji_can_be_pasted() {
        for icon in ICONS.split_whitespace().chain(ALSO.iter().map(|(icon, _)| *icon)) {
            assert_eq!(find(icon).len(), 1, "{icon}");
        }
        for icon in ["👩🏽‍💻", "🇩🇪", "👍🏿", "1️⃣", "🏳️‍🌈"] {
            assert_eq!(find(icon), [icon]);
        }
    }
}
