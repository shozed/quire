//! What a new, empty folder starts with: a guide to try things on, and a small database. It can be added to
//! any other folder too, beside what is there.
//!
//! Its pages are the Markdown files in `welcome/`. What differs between the systems is written there as
//! `{{Mac|other}}` or `{{Mac|Windows|Linux}}`, and a line for one of them alone starts with `{{only mac}}`.
//! `{{page …}}`, `{{link …}}` and `{{view …}}` lead to another page, or show the database.

use std::collections::HashMap;
use std::io;

use crate::database::{Choice, Layout, Library, PropertyKind, Stage, Value, View};
use crate::date::{DateRange, Stamp};
use crate::store::Workspace;
use crate::{Block, BlockKind, Color, markdown};

const START: &str = "Getting Started";

/// The pages: their titles, icons and what is on them. The others are inside the first.
const PAGES: [(&str, &str, &str); 8] = [
    (START, "👋", include_str!("welcome/start.md")),
    ("Writing", "✏️", include_str!("welcome/writing.md")),
    ("Pages and Links", "🔗", include_str!("welcome/pages.md")),
    ("Databases", "🗂️", include_str!("welcome/databases.md")),
    ("Dates and Tasks", "📅", include_str!("welcome/dates.md")),
    (
        "Files and Other Apps",
        "📁",
        include_str!("welcome/files.md"),
    ),
    ("Making It Yours", "🎨", include_str!("welcome/yours.md")),
    ("Keyboard Shortcuts", "⌨️", include_str!("welcome/keys.md")),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum System {
    Mac,
    Windows,
    Linux,
}

impl System {
    const HERE: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };

    fn name(self) -> &'static str {
        match self {
            Self::Mac => "mac",
            Self::Windows => "windows",
            Self::Linux => "linux",
        }
    }
}

/// What the pages are filled in with.
struct Guide<'a> {
    system: System,
    settings: &'a str,
    /// The ids of the pages, by title.
    pages: HashMap<&'a str, String>,
    /// The ids of the database and of its views, by name.
    tasks: String,
    views: HashMap<String, String>,
}

impl Guide<'_> {
    /// A page as it is on this system, with everything in braces filled in.
    fn fill_in(&self, text: &str) -> String {
        let mut out = String::new();
        for line in text.lines() {
            let line = match line
                .strip_prefix("{{only ")
                .and_then(|rest| rest.split_once("}}"))
            {
                Some((system, line)) if system == self.system.name() => line,
                Some(_) => continue,
                None => line,
            };
            let mut rest = line;
            while let Some((before, (inside, after))) = rest
                .split_once("{{")
                .and_then(|(before, rest)| Some((before, rest.split_once("}}")?)))
            {
                out.push_str(before);
                out.push_str(&self.piece(inside));
                rest = after;
            }
            out.push_str(rest);
            out.push('\n');
        }
        out
    }

    fn piece(&self, inside: &str) -> String {
        let block = |kind, title: &str| {
            markdown::write(&[Block::new(kind, title)])
                .trim_end()
                .to_owned()
        };
        let page = |title: &str| self.pages.get(title).cloned().unwrap_or_default();
        if inside == "settings" {
            return self.settings.to_owned();
        } else if let Some(title) = inside.strip_prefix("page ") {
            return block(BlockKind::Page { id: page(title) }, title);
        } else if let Some(title) = inside.strip_prefix("link ") {
            return format!("[{title}](page:{})", page(title));
        } else if let Some(name) = inside.strip_prefix("view ") {
            let view = self.views.get(name).cloned();
            return block(
                BlockKind::Database {
                    id: self.tasks.clone(),
                    view,
                },
                "Tasks",
            );
        }
        let ways: Vec<&str> = inside.split('|').collect();
        let way = match self.system {
            System::Mac => ways.first(),
            System::Windows => ways.get(1),
            System::Linux => ways.last(),
        };
        way.copied().unwrap_or_default().to_owned()
    }
}

/// Puts the guide into `workspace` and returns the id of its first page. `settings` is what the system calls
/// them.
pub fn fill(workspace: &mut Workspace, settings: &str) -> io::Result<String> {
    fill_for(workspace, System::HERE, settings)
}

/// Whether there is a page at the top level that is called like the guide, which it most likely is.
pub fn is_there(workspace: &Workspace) -> bool {
    workspace.children(None).any(|node| node.title() == START)
}

fn fill_for(workspace: &mut Workspace, system: System, settings: &str) -> io::Result<String> {
    let start = workspace.add_page(None, START)?;
    let written = write(workspace, system, settings, &start);
    if written.is_err() {
        // Half a guide is none.
        workspace.move_to_trash(&start).ok();
    }
    written.map(|()| start)
}

