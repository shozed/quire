//! The bar for finding words on a page, and for putting others in their place. Its fields and its arrows are AppKit's
//! own: Coffee has a search field too, but that does not tell of Tab and Escape.

use std::cell::{Cell, RefCell};

use coffee::*;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSControl, NSControlTextEditingDelegate, NSImage, NSSearchField, NSSearchFieldDelegate, NSSegmentSwitchTracking,
    NSSegmentedControl, NSTextField, NSTextFieldDelegate, NSTextView,
};
use objc2_foundation::{NSArray, NSNotification, NSString, ns_string};

use crate::editor::Editor;
use crate::look::{self, Look};

/// How far down the window it is, and in from the right.
const TOP: f32 = 60.;
const RIGHT: f32 = 20.;
const WIDTH: f32 = 420.;
const LINE: f32 = 24.;
const GAP: f32 = 8.;

/// The field for what is looked for, and that for what is to be there instead.
#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Words,
    With,
}

struct Ivars {
    editor: Cell<Option<Entity<Editor>>>,
    words: RefCell<Weak<NSTextField>>,
    with: RefCell<Weak<NSTextField>>,
}

thread_local! {
    static RELAY: Retained<Relay> = Relay::new(MainThreadMarker::new().expect("windows are drawn on the main thread"));
}

define_class!(
    /// Told by the fields and the arrows of what is done with them.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireFinding"]
    #[ivars = Ivars]
    struct Relay;

    unsafe impl NSObjectProtocol for Relay {}

    impl Relay {
        #[unsafe(method(quireStep:))]
        fn stepped(&self, control: &NSSegmentedControl) {
            let on = control.selectedSegment() == 1;
            self.tell(move |editor, cx| editor.find_step(on, cx));
        }

        /// The cross in the search field tells of itself by this alone.
        #[unsafe(method(quireSearched:))]
        fn searched(&self, field: &NSTextField) {
            self.typed(field);
        }
    }

    unsafe impl NSControlTextEditingDelegate for Relay {
        #[unsafe(method(controlTextDidChange:))]
        fn changed(&self, note: &NSNotification) {
            if let Some(field) = note.object().and_then(|field| field.downcast::<NSTextField>().ok()) {
                self.typed(&field);
            }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn commanded(&self, control: &NSControl, _: &NSTextView, command: Sel) -> Bool {
            let field = self.which(control);
            if command == sel!(insertNewline:) {
                self.tell(move |editor, cx| entered(field, editor, cx));
            } else if command == sel!(insertTab:) || command == sel!(insertBacktab:) {
                // From one field to the other, if both are there, and to nothing else.
                self.tell(move |editor, _| {
                    if let Some(find) = editor.find.as_ref().filter(|find| find.replaces) {
                        find.asks.set(Some(if field == Field::Words { Field::With } else { Field::Words }));
                    }
                });
            } else if command == sel!(cancelOperation:) {
                self.tell(Editor::stop_finding);
            } else {
                return Bool::NO;
            }
            Bool::YES
        }
    }

    unsafe impl NSTextFieldDelegate for Relay {}
    unsafe impl NSSearchFieldDelegate for Relay {}
);

impl Relay {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let ivars = Ivars { editor: Cell::new(None), words: RefCell::default(), with: RefCell::default() };
        let this = Self::alloc(main).set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }

    fn tell(&self, act: impl FnOnce(&mut Editor, &mut Cx) + 'static) {
        if let Some(editor) = self.ivars().editor.get() {
            coffee::on_main(move |cx| {
                // The page may have been left since.
                if editor.is_alive(cx) {
                    editor.update(cx, act);
                }
            });
        }
    }

    fn which(&self, control: &NSControl) -> Field {
        let with = self.ivars().with.borrow().load();
        match with.is_some_and(|with| std::ptr::addr_eq(control, Retained::as_ptr(&with))) {
            true => Field::With,
            false => Field::Words,
        }
    }

    fn typed(&self, field: &NSTextField) {
        let (which, typed) = (self.which(field), field.stringValue().to_string());
        self.tell(move |editor, cx| changed(which, typed, editor, cx));
    }

    /// Gives a field the keys, with all of its words selected.
    fn focus(&self, which: Field) {
        let field = match which {
            Field::Words => self.ivars().words.borrow().load(),
            Field::With => self.ivars().with.borrow().load(),
        };
        if let Some(field) = field.filter(|field| field.window().is_some()) {
            unsafe { field.selectText(None) };
        }
    }
}

fn changed(field: Field, typed: String, editor: &mut Editor, cx: &mut Cx) {
    match (field, &mut editor.find) {
        (Field::With, Some(find)) => find.with = typed,
        // Return and the cross tell of the same words once more.
        (Field::Words, Some(find)) if find.words != typed => editor.find_words(&typed, cx),
        _ => {}
    }
}

/// What Return does in a field.
fn entered(field: Field, editor: &mut Editor, cx: &mut Cx) {
    match field {
        Field::Words => editor.find_step(true, cx),
        Field::With => {
            editor.replace_found(false, cx);
            // For Return to be pressed again.
            if let Some(find) = &editor.find {
                find.asks.set(Some(Field::With));
            }
        }
    }
}

