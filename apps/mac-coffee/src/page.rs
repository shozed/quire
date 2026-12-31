//! A page: its cover, icon and title, the properties it has as a row, and its text or its database.

use std::path::PathBuf;
use std::time::Duration;

use coffee::*;
use quire_core::Color as Ink;
use quire_core::database::PropertyKind;
use quire_core::history::Scope;
use quire_core::store::Look as PageLook;

use crate::ask;
use crate::cells::{self, At};
use crate::editor::Editor;
use crate::library::Library;
use crate::look::{self, Look};
use crate::records::Records;
use crate::shell;

const COVER: f32 = 210.;
const WIDTH: f32 = 860.;
/// How far something has to be scrolled before the text is drawn for there.
const STEP: f32 = 300.;

pub struct Page {
    library: Entity<Library>,
    id: String,
    pub title: String,
    saved: String,
    editor: Option<Entity<Editor>>,
    records: Option<Entity<Records>>,
    room: (f32, f32),
    save: Option<Timer>,
    /// Whether the pointer is at the top, where more can be added.
    near: bool,
}

impl Page {
    pub fn open(library: Entity<Library>, id: &str, cx: &mut Cx) -> Entity<Page> {
        let node = library.read(cx).workspace.node(id);
        let title = node.map(|node| node.row.title.clone()).unwrap_or_default();
        let database = node.is_some_and(|node| node.is_database());
        let records = database.then(|| Records::open(library, id, None, cx));
        if let Some(records) = records {
            records.update(cx, |records, _| records.whole = true);
        }
        let editor = (!database).then(|| Editor::open(library, id, cx));
        cx.new(Page {
            library,
            id: id.to_owned(),
            saved: title.clone(),
            title,
            editor,
            records,
            room: (0., 0.),
            save: None,
            near: false,
        })
    }

    pub fn fit(&mut self, width: f32, height: f32) -> bool {
        std::mem::replace(&mut self.room, (width, height)) != (width, height)
    }

    pub fn flush(&mut self, cx: &mut Cx) {
        self.save_title(cx);
        if let Some(editor) = self.editor {
            editor.update(cx, Editor::flush);
        }
    }

    /// Lets go of what is only here for this page.
    pub fn close(&mut self, cx: &mut Cx) {
        if let Some(editor) = self.editor.take() {
            editor.update(cx, Editor::close);
            cx.release(editor);
        }
        if let Some(records) = self.records.take() {
            cx.release(records);
        }
    }

    fn save_title(&mut self, cx: &mut Cx) {
        self.save = None;
        if self.title == self.saved {
            return;
        }
        self.saved = self.title.clone();
        let (id, title) = (self.id.clone(), self.title.trim().to_owned());
        self.library.update(cx, |library, _| {
            library.attempt("rename the page", |workspace| workspace.rename(&id, &title));
        });
    }

    pub fn act(&mut self, id: &str, cx: &mut Cx) {
        if let Some(editor) = self.editor {
            editor.update(cx, |editor, cx| editor.ask(id, cx));
        }
    }

    pub fn undo(&mut self, back: bool, cx: &mut Cx) {
        let own = self.library.read(cx).workspace.database_of(&self.id).map(|(database, _)| database.to_owned());
        let id = self.id.clone();
        self.library.update(cx, |library, _| match (&self.records, &own) {
            (Some(_), _) => library.undo(Scope::Database(&id), back),
            (None, Some(database)) => library.undo(Scope::Row { database, row: &id }, back),
            _ => {}
        });
    }

    fn change_look(&mut self, cx: &mut Cx, change: impl FnOnce(&mut PageLook)) {
        let id = self.id.clone();
        self.library.update(cx, |library, _| {
            library.attempt("change the page", |workspace| workspace.update(&id, |node| change(&mut node.look)));
        });
    }

