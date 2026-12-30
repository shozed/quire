//! The tabs as the toolbar shows them: one capsule with all of them in it, as in Safari. A single tab
//! is not shown, and its room is a part of the title bar like any other.
//!
//! An AppKit view, since what GPUI draws is under the toolbar and its drags move the window.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use objc2::rc::{Retained, Weak};
use objc2::runtime::AnyObject;
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, available, define_class, msg_send,
    sel,
};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityElement, NSAccessibilityRadioButtonRole,
    NSAccessibilityTabGroupRole, NSAppearanceCustomization, NSAppearanceNameAqua,
    NSAppearanceNameDarkAqua, NSBezierPath, NSBox, NSBoxType, NSColor, NSEvent, NSGlassEffectView,
    NSGraphicsContext, NSMenu, NSMenuItem, NSStringDrawing, NSTitlePosition, NSTrackingArea,
    NSTrackingAreaOptions, NSView, NSVisualEffectBlendingMode, NSVisualEffectMaterial,
    NSVisualEffectState, NSVisualEffectView, NSWindingRule, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSNumber, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSString, NSUserDefaults,
};

use crate::ink::{Icon, Icons, attributes, contains, rect};

/// As tall as the buttons beside it.
const HEIGHT: f64 = 36.;
/// Between the capsule and the tab in it that is shown.
const INSET: f64 = 3.;
const TAB: f64 = 250.;
const LEAST: f64 = 340.;
const ICON: f64 = 16.;
const GAP: f64 = 5.;
const CLOSE: f64 = 16.;
/// Narrower tabs have no room for a button that closes them.
const ROOMY: f64 = 72.;
/// From here on the title keeps clear of the button at all times.
const AMPLE: f64 = 150.;
/// Narrower tabs have room only for their icon.
const NARROW: f64 = 44.;
/// How long the tabs take to their new places.
const GLIDE: Duration = Duration::from_millis(280);

#[derive(Clone, Debug, PartialEq)]
pub enum TabEvent {
    Show(usize),
    Close(usize),
    CloseOthers(usize),
    Move(usize, usize),
    /// The tab under the pointer, and where its middle is in the window.
    Hover(Option<(usize, f32)>),
}

#[derive(Clone, PartialEq)]
pub struct Face {
    /// Which tab it is, wherever that goes.
    pub key: u64,
    pub icon: Icon,
    pub title: String,
}

#[derive(Clone, Default, PartialEq)]
pub struct Shown {
    pub faces: Vec<Face>,
    pub open: usize,
    /// The middle of what the tabs belong to, in the window.
    pub middle: f64,
    /// Whether the window is the one in use.
    pub active: bool,
}

#[derive(Clone, Copy)]
enum Press {
    Tab {
        index: usize,
        from: f64,
        moving: bool,
    },
    Close(usize),
}

/// Where everything is drawn, which is not yet where it belongs while the tabs move.
#[derive(Clone)]
struct Scene {
    capsule: NSRect,
    slots: Vec<NSRect>,
    pill: NSRect,
    /// How much of the way there it is, for each tab: what is new fades in.
    fade: Vec<f64>,
}

/// The tabs on the way from where they were.
struct Motion {
    began: Instant,
    capsule: NSRect,
    slots: HashMap<u64, NSRect>,
    /// Where the pill came from, if it goes to another tab. Else it stays with its own.
    pill: Option<NSRect>,
    /// Tells of every frame until it is over.
    link: Option<Retained<AnyObject>>,
}

impl Drop for Motion {
    fn drop(&mut self) {
        if let Some(link) = &self.link {
            let _: () = unsafe { msg_send![link, invalidate] };
        }
    }
}

/// What the bar is made of, from the back to the front.
struct Layers {
    /// Blurs the page under the tabs. Not glass, which would have an edge that catches the light.
    track: Retained<NSVisualEffectView>,
    /// What sets the track apart from the toolbar.
    shade: Retained<NSBox>,
    /// The tabs that are not shown.
    canvas: Retained<Canvas>,
    /// The tab that is shown.
    pill: Retained<NSGlassEffectView>,
    /// The tabs again, of which only what is on the pill can be seen. Glass keeps nothing sharp
    /// but its own content.
    front: Retained<Canvas>,
}

