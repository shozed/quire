//! Takes the keys for the text of a page.
//!
//! Coffee draws the text, but only AppKit knows of accents, Emoji & Symbols, dictation and the ways other
//! languages are typed. This view, which cannot be seen, stands in for the text there and passes on what
//! comes of it.

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ops::Range;
use std::ptr::NonNull;
use std::rc::Rc;

use coffee::{Cx, Node, Rect, native};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSResponder, NSTextInputClient, NSView};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSNotFound, NSObjectProtocol, NSPoint, NSRange,
    NSRangePointer, NSRect, NSSize, NSString,
};

/// What someone does at the keyboard, as the text wants to hear of it. Ranges are counted as AppKit does.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Text(String, Option<Range<usize>>),
    /// Not done being typed.
    Marked(String, Option<Range<usize>>),
    Unmarked,
    /// By the name AppKit has for it, such as `moveLeft:`.
    Command(String, bool),
    Focus(bool),
}

/// What AppKit asks about the text, kept as it was last drawn.
#[derive(Clone, Debug, Default)]
pub struct Told {
    pub text: String,
    pub selected: Range<usize>,
    pub marked: Option<Range<usize>>,
    /// The caret, in points from the top left of the window.
    pub caret: Option<Rect>,
}

type Listener = Rc<dyn Fn(Input, &mut Cx)>;

thread_local! {
    static LISTENER: RefCell<Option<Listener>> = const { RefCell::new(None) };
    static TOLD: RefCell<Told> = RefCell::default();
    static VIEW: RefCell<Option<Retained<Typing>>> = const { RefCell::new(None) };
    static SHIFT: Cell<bool> = const { Cell::new(false) };
}

pub fn tell(told: Told) {
    TOLD.set(told);
}

/// Has the keys go to `listener`. This ends what another one was in the middle of.
pub fn focus(listener: impl Fn(Input, &mut Cx) + 'static) {
    LISTENER.set(Some(Rc::new(listener)));
    // The click that led here gives the keys to Coffee once it is done with it.
    coffee::run_loop_soon(|| {
        VIEW.with_borrow(|view| {
            if let Some((view, window)) = view.as_ref().and_then(|view| Some((view, view.window()?))) {
                window.makeFirstResponder(Some(view));
            }
        });
    });
}

fn send(input: Input) {
    if let Some(listener) = LISTENER.with_borrow(Clone::clone) {
        coffee::on_main(move |cx| listener(input, cx));
    }
}

fn plain(text: &AnyObject) -> String {
    match text.downcast_ref::<NSAttributedString>() {
        Some(styled) => styled.string().to_string(),
        None => text.downcast_ref::<NSString>().map(ToString::to_string).unwrap_or_default(),
    }
}

fn given(range: NSRange) -> Option<Range<usize>> {
    (range.location != NSNotFound as usize).then(|| range.location..range.location + range.length)
}

