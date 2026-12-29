//! The search bar of a page, and the field that the address of a link is typed into. On the Mac there is
//! another file for this, as the fields are of AppKit there.

use std::ops::Range;

use gpui::{div, point, prelude::*, px, AnyElement, App, Context, Entity, Focusable, Window};
use quire_core::edit::{Found, Selection};
use quire_core::BlockId;

use crate::controls::{button, field_look, text_box, tool};
use crate::editor::{floating, panel, Editor};
use crate::field::{Field, FieldEvent};
use crate::keys::hint;
use crate::{style_bar, theme};

/// Looking for words on the page.
pub struct Finding {
    pub typed: String,
    pub hits: Vec<Found>,
    pub at: usize,
    pub field: Entity<Field>,
    /// What is to be there instead, once that was asked for.
    pub new: Option<Entity<Field>>,
    pub _typed: Vec<gpui::Subscription>,
}

impl Finding {
    pub fn instead(&self, cx: &App) -> String {
        self.new
            .as_ref()
            .map(|new| new.read(cx).text().to_owned())
            .unwrap_or_default()
    }

    /// Whether what is selected was so before this was asked for. The fields have the focus here, and then nothing
    /// of the page counts as selected.
    pub fn is_over(&self, _: Selection) -> bool {
        false
    }
}

/// The small bar where a link's address is typed.
pub struct LinkBar {
    pub range: Range<usize>,
    pub block: BlockId,
    pub field: Entity<Field>,
    pub _typed: gpui::Subscription,
}

impl LinkBar {
    pub fn new(
        range: Range<usize>,
        block: BlockId,
        address: String,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Self {
        let field = cx.new(|cx| {
            Field::new(&address, field_look(), window, cx)
                .placeholder("Paste or type a link")
                .single()
        });
        field.update(cx, |field, cx| field.select_all(cx));
        let typed = cx.subscribe_in(
            &field,
            window,
            |editor, field, event, window, cx| match event {
                FieldEvent::Submitted => {
                    let address = field.read(cx).text().to_owned();
                    editor.finish_link(&address, window, cx);
                }
                FieldEvent::Cancelled => {
                    editor.leave_link(window, cx);
                }
                // Tab has nowhere to go from here.
                _ => {}
            },
        );
        window.focus(&field.focus_handle(cx), cx);
        Self {
            range,
            block,
            field,
            _typed: typed,
        }
    }

    pub fn has_keys(&self, window: &Window, cx: &App) -> bool {
        self.field.focus_handle(cx).is_focused(window)
    }
}

impl Editor {
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.finding.is_none() {
            let look = field_look();
            let field = cx.new(|cx| {
                Field::new("", look, window, cx)
                    .placeholder("Find on this page")
                    .single()
            });
            let typed =
                cx.subscribe_in(
                    &field,
                    window,
                    |editor, field, event, window, cx| match event {
                        FieldEvent::Changed => {
                            if let Some(finding) = &mut editor.finding {
                                finding.typed = field.read(cx).text().to_owned();
                            }
                            editor.find(cx);
                        }
                        FieldEvent::Submitted => editor.find_step(!window.modifiers().shift, cx),
                        FieldEvent::Left(down) => editor.find_step(*down, cx),
                        FieldEvent::Cancelled => editor.close_find(window, cx),
                        FieldEvent::Tabbed(_) => {
                            if let Some(new) = editor
                                .finding
                                .as_ref()
                                .and_then(|finding| finding.new.as_ref())
                            {
                                window.focus(&new.focus_handle(cx), cx);
                            }
                        }
                        FieldEvent::Blurred => {}
                    },
                );
            self.finding = Some(Finding {
                typed: String::new(),
                hits: Vec::new(),
                at: 0,
                field,
                new: None,
                _typed: vec![typed],
            });
        }
        if let Some(finding) = &self.finding {
            finding.field.update(cx, |field, cx| field.select_all(cx));
            window.focus(&finding.field.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Shows or hides where to type what is to be put in place of what is found.
    pub fn show_replace(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finding) = &mut self.finding else {
            return;
        };
        if !on {
            finding.new = None;
            window.focus(&finding.field.focus_handle(cx), cx);
        } else if finding.new.is_none() {
            let new = cx.new(|cx| {
                Field::new("", field_look(), window, cx)
                    .placeholder("Replace with")
                    .single()
            });
            finding._typed.push(
                cx.subscribe_in(&new, window, |editor, _, event, window, cx| match event {
                    FieldEvent::Submitted => editor.replace_hits(false, cx),
                    FieldEvent::Cancelled => editor.close_find(window, cx),
                    FieldEvent::Tabbed(_) => {
                        if let Some(finding) = &editor.finding {
                            window.focus(&finding.field.focus_handle(cx), cx);
                        }
                    }
                    FieldEvent::Changed | FieldEvent::Left(_) | FieldEvent::Blurred => {}
                }),
            );
            finding.new = Some(new);
        }
        cx.notify();
    }

    pub fn open_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
        self.show_replace(true, window, cx);
    }

