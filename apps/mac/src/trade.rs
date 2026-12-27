//! Notes on their way in and out: HTML, CSV and Markdown files.

use std::io;
use std::path::Path;

use quire_core::database::{Choice, NumberFormat, PropertyKind, Value, value_of};
use quire_core::html;
use quire_core::store::{Typeface, Workspace};
use quire_core::{Color, csv, markdown};

const STYLE: &str = "body{font:16px/1.55 -apple-system,system-ui,sans-serif;max-width:46rem;\
    margin:3rem auto;padding:0 1.5rem;color:#1d1d1f;background:#fff}\
    h1{font-size:2.1rem}img{max-width:100%;border-radius:8px}\
    table{border-collapse:collapse;margin:1rem 0}th,td{border:1px solid #d2d2d7;padding:.35rem .6rem;\
    text-align:left;vertical-align:top}th{background:#f5f5f7}\
    pre,aside{background:#f5f5f7;border-radius:8px;padding:.9rem;overflow:auto}\
    pre,code{font:.86em/1.5 ui-monospace,Menlo,monospace}aside{display:flex;gap:.8rem}\
    blockquote{margin:0;padding-left:1rem;border-left:3px solid}\
    .inner{margin-left:1.6rem}.columns{display:flex;gap:2.5rem}.column{flex:1;min-width:0}\
    li:has(>input){list-style:none;margin-left:-1.3rem}\
    @media print{html{-webkit-print-color-adjust:exact}body{margin:0;padding:0;max-width:none;font-size:15px}\
    h1,h2,h3,summary{break-after:avoid}pre,aside,img,tr,li>input{break-inside:avoid}pre{white-space:pre-wrap}\
    h1:first-child{margin-top:0}a{color:#0066cc}p,li{widows:2;orphans:2}center{margin:1em 0}\
    body>:last-child{margin-bottom:0}div:has(>img:only-child){text-align:center}input{-webkit-appearance:none;width:1em;height:1em;margin:0 .3em 0 0;\
    vertical-align:-.12em;border:1.5px solid #8e8e93;border-radius:50%}input:checked{border-color:#007aff;\
    background:#007aff url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16' \
    fill='none' stroke='white' stroke-width='2'%3E%3Cpath d='M4 8.5l3 3 5-6.5'/%3E%3C/svg%3E\")}}\
    @media(prefers-color-scheme:dark){body{color:#f5f5f7;background:#1d1d1f}\
    th,pre,aside{background:#2c2c2e}th,td{border-color:#48484a}a{color:#4da3ff}}";

pub fn html_page(workspace: &Workspace, id: &str) -> String {
    page_with(workspace, id, 1., &|_, _| None)
}

/// The equations on a page, each with whether it is on a line of its own.
pub fn equations(workspace: &Workspace, id: &str) -> Vec<(String, bool)> {
    let found = std::cell::RefCell::new(Vec::new());
    html::body_with(workspace, id, &|source, display| {
        let equation = (source.to_owned(), display);
        let mut found = found.borrow_mut();
        if !found.contains(&equation) {
            found.push(equation);
        }
        None
    });
    found.into_inner()
}

/// `scale` is how much larger than usual all of it is.
pub fn page_with(workspace: &Workspace, id: &str, scale: f64, equations: html::Equations) -> String {
    let node = workspace.node(id);
    let title = html::escape(node.map_or("", |node| node.title()));
    let icon = node
        .and_then(|node| node.look.icon.clone())
        .and_then(|icon| Some(format!("{} ", html::escape(quire_core::icon::emoji(&icon)?))))
        .unwrap_or_default();
    let body = html::body_with(workspace, id, equations);
    let look = node.map(|node| node.look.clone()).unwrap_or_default();
    let font = match look.typeface {
        Typeface::System => "",
        Typeface::Serif => "font-family:ui-serif,'New York',Georgia,serif;",
        Typeface::Mono => "font-family:ui-monospace,Menlo,monospace;",
    };
    let zoom = if look.small_text { 0.88 * scale } else { scale };
    let small = if zoom == 1. { String::new() } else { format!("zoom:{zoom:.3};") };
    format!(
        "<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width\">\n\
         <title>{title}</title>\n<style>{STYLE}</style>\n</head>\n<body style=\"{font}{small}\">\n\
         <h1>{icon}{title}</h1>\n{body}</body>\n</html>\n"
    )
}

pub fn csv(workspace: &Workspace, id: &str) -> String {
    let Some(database) = workspace.node(id).and_then(|node| node.database.as_ref()) else {
        return String::new();
    };
    let (properties, rows) = html::records(workspace, id, None);
    let head = properties.iter().map(|property| property.name.clone());
    let mut table = vec![head.collect::<Vec<_>>()];
    for row in rows {
        let cells = properties.iter().map(|property| {
            match value_of(workspace, database, row, property) {
                // Written so that a spreadsheet can work with them.
                value @ (Value::Number(_) | Value::Date(_) | Value::Checked(_)) => value.plain(),
                value => html::plain_value(workspace, property, &value),
            }
        });
        table.push(cells.collect());
    }
    csv::write(&table)
}

