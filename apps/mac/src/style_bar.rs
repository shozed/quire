//! The bar over a selection, as the one that an iPhone has there: a capsule of glass with thin lines
//! between its buttons. To add a link, it makes way for a field on the same glass.
//!
//! An AppKit view, as it is of glass. It only draws, and what lies under it takes the clicks.

use std::cell::{Cell, OnceCell, RefCell};

use gpui::{Bounds, IntoElement, Pixels, Point, Styled, Window, canvas, point, px};
use native_gpui::{Layer, NativeHost};
use objc2::rc::Retained;
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSBezierPath, NSColor, NSEvent, NSGlassEffectView, NSStringDrawing, NSTrackingArea,
    NSTrackingAreaOptions, NSView,
};
use objc2_foundation::{NSPoint, NSRect, NSString};

use crate::glass::{SHADE, cast_shadow, panel};
use crate::ink::{Icon, Icons, contains, medium, rect};

/// Tells it apart from the other native views of the window.
const KEY: u64 = u64::from_be_bytes(*b"quirebar");

pub const HEIGHT: f32 = 36.;
/// How wide each button is.
pub const BUTTON: f32 = 38.;
/// Between the edge and the buttons.
pub const EDGE: f32 = 4.;

/// How wide it is, with its nine buttons. The field gets as much room.
pub const WIDTH: f32 = 2. * EDGE + 9. * BUTTON;
/// Where a field has room beside its symbol.
pub const FIELD_LEFT: f32 = EDGE + BUTTON - 6.;

const LINE: f64 = 14.;
/// How high what is behind a button gets when the pointer is over it.
const HOVER: f64 = 28.;
const ICON: f64 = 24.;
const TEXT: f64 = 15.;

/// Red, green and blue.
type Paint = (u8, u8, u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign {
    Symbol(&'static str),
    /// A letter with a line of this colour under it, for the colour of the text.
    Text(Paint),
    /// A letter on a patch of this colour, for the one behind it.
    Background(Paint),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub sign: Sign,
    /// Whether the selection has this style already.
    pub on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Contents {
    Buttons(Vec<Button>),
    /// The caller puts the field over it, `FIELD_LEFT` from its edge.
    Field {
        /// The symbol in front of the field.
        symbol: &'static str,
    },
}

/// Where to put a bar of this width: in the middle above what is selected, or below it if the toolbar
/// is there. Nowhere if nothing of the selection is to be seen. `page` is what is to be seen of the page.
pub fn place(selected: Bounds<Pixels>, width: f32, page: Bounds<Pixels>) -> Option<Point<Pixels>> {
    /// Between the bar and the selection.
    const GAP: Pixels = px(8.);
    /// What is left free above it, for the toolbar, and below it.
    const TOP: Pixels = px(56.);
    const BOTTOM: Pixels = px(12.);
    const SIDE: Pixels = px(12.);
    let (highest, lowest) = (page.top() + TOP, page.bottom() - BOTTOM - px(HEIGHT));
    if selected.bottom() <= highest || selected.top() >= page.bottom() {
        return None;
    }
    let above = selected.top() - GAP - px(HEIGHT);
    let below = selected.bottom() + GAP;
    let top = if above >= highest {
        above
    } else if below <= lowest {
        below
    } else {
        highest
    };
    let left = selected.center().x - px(width / 2.);
    let left = left
        .min(page.right() - SIDE - px(width))
        .max(page.left() + SIDE);
    Some(point(left.round(), top.round()))
}

/// As large as what it is in, which is to be of `WIDTH` and `HEIGHT`.
pub fn style_bar(contents: Contents) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window: &mut Window, cx| {
            let around = bounds.dilate(px(SHADE as f32));
            let mask = Bounds::new(Point::default(), window.viewport_size());
            let host = NativeHost::get(window, cx);
            let bar = host.place(KEY, Layer::Above, around, mask, |mtm, _| StyleBar::new(mtm));
            bar.show(contents);
        },
    )
    .size_full()
}

struct Parts {
    /// Casts the shadow, and has a hole where the glass is.
    shade: Retained<NSView>,
    glass: Retained<NSGlassEffectView>,
    face: Retained<Face>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireStyleBar"]
    #[ivars = OnceCell<Parts>]
    struct StyleBar;

    impl StyleBar {
        #[unsafe(method(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> *mut NSView {
            std::ptr::null_mut()
        }
    }
);

