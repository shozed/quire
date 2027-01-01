//! The open folder as the views share it, along with the last thing that went wrong with it.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

use coffee::*;
use quire_core::history::{History, Picture};
use quire_core::store::Workspace;
use quire_core::watch::{Change, Sight};

use crate::reminders::Reminders;

pub struct Library {
    pub workspace: Workspace,
    /// Goes up when pages changed on disk under the app, or for another reason than being typed in. Views
    /// that hold a page read it again then.
    pub round: u64,
    /// Yet to be told by the window: a failed write must never pass unnoticed.
    pub trouble: Option<String>,
    history: History,
    pub reminders: Reminders,
}

/// How often the folder is looked at.
const PAUSE: Duration = Duration::from_secs(2);

impl Library {
    pub fn new(workspace: Workspace) -> Self {
        let trouble = workspace.unread().first().map(|(file, error)| {
            format!("“{}” could not be read and is not shown. {error}", file.display())
        });
        Self { workspace, round: 0, trouble, history: History::default(), reminders: Reminders::default() }
    }

    fn refresh(&mut self) {
        match self.workspace.refresh() {
            Ok(true) => self.round += 1,
            Ok(false) => {}
            Err(error) => self.trouble = Some(format!("Quire could not read the folder. {error}")),
        }
    }

    /// Does something to the workspace, and keeps what went wrong for the window to tell.
    pub fn attempt<T>(&mut self, what: &str, act: impl FnOnce(&mut Workspace) -> io::Result<T>) -> Option<T> {
        match act(&mut self.workspace) {
            Ok(value) => Some(value),
            Err(error) => {
                self.trouble = Some(format!("Quire could not {what}. {error}"));
                None
            }
        }
    }

    /// As above, but `again` says that it failed before and that this has been told.
    pub fn attempt_again<T>(
        &mut self,
        again: bool,
        what: &str,
        act: impl FnOnce(&mut Workspace) -> io::Result<T>,
    ) -> Option<T> {
        let trouble = self.trouble.clone();
        let done = self.attempt(what, act);
        if again {
            self.trouble = trouble;
        }
        done
    }

    /// Does something to a database that can be undone.
    pub fn change<T>(
        &mut self,
        database: &str,
        what: &str,
        act: impl FnOnce(&mut Workspace) -> io::Result<T>,
    ) -> Option<T> {
        let before = Picture::of(&self.workspace, database);
        let done = self.attempt(what, act);
        if let Some(before) = before {
            self.history.keep(before, &self.workspace);
        }
        done
    }

    /// Takes back the last step in a database, or does it again.
    pub fn undo(&mut self, scope: quire_core::history::Scope, back: bool) {
        let mut history = std::mem::take(&mut self.history);
        self.attempt("undo that", |workspace| history.step(workspace, scope, back));
        self.history = history;
        self.round += 1;
    }
}

/// Looks at the folder now and then, for what other apps have changed. Views are drawn again whenever something is
/// done to what they read, even if that changes nothing, so this is no part of the library.
pub struct Watch {
    library: Entity<Library>,
    sight: Option<Sight>,
}

impl Watch {
    pub fn begin(library: Entity<Library>, cx: &mut Cx) {
        let watch = cx.new(Watch { library, sight: None });
        cx.every(PAUSE, &watch, Self::look).detach();
    }

    fn look(&mut self, cx: &mut Cx) {
        let (this, library) = (cx.entity::<Watch>(), self.library);
        if !library.is_alive(cx) {
            return cx.release(this);
        }
        library.update_if(cx, |own, _| {
            own.update_reminders(library);
            false
        });
        let root = library.read(cx).workspace.root().to_owned();
        let before = self.sight.clone();
        // Off the main thread, as there can be many files.
        cx.spawn(&this, move || look_at(root, before), move |this: &mut Watch, (sight, change), cx| {
            this.sight = Some(sight);
            if let Some(change) = change
                && library.is_alive(cx)
                && !library.read(cx).workspace.knows(&change)
            {
                library.update(cx, |library, _| library.refresh());
            }
        });
    }
}

fn look_at(root: PathBuf, before: Option<Sight>) -> (Sight, Option<Change>) {
    let sight = Sight::of(&root);
    let change = before.and_then(|before| sight.since(&before, &root));
    (sight, change)
}
