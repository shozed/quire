//! Drives the whole app in windows that never come on screen, with notes of its own in a folder that is gone
//! afterwards. `QUIRE_SHOTS` names a folder for pictures of what it saw.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Days;
use coffee::*;
use objc2_foundation::{NSDate, NSRunLoop};
use quire_core::Color as Ink;
use quire_core::database::{Calculation, Choice, Layout, NumberFormat, PropertyKind, Value, View as Shown};
use quire_core::date::{DateRange, Stamp};
use quire_core::store::Workspace;
use quire_core::welcome;

fn home() -> PathBuf {
    std::env::temp_dir().join(format!("quire-coffee-{}", std::process::id()))
}

fn notes() -> PathBuf {
    home().join("Notes")
}

fn shot(d: &mut Driver, name: &str) {
    if let Ok(folder) = std::env::var("QUIRE_SHOTS") {
        d.shot(&format!("{folder}/{}.png", name.replace(' ', "-")));
    }
}

/// Where the first node is that the tree has under these words.
fn place(d: &mut Driver, words: &str) -> Point {
    let tree = d.tree(None);
    let line = tree.lines().find(|line| line.contains(words));
    let line = line.unwrap_or_else(|| panic!("{words} is not there:\n{tree}"));
    let (size, at) = line.rsplit_once(" at (").expect("it has a place");
    let size = size.rsplit(' ').next().and_then(|size| size.split_once('×')).expect("it has a size");
    let at = at.split(')').next().and_then(|at| at.split_once(", ")).expect("it has two parts");
    let number = |text: &str| text.parse::<f32>().expect("it is a number");
    pt(number(at.0) + number(size.0) / 2., number(at.1) + number(size.1) / 2.)
}

fn click(d: &mut Driver, words: &str) {
    let at = place(d, words);
    d.click(at.x, at.y);
    d.settle();
}

fn right_click(d: &mut Driver, words: &str) {
    let at = place(d, words);
    d.right_click(at.x, at.y);
    d.settle();
}

/// Lets AppKit do what it has put off, which is where menus and popovers open.
fn breathe(d: &mut Driver) {
    let until = NSDate::dateWithTimeIntervalSinceNow(0.05);
    NSRunLoop::currentRunLoop().runUntilDate(&until);
    d.settle();
}

/// The menu that is open, which it closes.
fn menu(d: &mut Driver, has: &str) {
    breathe(d);
    let menu = d.command("menu");
    assert!(menu.contains(has), "a menu with {has} is open, not {menu}");
    d.command("menu close");
    d.settle();
}

/// That one more popover is there. They stay until the end, as nothing outside of them is really clicked.
fn popover(d: &mut Driver, count: usize) {
    let open = d.command("popovers");
    assert_eq!(open.lines().filter(|line| line.contains("window")).count(), count, "{open}");
}

/// A database with a view of each kind.
fn books(workspace: &mut Workspace) -> String {
    let id = workspace.add_database(None, "Books").unwrap();
    let today = chrono::Local::now().date_naive();
    let options = ["To Read", "Reading", "Read"].into_iter().zip([Ink::Blue, Ink::Orange, Ink::Green]);
    let options: Vec<Choice> = options.map(|(name, color)| Choice::new(name, Some(color))).collect();
    let mut ids = Vec::new();
    workspace
        .update_database(&id, |database| {
            database.properties.retain(|property| property.kind == PropertyKind::Title);
            ids.push(database.add_property("State", PropertyKind::Select { options }));
            ids.push(database.add_property("Pages", PropertyKind::Number { format: NumberFormat::Commas }));
            ids.push(database.add_property("Due", PropertyKind::Date));
            ids.push(database.add_property("Owned", PropertyKind::Checkbox));
            database.views = Layout::ALL.map(|layout| Shown::new(format!("As {}", layout.label()), layout)).to_vec();
            database.views[0].calculations.insert(ids[1].clone(), Calculation::Sum);
        })
        .unwrap();
    for index in 0..60_u64 {
        let row = workspace.add_row(&id, None, &format!("Book {index}")).unwrap();
        let state = ["To Read", "Reading", "Read"][index as usize % 3];
        let day = DateRange::on(Stamp { date: today + Days::new(index % 20), time: None });
        workspace.set_value(&row, &ids[0], Value::Choice(state.into())).unwrap();
        workspace.set_value(&row, &ids[1], Value::Number(100. + index as f64)).unwrap();
        workspace.set_value(&row, &ids[2], Value::Date(day)).unwrap();
        workspace.set_value(&row, &ids[3], Value::Checked(index % 2 == 0)).unwrap();
    }
    id
}