/// What kind of property a column of text looks like.
fn guess(cells: &[&str]) -> PropertyKind {
    let filled: Vec<&str> = cells
        .iter()
        .map(|cell| cell.trim())
        .filter(|cell| !cell.is_empty())
        .collect();
    let all = |test: &dyn Fn(&str) -> bool| !filled.is_empty() && filled.iter().all(|c| test(c));
    if all(&|cell| cell.parse::<f64>().is_ok_and(f64::is_finite)) {
        return PropertyKind::Number {
            format: NumberFormat::default(),
        };
    }
    if all(&|cell| quire_core::date::DateRange::parse(cell).is_some()) {
        return PropertyKind::Date;
    }
    if all(&|cell| ["yes", "no", "true", "false"].contains(&cell.to_lowercase().as_str())) {
        return PropertyKind::Checkbox;
    }
    if all(&|cell| cell.starts_with("https://") || cell.starts_with("http://")) {
        return PropertyKind::Url;
    }
    let mut kinds: Vec<&str> = filled.clone();
    kinds.sort_unstable();
    kinds.dedup();
    // The same few short words over and over are choices.
    if kinds.len() <= 12 && kinds.len() * 2 <= filled.len() && kinds.iter().all(|k| k.len() < 40) {
        let options = kinds.iter().enumerate().map(|(index, name)| {
            let color = Color::ALL[index % Color::ALL.len()];
            Choice::new(*name, Some(color))
        });
        return PropertyKind::Select {
            options: options.collect(),
        };
    }
    PropertyKind::Text
}

fn typed(kind: &PropertyKind, cell: &str) -> Value {
    let cell = cell.trim();
    if cell.is_empty() {
        return Value::Empty;
    }
    match kind {
        PropertyKind::Number { .. } => cell.parse().map_or(Value::Empty, Value::Number),
        PropertyKind::Date => {
            quire_core::date::DateRange::parse(cell).map_or(Value::Empty, Value::Date)
        }
        PropertyKind::Checkbox => {
            Value::Checked(["yes", "true"].contains(&cell.to_lowercase().as_str()))
        }
        PropertyKind::Select { .. } => Value::Choice(cell.to_owned()),
        _ => Value::Text(cell.to_owned()),
    }
}

/// Makes a page of a Markdown or text file, or a database of a CSV file. Returns its id.
pub fn import(workspace: &mut Workspace, path: &Path) -> io::Result<String> {
    let source = std::fs::read_to_string(path)?;
    let title = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    if !extension.eq_ignore_ascii_case("csv") {
        let page = workspace.add_page(None, &title)?;
        let mut blocks = markdown::read(&source);
        // A first heading that only repeats the name of the file is its title.
        if blocks.len() > 1 && blocks[0].text.as_str() == title {
            blocks.remove(0);
        }
        workspace.save_blocks(&page, &blocks)?;
        return Ok(page);
    }
    let mut rows = csv::read(&source);
    if rows.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "there is nothing in the file",
        ));
    }
    let head = rows.remove(0);
    let id = workspace.add_database(None, &title)?;
    let mut columns = Vec::new();
    workspace.update_database(&id, |database| {
        database
            .properties
            .retain(|property| property.kind == PropertyKind::Title);
        for (index, name) in head.iter().enumerate() {
            let name = if name.trim().is_empty() {
                "Column"
            } else {
                name.trim()
            };
            if index == 0 {
                if let Some(title) = database.properties.first_mut() {
                    title.name = name.to_owned();
                }
                continue;
            }
            let cells: Vec<&str> = rows
                .iter()
                .filter_map(|row| row.get(index).map(String::as_str))
                .collect();
            let kind = guess(&cells);
            columns.push((index, database.add_property(name, kind.clone()), kind));
        }
    })?;
    for row in rows {
        let page = workspace.add_page(Some(&id), row.first().map_or("", |cell| cell.trim()))?;
        workspace.update(&page, |node| {
            for (index, property, kind) in &columns {
                let value = typed(kind, row.get(*index).map_or("", String::as_str));
                if value != Value::Empty {
                    node.row.values.insert(property.clone(), value);
                }
            }
        })?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_csv_file_becomes_a_database_and_back() {
        let folder = std::env::temp_dir().join(format!("quire-csv-{}", quire_core::fresh_id()));
        let mut workspace = Workspace::open(folder.join("notes")).unwrap();
        let file = folder.join("Trips.csv");
        let source = "Place,Days,When,Kind\nRome,3,2026-05-01,City\nAlps,5,2026-07-02,Hike\n\
                      Oslo,2,2026-08-09,City\n\"Lakes, north\",4,,Hike\n";
        std::fs::write(&file, source).unwrap();
        let id = import(&mut workspace, &file).unwrap();
        let database = workspace.node(&id).unwrap().database.clone().unwrap();
        let kinds: Vec<&str> = database.properties.iter().map(|p| p.kind.label()).collect();
        assert_eq!(kinds, ["Title", "Number", "Date", "Select"]);
        assert_eq!(csv(&workspace, &id), source);
        std::fs::remove_dir_all(folder).ok();
    }
}
