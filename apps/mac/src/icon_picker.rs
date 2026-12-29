//! Picks an icon: an emoji, a symbol of the system in a colour, or a picture.
//!
//! A popover of AppKit with its own controls, so it may reach out of the window it belongs to.

use std::cell::{Cell, OnceCell, RefCell};
use std::rc::Rc;

use gpui::{App, AsyncWindowContext, Window, px, size};
use native_gpui::{
    NativePopover, PopoverBehavior, PopoverOptions, SurfaceAnchor, SurfaceEdge, present_popover,
};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{
    AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityButtonRole, NSAccessibilityElement, NSAccessibilityListRole,
    NSBezierPath, NSButton, NSColor, NSControl, NSControlTextEditingDelegate, NSEvent, NSFont,
    NSImage, NSScrollView, NSScrollerStyle, NSSearchField, NSSearchFieldDelegate,
    NSSegmentSwitchTracking, NSSegmentedControl, NSShadow, NSStringDrawing, NSTextField,
    NSTextFieldDelegate, NSTextView, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
};
use objc2_foundation::{NSArray, NSNotification, NSPoint, NSRect, NSSize, NSString};
use quire_core::Color;
use quire_core::emoji;
use quire_core::icon::Symbol;

use crate::ink::{Icon, Icons, attributes, checked, contains, rect, symbol};
use crate::{symbols, theme};

#[derive(Clone, Debug)]
pub enum IconEvent {
    /// With `done`, there is nothing more to pick. Otherwise it was only given another colour.
    Picked {
        icon: String,
        done: bool,
    },
    /// A picture is to be chosen.
    Picture,
    Removed,
    Closed,
    /// There was a click beside it, which has its own thing to do.
    Left,
}

const ACROSS: usize = 10;
const CELL: f64 = 32.;
/// How many rows there are to see at once, which is as many as the emoji have before a search.
const DOWN: f64 = 9.;
/// Around the cells, and around all else.
const INSET: f64 = 10.;
const MARGIN: f64 = 14.;
const GAP: f64 = 10.;
const WIDTH: f64 = ACROSS as f64 * CELL + 2. * INSET;
/// The row of colours.
const COLORS: f64 = 24.;
/// For how long the pointer has to rest on a cell before that says what is in it, in seconds.
const REST: f64 = 0.5;

/// Closes with it.
pub struct IconPicker {
    popover: NativePopover,
    /// Its controls know it only weakly.
    _view: Retained<Picker>,
}

impl Drop for IconPicker {
    fn drop(&mut self) {
        self.popover.close();
    }
}

/// What there is to pick from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kinds {
    All,
    /// All but pictures.
    Signs,
    /// Only symbols, in the colour of whatever they are for.
    Symbols,
}

type Tell = Rc<dyn Fn(&IconEvent, &mut Window, &mut App)>;

/// Opens it beside `anchor`. Whoever asked keeps it for as long as it is to be there.
pub fn open(
    anchor: &SurfaceAnchor,
    current: Option<String>,
    of: Kinds,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(&IconEvent, &mut Window, &mut App) + 'static,
) -> Option<IconPicker> {
    let tell: Tell = Rc::new(tell);
    let main = MainThreadMarker::new()?;
    let view = Picker::new(main, current, of, (window.to_async(cx), tell.clone()));
    let height = view.arrange();
    let options = PopoverOptions {
        size: size(px(WIDTH as f32), px(height as f32)),
        edge: SurfaceEdge::Below,
        behavior: PopoverBehavior::Transient,
        animates: true,
    };
    let content = Retained::into_super(view.clone());
    let popover = present_popover(window, cx, anchor, options, |_, _| content)?;
    let popover = popover.on_close(window, cx, move |window, cx| {
        tell(&IconEvent::Left, window, cx);
    });
    view.begin();
    Some(IconPicker {
        popover,
        _view: view,
    })
}

/// A way to go from cell to cell with the keys.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Left,
    Right,
    Up,
    Down,
}

/// The cell that a step leads to. Up from the first row, it goes back to the field.
fn step(from: Option<usize>, count: usize, step: Step) -> Option<usize> {
    let last = count.checked_sub(1)?;
    let Some(from) = from else {
        return (step == Step::Down).then_some(0);
    };
    match step {
        Step::Left => Some(from.saturating_sub(1)),
        Step::Right => Some((from + 1).min(last)),
        Step::Up => from.checked_sub(ACROSS),
        // The last row may be shorter than the one above it.
        Step::Down if from / ACROSS < last / ACROSS => Some((from + ACROSS).min(last)),
        Step::Down => Some(from),
    }
}