/// What all files in the folder say, one after another.
fn written(folder: &Path) -> String {
    let mut all = String::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            all += &written(&path);
        } else if path.extension().is_some_and(|end| end == "md") {
            all += &fs::read_to_string(&path).unwrap_or_default();
        }
    }
    all
}

fn main() {
    // SAFETY: nothing else runs yet.
    unsafe { std::env::set_var("QUIRE_COFFEE_HOME", home().join("App")) };
    fs::create_dir_all(notes()).unwrap();
    fs::create_dir_all(home().join("App")).unwrap();
    let mut workspace = Workspace::open(notes()).unwrap();
    welcome::fill(&mut workspace, "Settings").unwrap();
    books(&mut workspace);
    drop(workspace);
    let memory = format!(r#"{{"folder": {:?}}}"#, notes());
    fs::write(home().join("App/window.json"), memory).unwrap();
    coffee::run_test(quire_coffee::start, |cx| {
        let window = cx.windows()[0];
        cx.activate_window(window);
        let mut d = cx.driver(window);
        d.settle();
        shot(&mut d, "start");
        click(&mut d, "text \"Books\"");
        for layout in Layout::ALL {
            click(&mut d, &format!("text \"As {}\"", layout.label()));
            shot(&mut d, layout.label());
        }
        for place in ["Calendar", "Tasks", "Bin"] {
            click(&mut d, &format!("label \"{place}\""));
            shot(&mut d, &format!("all-{place}"));
        }
        // A name and a number are typed into the table.
        click(&mut d, "text \"Books\"");
        click(&mut d, "text \"As Table\"");
        click(&mut d, "text \"Book 3\"");
        d.key("cmd-a");
        d.type_text("Dune");
        d.key("enter");
        d.settle();
        assert!(notes().join("Books/Dune.md").exists(), "the note has its new name");
        click(&mut d, "text \"101\"");
        d.key("cmd-a");
        d.type_text("31415926");
        d.key("enter");
        d.settle();
        assert!(written(&notes()).contains("31415926"), "the number is written");
        shot(&mut d, "typed");
        d.key("cmd-z");
        d.settle();
        assert!(!written(&notes()).contains("31415926"), "it is taken back");
        // Every menu opens.
        d.command("toolbar more");
        d.settle();
        menu(&mut d, "Move to Bin");
        click(&mut d, "label \"Properties\"");
        menu(&mut d, "Pages");
        click(&mut d, "text \"As Table\"");
        menu(&mut d, "Duplicate");
        click(&mut d, "label \"New View\"");
        menu(&mut d, "Gallery");
        click(&mut d, "text \"State\"");
        menu(&mut d, "Rename");
        click(&mut d, "text \"To Read\"");
        breathe(&mut d);
        popover(&mut d, 1);
        d.key("escape");
        breathe(&mut d);
        right_click(&mut d, "text \"Dune\"");
        menu(&mut d, "Duplicate");
        right_click(&mut d, "text \"Getting Started\"");
        menu(&mut d, "Favourites");
        for (name, count) in [("Filter", 2), ("Sort", 3)] {
            click(&mut d, &format!("label \"{name}\""));
            breathe(&mut d);
            popover(&mut d, count);
            d.key("escape");
            d.settle();
        }
        click(&mut d, "text \"Tomorrow\"");
        breathe(&mut d);
        popover(&mut d, 4);
        d.key("escape");
        d.settle();
        // Quick Open finds a page by its name and goes there.
        click(&mut d, "label \"Search\"");
        d.type_text("dune");
        d.settle();
        shot(&mut d, "finder");
        d.key("enter");
        d.settle();
        shot(&mut d, "row");
        // The guide has most of what a page can hold.
        click(&mut d, "label \"Unfold\"");
        for page in ["Writing", "Pages and Links", "Databases", "Dates and Tasks", "Files and Other Apps"] {
            click(&mut d, &format!("text \"{page}\""));
            shot(&mut d, &format!("guide-{page}"));
        }
        d.key("shift-cmd-h");
        d.settle();
        let tree = d.tree(None);
        assert!(tree.contains("My Tasks"), "Home is shown, not\n{tree}");
        shot(&mut d, "home");
        d.key("cmd-,");
        d.settle();
        let settings = d.cx().windows().into_iter().next_back().filter(|other| *other != window).expect("the settings are open");
        let mut d = d.cx().driver(settings);
        for page in ["General", "Sidebar", "Fonts & Colours", "Keybinds", "Pages", "About"] {
            click(&mut d, &format!("text \"{page}\""));
            shot(&mut d, &format!("settings-{page}"));
        }
        fs::remove_dir_all(home()).ok();
    })
}
