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
use crate::{finding, scroll_bar, shell};

const COVER: f32 = 210.;
const WIDTH: f32 = 860.;
/// How far down the title of a page begins, and that of one with an icon.
const HEAD: f32 = 36.;
/// How far something has to be scrolled before the text is drawn for there.
const STEP: f32 = 300.;
/// The height of a line of a title, in parts of its size.
const TITLE: f32 = 1.22;

pub struct Page {
    library: Entity<Library>,
    id: String,
    pub title: String,
    saved: String,
    /// What it could not be called, which has been told.
    failed: Option<String>,
    editor: Option<Entity<Editor>>,
    records: Option<Entity<Records>>,
    room: (f32, f32),
    save: Option<Timer>,
    /// Whether the pointer is at the top, where more can be added.
    near: bool,
    /// The picture at the top while it can be dragged.
    moving: Option<Moving>,
}

/// Another part of a picture is chosen to be seen.
struct Moving {
    /// How far along what does not fit it is, as a percentage.
    at: Option<f32>,
    /// Where the pointer took hold of it, and what `at` was then.
    held: Option<(Point, f32)>,
}

/// Where a picture is that nobody has moved: a tall one from its top, a wide one from its middle.
fn usual(over: (f32, f32)) -> f32 {
    if over.1 > over.0 { 0. } else { 50. }
}

