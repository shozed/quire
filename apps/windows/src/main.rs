//! Quire: pages and databases in a folder of your own.

// Without this, Windows opens a console beside the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agenda;
mod ask;
mod calendar;
mod controls;
mod cover;
mod dates;
mod editor;
mod field;
mod float;
mod follow;
mod glyphs;
mod icon_picker;
mod icons;
mod ink;
mod keys;
mod library;
mod line;
mod menu;
mod menus;
mod month;
mod nesting;
mod option_list;
mod page;
mod pane;
mod pdf;
mod permissions;
mod pick_list;
mod pinned;
mod prefs;
mod records;
mod reminders;
mod settings;
mod settings_pages;
mod settings_window;
mod sheet;
mod shell;
mod spelling;
mod style_bar;
mod symbols;
mod tab_bar;
mod tabs;
mod tex;
mod theme;
mod tiles;
mod timing;
mod trade;
mod updates;
mod welcome;
mod win;

use std::path::PathBuf;

use futures::StreamExt;
use gpui::{
    AnyWindowHandle, App, Bounds, Entity, Global, Pixels, TitlebarOptions, WindowBounds, WindowOptions, point,
    prelude::*, px, size,
};
use gpui_winui::{SystemBackdrop, WinUiRoot};

use crate::settings::Settings;
use crate::settings_pages::Page;
use crate::shell::Shell;

/// The window with the notes. That of the settings can be there without it.
struct Main {
    window: AnyWindowHandle,
    shell: Entity<Shell>,
}

impl Global for Main {}

/// A window without a title bar of its own, as it draws that itself.
pub fn window_options(title: &'static str, bounds: WindowBounds) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Where the window was the last time, if a screen is still there.
fn frame(settings: &Settings, cx: &App) -> WindowBounds {
    let (sides, whole) = settings.frame.unwrap_or_default();
    let [left, top, width, height] = sides.map(px);
    let bounds = Bounds::new(point(left, top), size(width, height));
    // The part to take hold of it by.
    let bar = Bounds::new(bounds.origin, size(width, px(48.)));
    let seen = |bar: &Bounds<Pixels>| {
        cx.displays().iter().any(|screen| {
            let part = screen.bounds().intersect(bar);
            part.size.width > px(100.) && part.size.height > px(20.)
        })
    };
    match () {
        _ if !seen(&bar) => WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(780.)), cx)),
        _ if whole => WindowBounds::Maximized(bounds),
        _ => WindowBounds::Windowed(bounds),
    }
}

/// Opens the window, and in it the pages that `links` lead to.
fn open_window(links: Vec<String>, cx: &mut App) {
    let mut settings = Settings::load();
    // A folder on the command line is for this once.
    if let Some(folder) = folder() {
        settings = Settings { folder: Some(folder), fleeting: true, ..Settings::default() };
    }
    let options = WindowOptions {
        window_min_size: Some(size(px(700.), px(460.))),
        ..window_options("Quire", frame(&settings, cx))
    };
    let opening = WinUiRoot::open_window(options, SystemBackdrop::Mica, cx, move |window, cx| {
        let shell = cx.new(|cx| Shell::new(settings, window, cx));
        let closing = shell.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            closing.update(cx, |shell, cx| shell.close(cx)).ok();
            true
        });
        let quitting = shell.downgrade();
        cx.on_app_quit(move |cx| {
            quitting.update(cx, |shell, cx| shell.close(cx)).ok();
            async {}
        })
        .detach();
        cx.set_global(Main { window: window.window_handle(), shell: shell.clone() });
        let opened = shell.clone();
        window.defer(cx, move |window, cx| {
            opened.update(cx, |shell, cx| {
                for link in links {
                    shell.open_link(&link, window, cx);
                }
            });
        });
        shell
    });
    cx.spawn(async move |cx| {
        if let Err(error) = opening.await {
            eprintln!("could not open a window: {error}");
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// Opens the pages that links from other apps and from reminders lead to.
fn follow_links(links: Vec<String>, cx: &mut App) {
    let main = cx.try_global::<Main>().map(|main| (main.window, main.shell.clone()));
    let shown = main.is_some_and(|(window, shell)| {
        let follow = window.update(cx, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                for link in &links {
                    shell.open_link(link, window, cx);
                }
            });
            window.activate_window();
        });
        follow.is_ok()
    });
    if !shown {
        open_window(links, cx);
    }
    cx.activate(true);
}

fn is_link(argument: &String) -> bool {
    argument.starts_with("quire:")
}

/// The folder that the app was started with, if it was with one.
fn folder() -> Option<PathBuf> {
    std::env::args().nth(1).filter(|argument| !argument.starts_with('-') && !is_link(argument)).map(PathBuf::from)
}

fn main() {
    updates::wait();
    let links: Vec<String> = std::env::args().skip(1).filter(is_link).collect();
    let alone = folder().is_some();
    // Two of them would write over each other. One for a folder of its own does not.
    if !alone && win::hand_over(&links) {
        return;
    }
    win::register();
    let (told, mut others) = futures::channel::mpsc::unbounded::<Vec<String>>();
    if !alone {
        win::listen(move |links| {
            told.unbounded_send(links).ok();
        });
    }
    gpui_platform::application().run(move |cx: &mut App| {
        gpui_winui::init(cx);
        keys::bind(cx);
        prefs::load(cx);
        updates::start(cx);
        cx.on_action(|_: &keys::OpenSettings, cx| settings_window::open(None, cx));
        cx.on_action(|_: &keys::OpenAbout, cx| settings_window::open(Some(Page::About), cx));
        cx.on_action(|_: &keys::CheckForUpdates, cx| updates::check(cx));
        cx.on_action(|_: &keys::ToggleSpelling, cx| {
            prefs::change(cx, |prefs| prefs.spelling = !prefs.spelling);
        });
        open_window(links, cx);
        cx.activate(true);
        cx.spawn(async move |cx| {
            while let Some(links) = others.next().await {
                cx.update(|cx| follow_links(links, cx));
            }
        })
        .detach();
    });
}