    pub fn choose_icon(&mut self, place: Option<Rect>, cx: &mut Cx) {
        let place = cx.anchor("icon-place").or(place).unwrap_or(Rect::new(300., 200., 1., 1.));
        let me: Entity<Page> = cx.entity();
        ask::icon(place, false, cx, move |icon, cx| {
            me.update(cx, |this, cx| this.change_look(cx, |look| look.icon = icon));
        });
    }

    fn cover_menu(&mut self, cx: &mut Cx) {
        let mut colors = Menu::new("Colour");
        for color in Ink::ALL {
            colors = colors.action(color.label(), move |this: &mut Page, _, cx| {
                this.change_look(cx, |look| look.cover = Some(format!("color:{}", color.name())));
            });
        }
        let mut part = Menu::new("Part of the Picture");
        for (title, at) in [("Top", 0), ("Middle", 50), ("End", 100)] {
            part = part.action(title, move |this: &mut Page, _, cx| {
                this.change_look(cx, |look| look.cover_at = Some(at));
            });
        }
        let menu = Menu::new("")
            .action("Choose a Picture…", |_: &mut Page, _, cx| {
                let me: Entity<Page> = cx.entity();
                let panel = OpenPanel::files().types(&["png", "jpg", "jpeg", "webp", "heic", "gif"]);
                cx.open_panel(panel, &me, |this: &mut Page, e, cx| {
                    let (file, id) = (PathBuf::from(&e.paths[0]), this.id.clone());
                    let kept = this.library.update(cx, |library, _| {
                        library.attempt("keep the picture", |workspace| workspace.attach(&file, &id))
                    });
                    if let Some(kept) = kept {
                        this.change_look(cx, |look| (look.cover, look.cover_at) = (Some(kept), None));
                    }
                });
            })
            .icon("photo")
            .submenu(colors)
            .submenu(part)
            .separator()
            .action("Remove Cover", |this: &mut Page, _, cx| this.change_look(cx, |look| look.cover = None))
            .icon("trash");
        cx.context_menu(menu);
    }

    fn draw_cover(&self, look: Look, own: &PageLook, cx: &mut Cx) -> Option<Node> {
        let cover = own.cover.as_ref()?;
        let root = self.library.read(cx).workspace.root().to_owned();
        let shape = match cover.strip_prefix("color:").and_then(Ink::parse) {
            Some(color) => col().size_full().bg(look.ink(color).alpha(0.5)),
            None if cover.contains("://") => col().size_full().bg(look.inset()),
            None => {
                // As wide as the page, or as tall as the band, and moved to the part that is to be seen.
                let file = root.join(cover);
                let (w, h) = image_size(&file.to_string_lossy()).unwrap_or((16, 9));
                let ratio = w as f32 / h.max(1) as f32;
                let (width, height) = match self.room.0 / ratio > COVER {
                    true => (self.room.0, self.room.0 / ratio),
                    false => (COVER * ratio, COVER),
                };
                let at = f32::from(own.cover_at.unwrap_or(50)) / 100.;
                let picture = image(file.as_path()).w(width).h(height).absolute();
                picture.left((self.room.0 - width) * at).top((COVER - height) * at)
            }
        };
        Some(
            stack()
                .w_full()
                .h(COVER)
                .shrink(0.)
                .clip()
                .child(shape)
                .on_right_click(|this: &mut Page, _, cx| this.cover_menu(cx)),
        )
    }

    fn draw_title(&self, look: Look, own: &PageLook) -> Node {
        let size = if own.small_text { 30. } else { 34. };
        let database = self.records.is_some();
        input(&self.title)
            .key("title")
            .placeholder(if database { "Untitled Database" } else { "Untitled" })
            .size(size)
            .weight(700)
            .font(look::font(own.typeface))
            .color(look.label())
            .w_full()
            .h((size * 1.35_f32).round())
            .on_change(|this: &mut Page, e, cx| {
                this.title = e.text.to_owned();
                let me: Entity<Page> = cx.entity();
                this.save = Some(cx.after(Duration::from_millis(700), &me, |this: &mut Page, cx| this.save_title(cx)));
            })
            .on_blur(|this: &mut Page, _, cx| this.save_title(cx))
            .on_key("enter", |this: &mut Page, _, cx| this.go_below(cx))
            .on_key("down", |this: &mut Page, _, cx| this.go_below(cx))
    }

