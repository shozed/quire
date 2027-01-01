//! A page as a file of another kind.

use std::collections::HashMap;
use std::path::PathBuf;

use coffee::*;
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use quire_core::trade;

use crate::library::Library;
use crate::shell::Shell;
use crate::sheet::{self, Sheet};
use crate::{ask, pdf, prefs, tex};

/// Asks where to, and writes it there.
pub fn ask(how: &'static str, page: String, library: Entity<Library>, shell: Entity<Shell>, cx: &mut Cx) {
    let workspace = &library.read(cx).workspace;
    let Some(node) = workspace.node(&page) else {
        return;
    };
    let end = match how {
        "ExportHtml" => "html",
        "ExportPdf" => "pdf",
        _ if node.is_database() => "csv",
        _ => "md",
    };
    let name = format!("{}.{end}", node.title().replace(['/', ':'], "-"));
    if end == "pdf" {
        return ask_for_pdf(name, page, library, shell, cx);
    }
    cx.save_panel(SavePanel::new().name(&name), &shell, move |_: &mut Shell, e, cx| {
        let to = PathBuf::from(&e.paths[0]);
        let workspace = &library.read(cx).workspace;
        let text = match end {
            "html" => trade::html_page(workspace, &page),
            "csv" => trade::csv(workspace, &page),
            _ => workspace.exported(&page).unwrap_or_default(),
        };
        if let Err(error) = std::fs::write(&to, text) {
            failed(&error.to_string(), cx);
        }
    });
}

/// A PDF also asks for what it is printed on.
fn ask_for_pdf(name: String, page: String, library: Entity<Library>, shell: Entity<Shell>, cx: &mut Cx) {
    let app = MainThreadMarker::new().map(NSApplication::sharedApplication);
    let window = app.filter(|_| !cx.is_headless()).and_then(|app| app.mainWindow().or_else(|| app.keyWindow()));
    let Some(window) = window else {
        return;
    };
    let folder = std::env::home_dir().unwrap_or_default().join("Downloads");
    // The panel takes the keys from the window at once, which Coffee has to be free to hear.
    coffee::run_loop_soon(move || {
        sheet::ask(&name, &folder, prefs::get().sheet, &window, move |to, sheet, cx| {
            prefs::change(cx, |prefs| prefs.sheet = sheet);
            write_pdf(page, library, to, sheet, &shell, cx);
        });
    });
}

fn failed(error: &str, cx: &mut Cx) {
    ask::tell("Quire could not export the page", error, cx);
}

fn write_pdf(page: String, library: Entity<Library>, to: PathBuf, on: Sheet, shell: &Entity<Shell>, cx: &mut Cx) {
    let equations = trade::equations(&library.read(cx).workspace, &page);
    let set = move || -> HashMap<(String, bool), String> {
        let set = equations.into_iter().filter_map(|(source, display)| {
            let html = tex::html(&source, display)?;
            Some(((source, display), html))
        });
        set.collect()
    };
    cx.spawn(shell, set, move |_: &mut Shell, set, cx| {
        let known = |source: &str, display: bool| set.get(&(source.to_owned(), display)).cloned();
        let html = trade::page_with(&library.read(cx).workspace, &page, on.scale(), &known);
        pdf::write(&html, on, to.clone(), cx, |done, cx| {
            if let Err(error) = done {
                failed(&error, cx);
            }
        });
    });
}
