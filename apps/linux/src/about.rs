//! The dialogs of GNOME apps that say what the app is, and which keys it has.

use gpui::{
    div, prelude::*, px, size, AnyElement, App, Context, FocusHandle, FontWeight, Render,
    ScrollHandle, SharedString, Window,
};

use crate::controls::{strong, text};
use crate::float;
use crate::menu::MenuEntry;
use crate::menus::{self, Here};
use crate::settings_window::{credits, group, sheet_page};
use crate::theme;
use crate::updates::VERSION;

enum Subject {
    App,
    Keys,
}

struct About {
    subject: Subject,
    scroll: ScrollHandle,
    focus: FocusHandle,
}

/// Says what the app is.
pub fn show(window: &mut Window, cx: &mut App) {
    open(Subject::App, "", 400., 620., window, cx);
}

/// Lists all keys.
pub fn show_shortcuts(window: &mut Window, cx: &mut App) {
    open(Subject::Keys, "Shortcuts", 500., 720., window, cx);
}

fn open(
    subject: Subject,
    title: &'static str,
    width: f32,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|cx| About {
        subject,
        scroll: ScrollHandle::new(),
        focus: cx.focus_handle(),
    });
    let focus = view.read(cx).focus.clone();
    float::show_sheet(title, size(px(width), px(height)), view, &focus, window, cx);
}

/// A title, and the keys for what it says.
type Shortcut = (String, String);

/// The shortcuts of the main menu, each submenu of which is a part of its own.
fn shortcuts() -> Vec<(String, Vec<Shortcut>)> {
    fn gather(entries: &[MenuEntry], title: &str, parts: &mut Vec<(String, Vec<Shortcut>)>) {
        let place = parts.len();
        parts.push((title.to_owned(), Vec::new()));
        for entry in entries {
            let MenuEntry::Item {
                title,
                key,
                submenu,
                ..
            } = entry
            else {
                continue;
            };
            if let Some(key) = key {
                parts[place]
                    .1
                    .push((title.trim_end_matches('…').to_owned(), key.clone()));
            }
            if !submenu.is_empty() {
                gather(submenu, title, parts);
            }
        }
    }
    let mut parts = Vec::new();
    gather(&menus::all(&Here::default()).entries, "General", &mut parts);
    let more = [
        ("Main Menu", "OpenMainMenu"),
        ("Keyboard Shortcuts", "ShowShortcuts"),
    ];
    let more = more.map(|(title, id)| (title.to_owned(), crate::keys::shown(id)));
    parts[0]
        .1
        .extend(more.into_iter().filter(|(_, keys)| !keys.is_empty()));
    parts.retain(|(_, keys)| !keys.is_empty());
    parts
}

/// Keys as they are on a keyboard.
fn caps(keys: &str) -> impl IntoElement {
    // The last may be a plus itself.
    let (held, key) = keys
        .char_indices()
        .rev()
        .skip(1)
        .find(|(_, sign)| *sign == '+')
        .map_or(("", keys), |(at, _)| (&keys[..at], &keys[at + 1..]));
    let caps = held
        .split('+')
        .filter(|key| !key.is_empty())
        .chain([key])
        .map(|key| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .min_w(px(26.))
                .h(px(26.))
                .px(px(7.))
                .rounded(px(6.))
                .bg(theme::label().opacity(0.1))
                .text_size(px(12.5))
                .child(key.to_owned())
        });
    div().flex().flex_none().gap(px(4.)).children(caps)
}

fn draw_shortcuts() -> AnyElement {
    let parts = shortcuts().into_iter().map(|(title, keys)| {
        let rows = keys.into_iter().map(|(title, keys)| {
            let title = div().flex_1().min_w_0().child(title);
            div()
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(50.))
                .child(title)
                .child(caps(&keys))
                .into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(strong(title))
            .child(group(rows.collect()))
    });
    div()
        .flex()
        .flex_col()
        .gap(px(24.))
        .children(parts)
        .into_any_element()
}

fn draw_app() -> AnyElement {
    let version = div()
        .px(px(18.))
        .py(px(3.))
        .rounded_full()
        .bg(theme::label().opacity(0.1))
        .text_color(theme::accent_text())
        .font_weight(FontWeight::BOLD)
        .child(VERSION);
    let title = div()
        .pt(px(12.))
        .text_size(px(26.5))
        .line_height(px(34.))
        .font_weight(FontWeight::EXTRA_BOLD)
        .child("Quire");
    let row = |title: &'static str, value: SharedString| {
        let value = div()
            .flex_none()
            .text_color(theme::secondary())
            .child(value);
        div()
            .flex()
            .items_center()
            .min_h(px(50.))
            .child(div().flex_1().child(title))
            .child(value)
            .into_any_element()
    };
    let rows = vec![
        row(
            "Desktop",
            std::env::var("XDG_CURRENT_DESKTOP")
                .unwrap_or_else(|_| "Unknown".into())
                .into(),
        ),
        row("Processor", std::env::consts::ARCH.into()),
    ];
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .text_size(text())
        .child(theme::emblem(px(128.)))
        .child(title)
        .child(
            div()
                .text_center()
                .child("Pages and databases in a folder of your own"),
        )
        .child(div().pt(px(6.)).child(version))
        .child(div().w_full().pt(px(18.)).child(group(rows)))
        .child(credits(|_, rows| rows).w_full().pt(px(18.)))
        .into_any_element()
}

impl Render for About {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match self.subject {
            Subject::App => sheet_page("about", "Settings", &self.focus, &self.scroll, draw_app()),
            Subject::Keys => sheet_page(
                "shortcuts",
                "Settings",
                &self.focus,
                &self.scroll,
                draw_shortcuts(),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_keys_of_the_menus_are_listed() {
        let parts = shortcuts();
        let titles: Vec<&str> = parts.iter().map(|(title, _)| title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "General",
                "Edit",
                "Spelling",
                "Format",
                "Turn Into",
                "Page",
                "View"
            ]
        );
        assert!(parts[1].1.contains(&("Find".into(), "Ctrl+F".into())));
    }
}