pub struct Ivars {
    layers: OnceCell<Layers>,
    shown: RefCell<Shown>,
    motion: RefCell<Option<Motion>>,
    /// The tab under the pointer, and whether that is on the button that closes it.
    hover: Cell<Option<(usize, bool)>>,
    press: Cell<Option<Press>>,
    icons: Icons,
    tell: Box<dyn Fn(TabEvent)>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireTabBar"]
    #[ivars = Ivars]
    pub struct TabBar;

    impl TabBar {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn moves_window(&self) -> bool {
            false
        }

        // All of it, as the toolbar would not move the window by what is beside the capsule.
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> *mut NSView {
            let local = self.convertPoint_fromView(point, unsafe { self.superview() }.as_deref());
            if contains(self.bounds(), local) {
                (self as *const Self as *mut Self).cast()
            } else {
                std::ptr::null_mut()
            }
        }

        #[unsafe(method(layout))]
        fn layout(&self) {
            let _: () = unsafe { msg_send![super(self), layout] };
            self.arrange();
        }

        #[unsafe(method(quireFrame:))]
        fn frame_passed(&self, _: &AnyObject) {
            let over = |motion: &Motion| motion.began.elapsed() >= GLIDE;
            if self.ivars().motion.borrow().as_ref().is_some_and(over) {
                self.ivars().motion.take();
            }
            self.arrange();
            self.redraw();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.point_at(Some(self.place(event)));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.point_at(Some(self.place(event)));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.point_at(None);
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            let place = self.place(event);
            let Some(index) = self.tab_at(place) else {
                return self.as_title_bar(event);
            };
            if self.on_close(index, place) {
                self.ivars().press.set(Some(Press::Close(index)));
                return;
            }
            let press = Press::Tab { index, from: place.x, moving: false };
            self.ivars().press.set(Some(press));
            self.tell(TabEvent::Show(index));
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            let place = self.place(event);
            let Some(Press::Tab { index, from, moving }) = self.ivars().press.get() else {
                return;
            };
            if !moving && (place.x - from).abs() < 5. {
                return;
            }
            let capsule = self.capsule();
            // Past either end is at that end, and above or below still counts.
            let x = place.x.clamp(capsule.origin.x, capsule.origin.x + capsule.size.width - 1.);
            let to = self.tab_at(NSPoint::new(x, HEIGHT / 2.)).unwrap_or(index);
            self.ivars().press.set(Some(Press::Tab { index: to, from, moving: true }));
            if to != index {
                self.tell(TabEvent::Move(index, to));
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            let place = self.place(event);
            if let Some(Press::Close(index)) = self.ivars().press.take()
                && self.tab_at(place) == Some(index)
                && self.on_close(index, place)
            {
                self.tell(TabEvent::Close(index));
            }
            self.point_at(Some(place));
        }

        #[unsafe(method(otherMouseUp:))]
        fn other_mouse_up(&self, event: &NSEvent) {
            if event.buttonNumber() == 2 && let Some(index) = self.tab_at(self.place(event)) {
                self.tell(TabEvent::Close(index));
            }
        }

        #[unsafe(method_id(menuForEvent:))]
        fn menu_for(&self, event: &NSEvent) -> Option<Retained<NSMenu>> {
            self.tab_at(self.place(event)).map(|index| self.menu(index))
        }

        #[unsafe(method(quireCloseTab:))]
        fn close_tab(&self, item: &NSMenuItem) {
            self.tell(TabEvent::Close(item.tag() as usize));
        }

        #[unsafe(method(quireCloseOthers:))]
        fn close_others(&self, item: &NSMenuItem) {
            self.tell(TabEvent::CloseOthers(item.tag() as usize));
        }

        #[unsafe(method_id(accessibilityChildren))]
        fn accessibility_children(&self) -> Option<Retained<NSArray>> {
            let shown = self.ivars().shown.borrow();
            let tabs: Vec<Retained<AnyObject>> = shown
                .faces
                .iter()
                .enumerate()
                .filter(|_| self.has_several())
                .map(|(index, face)| {
                    let tab = TabElement::new(self, index);
                    unsafe { tab.setAccessibilityParent(Some(self.as_ref())) };
                    tab.setAccessibilityRole(Some(unsafe { NSAccessibilityRadioButtonRole }));
                    tab.setAccessibilityLabel(Some(&NSString::from_str(&face.title)));
                    let open = NSNumber::new_bool(index == shown.open);
                    unsafe { tab.setAccessibilityValue(Some(&open)) };
                    if let Some(window) = self.window() {
                        let frame = self.convertRect_toView(self.slot(index), None);
                        tab.setAccessibilityFrame(window.convertRectToScreen(frame));
                    }
                    Retained::into_super(Retained::into_super(Retained::into_super(tab)))
                })
                .collect();
            Some(NSArray::from_retained_slice(&tabs))
        }
    }
);

struct CanvasIvars {
    bar: Weak<TabBar>,
    on_pill: bool,
}

define_class!(
    /// The titles, icons and buttons, either beside the pill or on it.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireTabCanvas"]
    #[ivars = CanvasIvars]
    struct Canvas;

    impl Canvas {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            let CanvasIvars { bar, on_pill } = self.ivars();
            if let Some(bar) = bar.load() {
                bar.draw(*on_pill);
            }
        }
    }
);

