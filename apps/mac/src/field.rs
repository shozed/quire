//! A plain text field drawn by the app: page titles, table cells, and what is typed to search.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, Focusable, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, Render, SharedString, UTF16Selection, Window, canvas, div, prelude::*, size,
};
use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use quire_core::{Block, RichText};
use quire_core::edit::{Document, Pos, Unit};

use crate::follow::follow;
use crate::keys::*;
use crate::line::{Laid, Look, text_line};
use crate::menu::Menu;
use crate::spelling::{self, Mend, Spelling};

#[derive(Clone, Debug, PartialEq)]
pub enum FieldEvent {
    Changed,
    /// Return was pressed.
    Submitted,
    Cancelled,
    /// Tab, forward or back.
    Tabbed(bool),
    /// An arrow up or down with nowhere further to go in the field.
    Left(bool),
    Blurred,
}

pub struct Field {
    document: Document,
    look: Look,
    placeholder: SharedString,
    single: bool,
    focus: FocusHandle,
    marked: Option<Range<usize>>,
    laid: Rc<RefCell<Option<Laid>>>,
    /// How far a single line is scrolled, for the caret to be in sight.
    scroll: Rc<Cell<Pixels>>,
    selecting: bool,
    /// The keys went to a window of the system's, and will come back from there.
    away: bool,
    /// Whether words that are wrong are marked, and what is known of them.
    spelled: bool,
    spelling: Spelling<()>,
    /// Where something was typed last, if nothing was done since.
    typed: Option<usize>,
    /// The word that is wrong under the pointer, as of the last right click.
    pointed: Option<Range<usize>>,
    _blur: gpui::Subscription,
}

impl EventEmitter<FieldEvent> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub fn to_utf16(text: &str, at: usize) -> usize {
    text[..at].chars().map(char::len_utf16).sum()
}

pub fn from_utf16(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (index, c) in text.char_indices() {
        if units >= at {
            return index;
        }
        units += c.len_utf16();
    }
    text.len()
}

/// Whether the app has the keys, if not one of its windows.
fn is_app_active() -> bool {
    MainThreadMarker::new().is_some_and(|main| NSApplication::sharedApplication(main).isActive())
}

impl Field {
    pub fn new(text: &str, look: Look, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let blur = cx.on_blur(&focus, window, |field, window, cx| {
            field.selecting = false;
            // What is picked in Emoji & Symbols, which takes the keys for that, is typed here.
            field.away = field.focus.is_focused(window) && is_app_active();
            if field.away {
                return;
            }
            cx.emit(FieldEvent::Blurred);
            cx.notify();
        });
        Self {
            document: Document::new(vec![Block::paragraph(text)]),
            look,
            placeholder: SharedString::default(),
            single: false,
            focus,
            marked: None,
            laid: Rc::default(),
            scroll: Rc::default(),
            selecting: false,
            away: false,
            spelled: false,
            spelling: Spelling::default(),
            typed: None,
            pointed: None,
            _blur: blur,
        }
    }

    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    /// Has the spelling checked in it.
    pub fn spelled(mut self) -> Self {
        self.spelled = true;
        self
    }

    pub fn single(mut self) -> Self {
        self.single = true;
        self
    }

    pub fn text(&self) -> &str {
        self.document.blocks()[0].text.as_str()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.text() != text {
            self.document = Document::new(vec![Block::paragraph(text)]);
            self.marked = None;
            self.document.place(Pos::new(0, text.len()), false);
            cx.notify();
        }
    }

    pub fn set_look(&mut self, look: Look) {
        self.look = look;
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.document.select_block(0);
        cx.notify();
    }

    pub fn caret_to_end(&mut self, cx: &mut Context<Self>) {
        self.document.place(Pos::new(0, usize::MAX), false);
        cx.notify();
    }

    /// The word under the pointer, if it is known to be wrong.
    pub fn wrong_under(&self, place: Point<Pixels>) -> Option<Range<usize>> {
        let laid = self.laid.borrow();
        let laid = laid.as_ref().filter(|_| self.spelled)?;
        spelling::wrong_under(self.rich(), laid, place)
    }

    /// The menu for the word that was clicked last. There is none for others.
    pub fn spelling_menu(&self) -> Menu<Mend> {
        match &self.pointed {
            Some(word) => spelling::menu(self.rich(), word.clone(), |mend| mend),
            None => Menu::new(),
        }
    }

    pub fn mend(&mut self, mend: &Mend, cx: &mut Context<Self>) {
        self.pointed = None;
        match mend {
            Mend::Replace(range, text) => {
                self.document.replace(range.clone(), text);
                self.changed(cx);
                self.typed = None;
            }
            _ => mend.apply(cx),
        }
    }

    fn rich(&self) -> &RichText {
        &self.document.blocks()[0].text
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.typed = Some(self.document.selection.head.at);
        cx.emit(FieldEvent::Changed);
        cx.notify();
    }

