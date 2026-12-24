//! One page: its cover, icon, title and properties, and below them its text or its records.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, CursorStyle, Entity, EventEmitter, Focusable, FontWeight, MouseButton,
    ObjectFit, Pixels, Render, ScrollHandle, SharedString, Task, Window, canvas, div, img, prelude::*,
    px, relative,
};
use native_gpui::tokens::SystemColor;
use native_gpui::{MenuEntry, native_scroll_bars};
use quire_core::Color;
use quire_core::store::Typeface;

use crate::bounce::Bounce;
use crate::editor::{Editor, EditorEvent, panel};
use crate::field::{Field, FieldEvent};
use crate::icons;
use crate::library::{Library, Reloaded};
use crate::line::{Face, Look};
use crate::menu::{Menu, menu_on, title_case};
use crate::records::{Records, RecordsEvent};
use crate::theme;

pub enum PageEvent {
    Open(String),
}

#[derive(Clone)]
enum Cover {
    Color(Color),
    Choose,
    Remove,
}

/// How tall a cover is, the part behind the toolbar included.
const COVER: Pixels = px(210.);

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
    /// Where the icon ends, or what else is above the title, from the top of the page. Known once it
    /// has been drawn.
    head_end: Rc<Cell<Option<Pixels>>>,
    icons: Option<(Entity<Field>, gpui::Subscription)>,
    /// Ids, icons and titles of the pages that link here.
    backlinks: Vec<(String, Option<String>, SharedString)>,
    rename: Option<Task<()>>,
    _subscriptions: Vec<gpui::Subscription>,
}

impl EventEmitter<PageEvent> for PageView {}

fn face(typeface: Typeface) -> Face {
    match typeface {
        Typeface::System => Face::System,
        Typeface::Serif => Face::Serif,
        Typeface::Mono => Face::Mono,
    }
}