    fn go_below(&mut self, cx: &mut Cx) {
        cx.blur();
        self.save_title(cx);
        if let Some(editor) = self.editor {
            editor.update(cx, Editor::start);
        }
    }

    /// What can be added above the title, while the pointer is there.
    fn draw_extras(&self, look: Look, own: &PageLook) -> Node {
        let extra = |sign: &str, says: &str| {
            button(
                row()
                    .gap(5)
                    .items_center()
                    .child(look::sign(sign, 14., look.secondary()))
                    .child(text(says).size(12).color(look.secondary())),
            )
            .px(6)
            .h(24)
            .rounded(6)
        };
        let icon = own.icon.is_none().then(|| {
            extra("face.smiling", "Add Icon")
                .key("icon-place")
                .on_click(|this: &mut Page, _, cx| this.choose_icon(None, cx))
        });
        let cover = own.cover.is_none().then(|| {
            extra("photo", "Add Cover").on_click(|this: &mut Page, _, cx| {
                this.change_look(cx, |look| look.cover = Some("color:blue".into()));
                this.cover_menu(cx);
            })
        });
        row().h(26).ml(-6).gap(4).children(self.near.then_some([icon, cover]).into_iter().flatten().flatten())
    }

    /// The properties of a page that is a row of a database.
    fn draw_properties(&self, look: Look, room: f32, cx: &mut Cx) -> Option<Node> {
        let library = self.library;
        let workspace = &library.read(cx).workspace;
        let (id, database) = workspace.database_of(&self.id)?;
        let row_of = workspace.row_in(id, &self.id)?;
        let mut all = col().w(room).py(8).gap(2);
        for property in database.properties.iter().filter(|property| property.kind != PropertyKind::Title) {
            let at = At {
                library,
                database: id.to_owned(),
                row: self.id.clone(),
                property: property.id.clone(),
            };
            let value = quire_core::database::value_of(workspace, database, row_of, property);
            let shown = cells::field(&at, look).unwrap_or_else(|| {
                let blank = value.is_empty() && property.kind != PropertyKind::Checkbox;
                if blank && !property.kind.is_computed() {
                    text("Empty").size(13.5).color(look.tertiary())
                } else {
                    cells::draw(&value, property, workspace, true, look)
                }
            });
            let key = at.key();
            all = all.child(
                row()
                    .w(room)
                    .items_start()
                    .child(
                        row()
                            .w(170)
                            .h(30)
                            .gap(7)
                            .items_center()
                            .shrink(0.)
                            .child(look::sign(property.symbol(), 15., look.secondary()))
                            .child(text(database.label(property)).size(13.5).color(look.secondary()).truncate()),
                    )
                    .child(
                        col()
                            .key(key)
                            .w(room - 170.)
                            .min_h(30)
                            .px(7)
                            .py(5)
                            .rounded(6)
                            .justify_center()
                            .hover(move |node| node.bg(look.hover()))
                            .on_click(move |_: &mut Page, _, cx| cells::edit(at.clone(), cx))
                            .child(shown),
                    ),
            );
        }
        Some(all.child(col().h(1).mt(8).bg(look.line())))
    }

    fn draw_crumbs(&self, look: Look, cx: &mut Cx) -> Option<Node> {
        let workspace = &self.library.read(cx).workspace;
        let above = workspace.ancestors(&self.id);
        if above.is_empty() {
            return None;
        }
        let mut path = row().h(24).gap(2).ml(-4).items_center();
        for (index, node) in above.into_iter().enumerate() {
            let to = node.row.id.clone();
            path = path.child((index > 0).then(|| text("/").size(12).color(look.tertiary()))).child(
                button(
                    row()
                        .gap(4)
                        .items_center()
                        .child(look::page_icon(node, workspace.root(), 13., look))
                        .child(text(node.title()).size(12).color(look.secondary()).lines(1)),
                )
                .px(5)
                .h(22)
                .rounded(5)
                .on_click(move |_: &mut Page, _, _| shell::open(to.clone())),
            );
        }
        Some(path)
    }

