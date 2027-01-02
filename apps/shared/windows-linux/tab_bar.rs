//! What the tabs do in the same way on Windows and on Linux.

use super::*;

/// Where the tab `key` goes when the pointer is at `x`, over the tab `over`. Only once it is beyond the
/// middle of that, or two of different widths would change places for ever.
pub(super) fn target(
    keys: &[u64],
    key: u64,
    over: usize,
    bounds: Bounds<Pixels>,
    x: Pixels,
) -> Option<(usize, usize)> {
    let from = keys.iter().position(|other| *other == key)?;
    let beyond = match from.cmp(&over) {
        std::cmp::Ordering::Less => x > bounds.center().x,
        std::cmp::Ordering::Greater => x < bounds.center().x,
        std::cmp::Ordering::Equal => false,
    };
    beyond.then_some((from, over))
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn a_tab_moves_once_it_is_over_half_of_another() {
        let keys = [7, 8, 9];
        let bounds = Bounds::new(point(px(100.), px(0.)), size(px(100.), px(36.)));
        assert_eq!(target(&keys, 7, 1, bounds, px(120.)), None);
        assert_eq!(target(&keys, 7, 1, bounds, px(160.)), Some((0, 1)));
        assert_eq!(target(&keys, 9, 1, bounds, px(160.)), None);
        assert_eq!(target(&keys, 9, 1, bounds, px(120.)), Some((2, 1)));
        assert_eq!(target(&keys, 8, 1, bounds, px(120.)), None);
        assert_eq!(target(&keys, 1, 1, bounds, px(120.)), None);
    }
}
