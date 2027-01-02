//! Quire: pages and databases in a folder of your own.

#[path = "../../shared/agenda.rs"]
mod agenda;
mod ask;
mod bounce;
mod calendar;
mod controls;
#[path = "../../shared/cover.rs"]
mod cover;
mod dates;
mod drop_down;
#[path = "../../shared/editor.rs"]
mod editor;
mod emblem;
#[path = "../../shared/field.rs"]
mod field;
mod finding;
mod float;
#[path = "../../shared/follow.rs"]
mod follow;
mod fonts;
mod glass;
mod icon_picker;
mod ink;
#[path = "../../shared/keys.rs"]
mod keys;
#[path = "../../shared/library.rs"]
mod library;
#[path = "../../shared/line.rs"]
mod line;
mod menu;
mod memory;
mod menus;
#[path = "../../shared/month.rs"]
mod month;
mod nesting;
mod notices;
mod old_name;
mod option_list;
#[path = "../../shared/page.rs"]
mod page;
mod pdf;
mod permissions;
mod pick_list;
#[path = "../../shared/pictures.rs"]
mod pictures;
#[path = "../../shared/pinned.rs"]
mod pinned;
mod pinned_row;
#[path = "../../shared/prefs.rs"]
mod prefs;
mod raster;
#[path = "../../shared/records.rs"]
mod records;
#[path = "../../shared/reminders.rs"]
mod reminders;
mod root;
mod row_end;
mod settings_sidebar;
mod settings_window;
mod sheet;
mod shell;
#[path = "../../shared/shortcuts.rs"]
mod shortcuts;
#[cfg(feature = "snapshot")]
mod snapshot;
mod spelling;
mod spotlight;
mod style_bar;
mod symbols;
mod system;
mod tab_bar;
#[path = "../../shared/tex.rs"]
mod tex;
mod theme;
#[path = "../../shared/themes.rs"]
mod themes;
mod tiles;
#[path = "../../shared/timing.rs"]
mod timing;
mod top_bar;
mod updates;

use std::path::PathBuf;

use futures::StreamExt;
use gpui::{App, Bounds, Entity, WindowBounds, WindowHandle, WindowOptions, prelude::*, px, size};
use native_gpui::{install_menus, remember_frame, tokens, window_options};
use quire_core::session::Session;
use quire_core::settings::Page;

use crate::shell::Shell;

#[global_allocator]
static MEMORY: memory::Memory = memory::Memory;

fn open_window(cx: &mut App) {
    let mut settings = Session::load();
    // A folder on the command line is for this once.
    if let Some(folder) = std::env::args().nth(1).filter(|arg| !arg.starts_with('-')) {
        settings = Session {
            folder: Some(PathBuf::from(folder)),
            fleeting: true,
            ..Session::default()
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
        window
            .observe_window_appearance(|window, _| window.refresh())
            .detach();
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
    cx.windows()
        .into_iter()
        .find_map(|window| window.downcast::<Shell>())
}

/// What is in that window, if it is there.
pub fn main_shell(cx: &App) -> Option<Entity<Shell>> {
    main_window(cx)?.entity(cx).ok()
}

/// Opens the pages that links from other apps lead to.
fn follow_links(links: &[String], cx: &mut App) {
    if main_window(cx).is_none() {
        open_window(cx);
    }
    if let Some(window) = main_window(cx) {
        for link in links {
            window
                .update(cx, |shell, window, cx| shell.open_link(link, window, cx))
                .ok();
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
        old_name::leave();
        tokens::init(cx);
        install_menus(cx);
        prefs::load(cx);
        keys::bind(cx);
        menus::install();
        updates::start(prefs::get().updates.on_open);
        cx.on_action(|_: &keys::OpenSettings, cx| settings_window::open(None, cx));
        cx.on_action(|_: &keys::ToggleSpelling, cx| {
            prefs::change(cx, |prefs| prefs.spelling = !prefs.spelling);
        });
        cx.on_action(|_: &keys::CheckForUpdates, _| updates::check());
        cx.on_action(|_: &keys::OpenHelp, cx| cx.open_url(menus::HELP));
        cx.on_action(|_: &keys::OpenAbout, cx| settings_window::open(Some(Page::About), cx));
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
