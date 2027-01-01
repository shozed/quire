//! The open workspace as the views share it, along with the last thing that went wrong with it.

use std::io;

use gpui::{Context, EventEmitter};
use quire_core::history::{History, Picture, Scope};
use quire_core::store::Workspace;
use quire_core::watch::Change;

use crate::ask::Trouble;
use crate::calendar::Calendars;
use crate::prefs;
use crate::reminders::Reminders;
#[cfg(target_os = "macos")]
use crate::spotlight::Spotlight;

pub struct Library {
    pub workspace: Workspace,
    /// Yet to be told by the window: a failed write must never pass unnoticed.
    pub trouble: Option<Trouble>,
    /// The folder could not be read when last looked at, which has been told.
    lost: bool,
    /// The views that a calendar shows too: Apple Calendar, or whatever reads files of it.
    pub calendars: Calendars,
    pub reminders: Reminders,
    /// `None` where Spotlight is not to know of the pages.
    #[cfg(target_os = "macos")]
    pub spotlight: Option<Spotlight>,
    /// What was done in databases.
    history: History,
    /// Databases as they were before what is being done to them just now.
    before: Vec<Picture>,
    /// Whether attachments that nothing uses are being looked for, or asked about.
    pub cleaning: bool,
}

/// The content changed on disk under the app, so views must read it again.
pub struct Reloaded;

impl EventEmitter<Reloaded> for Library {}

impl Library {
    pub fn new(workspace: Workspace) -> Self {
        let mut library = Self {
            calendars: Calendars::load(workspace.root()),
            workspace,
            trouble: None,
            lost: false,
            reminders: Reminders::default(),
            #[cfg(target_os = "macos")]
            spotlight: None,
            history: History::default(),
            before: Vec::new(),
            cleaning: false,
        };
        library.tell_unread();
        library
    }

    /// Says which files are missing from view because they make no sense.
    fn tell_unread(&mut self) {
        let Some((file, error)) = self.workspace.unread().first() else {
            return;
        };
        let more = match self.workspace.unread().len() - 1 {
            0 => String::new(),
            more => format!(" ({more} more like it)"),
        };
        let file = file.display();
        self.trouble = Some(Trouble::new(format!("“{file}” could not be read and is not shown{more}."), error));
    }

    /// Does something to the workspace, and reports it if it fails.
    pub fn attempt<T>(
        &mut self,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> io::Result<T>,
    ) -> Option<T> {
        self.workspace.new_icon.clone_from(&prefs::get().icon);
        self.workspace.new_row_icon.clone_from(&prefs::get().row_icon);
        let done = act(&mut self.workspace);
        self.calendars_soon(cx);
        self.reminders_soon(cx);
        #[cfg(target_os = "macos")]
        self.spotlight_soon(cx);
        cx.notify();
        match done {
            Ok(value) => Some(value),
            Err(error) => {
                self.trouble = Some(Trouble::new(format!("Quire could not {what}."), error));
                None
            }
        }
    }

    /// As above, but `again` says that it failed before and that this has been told. The window comes
    /// back from telling it, and then much is tried again.
    pub fn attempt_again<T>(
        &mut self,
        again: bool,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> io::Result<T>,
    ) -> Option<T> {
        let trouble = self.trouble.clone();
        let done = self.attempt(what, cx, act);
        if again {
            self.trouble = trouble;
        }
        done
    }

    /// Does something to a database that can be undone. All that one click or key does to it is one
    /// step.
    pub fn change<T>(
        &mut self,
        database: &str,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> io::Result<T>,
    ) -> Option<T> {
        let known = self.before.iter().any(|picture| picture.id() == database);
        if !known && let Some(picture) = Picture::of(&self.workspace, database) {
            if self.before.is_empty() {
                let library = cx.weak_entity();
                cx.defer(move |cx| {
                    library.update(cx, |library, _| library.settle()).ok();
                });
            }
            self.before.push(picture);
        }
        self.attempt(what, cx, act)
    }

    /// Ends a step, so that what comes now is another.
    pub fn settle(&mut self) {
        for picture in std::mem::take(&mut self.before) {
            self.history.keep(picture, &self.workspace);
        }
    }

    /// Takes back the last step in a database, or does it again. Says whether there was one.
    pub fn undo(&mut self, scope: Scope, back: bool, cx: &mut Context<Self>) -> bool {
        self.settle();
        let mut history = std::mem::take(&mut self.history);
        let what = if back { "undo all of that" } else { "do all of that again" };
        let done = self.attempt(what, cx, |workspace| history.step(workspace, scope, back));
        self.history = history;
        let done = done.unwrap_or(true);
        if done {
            cx.emit(Reloaded);
        }
        done
    }

    /// To be called when the person comes back to the window. What was changed meanwhile is found out without
    /// this, but not what can be read again now and could not before.
    pub fn come_back(&mut self, cx: &mut Context<Self>) {
        if self.lost || !self.workspace.unread().is_empty() {
            return self.refresh(None, cx);
        }
        self.attempt("read the folder", cx, |workspace| {
            workspace.ask_again();
            Ok(())
        });
    }

    /// Reads the folder again, unless `change` was made from here.
    pub fn refresh(&mut self, change: Option<&Change>, cx: &mut Context<Self>) {
        if !self.lost && change.is_some_and(|change| self.workspace.knows(change)) {
            return;
        }
        let unread = self.workspace.unread().to_vec();
        let changed = self.attempt_again(self.lost, "read the folder", cx, Workspace::refresh);
        self.lost = changed.is_none();
        if changed == Some(true) {
            cx.emit(Reloaded);
        }
        if self.workspace.unread() != unread {
            self.tell_unread();
            cx.notify();
        }
    }
}