    fn draw_backlinks(&self, look: Look, cx: &mut Cx) -> Option<Node> {
        let workspace = &self.library.read(cx).workspace;
        let links = workspace.backlinks(&self.id);
        if links.is_empty() {
            return None;
        }
        let rows = links.into_iter().map(|node| {
            let to = node.row.id.clone();
            row()
                .h(28)
                .px(6)
                .gap(7)
                .rounded(6)
                .items_center()
                .hover(move |node| node.bg(look.hover()))
                .child(look::page_icon(node, workspace.root(), 15., look))
                .child(text(node.title()).size(13).color(look.label()).truncate())
                .on_click(move |_: &mut Page, _, _| shell::open(to.clone()))
        });
        let head = text("Linked From").size(11.5).weight(600).color(look.secondary()).pb(4);
        Some(col().pt(14).pb(30).border_t(1, look.line()).child(head).children(rows))
    }

    /// The bar for finding words in the page.
    fn draw_find(&self, look: Look, cx: &mut Cx) -> Option<Node> {
        let editor = self.editor?;
        let find = editor.read(cx).find.as_ref()?;
        let count = find.found.len();
        let says = match (count, find.words.is_empty()) {
            (_, true) => String::new(),
            (0, _) => "None".to_owned(),
            _ => format!("{} of {count}", find.shown + 1),
        };
        let words = ask::field(&find.words, "Find", "find", look)
            .w(220)
            .on_change(move |_: &mut Page, e, cx| editor.update(cx, |editor, cx| editor.find_words(e.text, cx)))
            .on_key("enter", move |_: &mut Page, _, cx| editor.update(cx, |editor, cx| editor.find_step(true, cx)))
            .on_key("shift-enter", move |_: &mut Page, _, cx| editor.update(cx, |editor, cx| editor.find_step(false, cx)))
            .on_key("escape", move |_: &mut Page, _, cx| editor.update(cx, Editor::stop_finding));
        let step = |sign: &str, says: &str, on: bool| {
            look::small_button(sign, says, look)
                .on_click(move |_: &mut Page, _, cx| editor.update(cx, |editor, cx| editor.find_step(on, cx)))
        };
        let first = row()
            .h(30)
            .gap(6)
            .items_center()
            .child(words)
            .child(text(says).size(12).font(Font::TABULAR).color(look.secondary()).w(60))
            .child(step("chevron.up", "Previous", false))
            .child(step("chevron.down", "Next", true))
            .child(
                look::small_button("xmark", "Close", look)
                    .on_click(move |_: &mut Page, _, cx| editor.update(cx, Editor::stop_finding)),
            );
        let replaces = find.replaces;
        let second = replaces.then(|| {
            let does = |says: &str, all: bool| {
                button(text(says).size(12.5).color(look.label()))
                    .px(10)
                    .h(26)
                    .rounded(7)
                    .items_center()
                    .bg(look.inset())
                    .on_click(move |_: &mut Page, _, cx| editor.update(cx, |editor, cx| editor.replace_found(all, cx)))
            };
            let with = ask::field(&find.with, "Replace with", "replace", look).w(220).on_change(
                move |_: &mut Page, e, cx| {
                    let with = e.text.to_owned();
                    editor.update(cx, |editor, _| {
                        if let Some(find) = &mut editor.find {
                            find.with = with;
                        }
                    });
                },
            );
            row().h(30).gap(6).items_center().child(with).child(does("Replace", false)).child(does("All", true))
        });
        let height = if replaces { 82. } else { 46. };
        let content = col().p(8).gap(6).child(first).child(second);
        Some(look::floating(392., height, content).absolute().right(18).top(6))
    }