/// Where a cell is.
fn slot(index: usize) -> NSRect {
    let (row, column) = (index / ACROSS, index % ACROSS);
    rect(INSET + column as f64 * CELL, row as f64 * CELL, CELL, CELL)
}

struct Parts {
    kinds: Retained<NSSegmentedControl>,
    field: Retained<NSSearchField>,
    colors: Vec<Retained<NSButton>>,
    scroll: Retained<NSScrollView>,
    cells: Retained<Cells>,
    picture: Option<Retained<NSButton>>,
    remove: Option<Retained<NSButton>>,
    tip: Retained<Tip>,
}

struct Ivars {
    parts: OnceCell<Parts>,
    /// The icon there is now.
    current: RefCell<Option<String>>,
    of: Kinds,
    /// Whether it shows symbols, rather than emoji.
    symbols: Cell<bool>,
    /// The colour to pick symbols in.
    color: Cell<Option<Color>>,
    found: RefCell<Vec<&'static str>>,
    /// The cell under the pointer, or the one that Return picks.
    chosen: Cell<Option<usize>>,
    /// Whether the arrow keys led there. Only then do left and right not move the caret.
    walked: Cell<bool>,
    pressed: Cell<Option<usize>>,
    /// The cell under the pointer that says what is in it, or is about to.
    hovered: Cell<Option<usize>>,
    icons: Icons,
    tell: (AsyncWindowContext, Tell),
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireIconPicker"]
    #[ivars = Ivars]
    struct Picker;

    impl Picker {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(quireTurn:))]
        fn turned(&self, kinds: &NSSegmentedControl) {
            self.ivars().symbols.set(kinds.selectedSegment() == 1);
            self.arrange();
            self.search();
            self.focus();
        }

        /// The field was emptied with its button.
        #[unsafe(method(quireSearch:))]
        fn searched(&self, _: &NSSearchField) {
            self.search();
        }

        #[unsafe(method(quireTint:))]
        fn tinted(&self, button: &NSButton) {
            let place = usize::try_from(button.tag()).ok();
            let color = place.and_then(|place| place.checked_sub(1)).and_then(|place| Color::ALL.get(place));
            self.tint(color.copied());
        }

        /// The pointer has rested on a cell for long enough.
        #[unsafe(method(quireShowName:))]
        fn rested(&self, _: Option<&AnyObject>) {
            self.show_name();
        }

        #[unsafe(method(quirePicture:))]
        fn picture(&self, _: &NSButton) {
            self.tell(IconEvent::Picture);
        }

        #[unsafe(method(quireRemove:))]
        fn remove(&self, _: &NSButton) {
            self.tell(IconEvent::Removed);
        }
    }

    unsafe impl NSObjectProtocol for Picker {}

    unsafe impl NSControlTextEditingDelegate for Picker {
        #[unsafe(method(controlTextDidChange:))]
        fn text_changed(&self, _: &NSNotification) {
            self.search();
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn do_command(&self, _: &NSControl, _: &NSTextView, command: Sel) -> bool {
            self.command(command)
        }
    }

    unsafe impl NSTextFieldDelegate for Picker {}

    unsafe impl NSSearchFieldDelegate for Picker {}
);

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireIconCells"]
    #[ivars = Weak<Picker>]
    struct Cells;

    impl Cells {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            if let Some(picker) = self.ivars().load() {
                picker.draw(self);
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.rest_on(self.cell_under(event));
        }

        /// A quick pointer may come to rest with its first step onto the cells.
        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.rest_on(self.cell_under(event));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.point(None);
            self.hover(None);
        }

        /// The pointer comes to other cells without having moved, so it points at none until it does.
        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            self.point(None);
            self.hover(None);
            unsafe { msg_send![super(self), scrollWheel: event] }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let cell = self.cell_under(event);
            self.point(cell);
            self.hover(None);
            if let Some(picker) = self.ivars().load() {
                picker.ivars().pressed.set(cell);
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.point(self.cell_under(event));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let Some(picker) = self.ivars().load() else {
                return;
            };
            let cell = self.cell_under(event);
            if let Some(cell) = cell.filter(|_| picker.ivars().pressed.take() == cell) {
                picker.pick(cell);
            }
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            Some(self.elements())
        }
    }
);

