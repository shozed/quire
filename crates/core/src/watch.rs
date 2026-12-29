//! Tells what has changed in a folder since it was last looked at.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::store::PAGE;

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
            let about = entry.metadata().ok();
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
