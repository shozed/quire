//! Pictures that fill a place of another shape, and which part of them is seen there.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    canvas, point, prelude::*, px, size, Bounds, Corners, ImgResourceLoader, IntoElement, Pixels,
    Resource, Size,
};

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