    fn see(&mut self, cx: &mut Cx) {
        let Some(below) = cx.rect("below") else {
            return;
        };
        let scroll = cx.scroll("page");
        let top = ((scroll.offset.y + shell::TOP - below.y) / STEP).floor() * STEP;
        let seen = (top, top + self.room.1 + STEP * 2.);
        if let Some(editor) = self.editor {
            editor.update_if(cx, |editor, _| std::mem::replace(&mut editor.seen, seen) != seen);
        }
        if let Some(records) = self.records {
            records.update_if(cx, |records, _| std::mem::replace(&mut records.seen, seen) != seen);
        }
    }
}

impl View for Page {
    fn render(&mut self, cx: &mut Cx) -> Node {
        let look = Look::of(cx);
        let Some(own) = self.library.read(cx).workspace.node(&self.id).map(|node| node.look.clone()) else {
            return col().size_full().items_center().justify_center().child(
                text("This page is not there any more.").size(14).color(look.secondary()),
            );
        };
        // The name may have been changed in the sidebar, or in the file.
        if self.title == self.saved {
            let title = self.library.read(cx).workspace.node(&self.id).map(|node| node.row.title.clone());
            self.title = title.unwrap_or_default();
            self.saved = self.title.clone();
        }
        let wide = own.full_width || self.records.is_some();
        let side = if self.room.0 < 560. { 24. } else { 64. };
        let column = if wide { self.room.0 } else { self.room.0.min(WIDTH) };
        let room = (column - 2. * side).max(200.);
        let cover = self.draw_cover(look, &own, cx);
        let (crumbs, find) = (self.draw_crumbs(look, cx), self.draw_find(look, cx));
        let icon = own.icon.as_ref().map(|icon| {
            let root = self.library.read(cx).workspace.root().to_owned();
            col()
                .key("icon-place")
                .w(66)
                .h(66)
                .when(cover.is_some() && crumbs.is_none(), |node| node.mt(-40))
                .cursor(Cursor::Pointer)
                .label("Change Icon")
                .child(look::icon(icon, &root, 60., look))
                .on_click(|this: &mut Page, _, cx| this.choose_icon(None, cx))
        });
        let below = match (self.editor, self.records) {
            (Some(editor), _) => {
                editor.update_if(cx, |editor, _| std::mem::replace(&mut editor.width, room) != room);
                view(&editor)
            }
            (_, Some(records)) => {
                records.update_if(cx, |records, _| records.fit(room));
                view(&records)
            }
            _ => col(),
        };
        let head = col()
            .w(room)
            .on_hover(|this: &mut Page, e, _| this.near = e.value > 0.)
            .child(crumbs)
            .child(icon)
            .child(self.draw_extras(look, &own))
            .child(self.draw_title(look, &own));
        let properties = self.draw_properties(look, room, cx);
        let backlinks = self.draw_backlinks(look, cx);
        // So that `see` knows where the text begins.
        let known = cx.rect("below").is_some();
        if !known {
            let me: Entity<Page> = cx.entity();
            cx.after(Duration::from_millis(40), &me, |this: &mut Page, cx| this.see(cx)).detach();
        }
        let content = col()
            .key("page")
            .scroll_y()
            .indicators()
            .size_full()
            .on_scroll(|this: &mut Page, _, cx| this.see(cx))
            .child(cover)
            .child(
                col()
                    .w_full()
                    .items_center()
                    .shrink(0.)
                    .child(col().w(room).pt(6).child(head).child(properties).child(col().h(10)).child(
                        col().key("below").w(room).child(below),
                    ).child(backlinks)),
            );
        stack().size_full().child(content).child(find).on_drop(|this: &mut Page, e, cx| {
            let files = (0..e.paths.len()).map(|index| PathBuf::from(&e.paths[index])).collect();
            if let Some(editor) = this.editor {
                editor.update(cx, |editor, cx| editor.add_files(files, cx));
            }
        })
    }
}
