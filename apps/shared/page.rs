//! One page: its cover, icon, title and properties, and below them its text or its records.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, CursorStyle, DispatchPhase, Div, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point, Render, ScrollHandle, SharedString, Task, Window, canvas, div, img, prelude::*,
    px, relative,
};
use quire_core::Color;
use quire_core::icon::Symbol;
use quire_core::store::Typeface;
use quire_core::system::MAC;

use crate::bounce::{Bounce, on_wheel};
use crate::controls::{button, scroll_bar_below};
use crate::cover;
use crate::editor::{Editor, EditorEvent};
use crate::field::{Field, FieldEvent};
use crate::float::{SurfaceAnchor, anchor, plate_on_picture};
use crate::icon_picker::{self, IconEvent, IconPicker, Kinds};
use crate::library::{Library, Reloaded};
use crate::line::{Face, Look};
use crate::menu::{Menu, MenuEntry, menu_on};
use crate::pictures;
use crate::records::{Records, RecordsEvent};
use crate::spelling::Mend;
use crate::theme::{self, SystemColor};

pub enum PageEvent {
    Open(String),
    Renamed,
}

#[derive(Clone)]
enum Cover {
    Color(Color),
    Choose,
    Move,
    Remove,
}

/// A cover that is being moved within its band.
struct Moving {
    /// How far along it is now, in percent, if it was ever moved.
    at: Option<f32>,
    /// Where the pointer took hold of it, and how far along it was then.
    held: Option<(Point<Pixels>, f32)>,
    /// How much of it does not fit into the band.
    rest: Rc<Cell<gpui::Size<Pixels>>>,
    focus: FocusHandle,
}

/// How tall a cover is, the part behind the toolbar of the Mac included.
const COVER: Pixels = px(if MAC { 210. } else { 190. });

