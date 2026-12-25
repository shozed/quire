//! The open workspace as the views share it, along with the last thing that went wrong with it.

use std::io;

use gpui::{Context, EventEmitter};
use quire_core::store::Workspace;

use crate::calendar::Calendars;
use crate::prefs;

pub struct Library {
    pub workspace: Workspace,
    /// Shown until dismissed: a failed write must never pass unnoticed.
    pub trouble: Option<String>,
    /// The views that Apple Calendar shows too.
    pub calendars: Calendars,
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
        self.trouble = Some(format!("“{file}” could not be read and is not shown{more}: {error}"));
    }

    /// Does something to the workspace, and reports it if it fails.
    pub fn attempt<T>(
        &mut self,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> io::Result<T>,
    ) -> Option<T> {
        self.workspace.new_icon.clone_from(&prefs::get().icon);
        let done = act(&mut self.workspace);
        self.calendars_soon(cx);
        cx.notify();
        match done {
            Ok(value) => Some(value),
            Err(error) => {
                self.trouble = Some(format!("Could not {what}: {error}"));
                None
            }
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let unread = self.workspace.unread().to_vec();
        let changed = self.attempt("read the folder", cx, Workspace::refresh);
        if changed == Some(true) {
            cx.emit(Reloaded);
        }
        if self.workspace.unread() != unread {
            self.tell_unread();
            cx.notify();
        }
    }
}
