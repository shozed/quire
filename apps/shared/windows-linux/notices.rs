//! Hands reminders to the notifications of the system.

use gpui::{AppContext, Context};

use crate::ask::Trouble;
use crate::calendar::link_to;
use crate::library::Library;
use crate::permissions::{Access, Permission};
use crate::reminders::Reminder;
use crate::system::{self, Toast};

pub fn are_there() -> bool {
    true
}

impl Library {
    /// Has the system hold these reminders and no others. `wanted` says that the person has just asked for one.
    pub fn remind(&mut self, coming: Vec<Reminder>, wanted: bool, cx: &mut Context<Self>) {
        let allowed = coming.is_empty() || Permission::Notifications.access() == Access::Allowed;
        if allowed {
            let toasts = coming.iter().map(|one| Toast {
                title: one.title.clone(),
                text: one.text.clone(),
                when: one.when,
                // A click on it opens the page, whether the app is open or not.
                link: link_to(&one.page),
            });
            let toasts: Vec<_> = toasts.collect();
            // The system takes its time over each.
            cx.background_spawn(async move { system::schedule(&toasts) }).detach();
        }
        if wanted && !allowed && !self.reminders.told {
            self.reminders.told = true;
            self.trouble = Some(Trouble::refused(Permission::Notifications));
            cx.notify();
        }
        self.reminders.refused = !allowed;
        self.reminders.told &= !allowed;
    }
}
