//! A page as a file of another kind.

use std::collections::HashMap;
use std::path::PathBuf;

use coffee::*;
use quire_core::trade;

use crate::library::Library;
use crate::shell::Shell;
use crate::{ask, pdf, tex};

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
    cx.save_panel(SavePanel::new().name(&name), &shell, move |_: &mut Shell, e, cx| {
        let to = PathBuf::from(&e.paths[0]);
        let workspace = &library.read(cx).workspace;
        let text = match end {
            "pdf" => return write_pdf(page.clone(), library, to, &shell, cx),
            "html" => trade::html_page(workspace, &page),
            "csv" => trade::csv(workspace, &page),
            _ => workspace.exported(&page).unwrap_or_default(),
        };
        if let Err(error) = std::fs::write(&to, text) {
            failed(&error.to_string(), cx);
        }
    });
}

fn failed(error: &str, cx: &mut Cx) {
    ask::tell("Quire could not export the page", error, cx);
}

fn write_pdf(page: String, library: Entity<Library>, to: PathBuf, shell: &Entity<Shell>, cx: &mut Cx) {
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
        let html = trade::page_with(&library.read(cx).workspace, &page, 1., &known);
        pdf::write(&html, to.clone(), cx, |done, cx| {
            if let Err(error) = done {
                failed(&error, cx);
            }
        });
    });
}
