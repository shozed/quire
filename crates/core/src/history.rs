//! Undo for databases: what a step changed, and taking it back or doing it again.
//!
//! A step is found by comparing a database before and after. Only what differs is kept, and only
//! that is put back, so what was written on a page in the meantime stays.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;

use crate::database::{Database, Library, Row, Value};
use crate::date::{Remind, Repeat};
use crate::store::Workspace;

const STEPS: usize = 100;

/// What of a row its database shows and changes.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    title: String,
    values: BTreeMap<String, Value>,
    repeat: Option<Repeat>,
    remind: Option<Remind>,
}

impl Kept {
    fn of(row: &Row) -> Self {
        Self {
            title: row.title.clone(),
            values: row.values.clone(),
            repeat: row.repeat,
            remind: row.remind,
        }
    }
}

/// A database and its rows at one moment.
pub struct Picture {
    id: String,
    database: Database,
    /// In their order.
    rows: Vec<(String, Kept)>,
}

impl Picture {
    pub fn of(workspace: &Workspace, id: &str) -> Option<Self> {
        let mut database = workspace.database(id)?.clone();
        // What only Obsidian knows of is no concern of ours, now or later.
        database.raw.clear();
        // All that could be, so that one its filters no longer let through is not taken for gone.
        let rows = workspace.within_reach(id);
        let rows = rows.iter().map(|row| (row.id.clone(), Kept::of(row)));
        Some(Self {
            id: id.to_owned(),
            database,
            rows: rows.collect(),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

struct Change {
    row: String,
    /// `None` where there was no such row.
    before: Option<Kept>,
    after: Option<Kept>,
}

struct Step {
    database: String,
    /// The properties and views, before and after.
    about: Option<(Database, Database)>,
    rows: Vec<Change>,
    order: Option<(Vec<String>, Vec<String>)>,
}

impl Step {
    fn between(before: Picture, after: Picture) -> Option<Self> {
        let ids = |rows: &[(String, Kept)]| -> Vec<String> {
            rows.iter().map(|(id, _)| id.clone()).collect()
        };
        let order = (ids(&before.rows), ids(&after.rows));
        let mut old: HashMap<String, Kept> = before.rows.into_iter().collect();
        let mut rows = Vec::new();
        for (row, now) in after.rows {
            let was = old.remove(&row);
            if was.as_ref() != Some(&now) {
                rows.push(Change {
                    row,
                    before: was,
                    after: Some(now),
                });
            }
        }
        rows.extend(old.into_iter().map(|(row, was)| Change {
            row,
            before: Some(was),
            after: None,
        }));
        let step = Self {
            database: before.id,
            about: (before.database != after.database).then_some((before.database, after.database)),
            rows,
            order: (order.0 != order.1).then_some(order),
        };
        let any = step.about.is_some() || !step.rows.is_empty() || step.order.is_some();
        any.then_some(step)
    }
}

/// Where someone is when they undo, which is what there is to see of it.
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    Database(&'a str),
    /// The properties of one row, on its page.
    Row {
        database: &'a str,
        row: &'a str,
    },
    /// The rows of several databases together.
    Rows(&'a [String]),
}

impl Scope<'_> {
    /// Finds the last step that can be seen from here. One that is passed over on the way changed
    /// other rows, and so does not mind.
    fn find(self, steps: &VecDeque<Step>) -> Option<usize> {
        for (index, step) in steps.iter().enumerate().rev() {
            match self {
                Self::Database(id) if step.database == id => return Some(index),
                Self::Row { database, row } if step.database == database => {
                    if step.about.is_some() || step.rows.iter().any(|change| change.row == row) {
                        return Some(index);
                    }
                }
                Self::Rows(databases) if databases.contains(&step.database) => {
                    // Properties are not to be seen there, and must not change unseen.
                    return step.about.is_none().then_some(index);
                }
                _ => {}
            }
        }
        None
    }
}

#[derive(Default)]
pub struct History {
    done: VecDeque<Step>,
    undone: VecDeque<Step>,
}

impl History {
    /// Remembers what has changed in a database since `before`.
    pub fn keep(&mut self, before: Picture, workspace: &Workspace) {
        let Some(after) = Picture::of(workspace, &before.id) else {
            return;
        };
        if let Some(step) = Step::between(before, after) {
            self.undone.retain(|other| other.database != step.database);
            self.done.push_back(step);
            if self.done.len() > STEPS {
                self.done.pop_front();
            }
        }
    }

    /// Takes back the last step, or does it again. Says whether there was one.
    pub fn step(
        &mut self,
        workspace: &mut Workspace,
        scope: Scope,
        back: bool,
    ) -> io::Result<bool> {
        let (from, to) = if back {
            (&mut self.done, &mut self.undone)
        } else {
            (&mut self.undone, &mut self.done)
        };
        let Some(step) = scope.find(from).and_then(|index| from.remove(index)) else {
            return Ok(false);
        };
        let done = go(workspace, &step, back);
        to.push_back(step);
        done.map(|()| true)
    }
}

/// Brings a database from one side of a step to the other. What fails does not keep the rest from it.
fn go(workspace: &mut Workspace, step: &Step, back: bool) -> io::Result<()> {
    let mut result = Ok(());
    let mut note = |done: io::Result<()>| {
        if result.is_ok() {
            result = done;
        }
    };
    let gathers = workspace
        .node(&step.database)
        .is_some_and(|node| node.gathers());
    let there = |workspace: &Workspace, row: &str| {
        let node = workspace.node(row);
        node.is_some_and(|node| gathers || node.parent.as_deref() == Some(&step.database))
    };
    // Read as another kind, a value seems to be another one, but the notes still say the same.
    let same_kind = |id: &str| {
        step.about.as_ref().is_none_or(|(before, after)| {
            let kinds = before.property(id).zip(after.property(id));
            kinds.is_some_and(|(a, b)| {
                std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)
            })
        })
    };
    for Change { row, before, after } in &step.rows {
        match if back {
            (after, before)
        } else {
            (before, after)
        } {
            (Some(_), None) if there(workspace, row) => note(workspace.move_to_trash(row)),
            (None, Some(_)) if !there(workspace, row) => note(workspace.restore(row)),
            _ => {}
        }
    }
    if let Some((before, after)) = &step.about {
        let mut to = if back { before } else { after }.clone();
        note(workspace.update_database(&step.database, |database| {
            to.raw = std::mem::take(&mut database.raw);
            *database = to;
        }));
    }
    for Change { row, before, after } in &step.rows {
        let (Some(from), Some(to)) = (if back {
            (after, before)
        } else {
            (before, after)
        }) else {
            continue;
        };
        if !there(workspace, row) {
            continue;
        }
        if from.title != to.title {
            note(workspace.rename(row, &to.title));
        }
        let keys: HashSet<&String> = from.values.keys().chain(to.values.keys()).collect();
        let differ: Vec<&String> = keys
            .into_iter()
            .filter(|key| from.values.get(*key) != to.values.get(*key))
            .collect();
        if differ.is_empty() && from.repeat == to.repeat && from.remind == to.remind {
            continue;
        }
        if gathers {
            for key in differ.iter().filter(|key| same_kind(key)) {
                let value = to.values.get(*key).cloned().unwrap_or_default();
                note(workspace.set_value_in(&step.database, row, key, value));
            }
        }
        let differ = if gathers { Vec::new() } else { differ };
        if gathers && from.repeat == to.repeat && from.remind == to.remind {
            continue;
        }
        note(workspace.update(row, |node| {
            for key in differ {
                match to.values.get(key) {
                    Some(value) => node.row.values.insert(key.clone(), value.clone()),
                    None => node.row.values.remove(key),
                };
            }
            if from.repeat != to.repeat {
                node.row.repeat = to.repeat;
            }
            if from.remind != to.remind {
                node.row.remind = to.remind;
            }
        }));
    }
    if let Some((before, after)) = step.order.as_ref().filter(|_| !gathers) {
        note(workspace.arrange_rows(&step.database, if back { before } else { after }));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::PropertyKind;

    struct Try {
        folder: std::path::PathBuf,
        workspace: Workspace,
        history: History,
        tasks: String,
    }

    impl Try {
        fn new() -> Self {
            let folder = std::env::temp_dir().join(format!("quire-undo-{}", crate::fresh_id()));
            std::fs::create_dir_all(&folder).unwrap();
            let mut workspace = Workspace::open(&folder).unwrap();
            let tasks = workspace.add_database(None, "Tasks").unwrap();
            for title in ["a", "b", "c"] {
                workspace.add_page(Some(&tasks), title).unwrap();
            }
            Self {
                folder,
                workspace,
                history: History::default(),
                tasks,
            }
        }

        fn change<T>(&mut self, act: impl FnOnce(&mut Workspace, &str) -> io::Result<T>) -> T {
            let before = Picture::of(&self.workspace, &self.tasks).unwrap();
            let done = act(&mut self.workspace, &self.tasks).unwrap();
            self.history.keep(before, &self.workspace);
            done
        }

        fn step(&mut self, back: bool) -> bool {
            let scope = Scope::Database(&self.tasks);
            self.history.step(&mut self.workspace, scope, back).unwrap()
        }

        fn row(&self, title: &str) -> String {
            self.workspace
                .rows(&self.tasks)
                .find(|row| row.title == title)
                .unwrap()
                .id
                .clone()
        }

        fn titles(&self) -> String {
            self.workspace
                .rows(&self.tasks)
                .map(|row| row.title.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        }

        /// What there is, as someone would find who opens the folder anew.
        fn on_disk(&self) -> (Database, Vec<(String, Kept)>) {
            let again = Workspace::open(&self.folder).unwrap();
            let picture = Picture::of(&again, &self.tasks).unwrap();
            (picture.database, picture.rows)
        }
    }

    impl Drop for Try {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.folder).ok();
        }
    }

    #[test]
    fn a_note_that_a_base_no_longer_shows_is_not_gone() {
        let mut it = Try::new();
        let write = |name: &str, text: &str| std::fs::write(it.folder.join(name), text).unwrap();
        write(
            "Some.base",
            "filters: status == \"open\"\nviews:\n  - type: table\n    name: All\n    order: [file.name, status]\n",
        );
        write("One.md", "---\nstatus: open\n---\nText\n");
        let read = |it: &Try, name: &str| std::fs::read_to_string(it.folder.join(name)).unwrap();
        it.workspace.refresh().unwrap();
        let some = it
            .workspace
            .nodes()
            .find(|node| node.title() == "Some")
            .unwrap()
            .row
            .id
            .clone();
        it.tasks = some;
        let one = it.row("One");
        let status = it.workspace.database(&it.tasks).unwrap().properties[1]
            .id
            .clone();
        it.change(|workspace, id| {
            workspace.set_value_in(id, &one, &status, Value::Text("shut".into()))
        });
        assert_eq!(it.titles(), "");
        assert!(it.step(true));
        assert_eq!(read(&it, "One.md"), "---\nstatus: \"open\"\n---\nText\n");
        assert_eq!(it.titles(), "One");
        assert!(it.step(false));
        assert_eq!(read(&it, "One.md"), "---\nstatus: \"shut\"\n---\nText\n");
        assert!(it.step(true));
        // A new one that comes to be shown goes to the trash again.
        it.change(|workspace, id| {
            let new = workspace.add_row(id, None, "Two")?;
            workspace.set_value_in(id, &new, &status, Value::Text("open".into()))
        });
        assert_eq!(it.titles(), "One Two");
        assert!(it.step(true));
        assert_eq!(it.titles(), "One");
        assert!(it.step(false));
        assert_eq!(it.titles(), "One Two");
        // Shown as another kind, what the notes say stays.
        it.change(|workspace, id| {
            workspace.update_database(id, |data| data.properties[1].kind = PropertyKind::Checkbox)
        });
        assert!(it.step(true));
        assert_eq!(read(&it, "One.md"), "---\nstatus: \"open\"\n---\nText\n");
    }

    #[test]
    fn every_kind_of_step_goes_back_and_forth_on_disk_too() {
        let mut it = Try::new();
        let mut states = vec![it.on_disk()];
        let mut text = String::new();
        it.change(|workspace, id| {
            workspace.update_database(id, |data| {
                text = data.add_property("Note", PropertyKind::Text)
            })
        });
        states.push(it.on_disk());
        let (a, b) = (it.row("a"), it.row("b"));
        it.change(|workspace, _| workspace.set_value(&a, &text, Value::Text("5".into())));
        states.push(it.on_disk());
        it.change(|workspace, _| workspace.set_value(&b, &text, Value::Text("many".into())));
        states.push(it.on_disk());
        it.change(|workspace, _| workspace.rename(&a, "first"));
        states.push(it.on_disk());
        it.change(|workspace, id| workspace.move_to(&a, Some(id), 3));
        states.push(it.on_disk());
        it.change(|workspace, id| workspace.add_page(Some(id), "new"));
        states.push(it.on_disk());
        it.change(|workspace, _| workspace.move_to_trash(&b));
        states.push(it.on_disk());
        it.change(|workspace, id| {
            workspace.update_database(id, |data| {
                data.property_mut(&text).unwrap().kind = PropertyKind::Number {
                    format: Default::default(),
                };
            })
        });
        states.push(it.on_disk());
        it.change(|workspace, id| {
            workspace.update_database(id, |data| {
                data.property_mut(&text).unwrap().name = "Count".into()
            })
        });
        states.push(it.on_disk());
        it.change(|workspace, id| {
            workspace.update_database(id, |data| {
                data.properties.retain(|property| property.id != text)
            })
        });
        states.push(it.on_disk());
        for _ in 0..2 {
            for (index, state) in states.iter().enumerate().rev().skip(1) {
                assert!(it.step(true));
                assert_eq!(it.on_disk(), *state, "back to {index}");
            }
            assert!(!it.step(true));
            for (index, state) in states.iter().enumerate().skip(1) {
                assert!(it.step(false));
                assert_eq!(it.on_disk(), *state, "on to {index}");
            }
            assert!(!it.step(false));
        }
    }

    #[test]
    fn what_did_not_change_is_no_step_and_a_new_one_ends_what_was_undone() {
        let mut it = Try::new();
        let a = it.row("a");
        it.change(|workspace, _| workspace.rename(&a, "a"));
        assert!(!it.step(true));
        it.change(|workspace, _| workspace.rename(&a, "x"));
        assert!(it.step(true));
        it.change(|workspace, _| workspace.rename(&a, "y"));
        assert!(!it.step(false));
        assert_eq!(it.titles(), "y b c");
    }

    #[test]
    fn what_is_written_on_a_page_in_the_meantime_stays() {
        let mut it = Try::new();
        let a = it.row("a");
        it.change(|workspace, _| workspace.rename(&a, "x"));
        it.workspace
            .update(&a, |node| node.body = "Some words\n".into())
            .unwrap();
        assert!(it.step(true));
        assert_eq!(it.workspace.node(&a).unwrap().body, "Some words\n");
        assert_eq!(it.titles(), "a b c");
    }

    #[test]
    fn a_page_takes_back_only_what_was_done_to_it() {
        let mut it = Try::new();
        let (a, b) = (it.row("a"), it.row("b"));
        it.change(|workspace, _| workspace.rename(&a, "x"));
        it.change(|workspace, _| workspace.rename(&b, "y"));
        let tasks = it.tasks.clone();
        let scope = Scope::Row {
            database: &tasks,
            row: &a,
        };
        assert!(it.history.step(&mut it.workspace, scope, true).unwrap());
        assert_eq!(it.titles(), "a y c");
        assert!(!it.history.step(&mut it.workspace, scope, true).unwrap());
        // Nor does anyone who sees only rows change properties without knowing.
        it.change(|workspace, id| {
            workspace.update_database(id, |data| {
                data.add_property("Note", PropertyKind::Text);
            })
        });
        let all = [tasks.clone()];
        assert!(
            !it.history
                .step(&mut it.workspace, Scope::Rows(&all), true)
                .unwrap()
        );
        assert!(it.step(true));
        assert!(
            it.history
                .step(&mut it.workspace, Scope::Rows(&all), true)
                .unwrap()
        );
        assert_eq!(it.titles(), "a b c");
    }
}
