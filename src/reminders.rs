//! Tells of rows before they are due, through the system's notifications.
//!
//! The system is given them ahead of time, so they come even while the app is not open. It holds
//! those of the folder that is open, and only so many; the ones after that follow as time goes by.

use std::time::Duration;

use chrono::{Datelike, Local, NaiveDateTime, Timelike};
use gpui::{Context, Task};
use objc2_foundation::{NSDateComponents, NSString};
use objc2_user_notifications::{
    UNCalendarNotificationTrigger, UNMutableNotificationContent, UNNotificationRequest,
    UNNotificationSound,
};
use quire_core::store::Workspace;

use crate::ask::Trouble;
use crate::library::Library;
use crate::permissions::{Access, Permission, notifications};

/// The system forgets some if it is given more than it wants to hold.
const MOST: usize = 60;
const SOON: Duration = Duration::from_secs(1);
const AGAIN: Duration = Duration::from_secs(1800);

#[derive(Clone, Debug, PartialEq)]
struct Reminder {
    page: String,
    title: String,
    text: String,
    when: NaiveDateTime,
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
    sent: Option<Vec<Reminder>>,
    refused: bool,
    /// The person knows that they will not be reminded.
    told: bool,
    soon: Option<Task<()>>,
}

impl Library {
    /// Has the system's notifications follow what has changed, in a moment.
    pub fn reminders_soon(&mut self, cx: &mut Context<Self>) {
        // There are none for a program that is not in an app, such as while it is being worked on.
        if notifications().is_none() {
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
        if coming.is_empty() {
            if let Some(center) = notifications() {
                center.removeAllPendingNotificationRequests();
            }
            return;
        }
        cx.spawn(async move |library, cx| {
            let access = Permission::Notifications.access().await;
            let allowed = Permission::Notifications.ask().await;
            library
                .update(cx, |library, cx| {
                    // Something may have changed while the person was asked.
                    if let Some(sent) = library.reminders.sent.as_ref().filter(|_| allowed) {
                        send(sent);
                    }
                    if wanted && access == Access::Refused && !library.reminders.told {
                        library.reminders.told = true;
                        library.trouble = Some(Trouble::refused(Permission::Notifications));
                        cx.notify();
                    }
                    library.reminders.refused = !allowed;
                    library.reminders.told &= !allowed;
                })
                .ok();
        })
        .detach();
    }
}

fn send(reminders: &[Reminder]) {
    let Some(center) = notifications() else {
        return;
    };
    center.removeAllPendingNotificationRequests();
    for Reminder { page, title, text, when } in reminders {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(text));
        content.setSound(Some(&UNNotificationSound::defaultSound()));
        // A time of day and not a point in time, so that it is right wherever one has gone.
        let time = NSDateComponents::new();
        time.setYear(when.year() as isize);
        time.setMonth(when.month() as isize);
        time.setDay(when.day() as isize);
        time.setHour(when.hour() as isize);
        time.setMinute(when.minute() as isize);
        let trigger = UNCalendarNotificationTrigger::triggerWithDateMatchingComponents_repeats(&time, false);
        // A click on it tells its name, which is that of the page.
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(page),
            &content,
            Some(&trigger),
        );
        center.addNotificationRequest_withCompletionHandler(&request, None);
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