    fn go(&mut self, unit: Unit, forward: bool, extend: bool, cx: &mut Context<Self>) {
        self.document.go(unit, forward, extend);
        cx.notify();
    }

    fn vertical(&mut self, down: bool, extend: bool, cx: &mut Context<Self>) {
        let target = self.laid.borrow().as_ref().and_then(|laid| {
            let mut place = laid.point_of(self.document.selection.head.at);
            place.y += laid.line_height * if down { 1.5 } else { -0.5 };
            (laid.bounds.top()..laid.bounds.bottom())
                .contains(&place.y)
                .then(|| laid.offset_at(place))
        });
        match target {
            Some(at) => self.document.place(Pos::new(0, at), extend),
            None => cx.emit(FieldEvent::Left(down)),
        }
        cx.notify();
    }

    fn erase(&mut self, unit: Unit, forward: bool, cx: &mut Context<Self>) {
        self.document.erase(unit, forward);
        self.changed(cx);
    }

    fn copy(&self, cx: &mut Context<Self>) {
        let selection = self.document.selection;
        if !selection.is_caret() {
            let text = &self.text()[selection.start().at..selection.end().at];
            cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        }
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let at = self
            .laid
            .borrow()
            .as_ref()
            .map_or(0, |laid| laid.offset_at(event.position));
        match event.click_count {
            2 => self.document.select_word(Pos::new(0, at)),
            3.. => self.document.select_block(0),
            _ => {
                self.document.place(Pos::new(0, at), event.modifiers.shift);
                self.selecting = true;
            }
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
            return cx.notify();
        }
        let at = self
            .laid
            .borrow()
            .as_ref()
            .map_or(0, |laid| laid.offset_at(event.position));
        self.document.place(Pos::new(0, at), true);
        cx.notify();
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.text();
        let bytes = from_utf16(text, range.start)..from_utf16(text, range.end);
        *actual = Some(to_utf16(text, bytes.start)..to_utf16(text, bytes.end));
        text.get(bytes).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let selection = self.document.selection;
        let text = self.text();
        Some(UTF16Selection {
            range: to_utf16(text, selection.start().at)..to_utf16(text, selection.end().at),
            reversed: selection.head < selection.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let text = self.text();
        let marked = self.marked.as_ref()?;
        Some(to_utf16(text, marked.start)..to_utf16(text, marked.end))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.text();
        let range = range
            .map(|range| from_utf16(text, range.start)..from_utf16(text, range.end))
            .or(self.marked.take());
        let new = new.replace(['\n', '\r'], " ");
        match range {
            Some(range) => self.document.replace(range, &new),
            None => self.document.insert_plain(&new),
        }
        self.changed(cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.text();
        let range = range
            .map(|range| from_utf16(text, range.start)..from_utf16(text, range.end))
            .or(self.marked.clone())
            .unwrap_or_else(|| {
                let selection = self.document.selection;
                selection.start().at..selection.end().at
            });
        let start = range.start;
        self.document.replace(range, new);
        self.marked = (!new.is_empty()).then(|| start..start + new.len());
        if let Some(selected) = selected {
            let anchor = start + from_utf16(new, selected.start);
            let head = start + from_utf16(new, selected.end);
            self.document.place(Pos::new(0, anchor), false);
            self.document.place(Pos::new(0, head), true);
        }
        self.changed(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let laid = self.laid.borrow();
        let laid = laid.as_ref()?;
        let origin = laid.point_of(from_utf16(self.text(), range.start));
        Some(Bounds::new(origin, size(gpui::px(1.), laid.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        place: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let laid = self.laid.borrow();
        Some(to_utf16(self.text(), laid.as_ref()?.offset_at(place)))
    }
}

impl Render for Field {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus.is_focused(window);
        if self.away && window.is_window_active() {
            self.away = false;
            if !focused {
                cx.emit(FieldEvent::Blurred);
            }
        }
        let selection = self.document.selection;
        let range = selection.start().at..selection.end().at;
        let slot = self.laid.clone();
        let typed = self.typed.filter(|at| focused && *at == selection.head.at);
        let wrong = if self.spelled {
            self.spelling.wrong((), self.rich(), typed, cx.entity_id(), cx)
        } else {
            Vec::new()
        };
        let line = text_line(self.document.blocks()[0].text.clone(), self.look.clone())
            .placeholder(self.placeholder.clone())
            .single(self.single)
            .marked(self.marked.clone())
            .wrong(wrong)
            .selected((focused && !range.is_empty()).then_some(range))
            .caret((focused && selection.is_caret()).then_some(selection.head.at))
            .report(move |laid| *slot.borrow_mut() = Some(laid));
        // Without the keys, it shows how it starts.
        let seen = if focused { selection.head.at } else { 0 };
        let line = if self.single { line.scrolled(self.scroll.clone(), seen) } else { line };
        let entity = cx.entity();
        let focus = self.focus.clone();
        div()
            .relative()
            .w_full()
            .key_context("Field")
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .when(self.single, |field| field.overflow_hidden())
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|field, event: &MouseDownEvent, _, _| {
                    field.pointed = field.wrong_under(event.position);
                }),
            )
            .on_action(cx.listener(|field, _: &Left, _, cx| {
                field.go(Unit::Character, false, false, cx);
            }))
            .on_action(cx.listener(|field, _: &Right, _, cx| {
                field.go(Unit::Character, true, false, cx);
            }))
            .on_action(cx.listener(|field, _: &SelectLeft, _, cx| {
                field.go(Unit::Character, false, true, cx);
            }))
            .on_action(cx.listener(|field, _: &SelectRight, _, cx| {
                field.go(Unit::Character, true, true, cx);
            }))
            .on_action(cx.listener(|field, _: &WordLeft, _, cx| {
                field.go(Unit::Word, false, false, cx);
            }))
            .on_action(cx.listener(|field, _: &WordRight, _, cx| {
                field.go(Unit::Word, true, false, cx);
            }))
            .on_action(cx.listener(|field, _: &SelectWordLeft, _, cx| {
                field.go(Unit::Word, false, true, cx);
            }))
            .on_action(cx.listener(|field, _: &SelectWordRight, _, cx| {
                field.go(Unit::Word, true, true, cx);
            }))
            .on_action(cx.listener(|field, _: &LineStart, _, cx| {
                field.go(Unit::Block, false, false, cx);
            }))
            .on_action(cx.listener(|field, _: &LineEnd, _, cx| {
                field.go(Unit::Block, true, false, cx);
            }))
            .on_action(cx.listener(|field, _: &SelectLineStart, _, cx| {
                field.go(Unit::Block, false, true, cx);
            }))
            .on_action(cx.listener(|field, _: &SelectLineEnd, _, cx| {
                field.go(Unit::Block, true, true, cx);
            }))
            .on_action(cx.listener(|field, _: &Up, _, cx| field.vertical(false, false, cx)))
            .on_action(cx.listener(|field, _: &Down, _, cx| field.vertical(true, false, cx)))
            .on_action(cx.listener(|field, _: &SelectUp, _, cx| field.vertical(false, true, cx)))
            .on_action(cx.listener(|field, _: &SelectDown, _, cx| field.vertical(true, true, cx)))
            .on_action(cx.listener(|field, _: &Backspace, _, cx| {
                field.erase(Unit::Character, false, cx);
            }))
            .on_action(cx.listener(|field, _: &Delete, _, cx| {
                field.erase(Unit::Character, true, cx);
            }))
            .on_action(cx.listener(|field, _: &DeleteWord, _, cx| {
                field.erase(Unit::Word, false, cx);
            }))
            .on_action(cx.listener(|field, _: &DeleteToStart, _, cx| {
                field.erase(Unit::Block, false, cx);
            }))
            .on_action(cx.listener(|field, _: &SelectAll, _, cx| field.select_all(cx)))
            .on_action(cx.listener(|field, _: &Copy, _, cx| field.copy(cx)))
            .on_action(cx.listener(|field, _: &Cut, _, cx| {
                field.copy(cx);
                if !field.document.selection.is_caret() {
                    field.erase(Unit::Character, false, cx);
                }
            }))
            .on_action(cx.listener(|field, _: &Paste, _, cx| {
                let pasted = cx.read_from_clipboard().and_then(|item| item.text());
                if let Some(text) = pasted {
                    let text = text.trim_end().replace(['\n', '\r'], " ");
                    field.document.insert_plain(&text);
                    field.changed(cx);
                }
            }))
            .on_action(cx.listener(|field, _: &Undo, _, cx| {
                if field.document.undo() {
                    field.changed(cx);
                } else {
                    // There may be something to undo in what the field is in.
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|field, _: &Redo, _, cx| {
                if field.document.redo() {
                    field.changed(cx);
                } else {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|_, _: &Enter, _, cx| cx.emit(FieldEvent::Submitted)))
            .on_action(cx.listener(|_, _: &Escape, _, cx| cx.emit(FieldEvent::Cancelled)))
            .on_action(cx.listener(|_, _: &Tab, _, cx| cx.emit(FieldEvent::Tabbed(true))))
            .on_action(cx.listener(|_, _: &BackTab, _, cx| cx.emit(FieldEvent::Tabbed(false))))
            .child(line)
            .when(self.selecting, |field| {
                field.child(follow(cx, Self::mouse_move, |field, _, cx| {
                    field.selecting = false;
                    cx.notify();
                }))
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let handler = ElementInputHandler::new(bounds, entity);
                        window.handle_input(&focus, handler, cx);
                    },
                )
                .absolute()
                .inset_0(),
            )
    }
}
