//! Quire: pages and databases in a folder of your own.

mod agenda;
mod ask;
mod bounce;
mod calendar;
mod cover;
mod dates;
mod drop_down;
mod editor;
mod emblem;
mod field;
mod follow;
mod glass;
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
mod pdf;
mod permissions;
mod pick_list;
mod pinned;
mod pinned_row;
mod prefs;
mod records;
mod reminders;
mod root;
mod settings;
mod settings_sidebar;
mod settings_window;
mod sheet;
mod shell;
#[cfg(feature = "snapshot")]
mod snapshot;
mod spelling;
mod spotlight;
mod style_bar;
mod symbols;
mod tab_bar;
mod tabs;
mod tex;
mod theme;
mod tiles;
mod timing;
mod top_bar;
mod trade;
mod updates;
mod welcome;

use std::path::PathBuf;

use futures::StreamExt;
use gpui::{App, Bounds, WindowBounds, WindowHandle, WindowOptions, prelude::*, px, size};
use native_gpui::{install_menus, remember_frame, tokens, window_options};

use crate::settings::Settings;
use crate::settings_sidebar::Pane;
use crate::shell::Shell;

fn open_window(cx: &mut App) {
    let mut settings = Settings::load();
    // A folder on the command line is for this once.
    if let Some(folder) = std::env::args().nth(1).filter(|arg| !arg.starts_with('-')) {
        settings = Settings {
            folder: Some(PathBuf::from(folder)),
            fleeting: true,
            ..Settings::default()
        };
    }
    let fleeting = settings.fleeting;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1180.), px(780.)),
            cx,
        ))),
        window_min_size: Some(size(px(700.), px(420.))),
        ..window_options()
    };
    let opened = cx.open_window(options, |window, cx| {
        if !fleeting {
            remember_frame(window, "Quire");
        }
        // The colours of a page are looked up as it is drawn, so light and dark need a new drawing.
        window.observe_window_appearance(|window, _| window.refresh()).detach();
        let shell = cx.new(|cx| Shell::new(settings, window, cx));
        let closing = shell.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            closing.update(cx, |shell, cx| shell.flush(cx)).ok();
            true
        });
        let quitting = shell.downgrade();
        cx.on_app_quit(move |cx| {
            quitting.update(cx, |shell, cx| shell.flush(cx)).ok();
            async {}
        })
        .detach();
        shell
    });
    match opened {
        #[cfg(feature = "snapshot")]
        Ok(window) => snapshot::run(window.into(), cx),
        #[cfg(not(feature = "snapshot"))]
        Ok(_) => {}
        Err(error) => {
            eprintln!("could not open a window: {error}");
            cx.quit();
        }
    }
}

/// The window with the notes. That of the settings can be there without it.
fn main_window(cx: &App) -> Option<WindowHandle<Shell>> {
    cx.windows().into_iter().find_map(|window| window.downcast::<Shell>())
}

/// Opens the pages that links from other apps lead to.
fn follow_links(links: &[String], cx: &mut App) {
    if main_window(cx).is_none() {
        open_window(cx);
    }
    if let Some(window) = main_window(cx) {
        for link in links {
            window.update(cx, |shell, window, cx| shell.open_link(link, window, cx)).ok();
        }
    }
    cx.activate(true);
}

fn main() {
    let app = gpui_platform::application();
    // A click on the Dock icon after the window was closed opens it again.
    app.on_reopen(|cx| {
        if main_window(cx).is_none() {
            open_window(cx);
        }
    });
    let (told, mut links) = futures::channel::mpsc::unbounded::<Vec<String>>();
    let found = told.clone();
    app.on_open_urls(move |urls| {
        told.unbounded_send(urls).ok();
    });
    spotlight::listen(move |page| {
        found.unbounded_send(vec![calendar::link_to(page)]).ok();
    });
    app.run(|cx: &mut App| {
        tokens::init(cx);
        install_menus(cx);
        keys::bind(cx);
        menus::install();
        prefs::load();
        updates::start(prefs::get().updates_on_open);
        cx.on_action(|_: &keys::OpenSettings, cx| settings_window::open(None, cx));
        cx.on_action(|_: &keys::ToggleSpelling, cx| {
            prefs::change(cx, |prefs| prefs.spelling = !prefs.spelling);
        });
        cx.on_action(|_: &keys::CheckForUpdates, _| updates::check());
        cx.on_action(|_: &keys::OpenAbout, cx| settings_window::open(Some(Pane::About), cx));
        // A click on a reminder, which may be what the app is opened with.
        cx.on_system_notification_response(|response, cx| {
            follow_links(&[calendar::link_to(&response.tag)], cx);
        });
        open_window(cx);
        cx.activate(true);
        cx.spawn(async move |cx| {
            while let Some(urls) = links.next().await {
                cx.update(|cx| follow_links(&urls, cx));
            }
        })
        .detach();
    });
}