impl Canvas {
    fn new(bar: &Retained<TabBar>, on_pill: bool) -> Retained<Self> {
        let this = Self::alloc(bar.mtm()).set_ivars(CanvasIvars {
            bar: Weak::from_retained(bar),
            on_pill,
        });
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// Lies at `frame` and draws what the bar has in `part`, though it is only as large as that.
    fn show(&self, frame: NSRect, part: NSRect) {
        if self.frame() != frame || self.bounds() != part {
            self.setFrame(frame);
            self.setBoundsOrigin(part.origin);
            self.setNeedsDisplay(true);
        }
    }
}

struct ElementIvars {
    bar: Weak<TabBar>,
    index: usize,
}

define_class!(
    /// A tab as VoiceOver has it.
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireTabElement"]
    #[ivars = ElementIvars]
    struct TabElement;

    impl TabElement {
        #[unsafe(method(accessibilityPerformPress))]
        fn press(&self) -> bool {
            let bar = self.ivars().bar.load();
            if let Some(bar) = &bar {
                bar.tell(TabEvent::Show(self.ivars().index));
            }
            bar.is_some()
        }
    }
);

impl TabElement {
    fn new(bar: &TabBar, index: usize) -> Retained<Self> {
        let this = Self::alloc(bar.mtm()).set_ivars(ElementIvars {
            bar: Weak::new(bar),
            index,
        });
        unsafe { msg_send![super(this), init] }
    }
}

fn round(rect: NSRect) -> Retained<NSBezierPath> {
    let radius = rect.size.height / 2.;
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, radius, radius)
}

/// How wide the capsule is for so many tabs, with so much room.
fn breadth(tabs: usize, room: f64) -> f64 {
    (tabs as f64 * TAB).max(LEAST).min(room)
}

/// Quick at first and slow at the end.
fn eased(part: f64) -> f64 {
    1. - (1. - part.clamp(0., 1.)).powi(3)
}

fn between(from: NSRect, to: NSRect, part: f64) -> NSRect {
    let mix = |from: f64, to: f64| from + (to - from) * part;
    rect(
        mix(from.origin.x, to.origin.x),
        mix(from.origin.y, to.origin.y),
        mix(from.size.width, to.size.width),
        mix(from.size.height, to.size.height),
    )
}