define_class!(
    // SAFETY: `NSView` asks nothing of those that build on it, and this does not implement `Drop`.
    #[unsafe(super(NSView, NSResponder))]
    #[thread_kind = MainThreadOnly]
    struct Typing;

    unsafe impl NSObjectProtocol for Typing {}

    impl Typing {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts(&self) -> bool {
            true
        }

        #[unsafe(method(becomeFirstResponder))]
        fn becomes(&self) -> bool {
            send(Input::Focus(true));
            true
        }

        #[unsafe(method(resignFirstResponder))]
        fn resigns(&self) -> bool {
            send(Input::Focus(false));
            true
        }

        /// The mouse is for what is drawn.
        #[unsafe(method(hitTest:))]
        fn hit(&self, _: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }

        #[unsafe(method(keyDown:))]
        fn key(&self, event: &NSEvent) {
            SHIFT.set(event.modifierFlags().contains(NSEventModifierFlags::Shift));
            self.interpretKeyEvents(&NSArray::from_slice(&[event]));
        }

        #[unsafe(method(copy:))]
        fn copies(&self, _: Option<&AnyObject>) {
            send(Input::Command("copy:".into(), false));
        }

        #[unsafe(method(cut:))]
        fn cuts(&self, _: Option<&AnyObject>) {
            send(Input::Command("cut:".into(), false));
        }

        #[unsafe(method(paste:))]
        fn pastes(&self, _: Option<&AnyObject>) {
            send(Input::Command("paste:".into(), false));
        }

        #[unsafe(method(pasteAsPlainText:))]
        fn pastes_plain(&self, _: Option<&AnyObject>) {
            send(Input::Command("pasteAsPlainText:".into(), false));
        }

        #[unsafe(method(selectAll:))]
        fn selects(&self, _: Option<&AnyObject>) {
            send(Input::Command("selectAll:".into(), false));
        }

        #[unsafe(method(undo:))]
        fn undoes(&self, _: Option<&AnyObject>) {
            send(Input::Command("undo:".into(), false));
        }

        #[unsafe(method(redo:))]
        fn redoes(&self, _: Option<&AnyObject>) {
            send(Input::Command("redo:".into(), false));
        }
    }

    unsafe impl NSTextInputClient for Typing {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert(&self, text: &AnyObject, range: NSRange) {
            send(Input::Text(plain(text), given(range)));
        }

        #[unsafe(method(doCommandBySelector:))]
        fn command(&self, command: Sel) {
            if command != sel!(noop:) {
                let name = command.name().to_string_lossy().into_owned();
                send(Input::Command(name, SHIFT.get()));
            }
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        fn mark(&self, text: &AnyObject, _: NSRange, range: NSRange) {
            let text = plain(text);
            TOLD.with_borrow_mut(|told| {
                let start = told.marked.as_ref().map_or(told.selected.start, |marked| marked.start);
                let length = text.encode_utf16().count();
                told.marked = (length > 0).then(|| start..start + length);
            });
            send(Input::Marked(text, given(range)));
        }

        #[unsafe(method(unmarkText))]
        fn unmark(&self) {
            TOLD.with_borrow_mut(|told| told.marked = None);
            send(Input::Unmarked);
        }

        #[unsafe(method(selectedRange))]
        fn selected(&self) -> NSRange {
            TOLD.with_borrow(|told| NSRange::from(told.selected.clone()))
        }

        #[unsafe(method(markedRange))]
        fn marked(&self) -> NSRange {
            let marked = TOLD.with_borrow(|told| told.marked.clone());
            marked.map_or(NSRange::new(NSNotFound as usize, 0), NSRange::from)
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked(&self) -> bool {
            TOLD.with_borrow(|told| told.marked.is_some())
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        fn part(&self, range: NSRange, actual: NSRangePointer) -> Option<Retained<NSAttributedString>> {
            let text = TOLD.with_borrow(|told| NSString::from_str(&told.text));
            let end = range.location.saturating_add(range.length).min(text.length());
            let range = NSRange::new(range.location.min(end), end - range.location.min(end));
            if let Some(mut actual) = NonNull::new(actual) {
                // SAFETY: AppKit gives a place for one range, or none.
                unsafe { *actual.as_mut() = range };
            }
            (range.length > 0).then(|| NSAttributedString::from_nsstring(&text.substringWithRange(range)))
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        fn place(&self, _: NSRange, _: NSRangePointer) -> NSRect {
            let caret = TOLD.with_borrow(|told| told.caret).unwrap_or(Rect::new(0., 0., 0., 0.));
            let Some(window) = self.window() else {
                return NSRect::ZERO;
            };
            let height = window.contentView().map_or(0., |view| view.frame().size.height);
            let origin = NSPoint::new(caret.x.into(), height - f64::from(caret.y + caret.h));
            window.convertRectToScreen(NSRect::new(origin, NSSize::new(1., caret.h.into())))
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn index(&self, _: NSPoint) -> usize {
            NSNotFound as usize
        }
    }
);

/// Has to be somewhere in the window for its pages to be written in.
pub fn view() -> Node {
    let pointer = native::keyed("typing", || {
        let main = MainThreadMarker::new().expect("windows are drawn on the main thread");
        // SAFETY: This is how every view starts.
        let view: Retained<Typing> =
            unsafe { msg_send![Typing::alloc(main), initWithFrame: NSRect::ZERO] };
        VIEW.set(Some(view.clone()));
        Retained::into_raw(view) as *mut c_void as _
    });
    // SAFETY: It is a view, which Coffee owns.
    unsafe { native::view(pointer) }.absolute().left(0).top(0).w(1).h(1)
}


/// From an offset of AppKit's to one in the text.
pub fn from_utf16(text: &str, at: usize) -> usize {
    let mut units = 0;
    for (index, letter) in text.char_indices() {
        if units >= at {
            return index;
        }
        units += letter.len_utf16();
    }
    text.len()
}

pub fn to_utf16(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].encode_utf16().count()
}

#[test]
fn offsets_go_there_and_back() {
    let text = "a🍎é";
    for (at, units) in [(0, 0), (1, 1), (5, 3), (7, 4)] {
        assert_eq!((to_utf16(text, at), from_utf16(text, units)), (units, at));
    }
}
