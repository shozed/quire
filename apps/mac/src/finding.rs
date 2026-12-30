//! The search bar of a page, and the field that the address of a link is typed into. They have fields of AppKit in
//! them, which take the keys from GPUI; the other apps have a file of their own for this.

use std::cell::Cell;
use std::ops::Range;

use gpui::{AnyElement, App, Context, FocusHandle, FontWeight, Window, div, point, prelude::*, px};
use native_gpui::{TrackingMode, native_search_field, native_segmented, native_text_field};
use quire_core::BlockId;
use quire_core::edit::{Found, Selection};

use crate::controls;
use crate::editor::{Editor, floating, panel};
use crate::theme::{self, SystemColor};
use crate::{style_bar, system};

/// Looking for words on the page.
pub struct Finding {
    pub typed: String,
    pub hits: Vec<Found>,
    pub at: usize,
    /// Set for its field to be given the focus.
    pub asks: Cell<bool>,
    /// What is to be there instead, once that was asked for.
    pub new: Option<String>,
    /// The same for the field of that.
    pub asks_new: Cell<bool>,
    /// What was selected when this was asked for. The page keeps its focus while AppKit's field has
    /// the keys, so this tells whether something was selected since.
    pub over: Selection,
}

impl Finding {
    pub fn instead(&self, _: &App) -> String {
        self.new.clone().unwrap_or_default()
    }

    /// Whether what is selected was so before this was asked for. The page keeps its focus while AppKit's field has
    /// the keys.
    pub fn is_over(&self, selection: Selection) -> bool {
        self.over == selection
    }
}

/// The small bar where a link's address is typed.
pub struct LinkBar {
    pub range: Range<usize>,
    pub block: BlockId,
    pub typed: String,
    /// Has the keys as far as GPUI knows, so that none of them are for the page.
    pub focus: FocusHandle,
    /// Where the selection starts once its field, which is one of AppKit, is given them. It goes on to
    /// the end of the text.
    pub asks: Cell<Option<usize>>,
}

impl LinkBar {
    pub fn new(
        range: Range<usize>,
        block: BlockId,
        typed: String,
        window: &mut Window,
        cx: &mut Context<Editor>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            range,
            block,
            typed,
            focus,
            asks: Some(0).into(),
        }
    }

    pub fn has_keys(&self, window: &Window, _: &App) -> bool {
        self.focus.is_focused(window)
    }
}

impl Editor {
    pub fn open_find(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let over = self.document.selection;
        let finding = self.finding.get_or_insert_with(|| Finding {
            typed: String::new(),
            hits: Vec::new(),
            at: 0,
            asks: Default::default(),
            new: None,
            asks_new: Default::default(),
            over,
        });
        finding.over = over;
        finding.asks.set(true);
        cx.notify();
    }

    /// Shows or hides where to type what is to be put in place of what is found.
    pub fn show_replace(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(finding) = &mut self.finding {
            finding.new = on.then(|| finding.new.take().unwrap_or_default());
            finding.asks.set(true);
        }
        cx.notify();
    }