/// How many rows the title takes up, as Down only leaves it from the last.
fn title_rows() -> usize {
    shell::ask_now(|_, cx| cx.anchor("title").map_or(1, |title| (title.h / (28. * TITLE)).floor() as usize)).unwrap_or(1)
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
            failed: None,
            title,
            editor,
            records,
            room: (0., 0.),
            save: None,
            near: false,
            moving: None,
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
        let again = self.failed.as_ref() == Some(&self.title);
        let (id, title) = (self.id.clone(), self.title.trim().to_owned());
        let done = self.library.update(cx, |library, _| {
            library.attempt_again(again, "rename the page", |workspace| workspace.rename(&id, &title))
        });
        // A name that the file cannot have stays here, for when it can.
        match done {
            Some(_) => (self.saved, self.failed) = (self.title.clone(), None),
            None => self.failed = Some(self.title.clone()),
        }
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
        let own = self.library.read(cx).workspace.node(&self.id).and_then(|node| node.look.cover.clone());
        let covered = own.is_some();
        let pictured = own.is_some_and(|cover| !cover.starts_with("color:") && !cover.contains("://"));
        let mut menu = Menu::new("")
            .action("Choose Picture…", |_: &mut Page, _, cx| {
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
            .icon("photo");
        if pictured {
            menu = menu
                .action("Reposition", |this: &mut Page, _, cx| {
                    let node = this.library.read(cx).workspace.node(&this.id);
                    let at = node.and_then(|node| node.look.cover_at).map(f32::from);
                    this.moving = Some(Moving { at, held: None });
                    // All of it is to be seen for that.
                    cx.scroll_to("page", pt(0., 0.), false);
                    cx.focus("cover");
                })
                .icon("arrow.up.and.down.and.arrow.left.and.right");
        }
        menu = menu.separator();
        for color in Ink::ALL {
            menu = menu
                .action(color.label(), move |this: &mut Page, _, cx| {
                    let cover = Some(format!("color:{}", color.name()));
                    this.change_look(cx, |look| (look.cover, look.cover_at) = (cover, None));
                })
                .icon_pixels(&look::dot(color));
        }
        if covered {
            menu = menu
                .separator()
                .action("Remove Cover", |this: &mut Page, _, cx| {
                    this.change_look(cx, |look| (look.cover, look.cover_at) = (None, None));
                })
                .icon("trash");
        }
        cx.context_menu(menu);
    }

    fn stop_moving(&mut self, keep: bool, cx: &mut Cx) {
        if let Some(moving) = self.moving.take().filter(|_| keep) {
            self.change_look(cx, |look| look.cover_at = moving.at.map(|at| at.round() as u8));
        }
    }

    fn draw_cover(&self, look: Look, own: &PageLook, cx: &mut Cx) -> Option<Node> {
        let cover = own.cover.as_ref()?;
        let root = self.library.read(cx).workspace.root().to_owned();
        // Pulled down, a cover grows, as there would be a gap above it.
        let more = (-cx.scroll("page").offset.y).max(0.);
        let tall = COVER + more;
        let band = stack().w_full().h(COVER).shrink(0.);
        let whole = || stack().absolute().left(0).right(0).top(-more).h(tall).clip();
        if let Some(color) = cover.strip_prefix("color:").and_then(Ink::parse) {
            let ink = look.ink(color);
            let shape = whole().bg_gradient(Gradient::linear(120., &[(0., ink.alpha(0.75)), (1., ink.alpha(0.3))]));
            return Some(band.child(shape).on_right_click(|this: &mut Page, _, cx| this.cover_menu(cx)));
        }
        if cover.contains("://") {
            let shape = whole().bg(look.inset());
            return Some(band.child(shape).on_right_click(|this: &mut Page, _, cx| this.cover_menu(cx)));
        }
        // As wide as the page, or as tall as the band, and moved to the part that is to be seen.
        let file = root.join(cover);
        let (w, h) = image_size(&file.to_string_lossy()).unwrap_or((16, 9));
        let ratio = w as f32 / h.max(1) as f32;
        let (width, height) = match self.room.0 / ratio > tall {
            true => (self.room.0, self.room.0 / ratio),
            false => (tall * ratio, tall),
        };
        let over = (width - self.room.0, height - tall);
        let at = self.moving.as_ref().map_or(own.cover_at.map(f32::from), |moving| moving.at);
        let share = at.unwrap_or_else(|| usual(over)) / 100.;
        let picture = image(file.as_path()).w(width).h(height).absolute().left(-over.0 * share).top(-over.1 * share);
        let shape = whole().child(picture);
        let Some(moving) = &self.moving else {
            return Some(band.child(shape).on_right_click(|this: &mut Page, _, cx| this.cover_menu(cx)));
        };
        let hint = row().h(26).px(12).items_center().rounded(12).bg(Color::BLACK.alpha(0.55)).child(
            text("Drag the picture to move it").size(12).color(Color::WHITE),
        );
        let ends = row()
            .absolute()
            .left(0)
            .right(0)
            .bottom(12)
            .px(16)
            .gap(8)
            .items_center()
            .justify_end()
            .child(hint)
            .child(
                native::button("Cancel")
                    .key("cover-cancel")
                    .on_change(|this: &mut Page, _, cx| this.stop_moving(false, cx)),
            )
            .child(
                native::button("Done")
                    .key("cover-done")
                    .on_change(|this: &mut Page, _, cx| this.stop_moving(true, cx)),
            );
        let shape = shape
            .key("cover")
            .cursor(if moving.held.is_some() { Cursor::Grabbing } else { Cursor::Grab })
            .on_key("enter", |this: &mut Page, _, cx| this.stop_moving(true, cx))
            .on_key("escape", |this: &mut Page, _, cx| this.stop_moving(false, cx))
            // The picture goes with the pointer, as far as there is more of it.
            .on_drag(move |this: &mut Page, e, _| {
                let Some(moving) = &mut this.moving else {
                    return;
                };
                match (e.phase, moving.held) {
                    (Phase::Began, _) => {
                        moving.held = Some((e.window_pos, moving.at.unwrap_or_else(|| usual(over))));
                    }
                    (Phase::Changed, Some((from, at))) => {
                        let (by, rest) = match over.1 > over.0 {
                            true => (e.window_pos.y - from.y, over.1),
                            false => (e.window_pos.x - from.x, over.0),
                        };
                        if rest > 0.5 {
                            moving.at = Some((at - by / rest * 100.).clamp(0., 100.));
                        }
                    }
                    _ => moving.held = None,
                }
            });
        Some(band.child(shape).child(ends))
    }

    fn draw_title(&self, look: Look, own: &PageLook) -> Node {
        let database = self.records.is_some();
        let size = if database { 28. } else { 34. };
        let hint = if database { "Untitled Database" } else { "Untitled" };
        // A field does not grow by itself. The same words, which are not to be seen, make room for it.
        let words = if self.title.is_empty() { hint } else { &self.title };
        let room = text(words)
            .size(size)
            .weight(700)
            .font(look::font(own.typeface))
            .line_height(TITLE)
            .color(Color::TRANSPARENT)
            .w_full()
            .passthrough()
            .ax_hidden();
        let field = editor(&self.title)
            .key("title")
            .placeholder(hint)
            .size(size)
            .weight(700)
            .font(look::font(own.typeface))
            .line_height(TITLE)
            .color(look.label())
            .absolute()
            .left(0)
            .right(0)
            .top(0)
            .bottom(0)
            .on_change(|this: &mut Page, e, cx| {
                // What is pasted may have several lines, but a name has one.
                this.title = e.text.replace(['\n', '\r'], " ");
                let me: Entity<Page> = cx.entity();
                this.save = Some(cx.after(Duration::from_millis(700), &me, |this: &mut Page, cx| this.save_title(cx)));
            })
            .on_blur(|this: &mut Page, _, cx| this.save_title(cx))
            .edit_command(|text, selection, command| {
                let start: fn(&mut Editor, &mut Cx) = match command {
                    // It would start another line in here.
                    "insertNewline:" => Editor::enter_from_title,
                    "insertTab:" => Editor::start,
                    "moveDown:" if selection.end == text.len() || title_rows() < 2 => Editor::start,
                    _ => return None,
                };
                // The field is still at work while it asks, so it can only be left afterwards.
                coffee::post(move |_| shell::later(move |shell, cx| shell.leave_title(start, cx)));
                Some(TextEdit { range: selection.end..selection.end, replacement: String::new(), selection })
            });
        stack().w_full().min_h((size * TITLE).ceil()).child(room).child(field)
    }

    /// Goes on writing below the title.
    pub fn leave_title(&mut self, start: fn(&mut Editor, &mut Cx), cx: &mut Cx) {
        cx.blur();
        self.save_title(cx);
        if let Some(editor) = self.editor {
            editor.update(cx, start);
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
            .px(4)
            .h(20)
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
        row().h(24).ml(-4).gap(8).children(self.near.then_some([icon, cover]).into_iter().flatten().flatten())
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
        let mut path = row().h(19).gap(4).ml(-4).items_center();
        for node in above {
            let to = node.row.id.clone();
            path = path.child(
                button(
                    row()
                        .gap(4)
                        .items_center()
                        .child(look::page_icon(node, workspace.root(), 13., look))
                        .child(text(node.title()).size(12).color(look.secondary()).lines(1)),
                )
                .px(4)
                .h(19)
                .rounded(6)
                .on_click(move |_: &mut Page, _, _| shell::open(to.clone())),
            ).child(symbol("chevron.right").size(8).color(look.tertiary()));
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
            let icon = match &node.look.icon {
                Some(own) => look::icon(own, workspace.root(), 14., look),
                None => symbol("arrow.turn.down.right").size(12).color(look.secondary()),
            };
            row()
                .h(27)
                .px(4)
                .gap(8)
                .rounded(6)
                .items_center()
                .cursor(Cursor::Pointer)
                .hover(move |node| node.bg(look.hover()))
                .child(icon)
                .child(text(node.title()).size(13).color(look.label()).truncate())
                .on_click(move |_: &mut Page, _, _| shell::open(to.clone()))
        });
        let head = text("Linked From").size(11).weight(600).color(look.secondary()).pb(4);
        Some(col().mt(16).pt(12).pb(48).border_t(1, look.line()).child(head).children(rows))
    }

    /// The bar for finding words in the page.
    fn see(&mut self, cx: &mut Cx) {
        let Some(below) = cx.rect("below") else {
            return;
        };
        let scroll = cx.scroll("page");
        let top = ((scroll.offset.y - below.y) / STEP).floor() * STEP;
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
        let side = if self.records.is_some() { 32. } else if self.room.0 < 560. { 48. } else { 72. };
        let column = if wide { self.room.0 } else { self.room.0.min(WIDTH) };
        let room = (column - 2. * side).max(200.);
        let cover = self.draw_cover(look, &own, cx);
        let (crumbs, find) = (self.draw_crumbs(look, cx), self.editor.and_then(|editor| finding::draw(editor, self.room.0, look, cx)));
        let icon = own.icon.as_ref().map(|icon| {
            let root = self.library.read(cx).workspace.root().to_owned();
            col()
                .key("icon-place")
                .w(64)
                .h(60)
                .when(cover.is_some(), |node| node.mt(-52))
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
        // An icon reaches up into the cover, over where the path would be, which then goes below it. There is
        // nothing left to add there.
        let (path, extras) = match crumbs {
            Some(crumbs) if cover.is_some() && icon.is_some() => (None, row().h(24).items_center().child(crumbs)),
            crumbs => (crumbs, self.draw_extras(look, &own)),
        };
        let covered = cover.is_some();
        // From here on the page is under the toolbar so far that it could not be read.
        let end = match (covered, icon.is_some()) {
            (true, _) => COVER - shell::top(),
            (_, true) => 68.,
            _ => HEAD,
        };
        let head = col()
            .w(room)
            .gap(4)
            .pt(if covered { 14. } else { 8. })
            .on_hover(|this: &mut Page, e, _| this.near = e.value > 0.)
            .child(path)
            .child(col().w(room).child(icon).child(extras))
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
            .size_full()
            .on_scroll(move |this: &mut Page, _, cx| {
                this.see(cx);
                scroll_bar::follow_page(cx);
                shell::scrolled(end, cx);
            })
            .on_press(|this: &mut Page, e, cx| {
                if let Some(editor) = this.editor {
                    editor.update(cx, |editor, cx| editor.press_beside(e.window_pos, cx));
                }
            })
            .on_drag(|this: &mut Page, e, cx| {
                if let Some(editor) = this.editor {
                    editor.update(cx, |editor, cx| editor.drag_band(e, cx));
                }
            })
            .on_click(|this: &mut Page, _, cx| {
                if let Some(editor) = this.editor {
                    editor.update(cx, Editor::release_band);
                }
            })
            .when(!covered, |node| node.pt(shell::top()))
            .child(cover)
            .child(
                col()
                    .w_full()
                    .items_center()
                    .shrink(0.)
                    .child(col().w(room).gap(8).child(head).child(properties).child(
                        col().key("below").w(room).child(below),
                    ).child(backlinks)),
            );
        let bar = scroll_bar::beside_page(cx);
        stack().size_full().child(content).child(bar).child(find).on_drop(|this: &mut Page, e, cx| {
            let files = (0..e.paths.len()).map(|index| PathBuf::from(&e.paths[index])).collect();
            if let Some(editor) = this.editor {
                editor.update(cx, |editor, cx| editor.add_files(files, cx));
            }
        })
    }
}
