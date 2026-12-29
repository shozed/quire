//! What macOS only lets the app do once the person has said so: whether that is so, and asking for it.
//! The system asks once. After a no, only System Settings can change it.

use std::cell::Cell;
use std::ptr::NonNull;

use block2::RcBlock;
use futures::channel::oneshot;
use gpui::{AnyElement, App, Context, Entity, Subscription, Window, div, prelude::*, px};
use native_gpui::native_button;
use native_gpui::tokens::SystemColor;
use objc2::runtime::Bool;
use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEventStore};
use objc2_foundation::{NSBundle, NSError};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNNotificationSettings, UNUserNotificationCenter,
};

use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Permission {
    Notifications,
    Calendars,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    /// The system has yet to ask.
    Open,
    Allowed,
    Refused,
}

impl Permission {
    pub const ALL: [Self; 2] = [Self::Notifications, Self::Calendars];

    fn title(self) -> &'static str {
        match self {
            Self::Notifications => "Notifications",
            Self::Calendars => "Calendars",
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::Notifications => "To remind you of what is due",
            Self::Calendars => "To show your databases in Apple Calendar",
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::Notifications => "bell.badge",
            Self::Calendars => "calendar",
        }
    }

    /// What to say when something needs it that was refused.
    pub fn refusal(self) -> (&'static str, &'static str) {
        match self {
            Self::Notifications => (
                "Quire is not allowed to remind you.",
                "To be told of what is due, allow notifications for Quire in System Settings.",
            ),
            Self::Calendars => (
                "Quire is not allowed to use Apple Calendar.",
                "To show your databases there, give Quire full access to your calendars in System Settings.",
            ),
        }
    }

    /// Where System Settings has it.
    pub fn place(self) -> String {
        match self {
            Self::Notifications => {
                let own = NSBundle::mainBundle().bundleIdentifier();
                let own = own.map(|own| own.to_string()).unwrap_or_default();
                format!("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={own}")
            }
            Self::Calendars => {
                "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Calendars"
                    .into()
            }
        }
    }

    /// Whether it has been given.
    pub async fn access(self) -> Access {
        match self {
            Self::Notifications => match told_of_notifications() {
                Some(status) => status.await.unwrap_or(Access::Refused),
                None => Access::Refused,
            },
            Self::Calendars => {
                match unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) }
                {
                    EKAuthorizationStatus::NotDetermined => Access::Open,
                    EKAuthorizationStatus::FullAccess => Access::Allowed,
                    // Only to add events is not enough, as they are kept up to date.
                    _ => Access::Refused,
                }
            }
        }
    }

    /// Has the system ask for it if it never did, and waits for the answer.
    pub async fn ask(self) -> bool {
        let answer = match self {
            Self::Notifications => ask_for_notifications(),
            Self::Calendars => Some(ask_for_calendars()),
        };
        match answer {
            Some(answer) => answer.await.unwrap_or(false),
            None => false,
        }
    }
}

/// None for a program that is not in an app, such as while it is being worked on.
pub fn notifications() -> Option<objc2::rc::Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

fn told_of_notifications() -> Option<oneshot::Receiver<Access>> {
    let (tell, told) = oneshot::channel();
    let tell = Cell::new(Some(tell));
    let done = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: the system hands over settings that are there as long as this runs.
        let access = match unsafe { settings.as_ref() }.authorizationStatus() {
            UNAuthorizationStatus::NotDetermined => Access::Open,
            UNAuthorizationStatus::Denied => Access::Refused,
            _ => Access::Allowed,
        };
        if let Some(tell) = tell.take() {
            tell.send(access).ok();
        }
    });
    notifications()?.getNotificationSettingsWithCompletionHandler(&done);
    Some(told)
}

fn ask_for_notifications() -> Option<oneshot::Receiver<bool>> {
    let (done, answer) = answered();
    let options = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound;
    notifications()?.requestAuthorizationWithOptions_completionHandler(options, &done);
    Some(answer)
}