    pub fn open_replace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
        self.show_replace(true, cx);
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finding = None;
        system::take_keys(window);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn draw_find(&self, _: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let finding = self.finding.as_ref()?;
        let view = self.scroll.bounds();
        // Beside another page, there may be less room.
        let width = px(420.).min(view.size.width - px(16.));
        let place = point(
            (view.right() - px(20.) - width).max(view.left() + px(8.)),
            view.top() + self.find_below,
        );
        let found = finding.hits.len();
        let count = match (found, finding.typed.is_empty()) {
            (_, true) => String::new(),
            (0, _) => "Not found".to_owned(),
            _ => format!("{} of {found}", finding.at + 1),
        };
        let mut field = native_search_field("find-field", &finding.typed)
            .placeholder("Find on This Page")
            .stretch()
            .on_change(cx.listener(|editor, typed: &String, _, cx| {
                if let Some(finding) = &mut editor.finding {
                    finding.typed.clone_from(typed);
                }
                editor.find(cx);
            }))
            .on_submit(cx.listener(|editor, _: &String, _, cx| editor.find_step(true, cx)))
            .on_cancel(cx.listener(|editor, _: &String, window, cx| editor.close_find(window, cx)))
            .on_command(&["insertTab:", "insertBacktab:"], {
                let editor = cx.entity();
                move |_, _, _, cx| {
                    editor.update(cx, |editor, cx| {
                        if let Some(finding) = &editor.finding {
                            finding.asks_new.set(finding.new.is_some());
                            cx.notify();
                        }
                    });
                }
            });
        if finding.asks.take() {
            field = field.editing(0..finding.typed.chars().count());
        }
        let steps = native_segmented("find-steps", usize::MAX)
            .symbols(["chevron.left", "chevron.right"])
            .tracking_mode(TrackingMode::Momentary)
            .enabled(found > 0)
            .on_change(cx.listener(|editor, step: &usize, _, cx| editor.find_step(*step == 1, cx)));
        let done = controls::button("find-done", "Done")
            .on_click(cx.listener(|editor, _, window, cx| editor.close_find(window, cx)));
        let open = finding.new.is_some();
        let more = div()
            .id("find-more")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(20.))
            .rounded(theme::corner())
            .hover(|style| style.bg(theme::hover()))
            .child(theme::symbol_weighted(
                if open {
                    "chevron.down"
                } else {
                    "chevron.right"
                },
                px(10.),
                FontWeight::SEMIBOLD,
                SystemColor::SecondaryLabel,
            ))
            .on_click(cx.listener(move |editor, _, _, cx| editor.show_replace(!open, cx)));
        let instead = finding.new.as_ref().map(|new| {
            let mut field = native_text_field("replace-field", new)
                .placeholder("Replace With")
                .stretch()
                .on_change(cx.listener(|editor, typed: &String, _, cx| {
                    if let Some(finding) = &mut editor.finding {
                        finding.new = Some(typed.clone());
                    }
                    cx.notify();
                }))
                .on_submit(cx.listener(|editor, _: &String, _, cx| {
                    editor.replace_hits(false, cx);
                    // For Return to be pressed again.
                    if let Some(finding) = &editor.finding {
                        finding.asks_new.set(true);
                    }
                }))
                .on_cancel(
                    cx.listener(|editor, _: &String, window, cx| editor.close_find(window, cx)),
                )
                .on_command(&["insertTab:", "insertBacktab:"], {
                    let editor = cx.entity();
                    move |_, _, _, cx| {
                        editor.update(cx, |editor, cx| {
                            if let Some(finding) = &editor.finding {
                                finding.asks.set(true);
                                cx.notify();
                            }
                        });
                    }
                });
            if finding.asks_new.take() {
                field = field.editing(0..new.chars().count());
            }
            let button = |id: &'static str, title: &'static str, all: bool| {
                controls::button(id, title)
                    .enabled(found > 0)
                    .on_click(cx.listener(move |editor, _, _, cx| editor.replace_hits(all, cx)))
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                // Below the field for what is looked for.
                .pl(px(28.))
                .child(div().flex_1().min_w_0().child(field))
                .child(button("replace", "Replace", false))
                .child(button("replace-all", "All", true))
        });
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(more)
            .child(div().flex_1().min_w_0().child(field))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .text_color(theme::secondary())
                    .child(count),
            )
            .child(steps)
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
        let Some(place) = style_bar::place(linked, style_bar::WIDTH, self.scroll.bounds()) else {
            // The field is gone while its text is scrolled away.
            bar.asks.set(Some(usize::MAX));
            return None;
        };
        let mut field = native_text_field("link-field", &bar.typed)
            .placeholder("Paste or type a link")
            .borderless()
            .font_size(13.)
            .stretch()
            .on_change(cx.listener(|editor, typed: &String, _, cx| {
                if let Some(bar) = &mut editor.link {
                    bar.typed.clone_from(typed);
                    cx.notify();
                }
            }))
            .on_submit(cx.listener(|editor, typed: &String, window, cx| {
                editor.finish_link(typed, window, cx);
            }))
            .on_cancel(cx.listener(|editor, _: &String, window, cx| {
                editor.leave_link(window, cx);
            }))
            // Tab has nowhere to go from here, and is taken for it to stay.
            .on_command(&["insertTab:", "insertBacktab:"], |_, _, _, _| {});
        if let Some(start) = bar.asks.take() {
            let end = bar.typed.chars().count();
            field = field.editing(start.min(end)..end);
        }
        let contents = style_bar::Contents::Field { symbol: "link" };
        let content = div()
            .id("link-bar")
            .track_focus(&bar.focus)
            .occlude()
            .relative()
            .flex()
            .items_center()
            .w(px(style_bar::WIDTH))
            .h(px(style_bar::HEIGHT))
            .pl(px(style_bar::FIELD_LEFT))
            .pr_3()
            // AppKit has the text above the middle of its field.
            .pt(px(8.))
            // A click beside the field takes the keys from it.
            .on_any_mouse_down(cx.listener(|editor, _, _, cx| {
                cx.stop_propagation();
                if let Some(bar) = &editor.link {
                    bar.asks.set(Some(usize::MAX));
                    cx.notify();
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
            .child(field)
            .into_any_element();
        Some(floating(place, content))
    }
}