/// An icon as its page has it: an emoji, or a picture in the folder.
pub fn icon(icon: &str, root: &Path, size: Pixels) -> AnyElement {
    if icon.contains('/') {
        img(root.join(icon))
            .size(size)
            .rounded(size * 0.18)
            .object_fit(ObjectFit::Cover)
            .into_any_element()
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
            Field::new(&title, Look::new(px(34.)), window, cx).placeholder(if is_database {
                "Untitled Database"
            } else {
                "Untitled"
            })
        });
        let mut subscriptions = vec![
            cx.subscribe_in(&field, window, Self::title_event),
            cx.observe(&library, |page, _, cx| page.look_again(cx)),
            cx.subscribe(&library, |page, _, _: &Reloaded, cx| page.reload(cx)),
        ];
        let mut editor = None;
        let mut records = None;
        let mut scroll = ScrollHandle::new();
        if is_database {
            let view = cx.new(|cx| Records::new(library.clone(), id, None, window, cx));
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
            top: px(52.),
            head_end: Rc::default(),
            icons: None,
            backlinks: Vec::new(),
            rename: None,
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

    pub fn find(&self, step: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            editor.update(cx, |editor, cx| match step {
                Some(forward) => editor.find_step(forward, cx),
                None => editor.open_find(window, cx),
            });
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
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            page.update(cx, |page, cx| {
                let kept = page.library.update(cx, |library, cx| {
                    library.attempt("copy the picture", cx, |workspace| workspace.attach(&path))
                });
                if kept.is_some() {
                    page.change_look(cx, |look| {
                        if cover {
                            look.cover = kept;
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

    pub fn open_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            Field::new("", Look::new(px(13.)), window, cx)
                .single()
                .placeholder("Search, or paste an emoji")
        });
        let events = cx.subscribe_in(&field, window, |page, field, event, window, cx| {
            match event {
                FieldEvent::Changed => return cx.notify(),
                FieldEvent::Submitted => {
                    let typed = field.read(cx).text().trim().to_owned();
                    if !typed.is_empty() {
                        // Nothing to pick leaves it open, to search for something else.
                        let Some(icon) = icons::find(&typed).first().copied() else {
                            return;
                        };
                        page.change_look(cx, |look| look.icon = Some(icon.to_owned()));
                    }
                    page.icons = None;
                }
                FieldEvent::Cancelled => page.icons = None,
                _ => return,
            }
            page.focus_title(window, cx);
            cx.notify();
        });
        window.focus(&field.focus_handle(cx), cx);
        self.icons = Some((field, events));
        cx.notify();
    }

    fn draw_icons(&self, field: &Entity<Field>, cx: &mut Context<Self>) -> AnyElement {
        let typed = field.read(cx).text().trim().to_owned();
        let found = icons::find(&typed);
        let none = found.is_empty();
        let button = |id: &'static str, title: &'static str| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .text_color(theme::accent())
                .hover(|style| style.bg(theme::hover()))
                .child(title)
        };
        let content = panel()
            .w(px(332.))
            .p_2()
            .on_mouse_down_out(cx.listener(|page, _, _, cx| {
                page.icons = None;
                cx.notify();
            }))
            .child(
                div()
                    .px_2()
                    .py_1()
                    .mb_1()
                    .rounded_md()
                    .bg(theme::inset())
                    .child(field.clone()),
            )
            .child(
                div()
                    .id("icons")
                    .flex()
                    .flex_wrap()
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .when(none, |list| {
                        list.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_color(theme::secondary())
                                .child("No emoji found"),
                        )
                    })
                    .children(found.into_iter().enumerate().map(|(index, emoji)| {
                        div()
                            .id(("icon", index))
                            .size(px(31.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .cursor(CursorStyle::PointingHand)
                            .hover(|style| style.bg(theme::hover()))
                            // The one that Return picks.
                            .when(index == 0 && !typed.is_empty(), |icon| icon.bg(theme::hover()))
                            .text_size(px(19.))
                            .child(emoji)
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.icons = None;
                                page.change_look(cx, |look| look.icon = Some(emoji.to_owned()));
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pt_1()
                    .child(
                        button("picture", "Choose Picture…").on_click(cx.listener(
                            |page, _, _, cx| {
                                page.icons = None;
                                page.choose_picture(false, cx);
                            },
                        )),
                    )
                    .child(button("remove", "Remove").on_click(cx.listener(|page, _, _, cx| {
                        page.icons = None;
                        page.change_look(cx, |look| look.icon = None);
                    }))),
            );
        below(content.into_any_element())
    }

    fn cover_menu(&self, id: &'static str, child: AnyElement, cx: &Context<Self>) -> AnyElement {
        let current = self
            .library
            .read(cx)
            .workspace
            .node(&self.id)
            .and_then(|node| node.look.cover.clone());
        let covered = current.is_some();
        let menu = menu_on(
            id,
            child,
            move |_| {
                Menu::new()
                    .item("Choose Picture…", "photo", Cover::Choose)
                    .separator()
                    .each(Color::ALL, |menu, color| {
                        let entry = MenuEntry::item(title_case(color.name())).dot(theme::dot(color));
                        menu.entry(entry, Cover::Color(color))
                    })
                    .when(current.is_some(), |menu| {
                        menu.separator().item("Remove Cover", "trash", Cover::Remove)
                    })
            },
            cx.listener(|page, cover: &Cover, _, cx| match cover {
                Cover::Color(color) => {
                    let cover = format!("color:{}", color.name());
                    page.change_look(cx, |look| look.cover = Some(cover));
                }
                Cover::Choose => page.choose_picture(true, cx),
                Cover::Remove => page.change_look(cx, |look| look.cover = None),
            }),
        );
        // A button opens its menu on any click, but a cover is easily clicked by accident.
        let menu = if covered { menu } else { menu.opens_on_click() };
        menu.into_any_element()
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
                                .rounded_md()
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

    /// Whether the cover still reaches behind the toolbar.
    pub fn covers_top(&self, cx: &gpui::App) -> bool {
        self.has_cover(cx) && !self.is_text_under(cx)
    }

    /// Whether the page has gone under the toolbar as far as the end of its cover or, if it has none,
    /// of its icon.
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
                None => band.child(
                    img(root.join(cover))
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                ),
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
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                .text_size(px(12.))
                .text_color(theme::secondary())
                .child(theme::symbol(symbol, px(12.), SystemColor::SecondaryLabel))
                .child(name)
        };
        let extras = div()
            .flex()
            .gap_2()
            .h(px(24.))
            .ml(px(-4.))
            .invisible()
            .group_hover("head", |style| style.visible())
            .when(look.icon.is_none(), |row| {
                row.child(quiet("Add Icon", "face.smiling").id("add-icon").on_click(
                    cx.listener(|page, _, window, cx| page.open_icons(window, cx)),
                ))
            })
            .when(!has_cover, |row| {
                let button = quiet("Add Cover", "photo").into_any_element();
                row.child(self.cover_menu("add-cover", button, cx))
            });
        let measure = self.measure_head(moved);
        let (on_icon, on_row) = match look.icon {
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
                .child(icon(own, &root, px(60.)))
                .on_click(cx.listener(|page, _, window, cx| page.open_icons(window, cx)))
        });
        let icons = self
            .icons
            .as_ref()
            .map(|(field, _)| field.clone())
            .map(|field| self.draw_icons(&field, cx));
        let path = self.crumbs(cx);
        // An icon reaches up into the cover, over where the path would be. The path goes below it
        // then, in place of the buttons, as there is nothing left to add.
        let (above, extras) = if has_cover && shown.is_some() && path.is_some() {
            let row = div().flex().items_center().h(px(24.)).ml(px(-4.));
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
                    .children(shown)
                    .child(extras)
                    .children(icons),
            )
            .child(self.title.clone())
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
                                .rounded_md()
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
        let side = px(if self.records.is_some() { 32. } else { 72. });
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
                    .when(!has_cover, |page| page.pt(self.top))
                    .on_scroll_wheel(cx.listener(|page, event, _, cx| {
                        if page.bounce.wheel(event, &page.scroll) {
                            cx.notify();
                        }
                    }))
                    .children(cover.map(|cover| div().relative().top(moved).flex_none().child(cover)))
                    .child(column),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    // Behind the toolbar, AppKit would lay a strip over the page for them.
                    .top(self.top)
                    .child(native_scroll_bars("page-bars").vertical(&self.scroll)),
            )
    }
}