struct FaceIvars {
    contents: RefCell<Contents>,
    hovered: Cell<Option<usize>>,
    icons: Icons,
}

define_class!(
    /// What is on the glass.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "QuireStyleFace"]
    #[ivars = FaceIvars]
    struct Face;

    impl Face {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            self.draw();
        }

        #[unsafe(method(mouseEntered:))]
        fn mouse_entered(&self, event: &NSEvent) {
            self.hover(self.button_under(event));
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &NSEvent) {
            self.hover(self.button_under(event));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.hover(None);
        }
    }
);

/// Where the button at `index` is.
fn slot(index: usize) -> NSRect {
    let left = f64::from(EDGE + index as f32 * BUTTON);
    rect(left, 0., f64::from(BUTTON), f64::from(HEIGHT))
}

fn painted((red, green, blue): Paint) -> Retained<NSColor> {
    let [red, green, blue] = [red, green, blue].map(|byte| f64::from(byte) / 255.);
    NSColor::colorWithSRGBRed_green_blue_alpha(red, green, blue, 1.)
}

/// Whether black is easier to read on it than white, by how bright each part looks.
fn is_bright((red, green, blue): Paint) -> bool {
    0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue) > 170.
}

impl Face {
    fn button_under(&self, event: &NSEvent) -> Option<usize> {
        let place = self.convertPoint_fromView(event.locationInWindow(), None);
        let count = match &*self.ivars().contents.borrow() {
            Contents::Buttons(buttons) => buttons.len(),
            Contents::Field { .. } => 0,
        };
        (0..count).find(|&index| contains(slot(index), place))
    }

    fn hover(&self, index: Option<usize>) {
        if self.ivars().hovered.replace(index) != index {
            self.setNeedsDisplay(true);
        }
    }

    fn draw(&self) {
        match &*self.ivars().contents.borrow() {
            Contents::Buttons(buttons) => self.draw_buttons(buttons),
            Contents::Field { symbol } => {
                self.draw_symbol(symbol, slot(0), &NSColor::labelColor());
            }
        }
    }

    /// Draws one in the middle of a button.
    fn draw_symbol(&self, symbol: &'static str, slot: NSRect, color: &NSColor) {
        let NSRect { origin, size } = slot;
        let (left, up) = ((size.width - ICON) / 2., (size.height - ICON) / 2.);
        let into = rect(origin.x + left, origin.y + up, ICON, ICON);
        self.ivars()
            .icons
            .draw(&Icon::Plain(symbol), into, TEXT, color);
    }

    /// Draws the letter that shows a colour, higher by `up` than the middle of a button.
    fn draw_letter(slot: NSRect, up: f64, points: f64, color: &NSColor) {
        let letter = NSString::from_str("A");
        let look = medium(points, color);
        let size = unsafe { letter.sizeWithAttributes(Some(&look)) };
        let x = slot.origin.x + (slot.size.width - size.width) / 2.;
        let y = slot.origin.y + (slot.size.height - size.height) / 2. + up;
        unsafe { letter.drawAtPoint_withAttributes(NSPoint::new(x, y), Some(&look)) };
    }

    fn draw_sign(&self, sign: Sign, slot: NSRect, color: &NSColor) {
        /// The line under the letter, and how far its middle is below that of the button.
        const LINE: (f64, f64, f64) = (14., 3., 8.);
        const PATCH: f64 = 17.;
        let middle = NSPoint::new(
            slot.origin.x + slot.size.width / 2.,
            slot.origin.y + slot.size.height / 2.,
        );
        let fill = |paint: Paint, (width, high): (f64, f64), down: f64, corner: f64| {
            let area = rect(
                middle.x - width / 2.,
                middle.y - down - high / 2.,
                width,
                high,
            );
            painted(paint).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, corner, corner).fill();
        };
        match sign {
            Sign::Symbol(symbol) => self.draw_symbol(symbol, slot, color),
            Sign::Text(paint) => {
                fill(paint, (LINE.0, LINE.1), LINE.2, LINE.1 / 2.);
                Self::draw_letter(slot, 2., 14., color);
            }
            Sign::Background(paint) => {
                fill(paint, (PATCH, PATCH), 0., 4.5);
                let letter = if is_bright(paint) {
                    NSColor::blackColor().colorWithAlphaComponent(0.85)
                } else {
                    NSColor::whiteColor()
                };
                Self::draw_letter(slot, 0., 12.5, &letter);
            }
        }
    }

    fn draw_buttons(&self, buttons: &[Button]) {
        let hovered = self.ivars().hovered.get();
        let label = NSColor::labelColor();
        for (index, button) in buttons.iter().enumerate() {
            let NSRect { origin, size } = slot(index);
            if hovered == Some(index) {
                let up = (size.height - HOVER) / 2.;
                let area = rect(origin.x + 1., up, size.width - 2., HOVER);
                let corner = HOVER / 2.;
                label.colorWithAlphaComponent(0.08).setFill();
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(area, corner, corner)
                    .fill();
            }
            // The one that the pointer is over is parted from the others by what is behind it.
            let next = hovered.is_some_and(|hovered| hovered == index || hovered == index + 1);
            if index + 1 < buttons.len() && !next {
                NSColor::separatorColor().setFill();
                let left = origin.x + size.width - 0.5;
                NSBezierPath::fillRect(rect(left, (size.height - LINE) / 2., 1., LINE));
            }
            let color = if button.on {
                &NSColor::controlAccentColor()
            } else {
                &label
            };
            self.draw_sign(button.sign, slot(index), color);
        }
    }
}

