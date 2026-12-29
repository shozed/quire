//! What the desktop lets the app do as long as the person agrees: whether that is so, and where to change it.
//! It never asks by itself. Only the settings of the desktop can allow what has been turned off.

use gpui::{div, prelude::*, px, AnyElement, App, Context, Entity, Subscription, Window};
use quire_core::Color;

use crate::controls::button;
use crate::system;
use crate::theme::{self, SystemColor};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Permission {
    Notifications,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Access {
    Allowed,
    Refused,
}

impl Permission {
    pub const ALL: [Self; 1] = [Self::Notifications];

    fn title(self) -> &'static str {
        match self {
            Self::Notifications => "Notifications",
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::Notifications => "To remind you of what is due",
        }
    }

    fn symbol(self) -> &'static str {
        match self {
            Self::Notifications => "bell.badge",
        }
    }

    /// What to say when something needs it that was refused.
    pub fn refusal(self) -> (&'static str, &'static str) {
        match self {
            Self::Notifications => (
                "Quire is not allowed to remind you.",
                if cfg!(windows) {
                    "To be told of what is due, turn on notifications for Quire in Windows Settings."
                } else {
                    "To be told of what is due, turn on notifications for Quire in the settings of your desktop."
                },
            ),
        }
    }

    /// Whether the desktop has settings for it that can be opened from here.
    pub fn has_place(self) -> bool {
        match self {
            Self::Notifications => system::has_notification_settings(),
        }
    }

    /// Opens them.
    pub fn open_place(self, cx: &App) {
        match self {
            Self::Notifications => system::open_notification_settings(cx),
        }
    }

    /// Whether it has been given.
    pub fn access(self) -> Access {
        let allowed = match self {
            Self::Notifications => system::may_notify(),
        };
        if allowed {
            Access::Allowed
        } else {
            Access::Refused
        }
    }
}

// ---------------------------------------------------------------- on screen

/// All permissions as a window shows them. Looks again whenever one comes back to that window, such as
/// from the settings of the desktop.
pub struct Permissions {
    access: [Access; Permission::ALL.len()],
    _back: Subscription,
}

impl Permissions {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let back = cx.observe_window_activation(window, |permissions, window, cx| {
            if window.is_window_active() {
                permissions.look(cx);
            }
        });
        Self {
            access: Permission::ALL.map(Permission::access),
            _back: back,
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let access = Permission::ALL.map(Permission::access);
        if self.access != access {
            self.access = access;
            cx.notify();
        }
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
                .child(control(permission, access))
                .into_any_element()
        });
    rows.collect()
}

fn control(permission: Permission, access: Access) -> AnyElement {
    match access {
        Access::Refused if permission.has_place() => button(permission.title(), "Open Settings")
            .on_click(move |_, _, cx| permission.open_place(cx))
            .into_any_element(),
        Access::Refused => div()
            .text_color(theme::secondary())
            .child("Not available")
            .into_any_element(),
        Access::Allowed => div()
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(theme::secondary())
            .child(theme::symbol_inked(
                "checkmark.circle.fill",
                px(16.),
                Color::Green,
            ))
            .child("Allowed")
            .into_any_element(),
    }
}
