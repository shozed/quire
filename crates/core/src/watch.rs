//! Tells what has changed in a folder since it was last looked at.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::store::{PAGE, types_file};

/// More pages than this at once were hardly written from here.
const MOST: usize = 20;

/// The files in a folder, each with its size and when it was changed. Folders have neither.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sight(BTreeMap<PathBuf, Option<(u64, Option<SystemTime>)>>);

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// Nothing but what these pages say, by the paths of their files in the folder.
    Pages(Vec<(PathBuf, String)>),
    /// Anything else, such as files that came or went.
    More,
}

impl Sight {
    pub fn of(root: &Path) -> Self {
        let mut sight = Self::default();
        sight.walk(root, Path::new(""));
        // Obsidian keeps the types of properties in a folder that is hidden.
        if let Some(types) = types_file(root)
            && let Ok(about) = fs::metadata(&types)
        {
            let about = (about.len(), about.modified().ok());
            sight.0.insert(types, Some(about));
        }
        sight
    }

    fn walk(&mut self, root: &Path, folder: &Path) {
        for entry in fs::read_dir(root.join(folder))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            let path = folder.join(name);
            // This does not follow links, which could lead round in circles.
            let mut about = entry.metadata().ok();
            if about.as_ref().is_some_and(fs::Metadata::is_symlink) {
                // What a link to a file leads to is read, though.
                about = fs::metadata(root.join(&path))
                    .ok()
                    .filter(|about| !about.is_dir())
                    .or(about);
            }
            if about.as_ref().is_some_and(fs::Metadata::is_dir) {
                self.walk(root, &path);
            }
            let about = about.filter(|about| !about.is_dir());
            self.0.insert(
                path,
                about.map(|about| (about.len(), about.modified().ok())),
            );
        }
    }

    /// What is different from `before`, and `None` if nothing is.
    pub fn since(&self, before: &Self, root: &Path) -> Option<Change> {
        if self == before {
            return None;
        }
        if !self.0.keys().eq(before.0.keys()) {
            return Some(Change::More);
        }
        let changed = self
            .0
            .iter()
            .filter(|(path, about)| before.0.get(*path) != Some(*about));
        let changed: Vec<&PathBuf> = changed.map(|(path, _)| path).collect();
        if changed.len() > MOST {
            return Some(Change::More);
        }
        let read = |path: &PathBuf| {
            path.to_str().filter(|path| path.ends_with(PAGE))?;
            Some((path.clone(), fs::read_to_string(root.join(path)).ok()?))
        };
        let pages: Option<Vec<_>> = changed.into_iter().map(read).collect();
        Some(pages.map_or(Change::More, Change::Pages))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn what_a_link_leads_to_is_looked_at_but_no_folder_twice() {
        let folder = std::env::temp_dir().join(format!("quire-sight-{}", std::process::id()));
        let (inner, other) = (folder.join("Notes"), folder.join("Other.md"));
        fs::create_dir_all(&inner).unwrap();
        fs::write(&other, "one").unwrap();
        std::os::unix::fs::symlink(&other, inner.join("Linked.md")).unwrap();
        std::os::unix::fs::symlink(&folder, inner.join("Round")).unwrap();
        let before = Sight::of(&inner);
        assert_eq!(before.0.len(), 2);
        assert_eq!(Sight::of(&inner).since(&before, &inner), None);
        fs::write(&other, "one and two").unwrap();
        let change = Sight::of(&inner).since(&before, &inner);
        fs::remove_dir_all(&folder).unwrap();
        let linked = (PathBuf::from("Linked.md"), "one and two".to_owned());
        assert_eq!(change, Some(Change::Pages(vec![linked])));
    }
}