pub struct PageView {
    library: Entity<Library>,
    pub id: String,
    title: Entity<Field>,
    editor: Option<Entity<Editor>>,
    records: Option<Entity<Records>>,
    /// The properties of a page that is in a database.
    properties: Option<Entity<Records>>,
    pub scroll: ScrollHandle,
    bounce: Bounce,
    /// Room for the toolbar, which the page scrolls under.
    pub top: Pixels,
    /// Beside another page, there may not be much room at the sides.
    pub narrow: bool,
    /// Whether it is the one with the buttons to close it, which the find bar goes below.
    pub beside: bool,
    /// Where the icon ends, or what else is above the title, from the top of the page. Known once it
    /// has been drawn.
    head_end: Rc<Cell<Option<Pixels>>>,
    icons: Option<IconPicker>,
    /// Where the icon is, or would be.
    icon_place: SurfaceAnchor,
    /// Ids, icons and titles of the pages that link here.
    backlinks: Vec<(String, Option<String>, SharedString)>,
    rename: Option<Task<()>>,
    moving: Option<Moving>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<PageEvent> for PageView {}

pub fn face(typeface: Typeface) -> Face {
    match typeface {
        Typeface::System => Face::System,
        Typeface::Serif => Face::Serif,
        Typeface::Mono => Face::Mono,
    }
}

/// An icon as its page has it: an emoji, a symbol, or a picture in the folder.
pub fn icon(icon: &str, root: &Path, size: Pixels) -> AnyElement {
    if icon.contains('/') {
        pictures::picture(root.join(icon))
            .size(size)
            .rounded(size * 0.18)
            .object_fit(ObjectFit::Cover)
            .into_any_element()
    } else if let Some(symbol) = Symbol::parse(icon) {
        theme::icon(symbol, size)
    } else {
        div()
            .text_size(size * 0.86)
            .line_height(size)
            .child(icon.to_owned())
            .into_any_element()
    }
}

/// The icon of a page in a list, or the symbol that stands for one.
pub fn small_icon(node: &quire_core::store::Node, root: &Path, size: Pixels) -> AnyElement {
    match &node.look.icon {
        Some(own) => icon(own, root, size),
        None => theme::symbol(
            if node.is_database() {
                "tablecells"
            } else {
                "doc.text"
            },
            size * 0.92,
            SystemColor::SecondaryLabel,
        ),
    }
}

impl PageView {
    pub fn new(
        library: Entity<Library>,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (title, is_database, database) = {
            let workspace = &library.read(cx).workspace;
            let node = workspace.node(id);
            let parent = node.and_then(|node| node.parent.clone());
            let within = parent.filter(|parent| {
                workspace
                    .node(parent)
                    .is_some_and(|parent| parent.is_database())
            });
            (
                node.map(|node| node.row.title.clone()).unwrap_or_default(),
                node.is_some_and(|node| node.is_database()),
                within,
            )
        };
        let field = cx.new(|cx| {
            Field::new(&title, Look::new(px(34.)), window, cx).spelled().placeholder(if is_database {
                "Untitled Database"
            } else {
                "Untitled"
            })
        });
        let shown_in = window.window_handle().window_id();
        let mut subscriptions = vec![
            cx.subscribe_in(&field, window, Self::title_event),
            cx.observe(&library, |page, _, cx| page.look_again(cx)),
            cx.subscribe(&library, |page, _, _: &Reloaded, cx| page.reload(cx)),
            cx.on_release(move |_, cx| pictures::leave(shown_in, cx)),
        ];
        let mut editor = None;
        let mut records = None;
        let mut scroll = ScrollHandle::new();
        if is_database {
            let view = cx.new(|cx| Records::new(library.clone(), id, id, None, window, cx));
            subscriptions.push(cx.subscribe(&view, Self::records_event));
            records = Some(view);
        } else {
            let view = cx.new(|cx| Editor::new(library.clone(), id, window, cx));
            scroll = view.read(cx).scroll.clone();
            subscriptions.push(cx.subscribe_in(
                &view,
                window,
                |page, _, event, window, cx| match event {
                    EditorEvent::Open(id) => cx.emit(PageEvent::Open(id.clone())),
                    EditorEvent::LeftTop => page.focus_title(window, cx),
                },
            ));
            editor = Some(view);
        }
        let properties = database.map(|database| {
            let view = cx.new(|cx| Records::for_row(library.clone(), &database, id, window, cx));
            subscriptions.push(cx.subscribe(&view, Self::records_event));
            view
        });
        let mut page = Self {
            library,
            id: id.to_owned(),
            title: field,
            editor,
            records,
            properties,
            scroll,
            bounce: Bounce::default(),
            top: px(if MAC { 52. } else { 16. }),
            narrow: false,
            beside: false,
            head_end: Rc::default(),
            icons: None,
            icon_place: SurfaceAnchor::new(),
            backlinks: Vec::new(),
            rename: None,
            moving: None,
            _subscriptions: subscriptions,
        };
        page.look_again(cx);
        page
    }

    fn records_event(&mut self, _: Entity<Records>, event: &RecordsEvent, cx: &mut Context<Self>) {
        if let RecordsEvent::Open(id) = event {
            cx.emit(PageEvent::Open(id.clone()));
        }
    }

    pub fn focus_title(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.title.focus_handle(cx), cx);
        self.title.update(cx, |title, cx| title.caret_to_end(cx));
    }

    /// For when nothing on the page has the keys, or what does has nothing to undo.
    pub fn undo(&self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(records) = &self.records {
            records.update(cx, |records, cx| records.undo(back, window, cx));
        }
    }

