//! Tells of rows before they are due, through the system's notifications.
//!
//! The system is given them ahead of time, so they come even while the app is not open. It holds
//! those of the folder that is open, and only so many; the ones after that follow as time goes by.

use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use gpui::{Context, Task};
use quire_core::store::Workspace;

use crate::library::Library;
use crate::notices;

/// The system forgets some if it is given more than it wants to hold.
const MOST: usize = 60;
const SOON: Duration = Duration::from_secs(1);
const AGAIN: Duration = Duration::from_secs(1800);

#[derive(Clone, Debug, PartialEq)]
pub struct Reminder {
    pub page: String,
    pub title: String,
    pub text: String,
    pub when: NaiveDateTime,
}

/// Those still to come, the next one first.
fn coming(workspace: &Workspace, now: NaiveDateTime) -> Vec<Reminder> {
    let rows = workspace.nodes().filter_map(|node| {
        let row = &node.row;
        let remind = row.remind?;
        let (database, data) = workspace.database_of(&row.id)?;
        let date = row.values.get(&data.day_property()?.id)?.date()?;
        let when = remind.when(date.start)?;
        if when <= now || data.is_done(row) || workspace.is_template(&row.id) {
            return None;
        }
        let database = workspace.node(database)?.title();
        Some(Reminder {
            page: row.id.clone(),
            title: node.title().to_owned(),
            // As it will be read then, and not as of now.
            text: format!("{} – {database}", date.label(when.date())),
            when,
        })
    });
    let mut coming: Vec<Reminder> = rows.collect();
    coming.sort_by(|a, b| (a.when, &a.page).cmp(&(b.when, &b.page)));
    coming.truncate(MOST);
    coming
}

#[derive(Default)]
pub struct Reminders {
    /// What the system was last told to hold. `None` before that.
    pub sent: Option<Vec<Reminder>>,
    pub refused: bool,
    /// The person knows that they will not be reminded.
    pub told: bool,
    soon: Option<Task<()>>,
}

impl Library {
    /// Has the system's notifications follow what has changed, in a moment.
    pub fn reminders_soon(&mut self, cx: &mut Context<Self>) {
        if !notices::are_there() {
            return;
        }
        self.reminders.soon = Some(cx.spawn(async move |library, cx| {
            cx.background_executor().timer(SOON).await;
            while library.update(cx, |library, cx| library.update_reminders(cx)).is_ok() {
                cx.background_executor().timer(AGAIN).await;
            }
        }));
    }

    /// To be called when the person comes back, perhaps from allowing them.
    pub fn retry_reminders(&mut self, cx: &mut Context<Self>) {
        if self.reminders.refused {
            self.reminders_soon(cx);
        }
    }

    fn update_reminders(&mut self, cx: &mut Context<Self>) {
        let coming = coming(&self.workspace, Local::now().naive_local());
        // Once refused, it may have been allowed since.
        if self.reminders.sent.as_ref() == Some(&coming) && !self.reminders.refused {
            return;
        }
        // To say no is fine, and not to be brought up until the person asks for another reminder.
        let before = self.reminders.sent.replace(coming.clone());
        let wanted = before.is_some_and(|before| coming.iter().any(|one| !before.contains(one)));
        self.remind(coming, wanted, cx);
    }
}

#[cfg(test)]
mod tests {
    use quire_core::database::{PropertyKind, Value};
    use quire_core::date::{DateRange, Remind};

    use super::*;

    #[test]
    fn what_is_due_is_told_of_until_it_is_done() {
        let folder = std::env::temp_dir().join(format!("quire-remind-{}", quire_core::fresh_id()));
        let mut workspace = Workspace::open(&folder).unwrap();
        let tasks = workspace.add_database(None, "Tasks").unwrap();
        let (mut due, mut done) = (String::new(), String::new());
        workspace
            .update_database(&tasks, |data| {
                due = data.add_property("Due", PropertyKind::Date);
                done = data.add_property("Done", PropertyKind::Checkbox);
            })
            .unwrap();
        let mut add = |title: &str, date: &str, minutes: Option<u32>| {
            let id = workspace.add_page(Some(&tasks), title).unwrap();
            workspace.set_value(&id, &due, Value::Date(DateRange::parse(date).unwrap())).unwrap();
            workspace.set_remind(&id, minutes.map(Remind::Before)).unwrap();
            id
        };
        add("late", "2026-12-20", Some(0));
        add("quiet", "2026-12-24", None);
        let call = add("call", "2026-12-24T18:00", Some(60));
        add("whole day", "2026-12-24", Some(24 * 60));
        let now = NaiveDateTime::parse_from_str("2026-12-22 12:00", "%Y-%m-%d %H:%M").unwrap();
        let told = |workspace: &Workspace| -> Vec<String> {
            let coming = coming(workspace, now).into_iter();
            coming.map(|one| format!("{} {} {}", one.when, one.title, one.text)).collect()
        };
        let first = "2026-12-23 09:00:00 whole day Tomorrow – Tasks";
        assert_eq!(told(&workspace), [first, "2026-12-24 17:00:00 call Today 18:00 – Tasks"]);
        workspace.set_remind(&call, Remind::parse("2026-12-22T20:15")).unwrap();
        assert_eq!(told(&workspace), ["2026-12-22 20:15:00 call 24 Dec 2026 18:00 – Tasks", first]);
        workspace.set_value(&call, &done, Value::Checked(true)).unwrap();
        assert_eq!(told(&workspace), [first]);
        std::fs::remove_dir_all(folder).ok();
    }
}
