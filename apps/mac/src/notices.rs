//! Hands reminders to the notifications of macOS.

use chrono::{Datelike, Timelike};
use gpui::Context;
use objc2_foundation::{NSDateComponents, NSString};
use objc2_user_notifications::{
    UNCalendarNotificationTrigger, UNMutableNotificationContent, UNNotificationRequest,
    UNNotificationSound,
};

use crate::ask::Trouble;
use crate::library::Library;
use crate::permissions::{Access, Permission, notifications};
use crate::reminders::Reminder;

/// There are none for a program that is not in an app, such as while it is being worked on.
pub fn are_there() -> bool {
    notifications().is_some()
}

impl Library {
    /// Has the system hold these reminders and no others. `wanted` says that the person has just asked for one.
    pub fn remind(&mut self, coming: Vec<Reminder>, wanted: bool, cx: &mut Context<Self>) {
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
    for Reminder {
        page,
        title,
        text,
        when,
    } in reminders
    {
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
        let trigger =
            UNCalendarNotificationTrigger::triggerWithDateMatchingComponents_repeats(&time, false);
        // A click on it tells its name, which is that of the page.
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(page),
            &content,
            Some(&trigger),
        );
        center.addNotificationRequest_withCompletionHandler(&request, None);
    }
}