fn write(workspace: &mut Workspace, system: System, settings: &str, start: &str) -> io::Result<()> {
    let mut pages = HashMap::from([(START, start.to_owned())]);
    for (title, ..) in &PAGES[1..] {
        pages.insert(title, workspace.add_page(Some(start), title)?);
    }
    let tasks = add_tasks(workspace, start)?;
    let views = workspace
        .database(&tasks)
        .into_iter()
        .flat_map(|database| &database.views);
    let views = views
        .map(|view| (view.name.clone(), view.id.clone()))
        .collect();
    let guide = Guide {
        system,
        settings,
        pages,
        tasks,
        views,
    };
    for (title, icon, text) in PAGES {
        let page = &guide.pages[title];
        let mut blocks = markdown::read(&guide.fill_in(text));
        // Somewhere to go on writing below a database.
        if blocks
            .last()
            .is_some_and(|last| matches!(last.kind, BlockKind::Database { .. }))
        {
            blocks.push(Block::default());
        }
        workspace.save_blocks(page, &blocks)?;
        workspace.update(page, |node| node.look.icon = Some(icon.into()))?;
    }
    Ok(())
}

fn add_tasks(workspace: &mut Workspace, page: &str) -> io::Result<String> {
    let tasks = workspace.add_database(Some(page), "Tasks")?;
    let (mut status, mut due, mut area) = Default::default();
    workspace.update_database(&tasks, |database| {
        let title = database.title().map(|title| title.id.clone());
        database
            .properties
            .retain(|property| Some(&property.id) == title.as_ref());
        database.views.clear();
        status = database.add_property("Status", PropertyKind::new_status());
        due = database.add_property("Due", PropertyKind::Date);
        let options = vec![
            Choice::new("Home", Some(Color::Orange)),
            Choice::new("Work", Some(Color::Blue)),
        ];
        area = database.add_property("Area", PropertyKind::Select { options });
        database.views = vec![
            View::new("All Tasks", Layout::Table),
            View::new("Board", Layout::Board),
            View::new("Calendar", Layout::Calendar),
        ];
    })?;
    let names: Vec<String> = [Stage::Todo, Stage::InProgress, Stage::Done]
        .into_iter()
        .map(|stage| {
            let node = workspace.node(&tasks);
            let database = node.and_then(|node| node.database.as_ref());
            let property = database.and_then(|database| database.property(&status));
            property
                .and_then(|property| property.kind.options())
                .and_then(|options| options.iter().find(|option| option.stage == Some(stage)))
                .map(|option| option.name.clone())
                .unwrap_or_default()
        })
        .collect();
    let today = Stamp::today().date;
    for (title, stage, days, place) in [
        ("Look around", 2, 0, "Home"),
        ("Write a first page", 1, 1, "Work"),
        ("Try the board view", 0, 3, "Work"),
    ] {
        let row = workspace.add_page(Some(&tasks), title)?;
        let day = Stamp::day(today + chrono::Duration::days(days));
        workspace.update(&row, |node| {
            let values = &mut node.row.values;
            values.insert(status.clone(), Value::Choice(names[stage].clone()));
            values.insert(due.clone(), Value::Date(DateRange::on(day)));
            values.insert(area.clone(), Value::Choice(place.into()));
        })?;
    }
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(system: System, name: &str) -> (std::path::PathBuf, Workspace, String) {
        let folder =
            std::env::temp_dir().join(format!("quire-welcome-{name}-{}", crate::fresh_id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut workspace = Workspace::open(&folder).unwrap();
        let start = fill_for(&mut workspace, system, "Settings").unwrap();
        (folder, workspace, start)
    }

    #[test]
    fn a_new_folder_has_a_guide_for_its_system() {
        for (system, new, other) in [
            (System::Mac, "⌘N", "Ctrl+"),
            (System::Windows, "Ctrl+N", "⌘"),
            (System::Linux, "Ctrl+N", "⌘"),
        ] {
            let (folder, workspace, start) = filled(system, system.name());
            // The other pages, and the database.
            assert_eq!(workspace.children(Some(&start)).count(), PAGES.len());
            let mut whole = String::new();
            for (title, icon, _) in PAGES {
                let node = workspace
                    .nodes()
                    .find(|node| node.title() == title)
                    .unwrap();
                assert_eq!(node.look.icon.as_deref(), Some(icon));
                whole += &workspace.markdown(&node.row.id).unwrap();
                for block in workspace.blocks(&node.row.id) {
                    if let BlockKind::Page { id } | BlockKind::Database { id, .. } = &block.kind {
                        assert!(
                            workspace.node(id).is_some(),
                            "{title}: {}",
                            block.text.as_str()
                        );
                    }
                    if let BlockKind::Database { view, .. } = &block.kind {
                        assert!(view.is_some(), "{title}");
                    }
                }
            }
            assert!(whole.contains(new) && !whole.contains(other), "{system:?}");
            assert!(
                !whole.contains("{{") && !whole.contains("}}") && !whole.contains("(page:"),
                "{system:?}"
            );
            assert_eq!(whole.contains("Apple Calendar"), system == System::Mac);
            assert_eq!(whole.contains("File Explorer"), system == System::Windows);
            assert_eq!(whole.contains("shows them all"), system == System::Linux);
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn the_guide_is_the_same_once_it_is_opened_again() {
        let (folder, workspace, _) = filled(System::HERE, "again");
        let again = Workspace::open(&folder).unwrap();
        for node in workspace.nodes().filter(|node| !node.is_database()) {
            let (old, new) = (workspace.blocks(&node.row.id), again.blocks(&node.row.id));
            assert_eq!(old.len(), new.len(), "{}", node.title());
            for (old, new) in old.iter().zip(&new) {
                assert!(old.same_as(new), "{}: {old:?} {new:?}", node.title());
            }
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// All files below a folder but those of Quire's own, with what is in them.
    fn files(folder: &std::path::Path) -> HashMap<std::path::PathBuf, Vec<u8>> {
        let mut all = HashMap::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.ends_with(".quire") {
                continue;
            } else if path.is_dir() {
                all.extend(files(&path));
            } else {
                all.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
        all
    }

    #[test]
    fn the_guide_leaves_what_is_there_alone() {
        let folder =
            std::env::temp_dir().join(format!("quire-welcome-beside-{}", crate::fresh_id()));
        // Pages of the same names, in the same places and elsewhere, and other files.
        for (path, text) in [
            ("Getting Started.md", "My own start, see [[Plans]].\n"),
            ("Getting Started/Writing.md", "What I write.\n"),
            ("getting started 2.md", "In small letters.\n"),
            ("Tasks.md", "- [ ] Mine\n"),
            (
                "Plans.md",
                "Off to [[Getting Started]], [[Tasks]] and [[Dates and Tasks]].\n",
            ),
            // Further down than that of the guide, which the link would lead to if it stayed as it is.
            (
                "A Long Way/Down There/In a Corner/Dates and Tasks.md",
                "Mine as well.\n",
            ),
            ("Pages/Databases.md", "Mine too.\n"),
            ("Pages/notes.txt", "No page."),
            ("Attachments/a.png", "No picture."),
        ] {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let before = files(&folder);
        let mut workspace = Workspace::open(&folder).unwrap();
        assert!(is_there(&workspace));
        let mine: Vec<String> = workspace.nodes().map(|node| node.row.id.clone()).collect();
        let led = |workspace: &Workspace| {
            let plans = workspace
                .nodes()
                .find(|node| node.title() == "Plans")
                .unwrap();
            workspace
                .blocks(&plans.row.id)
                .iter()
                .map(|block| format!("{:?}", block.text))
                .collect::<String>()
        };
        let links = led(&workspace);
        let start = fill_for(&mut workspace, System::HERE, "Settings").unwrap();
        let guide = workspace.file(&start).unwrap();
        for workspace in [&workspace, &Workspace::open(&folder).unwrap()] {
            assert!(mine.iter().all(|id| workspace.node(id).is_some()));
            assert_eq!(led(workspace), links);
        }
        let after = files(&folder);
        for (path, text) in &before {
            // Where a name is no longer the only one, a link to it says which is meant.
            if !path.ends_with("Plans.md") {
                assert_eq!(after.get(path), Some(text), "{}", path.display());
            }
        }
        let plans = String::from_utf8(after[&folder.join("Plans.md")].clone()).unwrap();
        assert!(
            plans.contains("[[A Long Way/Down There/In a Corner/Dates and Tasks"),
            "{plans}"
        );
        assert!(!before.contains_key(&guide) && after.contains_key(&guide));
        // And it goes again as it came.
        workspace.move_to_trash(&start).unwrap();
        let left = files(&folder);
        assert_eq!(left.len(), before.len());
        assert_eq!(led(&workspace), links);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn everything_in_braces_is_known() {
        for (title, _, text) in PAGES {
            for piece in text.split("{{").skip(1) {
                let inside = piece.split_once("}}").expect(title).0;
                let known = match inside.split_once(' ') {
                    Some(("page" | "link", other)) => {
                        PAGES.iter().any(|(title, ..)| *title == other)
                    }
                    Some(("view", name)) => ["All Tasks", "Board", "Calendar"].contains(&name),
                    Some(("only", name)) => ["mac", "windows", "linux"].contains(&name),
                    _ => inside == "settings" || matches!(inside.split('|').count(), 2 | 3),
                };
                assert!(known, "{title}: {inside}");
            }
        }
    }
}
