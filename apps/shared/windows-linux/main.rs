//! How the app starts in the same way on Windows and on Linux.

use super::*;

/// Where the window was the last time, if a screen is still there.
pub(super) fn frame(settings: &Session, cx: &App) -> WindowBounds {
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

/// Opens the pages that links from other apps and from reminders lead to.
pub(super) fn follow_links(links: Vec<String>, cx: &mut App) {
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
