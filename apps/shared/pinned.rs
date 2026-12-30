//! A column that stays in sight while what is beside it scrolls sideways.
//!
//! The column moves along with the scrolling, and the others are cut off where it stands. As nothing
//! lies over anything, what is under the mouse and what is seen there are always the same.

use gpui::{
    point, px, AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, ScrollHandle, Window,
};

/// Where the column is in what scrolls, if nothing does.
#[derive(Clone)]
pub struct Column {
    pub scroll: ScrollHandle,
    pub left: Pixels,
    pub width: Pixels,
}

impl Column {
    /// How far it has to move to stay in sight. The scrolling is settled before what is in it is
    /// placed, so this is always up to date by then.
    pub fn shift(&self) -> Pixels {
        // One that takes up most of the view would leave too little of the rest to scroll.
        if self.width > self.scroll.bounds().size.width * 0.6 {
            return px(0.);
        }
        (-self.scroll.offset().x - self.left).max(px(0.))
    }

    /// Something in the column.
    pub fn hold(&self, child: impl IntoElement) -> Pinned {
        Pinned {
            child: child.into_any_element(),
            column: self.clone(),
            within: true,
        }
    }

    /// Something beside it.
    pub fn beside(&self, child: impl IntoElement) -> Pinned {
        Pinned {
            child: child.into_any_element(),
            column: self.clone(),
            within: false,
        }
    }
}

pub struct Pinned {
    child: AnyElement,
    column: Column,
    within: bool,
}

impl Pinned {
    /// What is left of the view beside the column, once that has moved.
    fn mask(&self) -> Option<ContentMask<Pixels>> {
        if self.within || self.column.shift() == px(0.) {
            return None;
        }
        let view = self.column.scroll.bounds();
        let from = point(view.left() + self.column.width, view.top() - px(10_000.));
        let to = point(view.right().max(from.x), view.bottom() + px(10_000.));
        Some(ContentMask {
            bounds: Bounds::from_corners(from, to),
        })
    }
}

// The GPUI of the other apps does this by itself.
#[cfg(target_os = "macos")]
impl gpui::IntoElement for Pinned {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Pinned {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let shift = if self.within {
            self.column.shift()
        } else {
            px(0.)
        };
        let mask = self.mask();
        window.with_content_mask(mask, |window| {
            window.with_element_offset(point(shift, px(0.)), |window| {
                self.child.prepaint(window, cx);
            });
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let mask = self.mask();
        window.with_content_mask(mask, |window| self.child.paint(window, cx));
    }
}
