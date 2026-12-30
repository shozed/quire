//! Finds the attachments that nothing uses any more.
//!
//! It does not go by what Quire understands of a file, as what it overlooked would then be thrown away. A file
//! is in use if its name is anywhere in any text of the folder: in pages, also those in the trash, in what other
//! apps have put there, and in files that make no sense. In a vault of Obsidian's, that is all of the vault.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Pictures and the like, which are large and name no others.
const NO_TEXT: [&str; 44] = [
    "7z", "aac", "aiff", "avi", "avif", "bmp", "db", "dmg", "docx", "epub", "exe", "flac", "gif", "gz", "heic",
    "heif", "icns", "ico", "jpeg", "jpg", "key", "m4a", "m4v", "mkv", "mov", "mp3", "mp4", "numbers", "ogg", "otf",
    "pages", "pdf", "png", "pptx", "psd", "rar", "tif", "tiff", "ttf", "wav", "webm", "webp", "xlsx",
    "zip",
];

/// These are written in, and can be pages of their own.
const NOTES: [&str; 3] = ["base", "canvas", "md"];

/// What is to be looked through, apart from the workspace so that it can be done beside it.
#[derive(Clone, Debug)]
pub struct Search {
    /// All of the vault, or the folder of the workspace if that is none.
    pub(crate) vault: PathBuf,
    pub(crate) attachments: PathBuf,
    /// Texts from elsewhere that may name some too.
    pub(crate) also: Vec<String>,
}

/// Files that nothing uses, by their paths among the attachments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unused {
    pub files: Vec<PathBuf>,
    pub bytes: u64,
}

impl Unused {
    /// How many there are, and how much room they take: “3 files, 1.2 MB”.
    pub fn summary(&self) -> String {
        let files = match self.files.len() {
            1 => "1 file".to_owned(),
            count => format!("{count} files"),
        };
        format!("{files}, {}", size_text(self.bytes))
    }
}

/// As people read it.
pub fn size_text(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["bytes", "KB", "MB"] {
        if size < 999.5 {
            return match unit {
                "bytes" if bytes == 1 => "1 byte".to_owned(),
                "MB" if size < 9.95 => format!("{size:.1} {unit}"),
                _ => format!("{size:.0} {unit}"),
            };
        }
        size /= 1000.;
    }
    format!("{size:.1} GB")
}

impl Search {
    /// Looks through everything, which can take a while. Fails if there is something that it cannot read,
    /// since that may use any of them.
    pub fn run(&self) -> io::Result<Unused> {
        let mut found = BTreeMap::new();
        // One that leads elsewhere may be there for others too.
        if fs::symlink_metadata(&self.attachments).is_ok_and(|about| about.is_dir()) {
            self.gather(Path::new(""), &mut found)?;
        }
        let mut left = Names::new(found.keys());
        for text in &self.also {
            left.cross_out(text.as_bytes());
        }
        if !left.is_empty() {
            read_all(&self.vault, &mut HashSet::new(), &mut left)?;
        }
        found.retain(|path, _| left.has(path));
        Ok(Unused {
            bytes: found.values().sum(),
            files: found.into_keys().collect(),
        })
    }

    /// All attachments, and how large each is.
    fn gather(&self, folder: &Path, found: &mut BTreeMap<PathBuf, u64>) -> io::Result<()> {
        for entry in fs::read_dir(self.attachments.join(folder))? {
            let entry = entry?;
            let path = folder.join(entry.file_name());
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            // This does not follow links.
            let about = entry.metadata()?;
            if about.is_dir() {
                self.gather(&path, found)?;
            } else if about.is_file() && !NOTES.contains(&extension(&path).as_str()) {
                found.insert(path, about.len());
            }
        }
        Ok(())
    }
}

fn extension(path: &Path) -> String {
    let extension = path.extension().unwrap_or_default();
    extension.to_string_lossy().to_lowercase()
}

