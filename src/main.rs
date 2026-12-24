//! Quire: pages and databases in a folder of your own.

mod bounce;
mod calendar;
mod editor;
mod emblem;
mod field;
mod icons;
mod ink;
mod keys;
mod library;
mod line;
mod menu;
mod menus;
mod nesting;
mod page;
mod pick_list;
mod records;
mod settings;
mod shell;
#[cfg(feature = "snapshot")]
mod snapshot;
mod tab_bar;
mod tabs;
mod tex;
mod theme;
mod top_bar;
mod trade;
mod welcome;

use std::path::PathBuf;

use futures::StreamExt;
use gpui::{App, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};
use native_gpui::{install_menus, remember_frame, tokens, window_options};

use crate::settings::Settings;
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

/// Opens the pages that links from other apps lead to.
fn follow_links(links: &[String], cx: &mut App) {
    if cx.windows().is_empty() {
        open_window(cx);
    }
    let window = cx.windows().into_iter().find_map(|window| window.downcast::<Shell>());
    if let Some(window) = window {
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
        if cx.windows().is_empty() {
            open_window(cx);
        }
    });
    let (told, mut links) = futures::channel::mpsc::unbounded::<Vec<String>>();
    app.on_open_urls(move |urls| {
        told.unbounded_send(urls).ok();
    });
    app.run(|cx: &mut App| {
        tokens::init(cx);
        install_menus(cx);
        keys::bind(cx);
        menus::install();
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
