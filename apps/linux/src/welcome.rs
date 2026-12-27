//! What a new, empty folder starts with: a page to try things on, and a small database.

use std::io;

use quire_core::database::{Choice, Layout, PropertyKind, Stage, Value, View};
use quire_core::date::{DateRange, Stamp};
use quire_core::store::Workspace;
use quire_core::{Block, BlockKind, Color, markdown};

const GUIDE: &str = "\
Everything here is an ordinary file in the folder you chose, and Obsidian can open them too. Change \
this page, or throw it away.

## Writing

- [ ] Press `/` on an empty line to pick a block
- [ ] Type `@` to mention a page or a day, or `[[` to link a page
- [ ] Select some text to style it, or type `**bold**` and `*italic*`
- [x] Tick this off

Start a line with `#` for a heading, `-` for a list, `[]` for a to-do, `>` for a toggle, or `\"` \
for a quote. Tab moves a line in, and Shift-Tab moves it back out.

## Moving things around

Point at a block to see its handle on the left. Drag that to move the block, also beside another \
one to make columns. Right-click for colours and more.

## A database

Each row is a page of its own. Below is one, which you can also see as a board or a calendar.
";

pub fn fill(workspace: &mut Workspace) -> io::Result<String> {
    let page = workspace.add_page(None, "Getting Started")?;
    let tasks = workspace.add_database(Some(&page), "Tasks")?;
    let (mut status, mut due, mut area) = Default::default();
    workspace.update_database(&tasks, |database| {
        let title = database.title().map(|title| title.id.clone());
        database.properties.retain(|property| Some(&property.id) == title.as_ref());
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
    let mut blocks = markdown::read(GUIDE);
    let kind = BlockKind::Database {
        id: tasks,
        view: None,
    };
    blocks.push(Block::new(kind, "Tasks"));
    blocks.push(Block::default());
    workspace.save_blocks(&page, &blocks)?;
    workspace.update(&page, |node| node.look.icon = Some("👋".into()))?;
    Ok(page)
}