/// Crosses out what the files in a folder name. `been` has the folders it has been to, as links can lead round
/// in circles.
fn read_all(folder: &Path, been: &mut HashSet<PathBuf>, left: &mut Names) -> io::Result<()> {
    if !been.insert(fs::canonicalize(folder).map_err(|error| about(folder, error))?) {
        return Ok(());
    }
    for entry in fs::read_dir(folder).map_err(|error| about(folder, error))? {
        let path = entry.map_err(|error| about(folder, error))?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // What iCloud has of a file that is not on this computer.
        let away = name.strip_prefix('.').and_then(|name| name.strip_suffix(".icloud"));
        if let Some(away) = away.map(Path::new) {
            if !NO_TEXT.contains(&extension(away).as_str()) {
                return Err(about(away, io::Error::other("it is still in iCloud")));
            }
            continue;
        }
        let Ok(kind) = fs::metadata(&path) else {
            // A link that leads nowhere, or a file that has just gone.
            continue;
        };
        if kind.is_dir() {
            // What has changed over time is no longer in use, and is large.
            if name != ".git" {
                read_all(&path, been, left)?;
            }
            continue;
        }
        // Obsidian keeps a list there of the files that were open last, whether or not anything has them.
        let open_last = name.starts_with("workspace") && folder.ends_with(".obsidian");
        let program = name == "main.js";
        if !kind.is_file() || open_last || program || NO_TEXT.contains(&extension(&path).as_str()) {
            continue;
        }
        match fs::read(&path) {
            Ok(text) => left.cross_out(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(about(&path, error)),
        }
    }
    Ok(())
}

fn about(path: &Path, error: io::Error) -> io::Error {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    io::Error::new(error.kind(), format!("“{name}” could not be read: {error}"))
}

/// Names of files that have not been come by yet.
struct Names {
    /// By how they end, from the last dot on.
    left: BTreeMap<Vec<u8>, HashSet<Vec<u8>>>,
}

impl Names {
    fn new<'a>(paths: impl Iterator<Item = &'a PathBuf>) -> Self {
        let mut left: BTreeMap<_, HashSet<_>> = BTreeMap::new();
        for path in paths {
            let name = Self::of(path);
            left.entry(ending(&name).to_vec()).or_default().insert(name);
        }
        Self { left }
    }

    fn of(path: &Path) -> Vec<u8> {
        fold(path.file_name().unwrap_or_default().to_string_lossy().as_bytes())
    }

    fn is_empty(&self) -> bool {
        self.left.is_empty()
    }

    fn has(&self, path: &Path) -> bool {
        let name = Self::of(path);
        self.left.get(ending(&name)).is_some_and(|names| names.contains(&name))
    }

    /// Takes out all that this text has in it, wherever that is.
    fn cross_out(&mut self, text: &[u8]) {
        let text = fold(text);
        for (end, names) in &mut self.left {
            if end.is_empty() {
                names.retain(|name| !text.windows(name.len()).any(|part| part == &name[..]));
                continue;
            }
            let dots = text.iter().enumerate().filter(|(_, byte)| **byte == b'.');
            for (at, _) in dots {
                if text[at..].starts_with(end) {
                    let before = &text[..at + end.len()];
                    names.retain(|name| !before.ends_with(name));
                }
            }
        }
        self.left.retain(|_, names| !names.is_empty());
    }
}

/// From the last dot on, or nothing.
fn ending(name: &[u8]) -> &[u8] {
    let dot = name.iter().rposition(|byte| *byte == b'.');
    dot.map_or(&[], |dot| &name[dot..])
}

/// A text in the one way that all ways to write a name come down to: as in a link of Markdown, of HTML or of
/// JSON, in small letters or not, and with accents that are letters of their own or not. What is not ASCII
/// becomes a question mark, so that two names can be taken for the same, but never one for two.
fn fold(text: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(&decode(text)).replace("&amp;", "&");
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let mut letters = text.chars();
    while let Some(letter) = letters.next() {
        let letter = match letter {
            '\\' => {
                let code = letters.as_str().strip_prefix('u').and_then(|rest| rest.get(..4));
                let Some(code) = code.and_then(|code| u32::from_str_radix(code, 16).ok()) else {
                    continue;
                };
                letters.nth(4);
                // Half of a letter is none, and neither is ASCII.
                char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER)
            }
            letter => letter,
        };
        // An accent belongs to the letter before it.
        if matches!(letter, '\u{300}'..='\u{36f}') {
            out.pop();
        }
        let byte = match letter {
            letter if letter.is_ascii_whitespace() => b' ',
            letter if letter.is_ascii() => letter.to_ascii_lowercase() as u8,
            _ => b'?',
        };
        // A long line can be broken at a space, and one letter can be several.
        if !(matches!(byte, b' ' | b'?') && out.last() == Some(&byte)) {
            out.push(byte);
        }
    }
    out
}

/// Turns `%20` into a space, and so on.
fn decode(text: &[u8]) -> Vec<u8> {
    let digit = |at: usize| text.get(at).and_then(|byte| char::from(*byte).to_digit(16));
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match (text[at], digit(at + 1), digit(at + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            (byte, ..) => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_named(name: &str, text: &str) -> bool {
        let path = PathBuf::from(name);
        let mut names = Names::new([&path].into_iter());
        names.cross_out(text.as_bytes());
        !names.has(&path)
    }

    #[test]
    fn a_name_is_found_however_it_is_written() {
        for text in [
            "![x](Attachments/My%20Trip.png)",
            "![[my trip.PNG|300]]",
            "<img src='Attachments\\My Trip.png'>",
            "cover: \"[[Attachments/My\n  Trip.png]]\"",
            "50%de and 100% [a](My\\ Trip.png)",
        ] {
            assert!(is_named("My Trip.png", text), "{text}");
        }
        assert!(!is_named("My Trip.png", "My Trip, My Trip.jpg, MyTrip.png"));
        assert!(is_named("a_b.png", "a\\_b.png"));
        assert!(is_named("a&b.png", "<img src=\"a&amp;b.png\">"));
        assert!(is_named("LICENSE", "see [it](Attachments/LICENSE)"));
        assert!(!is_named("LICENSE", "licence"));
    }

    #[test]
    fn accents_are_the_same_in_one_letter_or_two() {
        let (one, two) = ("Caf\u{e9}s.png", "Cafe\u{301}s.png");
        assert!(is_named(one, two) && is_named(two, one));
        assert!(is_named(one, "Caf%C3%A9s.png") && is_named(two, "Caf\\u00e9s.png"));
        assert!(is_named("図\u{1f600}.png", "![[図\\ud83d\\ude00.png]]"));
        assert!(!is_named(one, "Cafes.png"));
    }

    #[test]
    fn sizes_are_short() {
        let texts = [1, 820, 1_000, 999_499, 1_240_000, 34_000_000, 2_500_000_000].map(size_text);
        let short = ["1 byte", "820 bytes", "1 KB", "999 KB", "1.2 MB", "34 MB", "2.5 GB"];
        assert_eq!(texts, short);
    }
}