    pub fn find(&self, step: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| match step {
                Some(forward) => editor.find_step(forward, cx),
                None => editor.open_find(window, cx),
            });
        }
    }

    pub fn replace(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.open_replace(window, cx));
        }
    }

    pub fn next_misspelt(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.next_misspelt(window, cx));
        }
    }

    /// A new page starts at its title; one with something in it starts at its text.
    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.editor {
            Some(editor) if !self.title.read(cx).text().is_empty() => {
                editor.update(cx, |editor, cx| editor.focus_start(window, cx));
            }
            _ => self.focus_title(window, cx),
        }
    }

    fn look_again(&mut self, cx: &mut Context<Self>) {
        let workspace = &self.library.read(cx).workspace;
        self.backlinks = workspace
            .backlinks(&self.id)
            .into_iter()
            .map(|node| {
                let title = SharedString::from(node.title().to_owned());
                (node.row.id.clone(), node.look.icon.clone(), title)
            })
            .collect();
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let title = self
            .library
            .read(cx)
            .workspace
            .node(&self.id)
            .map(|node| node.row.title.clone());
        if let Some(title) = title
            && self.rename.is_none()
        {
            self.title.update(cx, |field, cx| field.set_text(&title, cx));
        }
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.reload(cx));
        }
    }

    /// Writes anything not written yet. To be called before the page is left.
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        self.save_title(cx);
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.save_now(cx));
        }
        for records in self.records.iter().chain(&self.properties) {
            records.update(cx, |records, cx| records.commit(cx));
        }
    }

    /// Another page has a new title, which links to it show.
    pub fn read_again(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| editor.reload(cx));
        }
    }

    fn save_title(&mut self, cx: &mut Context<Self>) {
        if self.rename.take().is_none() {
            return;
        }
        let title = self.title.read(cx).text().trim().to_owned();
        let id = self.id.clone();
        self.library.update(cx, |library, cx| {
            library.attempt("rename the page", cx, |workspace| {
                workspace.rename(&id, &title)
            });
        });
        cx.emit(PageEvent::Renamed);
    }

    fn title_event(
        &mut self,
        _: &Entity<Field>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Changed => {
                self.rename = Some(cx.spawn(async move |page, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(700))
                        .await;
                    page.update(cx, |page, cx| page.save_title(cx)).ok();
                }));
            }
            FieldEvent::Submitted => {
                self.save_title(cx);
                if let Some(editor) = &self.editor {
                    editor.update(cx, |editor, cx| editor.enter_from_title(window, cx));
                }
            }
            FieldEvent::Left(true) | FieldEvent::Tabbed(true) => {
                if let Some(editor) = &self.editor {
                    editor.update(cx, |editor, cx| editor.focus_start(window, cx));
                }
            }
            FieldEvent::Blurred => self.save_title(cx),
            _ => {}
        }
    }

    fn change_look(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut quire_core::store::Look),
    ) {
        let id = self.id.clone();
        self.library.update(cx, |library, cx| {
            library.attempt("save the page", cx, |workspace| {
                workspace.update(&id, |node| change(&mut node.look))
            });
        });
    }

    fn choose_picture(&mut self, cover: bool, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |page, cx| {
            let Some(paths) = crate::system::picked(asked, cx).await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            page.update(cx, |page, cx| {
                let kept = page.library.update(cx, |library, cx| {
                    library.attempt("copy the picture", cx, |workspace| workspace.attach(&path, &page.id))
                });
                if kept.is_some() {
                    page.change_look(cx, |look| {
                        if cover {
                            look.cover = kept;
                            look.cover_at = None;
                        } else {
                            look.icon = kept;
                        }
                    });
                }
            })
            .ok();
        })
        .detach();
    }

    /// Opens the icons to pick from beside the one there is now, which has to be seen for that.
    pub fn reveal_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll.set_offset(Default::default());
        cx.notify();
        // The first of these comes just before it is drawn there, and the second after that.
        cx.on_next_frame(window, |_, window, cx| {
            cx.on_next_frame(window, |page, window, cx| {
                if page.icons.is_none() {
                    page.toggle_icons(window, cx);
                }
            });
        });
    }

    fn toggle_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.icons.take().is_some() {
            return;
        }
        let node = self.library.read(cx).workspace.node(&self.id);
        let current = node.and_then(|node| node.look.icon.clone());
        let page = cx.weak_entity();
        let place = self.icon_place.clone();
        self.icons = icon_picker::open(&place, current, Kinds::All, window, cx, move |event, window, cx| {
            page.update(cx, |page, cx| page.icon_picked(event, window, cx)).ok();
        });
    }

    fn icon_picked(&mut self, event: &IconEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            IconEvent::Picked { icon, done } => {
                self.change_look(cx, |look| look.icon = Some(icon.clone()));
                if !done {
                    return;
                }
            }
            IconEvent::Picture => self.choose_picture(false, cx),
            IconEvent::Removed => self.change_look(cx, |look| look.icon = None),
            IconEvent::Closed | IconEvent::Left => {}
        }
        self.icons = None;
        if !matches!(event, IconEvent::Left) {
            self.focus_title(window, cx);
        }
        cx.notify();
    }

    fn cover_menu(&self, id: &'static str, child: AnyElement, cx: &Context<Self>) -> AnyElement {
        let current = self
            .library
            .read(cx)
            .workspace
            .node(&self.id)
            .and_then(|node| node.look.cover.clone());
        let covered = current.is_some();
        let pictured = current.is_some_and(|cover| !cover.starts_with("color:") && !cover.contains("://"));
        let menu = menu_on(
            id,
            child,
            move |_| {
                Menu::new()
                    .item("Choose Picture…", "photo", Cover::Choose)
                    .when(pictured, |menu| {
                        menu.item("Reposition", "arrow.up.and.down.and.arrow.left.and.right", Cover::Move)
                    })
                    .separator()
                    .each(Color::ALL, |menu, color| {
                        let entry = MenuEntry::item(color.label()).dot(theme::dot(color));
                        menu.entry(entry, Cover::Color(color))
                    })
                    .when(covered, |menu| {
                        menu.separator().item("Remove Cover", "trash", Cover::Remove)
                    })
            },
            cx.listener(|page, cover: &Cover, window, cx| match cover {
                Cover::Color(color) => {
                    let cover = format!("color:{}", color.name());
                    page.change_look(cx, |look| {
                        look.cover = Some(cover);
                        look.cover_at = None;
                    });
                }
                Cover::Choose => page.choose_picture(true, cx),
                Cover::Move => page.start_moving(window, cx),
                Cover::Remove => page.change_look(cx, |look| {
                    look.cover = None;
                    look.cover_at = None;
                }),
            }),
        );
        // A button opens its menu on any click, but a cover is easily clicked by accident.
        let menu = if covered { menu } else { menu.opens_on_click() };
        menu.into_any_element()
    }

    fn start_moving(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let node = self.library.read(cx).workspace.node(&self.id);
        let at = node.and_then(|node| node.look.cover_at).map(f32::from);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.moving = Some(Moving { at, held: None, rest: Rc::default(), focus });
        // All of it is to be seen for that.
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    fn stop_moving(&mut self, keep: bool, cx: &mut Context<Self>) {
        if let Some(moving) = self.moving.take().filter(|_| keep) {
            self.change_look(cx, |look| look.cover_at = moving.at.map(|at| at.round() as u8));
        }
        cx.notify();
    }

    /// The picture goes with the pointer, as far as there is more of it.
    fn move_cover(&mut self, to: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(moving) = &mut self.moving else {
            return;
        };
        let Some((from, at)) = moving.held else {
            return;
        };
        let rest = moving.rest.get();
        let (by, rest) = match rest.height > rest.width {
            true => (to.y - from.y, rest.height),
            false => (to.x - from.x, rest.width),
        };
        if rest > px(0.5) {
            moving.at = Some((at - by / rest * 100.).clamp(0., 100.));
            cx.notify();
        }
    }

    /// While it is held, the pointer can also be elsewhere in the window.
    fn follow_pointer(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let page = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let released = page.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        page.update(cx, |page, cx| page.move_cover(event.position, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        released.update(cx, |page, cx| {
                            if let Some(moving) = &mut page.moving {
                                moving.held = None;
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// The cover while it can be dragged, with what ends that.
    fn draw_moving(&self, band: Div, path: PathBuf, moving: &Moving, cx: &Context<Self>) -> AnyElement {
        let held = moving.held.is_some();
        let hint = div()
            .px_3()
            .py_1()
            .rounded(if MAC { px(12.) } else { theme::corner() })
            .bg(gpui::black().opacity(0.55))
            .text_size(px(12.))
            .text_color(gpui::white())
            .child("Drag the picture to move it");
        let cancel = button("cover-cancel", "Cancel")
            .on_click(cx.listener(|page, _, _, cx| page.stop_moving(false, cx)));
        let done = button("cover-done", "Done")
            .on_click(cx.listener(|page, _, _, cx| page.stop_moving(true, cx)));
        band.id("moving-cover")
            .relative()
            .track_focus(&moving.focus)
            .cursor(if held { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .child(cover::filling(path, moving.at, Default::default(), moving.rest.clone()))
            .children(held.then(|| self.follow_pointer(cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|page, event: &MouseDownEvent, window, cx| {
                    if let Some(moving) = &mut page.moving {
                        let at = moving.at.unwrap_or_else(|| cover::usual(moving.rest.get()));
                        moving.held = Some((event.position, at));
                        window.focus(&moving.focus, cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(|page, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => page.stop_moving(true, cx),
                    "escape" => page.stop_moving(false, cx),
                    _ => {}
                }
            }))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(12.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(hint)
                    .child(plate_on_picture().child(cancel).child(done)),
            )
            .into_any_element()
    }

    fn crumbs(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let workspace = &self.library.read(cx).workspace;
        let ancestors = workspace.ancestors(&self.id);
        if ancestors.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                // What is lit up under the pointer reaches out, so that the text is in line.
                .ml(px(-4.))
                .text_size(px(12.))
                .text_color(theme::secondary())
                .children(ancestors.into_iter().enumerate().map(|(index, node)| {
                    let id = node.row.id.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .id(("crumb", index))
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_1()
                                .rounded(theme::corner())
                                .cursor(CursorStyle::PointingHand)
                                .hover(|style| style.bg(theme::hover()))
                                .child(small_icon(node, workspace.root(), px(13.)))
                                .child(node.title().to_owned())
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(PageEvent::Open(id.clone()));
                                })),
                        )
                        .child(theme::symbol(
                            "chevron.right",
                            px(8.),
                            SystemColor::TertiaryLabel,
                        ))
                }))
                .into_any_element(),
        )
    }
}

/// Floats just below whatever it is put in, which has to be `relative`.
pub fn below(content: AnyElement) -> AnyElement {
    div()
        .absolute()
        .left_0()
        .top(relative(1.))
        .child(
            gpui::deferred(
                gpui::anchored()
                    .snap_to_window_with_margin(px(8.))
                    .child(div().pt_1().child(content)),
            )
            .with_priority(1),
        )
        .into_any_element()
}

impl PageView {
    fn has_cover(&self, cx: &gpui::App) -> bool {
        let node = self.library.read(cx).workspace.node(&self.id);
        node.is_some_and(|node| node.look.cover.is_some())
    }

    /// Whether the page has gone under the toolbar as far as the end of its cover or, if it has none,
    /// of its icon.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn is_text_under(&self, cx: &gpui::App) -> bool {
        let end = if self.has_cover(cx) { Some(COVER) } else { self.head_end.get() };
        end.is_some_and(|end| end + self.scroll.offset().y <= self.top)
    }

    /// Lies over what is above the title, to find out where it ends.
    fn measure_head(&self, moved: Pixels) -> impl IntoElement + use<> {
        let (head_end, scroll) = (self.head_end.clone(), self.scroll.clone());
        canvas(
            move |bounds, window, _| {
                let end = bounds.bottom() - scroll.bounds().top() - scroll.offset().y - moved;
                let end = end.round();
                if head_end.replace(Some(end)) != Some(end) {
                    // The toolbar's bar has been drawn already, without knowing.
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }
}

impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (look, root) = {
            let workspace = &self.library.read(cx).workspace;
            let look = workspace
                .node(&self.id)
                .map(|node| node.look.clone())
                .unwrap_or_default();
            (look, workspace.root().to_owned())
        };
        let size = if self.records.is_some() { 28. } else { 34. };
        let mut title = Look::new(px(size))
            .weight(FontWeight::BOLD)
            .face(face(look.typeface));
        title.line_height = px(size * 1.22);
        self.title.update(cx, |field, _| field.set_look(title));
        if let Some(editor) = &self.editor {
            let beside = self.beside;
            editor.update(cx, |editor, _| editor.find_below = px(match (MAC, beside) {
                (true, true) => 94.,
                (true, false) => 60.,
                (false, true) => 48.,
                (false, false) => 8.,
            }));
        }

        let wide = look.full_width || self.records.is_some();
        let stretch = self.bounce.stretch(self.scroll.bounds().size.height, window);
        // Pulled down, a cover grows, as there would be a gap above it.
        let (taller, moved) = match look.cover {
            Some(_) => (stretch.max(px(0.)), stretch.min(px(0.))),
            None => (px(0.), stretch),
        };
        let cover = look.cover.as_deref().map(|cover| {
            let band = div().flex_none().w_full().h(COVER + taller).overflow_hidden();
            let band = match cover.strip_prefix("color:").and_then(Color::parse) {
                Some(color) => band.bg(gpui::linear_gradient(
                    120.,
                    gpui::linear_color_stop(theme::ink(color).opacity(0.75), 0.),
                    gpui::linear_color_stop(theme::ink(color).opacity(0.3), 1.),
                )),
                None => {
                    let path = root.join(cover);
                    if let Some(moving) = &self.moving {
                        return self.draw_moving(band, path, moving, cx);
                    }
                    if cover.contains("://") {
                        band.child(img(cover.to_owned()).size_full().object_fit(ObjectFit::Cover))
                    } else {
                        let at = look.cover_at.map(f32::from);
                        band.child(cover::filling(path, at, Default::default(), Rc::default()))
                    }
                }
            };
            self.cover_menu("cover", band.into_any_element(), cx)
        });
        let has_cover = cover.is_some();
        let quiet = |name: &'static str, symbol: &'static str| {
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_1()
                .py(px(2.))
                .rounded(theme::corner())
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .text_size(px(12.))
                .text_color(theme::secondary())
                .child(theme::symbol(symbol, px(12.), SystemColor::SecondaryLabel))
                .child(name)
        };
        let extras = div()
            .id("extras")
            .flex()
            .gap_2()
            .h(px(24.))
            .ml(px(-4.))
            .invisible()
            .group_hover("head", |style| style.visible())
            .when(look.icon.is_none(), |row| {
                row.child(quiet("Add Icon", "face.smiling").id("add-icon").on_click(
                    cx.listener(|page, _, window, cx| page.toggle_icons(window, cx)),
                ))
            })
            .when(!has_cover, |row| {
                // Only what has an id is drawn again when the pointer comes over it.
                let button = quiet("Add Cover", "photo").id("cover-button").into_any_element();
                row.child(self.cover_menu("add-cover", button, cx))
            });
        let (asked, mended) = (self.title.clone(), self.title.clone());
        let title = menu_on(
            "title-menu",
            self.title.clone(),
            move |cx| asked.read(cx).spelling_menu(),
            move |mend: &Mend, _, cx| mended.update(cx, |title, cx| title.mend(mend, cx)),
        );
        let measure = self.measure_head(moved);
        let (on_icon, on_row) = match look.icon {
            // Only the Mac has a toolbar that the page scrolls under.
            _ if !MAC => (None, None),
            Some(_) => (Some(measure), None),
            None => (None, Some(measure)),
        };
        let shown = look.icon.as_deref().map(|own| {
            div()
                .id("page-icon")
                .relative()
                .children(on_icon)
                .w(px(64.))
                .when(has_cover, |icon| icon.mt(px(-52.)))
                .cursor(CursorStyle::PointingHand)
                .child(anchor(&self.icon_place, icon(own, &root, px(60.))))
                .on_click(cx.listener(|page, _, window, cx| page.toggle_icons(window, cx)))
        });
        // The button is not drawn until the pointer comes near, so this lies where it is.
        let place = look.icon.is_none().then(|| {
            let place = anchor(&self.icon_place, div().size_full());
            div().absolute().left_0().bottom_0().w(px(80.)).h(px(24.)).child(place)
        });
        let path = self.crumbs(cx);
        // An icon reaches up into the cover, over where the path would be. The path goes below it
        // then, in place of the buttons, as there is nothing left to add.
        let (above, extras) = if has_cover && shown.is_some() && path.is_some() {
            let row = div().id("extras").flex().items_center().h(px(24.));
            (None, row.children(path))
        } else {
            (path, extras)
        };
        let head = div()
            .group("head")
            .flex()
            .flex_col()
            .gap_1()
            .pt(px(if has_cover { 14. } else { 8. }))
            .children(above)
            .child(
                div()
                    .relative()
                    .children(on_row)
                    .children(place)
                    .children(shown)
                    .child(extras),
            )
            .child(title)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let links = (!self.backlinks.is_empty()).then(|| {
            div()
                .mt_4()
                .pt_3()
                .pb_12()
                .border_t_1()
                .border_color(theme::separator())
                .text_size(px(13.))
                .child(
                    div()
                        .pb_1()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::secondary())
                        .child("Linked From"),
                )
                .children(
                    self.backlinks
                        .iter()
                        .enumerate()
                        .map(|(index, (id, own, title))| {
                            let id = id.clone();
                            div()
                                .id(("backlink", index))
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_1()
                                .py(px(3.))
                                .rounded(theme::corner())
                                .cursor(CursorStyle::PointingHand)
                                .hover(|style| style.bg(theme::hover()))
                                .text_color(theme::label())
                                .child(match own {
                                    Some(own) => icon(own, &root, px(14.)),
                                    None => theme::symbol(
                                        "arrow.turn.down.right",
                                        px(12.),
                                        SystemColor::SecondaryLabel,
                                    ),
                                })
                                .child(title.clone())
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(PageEvent::Open(id.clone()));
                                }))
                        }),
                )
        });
        let side = px(match self.narrow {
            _ if self.records.is_some() => 32.,
            // The handles of the blocks still have to fit.
            true => 48.,
            false => 72.,
        });
        let column = div()
            .relative()
            .top(moved)
            .w_full()
            .when(!wide, |column| column.max_w(px(860.)))
            .mx_auto()
            .px(side)
            .flex()
            .flex_col()
            .flex_1()
            .gap_2()
            .child(head)
            .children(self.properties.clone())
            .children(self.records.clone())
            .children(self.editor.clone())
            .children(links);
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("page-scroll")
                    .size_full()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    // Otherwise a swipe across a table would move the page as well.
                    .restrict_scroll_to_axis()
                    .track_scroll(&self.scroll)
                    .on_mouse_down(MouseButton::Left, cx.listener(|page, event, window, cx| {
                        if let Some(editor) = &page.editor {
                            editor.update(cx, |editor, cx| editor.press_beside(event, window, cx));
                        }
                        if let Some(records) = &page.records {
                            records.update(cx, |records, cx| records.press_beside(event, window, cx));
                        }
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|page, _, window, cx| {
                        if let Some(editor) = &page.editor {
                            editor.update(cx, |editor, cx| editor.released(window, cx));
                        }
                    }))
                    .when(!has_cover, |page| page.pt(self.top))
                    .map(|page| {
                        on_wheel(page, cx.listener(|view, event, _, cx| {
                            if view.bounce.wheel(event, &view.scroll) {
                                cx.notify();
                            }
                        }))
                    })
                    .children(cover.map(|cover| div().relative().top(moved).flex_none().child(cover)))
                    .child(column),
            )
            .child(scroll_bar_below("page-bar", &self.scroll, self.top))
    }
}
