//! Tells of rows before they are due, through the system's notifications.
//!
//! The system is given them ahead of time, so they come even while the app is not open. It holds
//! those of the folder that is open, and only so many; the ones after that follow as time goes by.
//!
//! What is to come is worked out as in `apps/shared/reminders.rs`.

use std::cell::{Cell, OnceCell};
use std::ptr::NonNull;

use block2::{DynBlock, RcBlock};
use chrono::{Datelike, Local, NaiveDateTime, Timelike};
use coffee::{Cx, Entity};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSBundle, NSDateComponents, NSError, NSObject, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNCalendarNotificationTrigger, UNMutableNotificationContent,
    UNNotification, UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use quire_core::store::Workspace;

use crate::library::Library;
use crate::shell;

/// The system forgets some if it is given more than it wants to hold.
const MOST: usize = 60;
/// After how many looks at the folder it is tried again if it was refused, as it may have been allowed since.
const AGAIN: u32 = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct Reminder {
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
    looks: u32,
}

/// There is none for a program that is not in an app, such as while it is being worked on.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

impl Library {
    /// Has the system's notifications follow what has changed. To be called now and then.
    pub fn update_reminders(&mut self, me: Entity<Library>) {
        let Some(center) = center() else {
            return;
        };
        let coming = coming(&self.workspace, Local::now().naive_local());
        self.reminders.looks += 1;
        let again = self.reminders.refused && self.reminders.looks.is_multiple_of(AGAIN);
        if self.reminders.sent.as_ref() == Some(&coming) && !again {
            return;
        }
        // To say no is fine, and not to be brought up until the person asks for another reminder.
        let before = self.reminders.sent.replace(coming.clone());
        let wanted = before.is_some_and(|before| coming.iter().any(|one| !before.contains(one)));
        if coming.is_empty() {
            return center.removeAllPendingNotificationRequests();
        }
        // Both are answered on threads of the system's own.
        let settings = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // SAFETY: The system hands over settings that are there as long as this runs.
            let refused = unsafe { settings.as_ref() }.authorizationStatus() == UNAuthorizationStatus::Denied;
            ask(me, wanted && refused);
        });
        center.getNotificationSettingsWithCompletionHandler(&settings);
    }

    fn allowed(&mut self, allowed: bool, tell: bool) {
        // Something may have changed while the person was asked.
        if let Some(sent) = self.reminders.sent.as_ref().filter(|_| allowed) {
            send(sent);
        }
        if tell && !self.reminders.told {
            self.reminders.told = true;
            let refusal = "Quire is not allowed to remind you. To be told of what is due, allow notifications for Quire \
                           in System Settings.";
            self.trouble = Some(refusal.into());
        }
        self.reminders.refused = !allowed;
        self.reminders.told &= !allowed;
    }
}

/// Asks the person, if they have not been yet. With `tell`, they are told if the answer was no before.
fn ask(library: Entity<Library>, tell: bool) {
    let Some(center) = center() else {
        return;
    };
    let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound;
    let done = RcBlock::new(move |allowed: Bool, _: *mut NSError| {
        let allowed = allowed.as_bool();
        coffee::post(move |cx: &mut Cx| library.update(cx, |library, _| library.allowed(allowed, tell)));
    });
    center.requestAuthorizationWithOptions_completionHandler(options, &done);
}

fn send(reminders: &[Reminder]) {
    let Some(center) = center() else {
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

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireReminderDelegate"]
    #[ivars = Cell<bool>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// They are to be seen also while the app is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            use UNNotificationPresentationOptions as Shown;
            done.call((Shown::Banner | Shown::List | Shown::Sound,));
        }

        /// A click on one opens its page, and may be what the app is opened with.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let page = response.notification().request().identifier().to_string();
            coffee::post(move |cx| {
                if shell::here().is_none() {
                    shell::open_window(cx);
                }
                shell::open(page);
            });
            done.call(());
        }
    }
);

/// Listens for clicks on them, from before the app is done opening.
pub fn listen() {
    thread_local! {
        static DELEGATE: OnceCell<Retained<Delegate>> = const { OnceCell::new() };
    }
    let (Some(center), Some(main)) = (center(), MainThreadMarker::new()) else {
        return;
    };
    DELEGATE.with(|known| {
        let delegate = known.get_or_init(|| {
            let this = Delegate::alloc(main).set_ivars(Cell::default());
            // SAFETY: It is an object like any other, and has what it needs.
            unsafe { msg_send![super(this), init] }
        });
        // The centre does not keep it.
        center.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
    });
}

#[cfg(test)]
mod tests {
    use quire_core::database::{PropertyKind, Value};
    use quire_core::date::{DateRange, Remind};

    use super::*;

    #[test]
    fn what_is_due_is_told_of_until_it_is_done() {
        let folder = std::env::temp_dir().join(format!("quire-coffee-remind-{}", quire_core::fresh_id()));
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
            coming(workspace, now).into_iter().map(|one| format!("{} {} {}", one.when, one.title, one.text)).collect()
        };
        let first = "2026-12-23 09:00:00 whole day Tomorrow – Tasks";
        assert_eq!(told(&workspace), [first, "2026-12-24 17:00:00 call Today 18:00 – Tasks"]);
        workspace.set_value(&call, &done, Value::Checked(true)).unwrap();
        assert_eq!(told(&workspace), [first]);
        std::fs::remove_dir_all(folder).ok();
    }
}