    /// A click on a button takes the keys from the fields, and Escape and Return are for those.
    pub fn stay_in_find(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finding) = &self.finding else {
            return;
        };
        let mut fields = std::iter::once(&finding.field).chain(&finding.new);
        if !fields.any(|field| field.focus_handle(cx).is_focused(window)) {
            window.focus(&finding.field.focus_handle(cx), cx);
        }
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn draw_find(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let finding = self.finding.as_ref()?;
        let view = self.scroll.bounds();
        // Beside another page, there may be less room.
        let width = px(432.).min(view.size.width - px(16.));
        let place = point(
            (view.right() - px(24.) - width).max(view.left() + px(8.)),
            view.top() + self.find_below,
        );
        let found = finding.hits.len();
        let count = match (found, finding.typed.is_empty()) {
            (_, true) => String::new(),
            (0, _) => "Not found".to_owned(),
            _ => format!("{} of {found}", finding.at + 1),
        };
        let editor = cx.entity();
        let step = |id, symbol, says: &str, forward: bool| {
            let editor = editor.clone();
            tool(id, symbol, says.to_owned(), found > 0, move |window, cx| {
                editor.update(cx, |editor, cx| {
                    editor.find_step(forward, cx);
                    editor.stay_in_find(window, cx);
                });
            })
        };
        let up = step(
            "find-previous",
            "chevron.up",
            &hint("Previous", "FindPrevious"),
            false,
        );
        let down = step("find-next", "chevron.down", &hint("Next", "FindNext"), true);
        let closes = editor.clone();
        let done = tool(
            "find-done",
            "xmark",
            "Close (Esc)",
            true,
            move |window, cx| {
                closes.update(cx, |editor, cx| editor.close_find(window, cx));
            },
        );
        let open = finding.new.is_some();
        let (sign, says) = if open {
            ("chevron.down", "Hide Replace".to_owned())
        } else {
            ("chevron.right", hint("Replace", "ReplaceInPage"))
        };
        let more = tool("find-more", sign, says, true, move |window, cx| {
            editor.update(cx, |editor, cx| editor.show_replace(!open, window, cx));
        });
        let instead = finding.new.as_ref().map(|new| {
            let act = |all: bool| {
                cx.listener(move |editor, _, window, cx| {
                    editor.replace_hits(all, cx);
                    editor.stay_in_find(window, cx);
                })
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                // Below the field for what is looked for.
                .pl(px(40.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(text_box(new, false, window, cx)),
                )
                .child(button("replace", "Replace").on_click(act(false)))
                .child(button("replace-all", "All").on_click(act(true)))
        });
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(more)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text_box(&finding.field, true, window, cx)),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(theme::secondary())
                    .child(count),
            )
            .child(div().flex().child(up).child(down))
            .child(done);
        let content = panel()
            .w(width)
            .p_2()
            .flex()
            .flex_col()
            .gap_2()
            .child(row)
            .children(instead);
        Some(floating(place, content.into_any_element()))
    }

    /// Where the address of a link is typed, in place of the bar.
    pub fn draw_link(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.link.as_ref()?;
        let boxes = self.laid.borrow().get(&bar.block)?.boxes(bar.range.clone());
        let linked = boxes.into_iter().reduce(|all, next| all.union(&next))?;
        let place = style_bar::place(linked, style_bar::WIDTH, self.scroll.bounds())?;
        let contents = style_bar::Contents::Field { symbol: "link" };
        let content = div()
            .id("link-bar")
            .occlude()
            .relative()
            .flex()
            .items_center()
            .w(px(style_bar::WIDTH))
            .h(px(style_bar::HEIGHT))
            .pl(px(style_bar::FIELD_LEFT))
            .pr_3()
            // A click beside the field takes the keys from it.
            .on_any_mouse_down(cx.listener(|editor, _, window, cx| {
                cx.stop_propagation();
                if let Some(bar) = &editor.link {
                    window.focus(&bar.field.focus_handle(cx), cx);
                }
            }))
            .on_mouse_down_out(cx.listener(|editor, _, window, cx| {
                editor.leave_link(window, cx);
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .child(style_bar::style_bar(contents)),
            )
            .child(div().relative().flex_1().min_w_0().child(bar.field.clone()))
            .into_any_element();
        Some(floating(place, content))
    }
}