impl TabBar {
    pub fn new(mtm: MainThreadMarker, tell: impl Fn(TabEvent) + 'static) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            layers: OnceCell::new(),
            shown: RefCell::default(),
            motion: RefCell::default(),
            hover: Cell::default(),
            press: Cell::default(),
            icons: Icons::default(),
            tell: Box::new(tell),
        });
        let this: Retained<Self> =
            unsafe { msg_send![super(this), initWithFrame: rect(0., 0., LEAST, HEIGHT)] };
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::InVisibleRect
                    | NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::ActiveInActiveApp,
                Some(this.as_ref()),
                None,
            )
        };
        this.addTrackingArea(&area);
        let track = NSVisualEffectView::new(mtm);
        // Takes the page's own color, and lets little enough through that titles can be read.
        track.setMaterial(NSVisualEffectMaterial::HeaderView);
        track.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
        // Or it would be opaque while another app is active.
        track.setState(NSVisualEffectState::Active);
        track.setWantsLayer(true);
        if let Some(layer) = track.layer() {
            layer.setCornerRadius(HEIGHT / 2.);
            layer.setMasksToBounds(true);
        }
        let shade = NSBox::new(mtm);
        shade.setBoxType(NSBoxType::Custom);
        shade.setTitlePosition(NSTitlePosition::NoTitle);
        shade.setBorderWidth(0.);
        track.addSubview(&shade);
        let canvas = Canvas::new(&this, false);
        let front = Canvas::new(&this, true);
        let content = NSView::new(mtm);
        content.addSubview(&front);
        let pill = NSGlassEffectView::new(mtm);
        pill.setCornerRadius(HEIGHT / 2. - INSET);
        pill.setContentView(Some(&content));
        this.addSubview(&track);
        this.addSubview(&canvas);
        this.addSubview(&pill);
        this.ivars()
            .layers
            .set(Layers {
                track,
                shade,
                canvas,
                pill,
                front,
            })
            .ok();
        this.setAccessibilityRole(Some(unsafe { NSAccessibilityTabGroupRole }));
        this.setAccessibilityLabel(Some(&NSString::from_str("Tabs")));
        // Takes all the room the buttons leave it. The capsule finds its own place in that.
        this.setTranslatesAutoresizingMaskIntoConstraints(false);
        this.heightAnchor()
            .constraintEqualToConstant(HEIGHT)
            .setActive(true);
        this.widthAnchor()
            .constraintGreaterThanOrEqualToConstant(100.)
            .setActive(true);
        let wide = this.widthAnchor().constraintEqualToConstant(5000.);
        wide.setPriority(200.);
        wide.setActive(true);
        this
    }

    pub fn show(&self, shown: Shown) {
        if *self.ivars().shown.borrow() == shown {
            // The toolbar may have moved the bar without a word.
            return self.arrange();
        }
        let scene = self.scene();
        let before = self.ivars().shown.replace(shown);
        self.glide(&before, scene);
        self.arrange();
        self.redraw();
        // What is under the pointer may be another tab now.
        if self.ivars().hover.get().is_some()
            && let Some(window) = self.window()
        {
            let place = window.mouseLocationOutsideOfEventStream();
            self.point_at(Some(self.convertPoint_fromView(place, None)));
        }
    }

    fn tell(&self, event: TabEvent) {
        (self.ivars().tell)(event);
    }

    fn redraw(&self) {
        if let Some(layers) = self.ivars().layers.get() {
            layers.canvas.setNeedsDisplay(true);
            layers.front.setNeedsDisplay(true);
        }
    }

    /// Has the tabs move from where they were in `scene` to where they belong now.
    fn glide(&self, before: &Shown, scene: Scene) {
        let (moves, switches) = {
            let shown = self.ivars().shown.borrow();
            let keys = |shown: &Shown| shown.faces.iter().map(|face| face.key).collect::<Vec<_>>();
            let (old, new) = (keys(before), keys(&shown));
            // Other tabs altogether, as when a folder is opened, have nowhere to come from.
            let same = new.iter().any(|key| old.contains(key));
            let switches = old == new && before.open != shown.open;
            (same && (old != new || switches), switches)
        };
        // The bar comes and goes at once: its glass cannot fade, and would be left hanging there.
        let several = before.faces.len() > 1 && self.has_several();
        if several && !moves {
            return;
        }
        self.ivars().motion.take();
        if !several || NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            return;
        }
        let link: Option<Retained<AnyObject>> =
            unsafe { msg_send![self, displayLinkWithTarget: self, selector: sel!(quireFrame:)] };
        if let Some(link) = &link {
            let (turns, modes) = (NSRunLoop::currentRunLoop(), unsafe { NSRunLoopCommonModes });
            let _: () = unsafe { msg_send![link, addToRunLoop: &*turns, forMode: modes] };
        }
        let keys = before.faces.iter().map(|face| face.key);
        self.ivars().motion.replace(Some(Motion {
            began: Instant::now(),
            capsule: scene.capsule,
            slots: keys.zip(scene.slots).collect(),
            pill: switches.then_some(scene.pill),
            link,
        }));
    }

    fn scene(&self) -> Scene {
        let shown = self.ivars().shown.borrow();
        let capsule = self.capsule();
        let slots: Vec<NSRect> = (0..shown.faces.len())
            .map(|index| self.slot(index))
            .collect();
        let still = Scene {
            capsule,
            pill: self.slot(shown.open),
            fade: vec![1.; slots.len()],
            slots,
        };
        let motion = self.ivars().motion.borrow();
        let Some(motion) = motion.as_ref() else {
            return still;
        };
        let part = eased(motion.began.elapsed().as_secs_f64() / GLIDE.as_secs_f64());
        // New tabs come out of the end of the capsule.
        let end = motion.capsule.origin.x + motion.capsule.size.width - INSET;
        let places = shown.faces.iter().zip(&still.slots).map(|(face, slot)| {
            let new = rect(end, INSET, 0., slot.size.height);
            match motion.slots.get(&face.key) {
                Some(from) => (between(*from, *slot, part), 1.),
                None => (between(new, *slot, part), part),
            }
        });
        let (slots, fade): (Vec<NSRect>, _) = places.unzip();
        let pill = match motion.pill {
            Some(from) => between(from, still.pill, part),
            None => slots.get(shown.open).copied().unwrap_or(still.pill),
        };
        Scene {
            capsule: between(motion.capsule, still.capsule, part),
            pill,
            slots,
            fade,
        }
    }

    /// Puts the glass where the tabs are drawn.
    fn arrange(&self) {
        let Some(Layers {
            track,
            shade,
            canvas,
            pill,
            front,
        }) = self.ivars().layers.get()
        else {
            return;
        };
        let Scene {
            capsule,
            pill: slot,
            ..
        } = self.scene();
        // Not the bar itself, which the toolbar would give no room, and which moves the window.
        let hidden = !self.has_several();
        track.setHidden(hidden);
        canvas.setHidden(hidden);
        pill.setHidden(hidden);
        self.setAccessibilityElement(!hidden);
        if track.frame() != capsule {
            track.setFrame(capsule);
            shade.setFrame(rect(0., 0., capsule.size.width, capsule.size.height));
        }
        canvas.show(capsule, capsule);
        if pill.frame() != slot {
            pill.setFrame(slot);
        }
        front.show(rect(0., 0., slot.size.width, slot.size.height), slot);
        let dark = self.is_dark();
        let (white, strength) = if dark { (1., 0.1) } else { (0., 0.07) };
        shade.setFillColor(&NSColor::colorWithWhite_alpha(white, strength));
        // Dark glass was darker than the track before macOS 27, where Safari lightens it too.
        let lighter = NSColor::colorWithWhite_alpha(1., 0.25);
        pill.setTintColor((dark && !available!(macos = 27.0)).then_some(&*lighter));
    }

    /// What a click on an empty part of the title bar does.
    fn as_title_bar(&self, event: &NSEvent) {
        let Some(window) = self.window() else {
            return;
        };
        if event.clickCount() != 2 {
            return window.performWindowDragWithEvent(event);
        }
        // As chosen in System Settings, under Desktop & Dock.
        let key = NSString::from_str("AppleActionOnDoubleClick");
        let wanted = NSUserDefaults::standardUserDefaults().stringForKey(&key);
        match wanted.map(|wanted| wanted.to_string()).as_deref() {
            Some("None") => {}
            Some("Minimize") => window.performMiniaturize(None),
            _ => window.performZoom(None),
        }
    }

    fn count(&self) -> usize {
        self.ivars().shown.borrow().faces.len()
    }

    /// Whether there is anything to choose between, and so to show.
    fn has_several(&self) -> bool {
        self.count() > 1
    }

    fn place(&self, event: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(event.locationInWindow(), None)
    }

    fn capsule(&self) -> NSRect {
        let room = self.bounds().size.width;
        let width = breadth(self.count(), room);
        let middle = NSPoint::new(self.ivars().shown.borrow().middle, 0.);
        let middle = self.convertPoint_fromView(middle, None).x;
        let x = (middle - width / 2.).clamp(0., (room - width).max(0.));
        rect(x.round(), 0., width, HEIGHT)
    }

    fn slot(&self, index: usize) -> NSRect {
        let capsule = self.capsule();
        let width = (capsule.size.width - 2. * INSET) / self.count().max(1) as f64;
        let x = capsule.origin.x + INSET + width * index as f64;
        rect(x, INSET, width, HEIGHT - 2. * INSET)
    }

    fn tab_at(&self, place: NSPoint) -> Option<usize> {
        let capsule = self.capsule();
        let count = self.count();
        if !self.has_several() || !contains(capsule, place) {
            return None;
        }
        let part = (place.x - capsule.origin.x - INSET) / (capsule.size.width - 2. * INSET);
        Some(((part * count as f64).max(0.) as usize).min(count - 1))
    }

    fn close_button(&self, slot: NSRect) -> Option<NSRect> {
        let middle = slot.origin.y + slot.size.height / 2.;
        (self.has_several() && slot.size.width >= ROOMY)
            .then(|| rect(slot.origin.x + 7., middle - CLOSE / 2., CLOSE, CLOSE))
    }

    fn on_close(&self, index: usize, place: NSPoint) -> bool {
        self.close_button(self.slot(index)).is_some_and(|button| {
            // A little more than what is drawn.
            let NSRect { origin, size } = button;
            contains(
                rect(
                    origin.x - 3.,
                    origin.y - 3.,
                    size.width + 6.,
                    size.height + 6.,
                ),
                place,
            )
        })
    }

    fn point_at(&self, place: Option<NSPoint>) {
        let hover = place
            .and_then(|place| Some((self.tab_at(place)?, place)))
            .map(|(index, place)| (index, self.on_close(index, place)));
        let before = self.ivars().hover.replace(hover);
        if before == hover {
            return;
        }
        self.redraw();
        let tab = hover.map(|(index, _)| index);
        if before.map(|(index, _)| index) != tab {
            self.tell(TabEvent::Hover(tab.map(|index| {
                let slot = self.slot(index);
                let middle = NSPoint::new(slot.origin.x + slot.size.width / 2., 0.);
                (index, self.convertPoint_toView(middle, None).x as f32)
            })));
        }
    }

    fn menu(&self, index: usize) -> Retained<NSMenu> {
        let menu = NSMenu::new(self.mtm());
        menu.setAutoenablesItems(false);
        for (title, action) in [
            ("Close Tab", sel!(quireCloseTab:)),
            ("Close Other Tabs", sel!(quireCloseOthers:)),
        ] {
            let item = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(self.mtm()),
                    &NSString::from_str(title),
                    Some(action),
                    &NSString::new(),
                )
            };
            unsafe { item.setTarget(Some(self.as_ref())) };
            item.setTag(index as isize);
            menu.addItem(&item);
        }
        menu
    }

    // ------------------------------------------------------------ drawing

    fn is_dark(&self) -> bool {
        let (light, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
        let names = NSArray::from_slice(&[light, dark]);
        self.effectiveAppearance()
            .bestMatchFromAppearancesWithNames(&names)
            .is_some_and(|name| &*name == dark)
    }

    /// Draws the tabs, or what there is of them on the pill.
    fn draw(&self, on_pill: bool) {
        let shown = self.ivars().shown.borrow().clone();
        if shown.faces.is_empty() {
            return;
        }
        let dark = self.is_dark();
        let label = |strength: f64| {
            let strength = if shown.active {
                strength
            } else {
                strength * 0.6
            };
            NSColor::labelColor().colorWithAlphaComponent(strength)
        };
        let hover = self.ivars().hover.get();
        let scene = self.scene();
        if !on_pill {
            let beside = NSBezierPath::bezierPathWithRect(scene.capsule);
            beside.appendBezierPath(&round(scene.pill));
            beside.setWindingRule(NSWindingRule::EvenOdd);
            beside.addClip();
        }
        for (index, face) in shown.faces.iter().enumerate() {
            let (slot, fade) = (scene.slots[index], scene.fade[index]);
            let open = index == shown.open;
            let over = hover.filter(|(over, _)| *over == index);
            if !open && over.is_some() {
                NSColor::labelColor()
                    .colorWithAlphaComponent(0.06)
                    .setFill();
                round(slot).fill();
            }
            let beside =
                |other: usize| other == shown.open || hover.is_some_and(|(over, _)| over == other);
            if index > 0 && !beside(index) && !beside(index - 1) {
                NSColor::separatorColor().setFill();
                NSBezierPath::fillRect(rect(slot.origin.x - 0.5, HEIGHT / 2. - 8., 1., 16.));
            }
            // Laid out as it will be, so that a title is not cut short on the way.
            let wide = self.slot(index).size.width;
            let middle = slot.origin.x + slot.size.width / 2.;
            let room = rect(middle - wide / 2., slot.origin.y, wide, slot.size.height);
            NSGraphicsContext::saveGraphicsState_class();
            NSBezierPath::clipRect(slot);
            self.draw_face(face, room, over.is_some(), &label(0.9 * fade));
            NSGraphicsContext::restoreGraphicsState_class();
            if let (Some((_, on)), Some(button)) = (over, self.close_button(slot)) {
                draw_close(button, &label(if on { 0.9 } else { 0.55 }), dark);
            }
        }
    }

    /// The icon and the title, together in the middle.
    fn draw_face(&self, face: &Face, slot: NSRect, over: bool, color: &NSColor) {
        let NSRect { origin, size } = slot;
        let middle = origin.y + size.height / 2.;
        let narrow = size.width < NARROW;
        let button = 7. + CLOSE + GAP;
        // Where room is short, the title makes way for the button only while that is there.
        let (left, right) = match size.width {
            ROOMY..AMPLE => (if over { button } else { 8. }, 8.),
            AMPLE.. => (button, button),
            _ => (6., 6.),
        };
        let room = size.width - left - right - ICON - GAP;
        let title = NSString::from_str(&face.title);
        let look = attributes(13., color);
        let wants = unsafe { title.sizeWithAttributes(Some(&look)) };
        let width = if narrow {
            0.
        } else {
            wants.width.ceil().min(room).max(0.)
        };
        let whole = if narrow { ICON } else { ICON + GAP + width };
        let x = if narrow {
            origin.x + (size.width - whole) / 2.
        } else {
            origin.x + left + (size.width - left - right - whole) / 2.
        };
        let square = rect(x, middle - ICON / 2., ICON, ICON);
        self.ivars().icons.draw(&face.icon, square, 13., color);
        if !narrow {
            let line = rect(
                x + ICON + GAP,
                middle - wants.height / 2.,
                width,
                wants.height,
            );
            unsafe { title.drawInRect_withAttributes(line, Some(&look)) };
        }
    }
}

