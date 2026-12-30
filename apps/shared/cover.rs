//! Pictures that fill a place of another shape, and which part of them is seen there.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    canvas, img, point, prelude::*, px, size, Bounds, Corners, Div, ImgResourceLoader, IntoElement,
    ObjectFit, Pixels, Resource, SharedString, Size,
};
use quire_core::Color;

use crate::theme;

/// What is seen when nobody has moved it, in percent of the way along what does not fit: the top of a
/// picture that is too tall, and the middle of one that is too wide.
pub fn usual(rest: Size<Pixels>) -> f32 {
    if rest.height > rest.width {
        0.
    } else {
        50.
    }
}

/// How much of a picture is left over when it fills `place`, which is on one side only.
fn left_over(own: Size<f32>, place: Size<Pixels>) -> Size<Pixels> {
    let scale = f32::max(
        place.width.as_f32() / own.width,
        place.height.as_f32() / own.height,
    );
    size(
        px(own.width * scale) - place.width,
        px(own.height * scale) - place.height,
    )
}

/// Fills all of what it is put in, `at` percent of the way along what does not fit. How much that is
/// can be found in `rest` once it has been drawn.
pub fn filling(
    path: PathBuf,
    at: Option<f32>,
    corners: Corners<Pixels>,
    rest: Rc<Cell<Size<Pixels>>>,
) -> impl IntoElement {
    let source = Resource::Path(Arc::from(path));
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            let Some(Ok(picture)) = window.use_asset::<ImgResourceLoader>(&source, cx) else {
                return;
            };
            let own = picture.size(0).map(|side| i32::from(side) as f32);
            if own.width < 1. || own.height < 1. {
                return;
            }
            let over = left_over(own, bounds.size);
            rest.set(over);
            let share = at.unwrap_or_else(|| usual(over)) / 100.;
            let whole = Bounds {
                origin: bounds.origin - point(over.width * share, over.height * share),
                size: bounds.size + over,
            };
            window
                .paint_image(bounds, whole, corners, picture, 0, false)
                .ok();
        },
    )
    .size_full()
}

/// Puts a cover into the top of a card, whose corners it has to have as well.
pub fn on_card(
    frame: Div,
    cover: &str,
    at: Option<u8>,
    root: &Path,
    corners: Corners<Pixels>,
) -> Div {
    match cover.strip_prefix("color:").and_then(Color::parse) {
        Some(color) => frame.bg(theme::ink(color).opacity(0.5)),
        None if cover.contains("://") => frame.child(
            img(SharedString::from(cover.to_owned()))
                .size_full()
                .rounded_t(corners.top_left)
                .object_fit(ObjectFit::Cover),
        ),
        None => frame.child(filling(
            root.join(cover),
            at.map(f32::from),
            corners,
            Rc::default(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_does_not_fit_is_left_over_on_one_side_only() {
        let place = |width: f32, height: f32| size(px(width), px(height));
        // As wide as the place, and far too tall.
        assert_eq!(
            left_over(size(400., 800.), place(800., 200.)),
            place(0., 1400.)
        );
        // As tall, and too wide.
        assert_eq!(
            left_over(size(3000., 100.), place(600., 200.)),
            place(5400., 0.)
        );
        assert_eq!(left_over(size(40., 10.), place(800., 200.)), place(0., 0.));
    }
}
