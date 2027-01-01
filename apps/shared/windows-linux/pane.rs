//! What the pane does in the same way on Windows and on Linux.

use super::*;

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        crate::float::plate()
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(32.))
            .max_w(px(240.))
            .px(px(10.))
            .text_size(px(14.))
            .text_color(theme::label())
            .child(self.icon.draw(px(16.), theme::label()))
            .child(div().truncate().child(self.title.clone()))
    }
}

impl Pane {
    /// Shows what there is now.
    pub fn fill(
        &mut self,
        library: &Entity<Library>,
        selected: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        (self.sidebar.rows, self.lines) = self.lay_out(&library.read(cx).workspace);
        self.selected = selected.map(str::to_owned);
        let workspace = &library.read(cx).workspace;
        self.picked
            .take_if(|picked| Some(picked.as_str()) != selected || !workspace.is_favorite(picked));
        cx.notify();
    }

    /// The page that is being folded.
    pub(super) fn closing(&self) -> Option<&String> {
        self.folding
            .as_ref()
            .filter(|(_, motion)| motion.to == 0.)
            .map(|(id, _)| id)
    }

    /// The rows in the page that is being unfolded or folded.
    pub(super) fn rolling(&self) -> Range<usize> {
        let page = self
            .folding
            .as_ref()
            .and_then(|(id, _)| self.lines.iter().position(|line| line.id == *id));
        page.map_or(0..0, |page| {
            let path = &self.lines[page].path;
            let inner = self.lines[page + 1..]
                .iter()
                .take_while(|line| line.path.starts_with(path));
            page + 1..page + 1 + inner.count()
        })
    }

    /// Ends the unfolding or folding.
    pub(super) fn settle(&mut self) {
        if self.closing().is_some() {
            self.lines.drain(self.rolling());
        }
        self.folding = None;
    }

    /// The row of what is open. A favourite stands in for a page that is folded away, or else what it is in.
    /// There is none if a large button stands in for it.
    pub(super) fn chosen(&self) -> Option<usize> {
        let selected = self.selected.as_deref()?;
        let rows = self.rows();
        let find =
            |is: &dyn Fn(&Line) -> bool| rows.iter().copied().find(|row| is(&self.lines[*row]));
        let favorite = || find(&|line| line.id.strip_prefix(FAVORITE) == Some(selected));
        let own = || find(&|line| line.id == selected);
        let mut tiles = self.lines.iter().flat_map(|line| &line.tiles);
        let tile = self.open && tiles.any(|tile| tile.id == selected);
        let row = match self.picked {
            Some(_) if tile => return None,
            Some(_) => favorite().or_else(own),
            None => own().or_else(favorite),
        };
        if tile {
            return row;
        }
        row.or_else(|| {
            let path = self.sidebar.path(selected)?;
            rows.iter()
                .copied()
                .rev()
                .find(|row| path.starts_with(&self.lines[*row].path))
        })
    }

    /// Opens what was clicked, in the pane by its id there.
    pub(super) fn pick(&mut self, id: &str, window: &Window, cx: &mut Context<Self>) {
        let own = id.strip_prefix(FAVORITE);
        // With the Control key it opens behind what is shown, which stays the one that is selected.
        if !window.modifiers().secondary(cx) {
            self.picked = own.map(str::to_owned);
        }
        cx.emit(PaneEvent::Open(own.unwrap_or(id).to_owned()));
        cx.notify();
    }

    pub(super) fn hold(&mut self, index: usize, event: &DragMoveEvent<Dragged>, cx: &mut Context<Self>) {
        let at = event.event.position;
        let over = event.bounds.contains(&at).then(|| {
            let header = self.lines.get(index).is_none_or(Line::is_header);
            let part = part(event.bounds, at, header);
            (index, part, self.answer(&event.drag(cx).path, index, part))
        });
        let own = self.over.as_ref().is_some_and(|(row, ..)| *row == index);
        if (over.is_some() || own) && self.over != over {
            self.over = over;
            cx.notify();
        }
    }

    pub(super) fn drop(&mut self, dragged: &Dragged, cx: &mut Context<Self>) {
        cx.notify();
        let Some((.., Answer::Into(onto, index))) = self.over.take() else {
            return;
        };
        let (Some(row), Some(parent)) = (self.sidebar.row(&dragged.path), self.sidebar.row(&onto))
        else {
            return;
        };
        let (id, parent) = (
            row.id.clone(),
            Some(parent.id.clone()).filter(|parent| parent != PAGES),
        );
        if let Some(parent) = &parent {
            self.unfold(parent, cx);
        }
        cx.emit(PaneEvent::Move { id, parent, index });
    }
}

pub(super) fn part(bounds: Bounds<Pixels>, at: Point<Pixels>, header: bool) -> Part {
    let down = (at.y - bounds.top()) / bounds.size.height;
    match down {
        _ if header => Part::On,
        down if down < 0.28 => Part::Before,
        down if down > 0.72 => Part::After,
        _ => Part::On,
    }
}

pub(super) fn row(workspace: &Workspace, node: &Node) -> Row {
    let inner = inner(workspace, node).map(|child| row(workspace, child));
    Row {
        database: node.is_database(),
        ..Row::new(&node.row.id, inner)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size};

    use super::*;

    #[test]
    fn a_row_has_a_part_to_go_before_into_and_after() {
        let bounds = Bounds::new(point(px(0.), px(100.)), size(px(200.), px(34.)));
        let part = |y: f32, header| part(bounds, point(px(20.), px(y)), header);
        assert_eq!(part(102., false), Part::Before);
        assert_eq!(part(117., false), Part::On);
        assert_eq!(part(131., false), Part::After);
        assert_eq!(part(102., true), Part::On);
    }
}
