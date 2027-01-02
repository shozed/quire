//! The pictures in the folder that are on screen. GPUI keeps all it ever loaded, as large as the file has it,
//! once in memory and once more for each window. So those that no page shows any more are let go here.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, ImageCacheError, Img, ImgResourceLoader, RenderImage, Resource, Window, WindowId, img};

/// How long a picture is kept once its page was left. Going back to it soon, it is there at once.
const LINGER: Duration = Duration::from_secs(30);

thread_local! {
    static SHELF: RefCell<Shelf<WindowId, Arc<RenderImage>>> = RefCell::default();
}

/// Which pictures there are, and which windows show them.
struct Shelf<W, P> {
    /// How many pages each window has left so far.
    left: HashMap<W, u64>,
    kept: HashMap<Arc<Path>, Kept<W, P>>,
}

struct Kept<W, P> {
    /// `None` while it is being read, and if it cannot be.
    picture: Option<P>,
    /// How many pages each window had left when it last drew this.
    drawn: HashMap<W, u64>,
}

impl<W, P> Default for Shelf<W, P> {
    fn default() -> Self {
        Self { left: HashMap::new(), kept: HashMap::new() }
    }
}

impl<W: Copy + Eq + std::hash::Hash, P> Shelf<W, P> {
    fn draw(&mut self, path: &Arc<Path>, window: W, picture: Option<P>) {
        let left = self.left.get(&window).copied().unwrap_or_default();
        let empty = || Kept { picture: None, drawn: HashMap::new() };
        let kept = self.kept.entry(path.clone()).or_insert_with(empty);
        kept.picture = picture;
        kept.drawn.insert(window, left);
    }

    /// Returns how many pages the window has left now, which `let_go` is to be told.
    fn leave(&mut self, window: W) -> u64 {
        let left = self.left.entry(window).or_default();
        *left += 1;
        *left
    }

    /// Takes out what the window has not drawn since it had left that many pages, unless another window
    /// shows it.
    fn let_go(&mut self, window: W, left: u64) -> Vec<(Arc<Path>, Option<P>)> {
        let gone = self.kept.extract_if(|_, kept| {
            if kept.drawn.get(&window).is_some_and(|drawn| *drawn < left) {
                kept.drawn.remove(&window);
            }
            kept.drawn.is_empty()
        });
        gone.map(|(path, kept)| (path, kept.picture)).collect()
    }
}

/// The picture at `path` for what is being drawn, as soon as it has been read.
pub fn load(
    path: &Arc<Path>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
    let found = window.use_asset::<ImgResourceLoader>(&Resource::Path(path.clone()), cx);
    let picture = found.as_ref().and_then(|found| found.as_ref().ok()).cloned();
    SHELF.with_borrow_mut(|shelf| shelf.draw(path, window.window_handle().window_id(), picture));
    found
}

/// As GPUI's `img`, for a picture in the folder.
pub fn picture(path: PathBuf) -> Img {
    let path: Arc<Path> = path.into();
    img(move |window: &mut Window, cx: &mut App| load(&path, window, cx))
}

/// To be called when a window has left a page, or was closed with it. The pictures on it go a little later,
/// unless they have been drawn again by then.
pub fn leave(window: WindowId, cx: &mut App) {
    let left = SHELF.with_borrow_mut(|shelf| shelf.leave(window));
    cx.spawn(async move |cx| {
        cx.background_executor().timer(LINGER).await;
        cx.update(|cx| {
            for (path, picture) in SHELF.with_borrow_mut(|shelf| shelf.let_go(window, left)) {
                cx.remove_asset::<ImgResourceLoader>(&Resource::Path(path));
                if let Some(picture) = picture {
                    cx.drop_image(picture, None);
                }
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shelf(drawn: &[(&str, u8)]) -> Shelf<u8, ()> {
        let mut shelf = Shelf::default();
        for (path, window) in drawn {
            shelf.draw(&Path::new(path).into(), *window, Some(()));
        }
        shelf
    }

    fn names(gone: Vec<(Arc<Path>, Option<()>)>) -> Vec<String> {
        let mut names: Vec<_> = gone.iter().map(|(path, _)| path.display().to_string()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_picture_goes_with_its_page() {
        let mut shelf = shelf(&[("cover", 1), ("icon", 1)]);
        let left = shelf.leave(1);
        // The icon is in the pane as well.
        shelf.draw(&Path::new("icon").into(), 1, Some(()));
        assert_eq!(names(shelf.let_go(1, left)), ["cover"]);
        assert!(shelf.let_go(1, left).is_empty());
    }

    #[test]
    fn one_that_another_window_shows_stays() {
        let mut shelf = shelf(&[("cover", 1), ("cover", 2)]);
        let left = shelf.leave(1);
        assert!(shelf.let_go(1, left).is_empty());
        let left = shelf.leave(2);
        assert_eq!(names(shelf.let_go(2, left)), ["cover"]);
    }

    #[test]
    fn one_that_was_come_back_to_stays() {
        let mut shelf = shelf(&[("cover", 1)]);
        let first = shelf.leave(1);
        let second = shelf.leave(1);
        shelf.draw(&Path::new("cover").into(), 1, Some(()));
        assert!(shelf.let_go(1, first).is_empty());
        assert!(shelf.let_go(1, second).is_empty());
    }

    #[test]
    fn one_that_was_left_last_lingers_on_its_own() {
        let mut shelf = shelf(&[("first", 1)]);
        let first = shelf.leave(1);
        shelf.draw(&Path::new("second").into(), 1, Some(()));
        let second = shelf.leave(1);
        assert_eq!(names(shelf.let_go(1, first)), ["first"]);
        assert_eq!(names(shelf.let_go(1, second)), ["second"]);
    }
}