/// What something found is called. The names of symbols are those that Apple gives them.
fn title(found: &str) -> String {
    emoji::title(found).unwrap_or_else(|| found.to_owned())
}

impl Cells {
    fn cell_under(&self, event: &NSEvent) -> Option<usize> {
        let place = self.convertPoint_fromView(event.locationInWindow(), None);
        if !contains(self.visibleRect(), place) {
            return None;
        }
        let count = self.ivars().load()?.ivars().found.borrow().len();
        (0..count).find(|index| contains(slot(*index), place))
    }

    fn point(&self, cell: Option<usize>) {
        if let Some(picker) = self.ivars().load() {
            picker.ivars().walked.set(false);
            picker.choose(cell.or_else(|| picker.first()));
        }
    }

    fn rest_on(&self, cell: Option<usize>) {
        self.point(cell);
        self.hover(cell);
    }

    fn hover(&self, cell: Option<usize>) {
        if let Some(picker) = self.ivars().load() {
            picker.hover(cell);
        }
    }

    fn elements(&self) -> Retained<NSArray> {
        let Some(picker) = self.ivars().load() else {
            return NSArray::new();
        };
        let found = picker.ivars().found.borrow();
        let cells = found.iter().enumerate().map(|(index, name)| {
            let element = CellElement::new(self.mtm(), &picker, index);
            unsafe { element.setAccessibilityParent(Some(self.as_ref())) };
            element.setAccessibilityRole(Some(unsafe { NSAccessibilityButtonRole }));
            element.setAccessibilityLabel(Some(&NSString::from_str(&title(name))));
            element.setAccessibilitySelected(picker.is_current(name));
            if let Some(window) = self.window() {
                let frame = self.convertRect_toView(slot(index), None);
                element.setAccessibilityFrame(window.convertRectToScreen(frame));
            }
            Retained::into_super(Retained::into_super(Retained::into_super(element)))
        });
        let cells: Vec<Retained<AnyObject>> = cells.collect();
        NSArray::from_retained_slice(&cells)
    }
}

struct ElementIvars {
    picker: Weak<Picker>,
    index: usize,
}

define_class!(
    /// A cell as VoiceOver has it.
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireIconElement"]
    #[ivars = ElementIvars]
    struct CellElement;

    impl CellElement {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            let picker = self.ivars().picker.load();
            if let Some(picker) = &picker {
                picker.pick(self.ivars().index);
            }
            picker.is_some()
        }
    }
);

