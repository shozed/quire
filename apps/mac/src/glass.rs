//! What the glass that floats over the page has around it.

use objc2_app_kit::{NSBezierPath, NSView, NSWindingRule};
use objc2_foundation::{NSRect, NSSize};
use objc2_quartz_core::{CAShapeLayer, CATransaction, kCAFillRuleEvenOdd};

use crate::ink::rect;

/// Room for the shadow on every side.
pub const SHADE: f64 = 44.;

/// The glass within a view, which is all of it but the shadow.
pub fn panel(view: &NSView) -> NSRect {
    let NSSize { width, height } = view.bounds().size;
    rect(SHADE, SHADE, width - 2. * SHADE, height - 2. * SHADE)
}

/// Glass has next to no shadow of its own. What it lets through must not be darker for this one,
/// so there is none of it under the glass. Its edges still take on some of it, which shows the more the
/// smaller the glass is. `shade` fills the view that the glass is in.
pub fn cast_shadow(shade: &NSView, view: &NSView, corner: f64, opacity: f32) {
    let bounds = view.bounds();
    shade.setFrame(bounds);
    let Some(layer) = shade.layer() else {
        return;
    };
    let panel = panel(view);
    let glass = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(panel, corner, corner);
    let around = NSBezierPath::bezierPathWithRect(bounds);
    around.appendBezierPath(&glass);
    around.setWindingRule(NSWindingRule::EvenOdd);
    CATransaction::begin();
    CATransaction::setDisableActions(true);
    let hole = CAShapeLayer::new();
    hole.setFrame(bounds);
    hole.setPath(Some(&around.CGPath()));
    hole.setFillRule(unsafe { kCAFillRuleEvenOdd });
    layer.setShadowPath(Some(&glass.CGPath()));
    layer.setShadowOpacity(opacity);
    layer.setShadowRadius(16.);
    layer.setShadowOffset(NSSize::new(0., -8.));
    unsafe { layer.setMask(Some(&hole)) };
    CATransaction::commit();
}