fn ask_for_calendars() -> oneshot::Receiver<bool> {
    let (done, answer) = answered();
    let store = unsafe { EKEventStore::new() };
    // The system keeps what it is handed until the answer is there, and the store with it.
    let asking = store.clone();
    let done = RcBlock::new(move |allowed: Bool, error: *mut NSError| {
        let _ = &asking;
        done.call((allowed, error));
    });
    unsafe { store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&done)) };
    answer
}

type Done = RcBlock<dyn Fn(Bool, *mut NSError)>;

fn answered() -> (Done, oneshot::Receiver<bool>) {
    let (tell, answer) = oneshot::channel();
    // The system calls it once, and from a thread of its own.
    let tell = Cell::new(Some(tell));
    let done = RcBlock::new(move |allowed: Bool, _: *mut NSError| {
        if let Some(tell) = tell.take() {
            tell.send(allowed.as_bool()).ok();
        }
    });
    (done, answer)
}

/// Whether there is one that the system has yet to ask for.
pub async fn any_open() -> bool {
    for permission in Permission::ALL {
        if permission.access().await == Access::Open {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------- on screen

/// All permissions as a window shows them. Looks again whenever one comes back to that window, such as
/// from System Settings.
pub struct Permissions {
    /// None until the system has told.
    access: [Option<Access>; Permission::ALL.len()],
    _back: Subscription,
}

impl Permissions {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let back = cx.observe_window_activation(window, |permissions, window, cx| {
            if window.is_window_active() {
                permissions.look(cx);
            }
        });
        let permissions = Self {
            access: Default::default(),
            _back: back,
        };
        permissions.look(cx);
        permissions
    }

    fn look(&self, cx: &Context<Self>) {
        cx.spawn(async move |permissions, cx| {
            for (index, permission) in Permission::ALL.into_iter().enumerate() {
                let access = Some(permission.access().await);
                let seen = permissions.update(cx, |permissions, cx| {
                    if permissions.access[index] != access {
                        permissions.access[index] = access;
                        cx.notify();
                    }
                });
                if seen.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn ask(permission: Permission, cx: &Context<Self>) {
        cx.spawn(async move |permissions, cx| {
            let allowed = permission.ask().await;
            permissions
                .update(cx, |permissions, cx| {
                    // Without a word from the person, the system may still say no and count it as not
                    // asked. System Settings is what is left then.
                    let access = if allowed {
                        Access::Allowed
                    } else {
                        Access::Refused
                    };
                    permissions.access[permission as usize] = Some(access);
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }
}

/// A row for each, with what there is to do about it.
pub fn rows(permissions: &Entity<Permissions>, cx: &App) -> Vec<AnyElement> {
    let access = permissions.read(cx).access;
    let rows = Permission::ALL
        .into_iter()
        .zip(access)
        .map(|(permission, access)| {
            let text = div().flex_1().min_w_0().child(permission.title()).child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::secondary())
                    .child(permission.reason()),
            );
            let symbol = theme::symbol(permission.symbol(), px(16.), SystemColor::SecondaryLabel);
            div()
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(52.))
                .child(div().flex().justify_center().w(px(22.)).child(symbol))
                .child(text)
                .children(access.map(|access| control(permission, access, permissions)))
                .into_any_element()
        });
    rows.collect()
}

fn control(
    permission: Permission,
    access: Access,
    permissions: &Entity<Permissions>,
) -> AnyElement {
    match access {
        Access::Open => {
            let permissions = permissions.clone();
            native_button(permission.title(), "Allow…")
                .on_click(move |_, _, cx| {
                    permissions.update(cx, |_, cx| Permissions::ask(permission, cx));
                })
                .into_any_element()
        }
        Access::Refused => native_button(permission.title(), "Open System Settings…")
            .on_click(move |_, _, cx| cx.open_url(&permission.place()))
            .into_any_element(),
        Access::Allowed => div()
            .flex()
            .items_center()
            .gap(px(5.))
            .text_color(theme::secondary())
            .child(theme::symbol(
                "checkmark.circle.fill",
                px(14.),
                SystemColor::SystemGreen,
            ))
            .child("Allowed")
            .into_any_element(),
    }
}