impl CellElement {
    fn new(main: MainThreadMarker, picker: &Retained<Picker>, index: usize) -> Retained<Self> {
        let picker = Weak::from_retained(picker);
        let this = Self::alloc(main).set_ivars(ElementIvars { picker, index });
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    /// Says what is in a cell. It looks like the tooltips of the system, which stay away once a key was
    /// pressed, and so for all that was searched for.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireIconTip"]
    #[ivars = OnceCell<(Retained<NSVisualEffectView>, Retained<NSTextField>)>]
    struct Tip;

    impl Tip {
        /// It is not in the way of the cells under it.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

impl Tip {
    fn new(main: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(main).set_ivars(OnceCell::new());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setWantsLayer(true);
        let shadow = NSShadow::new();
        shadow.setShadowColor(Some(&NSColor::blackColor().colorWithAlphaComponent(0.3)));
        shadow.setShadowBlurRadius(3.);
        shadow.setShadowOffset(NSSize::new(0., -1.));
        this.setShadow(Some(&shadow));
        let back = NSVisualEffectView::new(main);
        back.setMaterial(NSVisualEffectMaterial::ToolTip);
        back.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        back.setState(NSVisualEffectState::Active);
        back.setWantsLayer(true);
        if let Some(layer) = back.layer() {
            layer.setCornerRadius(6.);
            layer.setMasksToBounds(true);
        }
        let text = NSTextField::labelWithString(&NSString::new(), main);
        text.setFont(Some(&NSFont::toolTipsFontOfSize(0.)));
        back.addSubview(&text);
        this.addSubview(&back);
        this.setAccessibilityHidden(true);
        this.setHidden(true);
        this.ivars().set((back, text)).ok();
        this
    }

    /// Says it below a cell of the picker or, without room there, above it.
    fn show(&self, name: &str, cell: NSRect, within: NSSize) {
        const PAD: (f64, f64) = (7., 4.);
        const EDGE: f64 = 6.;
        let Some((back, text)) = self.ivars().get() else {
            return;
        };
        text.setStringValue(&NSString::from_str(name));
        let NSSize { width, height } = text.fittingSize();
        let (width, height) = (width.ceil() + 2. * PAD.0, height.ceil() + 2. * PAD.1);
        let width = width.min(within.width - 2. * EDGE);
        let NSRect { origin, size } = cell;
        let left = (origin.x + (size.width - width) / 2.).round();
        let below = origin.y + size.height + 3.;
        let top = if below + height + EDGE > within.height {
            origin.y - height - 3.
        } else {
            below
        };
        self.setFrame(rect(
            left.clamp(EDGE, within.width - EDGE - width),
            top,
            width,
            height,
        ));
        back.setFrame(rect(0., 0., width, height));
        text.setFrame(rect(PAD.0, PAD.1, width - 2. * PAD.0, height - 2. * PAD.1));
        self.setHidden(false);
    }
}

/// A disc of a colour, with a tick on the one that is chosen.
fn disc(color: Option<Color>, on: bool) -> Option<Retained<NSImage>> {
    const POINTS: f64 = 17.;
    let ink = color.map_or_else(NSColor::labelColor, theme::ns_color);
    if !on {
        return symbol("circle.fill", POINTS, &ink);
    }
    let mark = match color {
        Some(_) => NSColor::whiteColor(),
        // That of text is white itself in the dark.
        None => NSColor::windowBackgroundColor(),
    };
    checked(POINTS, &mark, &ink)
}

impl Picker {
    fn new(
        main: MainThreadMarker,
        current: Option<String>,
        of: Kinds,
        tell: (AsyncWindowContext, Tell),
    ) -> Retained<Self> {
        let own = current.as_deref().and_then(Symbol::parse);
        let (symbols, color) = (
            own.is_some() || of == Kinds::Symbols,
            own.and_then(|own| own.color),
        );
        let removable = current.is_some();
        let this = Self::alloc(main).set_ivars(Ivars {
            parts: OnceCell::new(),
            current: RefCell::new(current),
            of,
            symbols: Cell::new(symbols),
            color: Cell::new(color),
            found: RefCell::default(),
            chosen: Cell::default(),
            walked: Cell::default(),
            pressed: Cell::default(),
            hovered: Cell::default(),
            icons: Icons::default(),
            tell,
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        let target: &AnyObject = this.as_ref();

        let labels = ["Emoji", "Symbols"].map(NSString::from_str);
        let kinds = unsafe {
            NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
                &NSArray::from_retained_slice(&labels),
                NSSegmentSwitchTracking::SelectOne,
                Some(target),
                Some(sel!(quireTurn:)),
                main,
            )
        };
        kinds.setSelectedSegment(symbols.into());
        this.addSubview(&kinds);

        let field = NSSearchField::new(main);
        // SAFETY: The method takes the field, and both only point back weakly.
        unsafe {
            field.setDelegate(Some(ProtocolObject::from_ref(&*this)));
            field.setTarget(Some(target));
            field.setAction(Some(sel!(quireSearch:)));
        }
        this.addSubview(&field);

        let button = |title: &str, action| {
            let title = NSString::from_str(title);
            let button = unsafe {
                NSButton::buttonWithTitle_target_action(&title, Some(target), Some(action), main)
            };
            this.addSubview(&button);
            button
        };
        let colors = [None].into_iter().chain(Color::ALL.map(Some)).enumerate();
        let colors = colors.map(|(place, color)| {
            let name = color.map_or("Same as Text", Color::label);
            let dot = button(name, sel!(quireTint:));
            dot.setBordered(false);
            dot.setTitle(&NSString::new());
            dot.setTag(place as isize);
            let name = NSString::from_str(name);
            dot.setToolTip(Some(&name));
            dot.setAccessibilityLabel(Some(&name));
            dot
        });
        let colors = colors.collect();
        let picture = (of == Kinds::All).then(|| button("Choose Picture…", sel!(quirePicture:)));
        let remove = removable.then(|| button("Remove", sel!(quireRemove:)));

        let cells = Cells::alloc(main).set_ivars(Weak::from_retained(&this));
        let cells: Retained<Cells> =
            unsafe { msg_send![super(cells), initWithFrame: NSRect::ZERO] };
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::InVisibleRect
                    | NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveAlways,
                Some(cells.as_ref()),
                None,
            )
        };
        cells.addTrackingArea(&area);
        cells.setAccessibilityElement(true);
        cells.setAccessibilityRole(Some(unsafe { NSAccessibilityListRole }));
        let scroll = NSScrollView::new(main);
        scroll.setDrawsBackground(false);
        scroll.setHasVerticalScroller(true);
        scroll.setAutohidesScrollers(true);
        // One that is always there would take the room of the last column.
        scroll.setScrollerStyle(NSScrollerStyle::Overlay);
        scroll.setDocumentView(Some(&cells));
        this.addSubview(&scroll);

        let tip = Tip::new(main);
        this.addSubview(&tip);

        let parts = Parts {
            kinds,
            field,
            colors,
            scroll,
            cells,
            picture,
            remove,
            tip,
        };
        this.ivars().parts.set(parts).ok();
        this
    }

    /// Puts everything where it belongs, and says how high that is together. It stays as high with
    /// the colours, for which there are fewer cells to see.
    fn arrange(&self) -> f64 {
        let Some(parts) = self.ivars().parts.get() else {
            return 0.;
        };
        let symbols = self.ivars().symbols.get();
        let mut top = MARGIN;
        let NSSize { width, height } = parts.kinds.fittingSize();
        let only = self.ivars().of == Kinds::Symbols;
        parts.kinds.setHidden(only);
        if !only {
            parts
                .kinds
                .setFrame(rect(((WIDTH - width) / 2.).round(), top, width, height));
            top += height + GAP;
        }

        let height = parts.field.fittingSize().height;
        parts
            .field
            .setFrame(rect(MARGIN, top, WIDTH - 2. * MARGIN, height));
        let hint = if symbols {
            "Search symbols"
        } else {
            "Search, or paste an emoji"
        };
        parts
            .field
            .setPlaceholderString(Some(&NSString::from_str(hint)));
        top += height + GAP;

        let mut seen = DOWN * CELL;
        for (index, dot) in parts.colors.iter().enumerate() {
            dot.setHidden(!symbols || only);
            dot.setFrame(rect(INSET + index as f64 * CELL, top, CELL, COLORS));
        }
        if symbols && !only {
            top += COLORS + GAP / 2.;
            seen -= COLORS + GAP / 2.;
        }
        parts.scroll.setFrame(rect(0., top, WIDTH, seen));
        top += seen + GAP;

        let mut foot = 0_f64;
        for button in [&parts.picture, &parts.remove].into_iter().flatten() {
            foot = foot.max(button.fittingSize().height);
        }
        if let Some(button) = &parts.picture {
            let NSSize { width, height } = button.fittingSize();
            button.setFrame(rect(MARGIN, top, width, height));
        }
        if let Some(button) = &parts.remove {
            let NSSize { width, height } = button.fittingSize();
            button.setFrame(rect(WIDTH - MARGIN - width, top, width, height));
        }
        if foot > 0. { top + foot + MARGIN } else { top }
    }

    /// Now that it is in a window.
    fn begin(&self) {
        self.color_discs();
        self.search();
        self.focus();
        let found = self.ivars().found.borrow();
        let current = found.iter().position(|name| self.is_current(name));
        if let (Some(parts), Some(current)) = (self.ivars().parts.get(), current) {
            parts.cells.scrollRectToVisible(slot(current));
        }
    }

    fn focus(&self) {
        if let (Some(parts), Some(window)) = (self.ivars().parts.get(), self.window()) {
            window.makeFirstResponder(Some(&parts.field));
        }
    }

    fn typed(&self) -> String {
        let field = self
            .ivars()
            .parts
            .get()
            .map(|parts| parts.field.stringValue().to_string());
        field.unwrap_or_default().trim().to_owned()
    }

    /// What Return picks before anything is pointed at. It is not to be a surprise, so without
    /// something to search for there is none.
    fn first(&self) -> Option<usize> {
        (!self.typed().is_empty() && !self.ivars().found.borrow().is_empty()).then_some(0)
    }

    fn search(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let typed = self.typed();
        // An emoji that is pasted among the symbols is still meant.
        let any = self.ivars().of != Kinds::Symbols;
        if any && self.ivars().symbols.get() && emojis::get(&typed).is_some() {
            self.ivars().symbols.set(false);
            parts.kinds.setSelectedSegment(0);
            self.arrange();
        }
        let found = if self.ivars().symbols.get() {
            symbols::find(&typed)
        } else {
            emoji::find(&typed)
        };
        let rows = found.len().div_ceil(ACROSS);
        self.ivars().found.replace(found);
        self.ivars().walked.set(false);
        self.ivars().chosen.set(self.first());
        let seen = parts.scroll.contentSize().height;
        parts
            .cells
            .setFrameSize(NSSize::new(WIDTH, (rows as f64 * CELL).max(seen)));
        self.hover(None);
        parts.cells.scrollPoint(NSPoint::ZERO);
        parts.cells.setNeedsDisplay(true);
    }

    /// Whether the field is to leave a command alone, as it was for the cells.
    fn command(&self, command: Sel) -> bool {
        let steps = [
            (sel!(moveLeft:), Step::Left),
            (sel!(moveRight:), Step::Right),
            (sel!(moveUp:), Step::Up),
            (sel!(moveDown:), Step::Down),
        ];
        if let Some((_, way)) = steps.into_iter().find(|(name, _)| *name == command) {
            return self.walk(way);
        }
        if command == sel!(insertNewline:) {
            match self.ivars().chosen.get() {
                Some(chosen) => self.pick(chosen),
                None if self.typed().is_empty() => self.tell(IconEvent::Closed),
                // Nothing to pick leaves it open, to search for something else.
                None => {}
            }
            return true;
        }
        if command == sel!(cancelOperation:) {
            match self.ivars().parts.get() {
                Some(parts) if !parts.field.stringValue().is_empty() => {
                    parts.field.setStringValue(&NSString::new());
                    self.search();
                }
                _ => self.tell(IconEvent::Closed),
            }
            return true;
        }
        false
    }

    fn walk(&self, way: Step) -> bool {
        let walked = self.ivars().walked.get();
        if !walked && matches!(way, Step::Left | Step::Right) {
            return false;
        }
        self.hover(None);
        let count = self.ivars().found.borrow().len();
        let to = step(self.ivars().chosen.get(), count, way);
        self.ivars().walked.set(to.is_some());
        self.choose(to.or_else(|| self.first()));
        if let (Some(parts), Some(to)) = (self.ivars().parts.get(), to) {
            parts.cells.scrollRectToVisible(slot(to));
        }
        true
    }

    /// Has a cell say what is in it once the pointer has rested there. While one does, others follow
    /// at once.
    fn hover(&self, cell: Option<usize>) {
        if self.ivars().hovered.replace(cell) == cell {
            return;
        }
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let name = sel!(quireShowName:);
        // SAFETY: The method takes any object or none, and AppKit keeps the view until it was called.
        unsafe {
            let _: () = msg_send![
                NSView::class(),
                cancelPreviousPerformRequestsWithTarget: self,
                selector: name,
                object: None::<&AnyObject>
            ];
        }
        if cell.is_none() {
            parts.tip.setHidden(true);
        } else if parts.tip.isHidden() {
            unsafe {
                let _: () = msg_send![
                    self,
                    performSelector: name,
                    withObject: None::<&AnyObject>,
                    afterDelay: REST
                ];
            }
        } else {
            self.show_name();
        }
    }

    fn show_name(&self) {
        let (Some(parts), Some(cell)) = (self.ivars().parts.get(), self.ivars().hovered.get())
        else {
            return;
        };
        let found = self.ivars().found.borrow().get(cell).copied();
        if let Some(found) = found {
            let slot = parts.cells.convertRect_toView(slot(cell), Some(self));
            parts.tip.show(&title(found), slot, self.bounds().size);
        }
    }

    fn choose(&self, cell: Option<usize>) {
        let before = self.ivars().chosen.replace(cell);
        if let Some(parts) = self.ivars().parts.get().filter(|_| before != cell) {
            for cell in [before, cell].into_iter().flatten() {
                parts.cells.setNeedsDisplayInRect(slot(cell));
            }
        }
    }

    /// The icon that something found stands for.
    fn icon(&self, found: &str) -> String {
        if self.ivars().symbols.get() {
            Symbol {
                name: found,
                color: self.ivars().color.get(),
            }
            .to_string()
        } else {
            found.to_owned()
        }
    }

    fn is_current(&self, found: &str) -> bool {
        self.ivars().current.borrow().as_deref() == Some(self.icon(found).as_str())
    }

    fn pick(&self, cell: usize) {
        let found = self.ivars().found.borrow().get(cell).copied();
        if let Some(found) = found {
            self.tell(IconEvent::Picked {
                icon: self.icon(found),
                done: true,
            });
        }
    }

    fn tint(&self, color: Option<Color>) {
        self.ivars().color.set(color);
        self.color_discs();
        let current = self.ivars().current.borrow().clone();
        if let Some(own) = current.as_deref().and_then(Symbol::parse) {
            let icon = Symbol { color, ..own }.to_string();
            self.ivars().current.replace(Some(icon.clone()));
            self.tell(IconEvent::Picked { icon, done: false });
        }
        if let Some(parts) = self.ivars().parts.get() {
            parts.cells.setNeedsDisplay(true);
        }
    }

    fn color_discs(&self) {
        let Some(parts) = self.ivars().parts.get() else {
            return;
        };
        let own = self.ivars().color.get();
        let colors = [None].into_iter().chain(Color::ALL.map(Some));
        for (dot, color) in parts.colors.iter().zip(colors) {
            dot.setImage(disc(color, color == own).as_deref());
            dot.setAccessibilitySelected(color == own);
        }
    }

    fn tell(&self, event: IconEvent) {
        let (cx, tell) = self.ivars().tell.clone();
        // AppKit is still in the middle of what led here.
        cx.spawn(async move |cx| {
            cx.update(|window, cx| tell(&event, window, cx)).ok();
        })
        .detach();
    }

    fn draw(&self, cells: &Cells) {
        let ivars = self.ivars();
        let found = ivars.found.borrow();
        if found.is_empty() {
            let none = if ivars.symbols.get() {
                "No symbols found"
            } else {
                "No emoji found"
            };
            let look = attributes(13., &NSColor::secondaryLabelColor());
            let text = NSString::from_str(none);
            let NSSize { width, height } = unsafe { text.sizeWithAttributes(Some(&look)) };
            let all = cells.bounds().size;
            let at = NSPoint::new((all.width - width) / 2., (all.height - height) / 2.);
            return unsafe { text.drawAtPoint_withAttributes(at, Some(&look)) };
        }
        for (index, name) in found.iter().enumerate() {
            let slot = slot(index);
            if !cells.needsToDrawRect(slot) {
                continue;
            }
            let current = self.is_current(name);
            let chosen = ivars.chosen.get() == Some(index);
            if current || chosen {
                let fill = if current {
                    NSColor::controlAccentColor().colorWithAlphaComponent(0.3)
                } else {
                    NSColor::labelColor().colorWithAlphaComponent(0.1)
                };
                fill.setFill();
                let NSRect { origin, size } = slot;
                let within = rect(
                    origin.x + 1.,
                    origin.y + 1.,
                    size.width - 2.,
                    size.height - 2.,
                );
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(within, 7., 7.).fill();
            }
            let (icon, points) = if ivars.symbols.get() {
                (Icon::Chosen((*name).to_owned(), ivars.color.get()), 18.)
            } else {
                (Icon::Emoji((*name).to_owned()), 21.)
            };
            let NSPoint { x, y } = slot.origin;
            let into = rect(x + 4., y + 4., CELL - 8., CELL - 8.);
            ivars
                .icons
                .draw(&icon, into, points, &NSColor::labelColor());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_go_from_cell_to_cell_and_back_to_the_field() {
        assert_eq!(step(None, 25, Step::Down), Some(0));
        assert_eq!(step(None, 25, Step::Up), None);
        assert_eq!(step(None, 0, Step::Down), None);
        assert_eq!(step(Some(3), 25, Step::Down), Some(13));
        assert_eq!(step(Some(13), 25, Step::Up), Some(3));
        assert_eq!(step(Some(3), 25, Step::Up), None);
        assert_eq!(step(Some(0), 25, Step::Left), Some(0));
        assert_eq!(step(Some(9), 25, Step::Right), Some(10));
        assert_eq!(step(Some(24), 25, Step::Right), Some(24));
    }

    #[test]
    fn down_reaches_a_last_row_that_is_shorter() {
        assert_eq!(step(Some(18), 25, Step::Down), Some(24));
        assert_eq!(step(Some(22), 25, Step::Down), Some(22));
    }
}