impl StyleBar {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(OnceCell::new());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        let face = Face::alloc(mtm).set_ivars(FaceIvars {
            contents: RefCell::new(Contents::Buttons(Vec::new())),
            hovered: Cell::default(),
            icons: Icons::default(),
        });
        let face: Retained<Face> = unsafe { msg_send![super(face), initWithFrame: NSRect::ZERO] };
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                NSRect::ZERO,
                NSTrackingAreaOptions::InVisibleRect
                    | NSTrackingAreaOptions::MouseEnteredAndExited
                    | NSTrackingAreaOptions::MouseMoved
                    | NSTrackingAreaOptions::ActiveInKeyWindow,
                Some(face.as_ref()),
                None,
            )
        };
        face.addTrackingArea(&area);
        let glass = NSGlassEffectView::new(mtm);
        glass.setCornerRadius(f64::from(HEIGHT) / 2.);
        glass.setContentView(Some(&face));
        let shade = NSView::new(mtm);
        shade.setWantsLayer(true);
        this.addSubview(&shade);
        this.addSubview(&glass);
        this.ivars().set(Parts { shade, glass, face }).ok();
        this
    }

    fn show(&self, contents: Contents) {
        let Some(parts) = self.ivars().get() else {
            return;
        };
        let panel = panel(self);
        if parts.glass.frame() != panel {
            parts.glass.setFrame(panel);
            parts
                .face
                .setFrame(rect(0., 0., panel.size.width, panel.size.height));
            cast_shadow(&parts.shade, self, f64::from(HEIGHT) / 2., 0.12);
        }
        if *parts.face.ivars().contents.borrow() != contents {
            parts.face.ivars().contents.replace(contents);
            parts.face.setNeedsDisplay(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    fn placed(left: f32, top: f32, wide: f32, high: f32) -> Option<(f32, f32)> {
        let selected = Bounds::new(point(px(left), px(top)), size(px(wide), px(high)));
        let page = Bounds::new(point(px(200.), px(0.)), size(px(700.), px(600.)));
        place(selected, 300., page).map(|at| (at.x.into(), at.y.into()))
    }

    #[test]
    fn the_letter_can_be_read_on_any_patch() {
        assert!(is_bright((255, 204, 0)));
        assert!(!is_bright((0, 122, 255)));
        assert!(!is_bright((40, 40, 40)));
    }

    #[test]
    fn it_is_in_the_middle_above_the_selection() {
        assert_eq!(placed(400., 300., 100., 20.), Some((300., 256.)));
    }

    #[test]
    fn it_stays_within_the_page() {
        assert_eq!(placed(220., 300., 40., 20.), Some((212., 256.)));
        assert_eq!(placed(850., 300., 40., 20.), Some((588., 256.)));
    }

    #[test]
    fn it_goes_below_where_the_toolbar_would_be_in_the_way() {
        assert_eq!(placed(400., 80., 100., 20.), Some((300., 108.)));
    }

    #[test]
    fn it_stays_at_the_top_of_a_selection_that_fills_the_window() {
        assert_eq!(placed(400., -50., 100., 900.), Some((300., 56.)));
    }

    #[test]
    fn it_goes_with_a_selection_that_is_scrolled_away() {
        assert_eq!(placed(400., -40., 100., 20.), None);
        assert_eq!(placed(400., 700., 100., 20.), None);
    }
}
