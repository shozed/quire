//! Quire: pages and databases in a folder of your own.

// Without this, Windows opens a console beside the window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[path = "../../shared/agenda.rs"]
mod agenda;
#[path = "../../shared/windows-linux/ask.rs"]
mod ask;
#[path = "../../shared/windows-linux/calendar.rs"]
mod calendar;
#[path = "../../shared/windows-linux/common.rs"]
mod common;
mod controls;
#[path = "../../shared/cover.rs"]
mod cover;
mod dates;
#[path = "../../shared/editor.rs"]
mod editor;
#[path = "../../shared/field.rs"]
mod field;
#[path = "../../shared/windows-linux/finding.rs"]
mod finding;
mod float;
#[path = "../../shared/follow.rs"]
mod follow;
#[path = "../../shared/windows-linux/fonts.rs"]
mod fonts;
#[path = "../../shared/windows-linux/still.rs"]
mod bounce;
mod glyphs;
#[path = "../../shared/windows-linux/icon_picker.rs"]
mod icon_picker;
#[path = "../../shared/windows-linux/ink.rs"]
mod ink;
#[path = "../../shared/keys.rs"]
mod keys;
#[path = "../../shared/library.rs"]
mod library;
#[path = "../../shared/line.rs"]
mod line;
mod menu;
mod menus;
#[path = "../../shared/month.rs"]
mod month;
#[path = "../../shared/windows-linux/nesting.rs"]
mod nesting;
#[path = "../../shared/windows-linux/notices.rs"]
mod notices;
#[path = "../../shared/windows-linux/option_list.rs"]
mod option_list;
#[path = "../../shared/page.rs"]
mod page;
mod pane;
mod pdf;
#[path = "../../shared/windows-linux/permissions.rs"]
mod permissions;
#[path = "../../shared/windows-linux/pick_list.rs"]
mod pick_list;
#[path = "../../shared/pinned.rs"]
mod pinned;
#[path = "../../shared/prefs.rs"]
mod prefs;
#[path = "../../shared/windows-linux/raster.rs"]
mod raster;
#[path = "../../shared/records.rs"]
mod records;
#[path = "../../shared/reminders.rs"]
mod reminders;
mod settings_window;
#[path = "../../shared/shortcuts.rs"]
mod shortcuts;
mod sheet;
mod shell;
mod spelling;
#[path = "../../shared/windows-linux/style_bar.rs"]
mod style_bar;
#[path = "../../shared/windows-linux/symbols.rs"]
mod symbols;
mod tab_bar;
#[path = "../../shared/tex.rs"]
mod tex;
mod theme;
#[path = "../../shared/themes.rs"]
mod themes;
#[path = "../../shared/windows-linux/tiles.rs"]
mod tiles;
#[path = "../../shared/timing.rs"]
mod timing;
mod updates;
mod win;

use std::path::PathBuf;

use futures::StreamExt;
use gpui::{
    AnyWindowHandle, App, Bounds, Entity, Global, Pixels, TitlebarOptions, WindowBounds, WindowOptions, point,
    prelude::*, px, size,
};
use gpui_winui::{SystemBackdrop, WinUiRoot};
use quire_core::session::Session;
use quire_core::settings::Page;

use crate::shell::Shell;
use win as system;

/// The window with the notes. That of the settings can be there without it.
struct Main {
    window: AnyWindowHandle,
    shell: Entity<Shell>,
}

impl Global for Main {}

/// What is in the main window, if that is there.
pub fn main_shell(cx: &App) -> Option<Entity<Shell>> {
    let main = cx.try_global::<Main>()?;
    cx.windows().contains(&main.window).then(|| main.shell.clone())
}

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
fn frame(settings: &Session, cx: &App) -> WindowBounds {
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
    let mut settings = Session::load();
    // A folder on the command line is for this once.
    if let Some(folder) = folder() {
        settings = Session { folder: Some(folder), fleeting: true, ..Session::default() };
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
        prefs::load(cx);
        keys::bind(cx);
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