/// Does what typing into a field and Return do, for tests, whose windows give AppKit no keys.
pub fn fill(field: Field, typed: &str, cx: &mut Cx) {
    let editor = RELAY.with(|relay| relay.ivars().editor.get()).expect("the bar is there");
    editor.update(cx, |editor, cx| {
        changed(field, typed.to_owned(), editor, cx);
        entered(field, editor, cx);
    });
}

/// The search field, or the other one, which is made when it is first shown.
fn field(which: Field, typed: &str) -> Node {
    let key = if which == Field::Words { "find" } else { "replace" };
    let made = native::keyed(key, || {
        let main = MainThreadMarker::new().expect("windows are drawn on the main thread");
        RELAY.with(|relay| {
            let field: Retained<NSTextField> = match which {
                Field::Words => {
                    let field = NSSearchField::new(main);
                    unsafe {
                        field.setTarget(Some(relay));
                        field.setAction(Some(sel!(quireSearched:)));
                    }
                    field.setPlaceholderString(Some(ns_string!("Find on This Page")));
                    Retained::into_super(field)
                }
                Field::With => {
                    let field = NSTextField::textFieldWithString(ns_string!(""), main);
                    field.setPlaceholderString(Some(ns_string!("Replace With")));
                    field
                }
            };
            unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&**relay))) };
            field.setStringValue(&NSString::from_str(typed));
            let own = relay.ivars();
            match which {
                Field::Words => own.words.replace(Weak::from_retained(&field)),
                Field::With => own.with.replace(Weak::from_retained(&field)),
            };
            Retained::into_raw(field).cast()
        })
    });
    show(made).grow().h(LINE)
}

fn steps(on: bool) -> Node {
    let made = native::keyed("find-steps", || {
        let main = MainThreadMarker::new().expect("windows are drawn on the main thread");
        let picture = |name: &str, says: &str| {
            let (name, says) = (NSString::from_str(name), NSString::from_str(says));
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, Some(&says))
        };
        let pictures = [picture("chevron.left", "Previous"), picture("chevron.right", "Next")];
        let pictures: Vec<_> = pictures.into_iter().flatten().collect();
        let control = RELAY.with(|relay| unsafe {
            NSSegmentedControl::segmentedControlWithImages_trackingMode_target_action(
                &NSArray::from_retained_slice(&pictures),
                NSSegmentSwitchTracking::Momentary,
                Some(relay),
                Some(sel!(quireStep:)),
                main,
            )
        });
        Retained::into_raw(control).cast()
    });
    // SAFETY: It is the one made above, for as long as the window has it.
    if let Some(control) = unsafe { made.cast::<NSSegmentedControl>().as_ref() } {
        control.setEnabled(on);
    }
    show(made).w(48).h(LINE)
}

fn show(made: *mut std::ffi::c_void) -> Node {
    match made.is_null() {
        true => col(),
        false => unsafe { native::view(made) },
    }
}

/// The bar at the top right of a page, which is `room` wide.
pub fn draw(editor: Entity<Editor>, room: f32, look: Look, cx: &mut Cx) -> Option<Node> {
    let find = editor.read(cx).find.as_ref()?;
    let count = find.found.len();
    let says = match (count, find.words.is_empty()) {
        (_, true) => String::new(),
        (0, _) => "Not found".to_owned(),
        _ => format!("{} of {count}", find.shown + 1),
    };
    let (open, asks) = (find.replaces, find.asks.take());
    let (words, with) = (field(Field::Words, &find.words), open.then(|| field(Field::With, &find.with)));
    RELAY.with(|relay| relay.ivars().editor.set(Some(editor)));
    if let Some(which) = asks {
        // They are only in the window once this is drawn.
        coffee::run_loop_soon(move || RELAY.with(|relay| relay.focus(which)));
    }
    let more = row()
        .w(20)
        .h(20)
        .shrink(0.)
        .rounded(6)
        .items_center()
        .justify_center()
        .hover(move |node| node.bg(look.hover()))
        .label(if open { "Hide Replace" } else { "Show Replace" })
        .child(
            symbol(if open { "chevron.down" } else { "chevron.right" })
                .size(10)
                .weight(600)
                .color(look.secondary()),
        )
        .on_click(move |_: &mut AnyView, _, cx| editor.update(cx, |editor, _| editor.show_replace(!open)));
    let push = |says: &str, width: f32, on: bool| native::button(says).key(says).w(width).h(LINE).enabled(on);
    let line = || row().h(LINE).gap(GAP).items_center();
    let first = line()
        .child(more)
        .child(words)
        .child(text(says).size(11).color(look.secondary()).shrink(0.))
        .child(steps(count > 0))
        .child(push("Done", 55., true).on_change(move |_: &mut AnyView, _, cx| {
            editor.update(cx, Editor::stop_finding);
        }));
    let second = with.map(|with| {
        let put = |says: &str, width: f32, all: bool| {
            push(says, width, count > 0).on_change(move |_: &mut AnyView, _, cx| {
                editor.update(cx, |editor, cx| editor.replace_found(all, cx));
            })
        };
        // Below the field for what is looked for.
        line()
            .pl(20. + GAP)
            .child(with)
            .child(put("Replace", 72., false))
            .child(put("All", 40., true))
    });
    let height = 2. * GAP + LINE + if open { GAP + LINE } else { 0. };
    let content = col().p(GAP).gap(GAP).child(first).child(second);
    let width = WIDTH.min(room - 2. * GAP);
    Some(look::card(content, look).w(width).h(height).absolute().right(RIGHT).top(TOP))
}
