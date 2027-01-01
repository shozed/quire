//! The values of properties: how they look, and how each kind is changed. A table, a card and the page of a
//! row all have them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use coffee::*;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSButton, NSButtonType,
    NSCellImagePosition, NSControlStateValueOff, NSControlStateValueOn,
};
use objc2_foundation::NSSize;
use quire_core::Color as Ink;
use quire_core::database::{Choice, Property, PropertyKind, Value, file_parts, value_of};
use quire_core::html::plain_value;
use quire_core::store::Workspace;

use crate::ask::{self, Asks, Picked};
use crate::library::Library;
use crate::look::{self, Look};
use crate::{colors, dates, shell};

/// Which value it is.
#[derive(Clone, PartialEq)]
pub struct At {
    pub library: Entity<Library>,
    pub database: String,
    pub row: String,
    pub property: String,
}

impl At {
    /// The key of the node that shows it.
    pub fn key(&self) -> String {
        format!("{}/{}/{}", self.database, self.row, self.property)
    }

    fn read<T>(&self, cx: &mut Cx, read: impl FnOnce(&Workspace, &Property, Value) -> T) -> Option<T> {
        let workspace = &self.library.read(cx).workspace;
        let node = workspace.node(&self.database)?;
        let database = node.database.as_ref()?;
        let property = database.property(&self.property)?;
        let row = workspace.row_in(&self.database, &self.row)?;
        let value = value_of(workspace, database, row, property);
        Some(read(workspace, property, value))
    }

    pub fn set(&self, value: Value, cx: &mut Cx) {
        self.library.update(cx, |library, _| {
            library.change(&self.database, "change the value", |workspace| {
                workspace.set_value_in(&self.database, &self.row, &self.property, value)
            });
            library.round += 1;
        });
    }

    fn rename(&self, title: &str, cx: &mut Cx) {
        self.library.update(cx, |library, _| {
            library.change(&self.database, "rename the page", |workspace| workspace.rename(&self.row, title));
            library.round += 1;
        });
    }
}

/// The one that is typed into, wherever it is.
struct Typed {
    at: At,
    text: String,
}

thread_local! {
    static TYPED: RefCell<Option<Typed>> = const { RefCell::new(None) };
}

/// Colours for choices that are made while typing, one after another.
const TURNS: [Option<Ink>; 8] = [
    Some(Ink::Blue),
    Some(Ink::Green),
    Some(Ink::Orange),
    Some(Ink::Purple),
    Some(Ink::Pink),
    Some(Ink::Yellow),
    Some(Ink::Red),
    Some(Ink::Brown),
];

/// Draws a value. `wraps` is for where there is room below.
pub fn draw(value: &Value, property: &Property, workspace: &Workspace, wraps: bool, look: Look) -> Node {
    let line = |says: &str| {
        let says = text(says).size(13.5).color(look.label());
        if wraps { says } else { says.truncate() }
    };
    let many = |all: Vec<Node>| row().gap(4).items_center().when(wraps, |node| node.wrap()).children(all);
    match (value, &property.kind) {
        (Value::Empty, _) => col(),
        (Value::Checked(on), _) => check(*on, look),
        (Value::Choice(_) | Value::Choices(_), kind) => {
            let color = |name: &str| {
                let options = kind.options().into_iter().flatten();
                options.clone().find(|choice| choice.name == name).and_then(|choice| choice.color)
            };
            many(value.items().iter().map(|name| look::chip(name, color(name), look)).collect())
        }
        (Value::Links(ids), _) => {
            let links = ids.iter().filter_map(|id| {
                let node = workspace.node(id)?;
                let to = id.clone();
                Some(
                    row()
                        .gap(4)
                        .items_center()
                        .child(look::page_icon(node, workspace.root(), 15., look))
                        .child(text(node.title()).size(13.5).color(look.label()).lines(1))
                        .cursor(Cursor::Pointer)
                        .on_click(move |_: &mut AnyView, _, _| shell::open(to.clone())),
                )
            });
            many(links.collect())
        }
        (Value::Files(files), _) => {
            let names = files.iter().map(|file| look::chip(file_parts(file).1, None, look));
            many(names.collect())
        }
        (Value::Text(address), PropertyKind::Url | PropertyKind::Email | PropertyKind::Phone) => {
            let to = match property.kind {
                PropertyKind::Email => format!("mailto:{address}"),
                PropertyKind::Phone => format!("tel:{address}"),
                _ if address.contains("://") => address.clone(),
                _ => format!("https://{address}"),
            };
            row().child(
                line(address)
                    .color(look.accent)
                    .cursor(Cursor::Pointer)
                    .on_click(move |_: &mut AnyView, _, cx| match to.starts_with("tel:") {
                        true => cx.open_url(&to),
                        false => crate::editor::open_link(&to, cx),
                    }),
            )
        }
        (Value::Date(range), _) => line(&range.label(chrono::Local::now().date_naive())),
        _ => line(&plain_value(workspace, property, value)),
    }
}