fn draw_close(button: NSRect, color: &NSColor, dark: bool) {
    color.setFill();
    round(button).fill();
    let cross = NSBezierPath::new();
    let NSRect { origin, size } = button;
    let (near, far) = (size.width * 0.33, size.width * 0.67);
    let point = |x, y| NSPoint::new(origin.x + x, origin.y + y);
    cross.moveToPoint(point(near, near));
    cross.lineToPoint(point(far, far));
    cross.moveToPoint(point(far, near));
    cross.lineToPoint(point(near, far));
    cross.setLineWidth(1.4);
    NSColor::colorWithWhite_alpha(if dark { 0.15 } else { 1. }, 1.).setStroke();
    cross.stroke();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_starts_where_it_was_and_ends_where_it_belongs() {
        let (from, to) = (rect(10., 0., 20., 36.), rect(50., 0., 80., 36.));
        assert_eq!(between(from, to, eased(0.)), from);
        assert_eq!(between(from, to, eased(1.)), to);
        assert_eq!(between(from, to, eased(7.)), to);
        assert!(eased(0.5) > 0.5);
    }

    #[test]
    fn the_capsule_grows_with_the_tabs_up_to_the_room() {
        assert_eq!(breadth(1, 900.), LEAST);
        assert_eq!(breadth(2, 900.), 2. * TAB);
        assert_eq!(breadth(9, 900.), 900.);
        assert_eq!(breadth(1, 120.), 120.);
    }
}