/// A box to tick, which is that of the system: AppKit draws one, and this is the picture of it. A table has too many
/// for each to be a view of its own.
pub fn check(on: bool, look: Look) -> Node {
    type Boxes = HashMap<(bool, bool, [u32; 4]), Option<Pixels>>;
    thread_local! {
        static DRAWN: RefCell<Boxes> = RefCell::default();
    }
    let accent = [look.accent.r, look.accent.g, look.accent.b, look.accent.a].map(f32::to_bits);
    let picture = DRAWN.with_borrow_mut(|drawn| {
        drawn.entry((on, look.dark, accent)).or_insert_with(|| draw_box(on, look.dark)).clone()
    });
    let Some(picture) = picture else {
        return col();
    };
    let (width, height) = (picture.width() as f32 / picture.scale(), picture.height() as f32 / picture.scale());
    image(&picture).w(width).h(height).shrink(0.)
}

fn draw_box(on: bool, dark: bool) -> Option<Pixels> {
    /// Pixels to a point, as on every display of today's Macs.
    const SCALE: f64 = 2.;
    let button = NSButton::new(MainThreadMarker::new()?);
    button.setButtonType(NSButtonType::Switch);
    button.setImagePosition(NSCellImagePosition::ImageOnly);
    // SAFETY: these are constants.
    let name = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    button.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
    button.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
    let size = button.fittingSize();
    let size = NSSize::new(size.width.ceil(), size.height.ceil());
    button.setFrameSize(size);
    let (width, height) = ((size.width * SCALE) as usize, (size.height * SCALE) as usize);
    let picture = colors::bitmap(width, height)?;
    picture.setSize(size);
    button.cacheDisplayInRect_toBitmapImageRep(button.bounds(), &picture);
    // SAFETY: It is as large as was asked for, and lives until the end.
    let bytes = unsafe { std::slice::from_raw_parts(picture.bitmapData(), 4 * width * height) };
    let mut bytes = bytes.to_vec();
    // Coffee wants blue first.
    bytes.as_chunks_mut::<4>().0.iter_mut().for_each(|pixel| pixel.swap(0, 2));
    Some(Pixels::new(width as u32, height as u32, SCALE as f32, bytes))
}

/// The field for a value that is being typed, if this is the one.
pub fn field(at: &At, look: Look) -> Option<Node> {
    let shown = TYPED.with_borrow(|typed| typed.as_ref().filter(|typed| typed.at == *at).map(|typed| typed.text.clone()))?;
    let node = input(&shown)
        .key("value")
        .w_full()
        .h(24)
        .py(4)
        .size(13.5)
        .color(look.label())
        .on_change(|_: &mut AnyView, e, _| {
            TYPED.with_borrow_mut(|typed| {
                if let Some(typed) = typed {
                    typed.text = e.text.to_owned();
                }
            });
        })
        .on_commit(|_: &mut AnyView, _, cx| {
            commit(cx);
            // So that ⌘Z is about the database again.
            cx.blur();
        })
        .on_blur(|_: &mut AnyView, _, cx| commit(cx))
        .on_key("escape", |_: &mut AnyView, _, cx| {
            TYPED.take();
            cx.blur();
        });
    Some(node)
}

fn commit(cx: &mut Cx) {
    let Some(Typed { at, text }) = TYPED.take() else {
        return;
    };
    let text = text.trim().to_owned();
    let Some((kind, old)) = at.read(cx, |_, property, value| (property.kind.clone(), value)) else {
        return;
    };
    let value = match kind {
        PropertyKind::Title => {
            if old != Value::Text(text.clone()) {
                at.rename(&text, cx);
            }
            return;
        }
        _ if text.is_empty() => Value::Empty,
        PropertyKind::Number { .. } => {
            let plain = text.replace(|letter: char| letter.is_whitespace() || "%€$£¥".contains(letter), "");
            let plain = if plain.contains('.') { plain.replace(',', "") } else { plain.replace(',', ".") };
            match plain.parse() {
                Ok(number) => Value::Number(number),
                Err(_) => return,
            }
        }
        _ => Value::Text(text),
    };
    if value != old {
        at.set(value, cx);
    }
}

/// Changes a value, in whichever way that is done for its kind.
pub fn edit(at: At, cx: &mut Cx) {
    commit(cx);
    let Some((kind, value)) = at.read(cx, |_, property, value| (property.kind.clone(), value)) else {
        return;
    };
    let place = cx.anchor(&at.key()).unwrap_or(Rect::new(200., 200., 1., 1.));
    match kind {
        PropertyKind::Checkbox => at.set(Value::Checked(value != Value::Checked(true)), cx),
        PropertyKind::Select { .. } | PropertyKind::Status { .. } => choose(at, false, place, cx),
        PropertyKind::MultiSelect { .. } => choose(at, true, place, cx),
        PropertyKind::Relation { database } => relate(at, database, place, cx),
        PropertyKind::Date => dates::ask(at, value.date(), place, cx),
        PropertyKind::Files => files(at, &value, cx),
        kind if kind.is_computed() => {}
        _ => {
            let text = match value {
                Value::Number(number) => quire_core::database::plain_number(number),
                other => other.plain(),
            };
            TYPED.set(Some(Typed { at, text }));
            cx.focus("value");
            cx.refresh_windows();
        }
    }
}

fn choose(at: At, several: bool, place: Rect, cx: &mut Cx) {
    let from = at.clone();
    let find = move |typed: &str, cx: &mut Cx| {
        let typed = typed.to_lowercase();
        let all = from.read(cx, |_, property, value| {
            let options = property.kind.options().into_iter().flatten();
            let fitting = options.filter(|choice| choice.name.to_lowercase().contains(&typed));
            let row = |choice: &Choice| ask::Choice {
                id: choice.name.clone(),
                title: choice.name.clone(),
                color: Some(choice.color),
                on: value.items().contains(&choice.name),
                ..ask::Choice::default()
            };
            fitting.map(row).collect::<Vec<_>>()
        });
        all.unwrap_or_default()
    };
    let asks = Asks { hint: "Find or make one", makes: Some("Make".into()), several };
    ask::list(place, asks, cx, find, move |picked, cx| {
        let name = match picked {
            Picked::One(name) => name,
            Picked::New(name) => {
                let choice = name.clone();
                at.library.update(cx, |library, _| {
                    library.change(&at.database, "add the choice", |workspace| {
                        workspace.update_database(&at.database, |database| {
                            let property = database.property_mut(&at.property);
                            if let Some(options) = property.and_then(|property| property.kind.options_mut()) {
                                let color = TURNS[options.len() % TURNS.len()];
                                options.push(Choice::new(choice, color));
                            }
                        })
                    });
                });
                name
            }
        };
        let old = at.read(cx, |_, _, value| value.items().to_vec()).unwrap_or_default();
        let value = if several {
            Value::Choices(toggled(old, name))
        } else if old.contains(&name) {
            Value::Empty
        } else {
            Value::Choice(name)
        };
        at.set(value, cx);
    });
}

fn toggled(mut all: Vec<String>, one: String) -> Vec<String> {
    match all.iter().position(|other| *other == one) {
        Some(at) => drop(all.remove(at)),
        None => all.push(one),
    }
    all
}

fn relate(at: At, database: String, place: Rect, cx: &mut Cx) {
    let from = at.clone();
    let find = move |typed: &str, cx: &mut Cx| {
        let chosen = from.read(cx, |_, _, value| value.items().to_vec()).unwrap_or_default();
        let typed = typed.to_lowercase();
        let workspace = &from.library.read(cx).workspace;
        let rows = workspace.rows(&database).filter(|row| row.title.to_lowercase().contains(&typed));
        let rows = rows.take(200).map(|row| ask::Choice {
            id: row.id.clone(),
            title: if row.title.is_empty() { "Untitled".into() } else { row.title.clone() },
            sign: "doc.text".into(),
            on: chosen.contains(&row.id),
            ..ask::Choice::default()
        });
        rows.collect()
    };
    let asks = Asks { hint: "Find a page", makes: None, several: true };
    ask::list(place, asks, cx, find, move |picked, cx| {
        if let Picked::One(id) = picked {
            let old = at.read(cx, |_, _, value| value.items().to_vec()).unwrap_or_default();
            at.set(Value::Links(toggled(old, id)), cx);
        }
    });
}

fn files(at: At, value: &Value, cx: &mut Cx) {
    let mut menu = Menu::new("");
    let root = at.library.read(cx).workspace.root().to_owned();
    let all = value.items().to_vec();
    for file in &all {
        let (path, name) = file_parts(file);
        let open = match path.contains("://") {
            true => path.to_owned(),
            false => format!("file://{}", crate::editor::encode(&root.join(path).to_string_lossy())),
        };
        let (at, left, file) = (at.clone(), all.clone(), file.clone());
        let own = Menu::new(name).action("Open", move |_: &mut AnyView, _, cx| match open.starts_with("file://") {
            true => cx.open_url(&open),
            false => crate::editor::open_link(&open, cx),
        }).action(
            "Remove",
            move |_: &mut AnyView, _, cx| at.set(Value::Files(toggled(left.clone(), file.clone())), cx),
        );
        menu = menu.submenu(own);
    }
    if !all.is_empty() {
        menu = menu.separator();
    }
    let menu = menu
        .action("Add Files…", move |_: &mut AnyView, _, cx| {
            let Some(shell) = shell::here() else {
                return;
            };
            let (at, old) = (at.clone(), all.clone());
            cx.open_panel(OpenPanel::files().multiple(), &shell, move |_: &mut shell::Shell, e, cx| {
                let mut all = old.clone();
                for index in 0..e.paths.len() {
                    let file = PathBuf::from(&e.paths[index]);
                    let kept = at.library.update(cx, |library, _| {
                        library.attempt("keep the file", |workspace| workspace.attach(&file, &at.row))
                    });
                    all.extend(kept);
                }
                at.set(Value::Files(all), cx);
            });
        })
        .icon("plus");
    cx.context_menu(menu);
}

#[test]
fn choices_go_on_and_off() {
    let all = toggled(vec!["a".into()], "b".into());
    assert_eq!(all, ["a", "b"]);
    assert_eq!(toggled(all, "a".into()), ["b"]);
}
