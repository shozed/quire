//! Dragging pages into others in the pane beside the page: where one may go, and where that is.

/// A row of the pane and those in it, in their order.
#[derive(Debug, Default)]
pub struct Row {
    pub id: String,
    pub inner: Vec<Row>,
    /// Pages go into it, but nowhere in particular, and no other database does.
    pub database: bool,
}

impl Row {
    pub fn new(id: impl Into<String>, inner: impl IntoIterator<Item = Row>) -> Self {
        Self {
            id: id.into(),
            inner: inner.into_iter().collect(),
            database: false,
        }
    }
}

#[derive(Default)]
pub struct Sidebar {
    pub rows: Vec<Row>,
    /// The group with the pages. Others are not for dropping.
    pub pages: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Never,
    /// Into the row that this path leads to, before the one at the index or after all.
    Into(Vec<usize>, Option<usize>),
}

impl Sidebar {
    pub fn row(&self, path: &[usize]) -> Option<&Row> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(self.rows.get(*first)?, |row, index| row.inner.get(*index))
    }

    /// Where a page is among the pages.
    pub fn path(&self, id: &str) -> Option<Vec<usize>> {
        fn find(row: &Row, id: &str) -> Option<Vec<usize>> {
            if row.id == id {
                return Some(Vec::new());
            }
            row.inner.iter().enumerate().find_map(|(at, row)| {
                let mut path = find(row, id)?;
                path.insert(0, at);
                Some(path)
            })
        }
        let pages = self.rows.iter().position(|row| row.id == self.pages)?;
        let mut path = find(&self.rows[pages], id)?;
        path.insert(0, pages);
        Some(path)
    }

    /// Paths lead from the outermost row to the one that is meant, by their places. That of `onto`
    /// is empty below all rows, and `index` is none on a row rather than between two.
    pub fn answer(&self, from: &[usize], onto: &[usize], index: Option<usize>) -> Answer {
        let Some(pages) = self.rows.iter().position(|row| row.id == self.pages) else {
            return Answer::Never;
        };
        // The calendar and the tasks stay where they are, and so do the favourites and the bin.
        let Some((_, parent)) = from
            .split_last()
            .filter(|_| from[0] == pages && from.len() > 1)
        else {
            return Answer::Never;
        };
        let is_database = |path| self.row(path).is_some_and(|row| row.database);
        match onto {
            // Above the group, by the calendar and the tasks, that is before all pages.
            [] if index.is_some_and(|index| index <= pages) => Answer::Into(vec![pages], Some(0)),
            [] => Answer::Into(vec![pages], Some(self.rows[pages].inner.len())),
            [group, ..] if *group != pages => Answer::Never,
            _ if onto.starts_with(from) => Answer::Never,
            _ if is_database(onto) && (index.is_some() || is_database(from)) => Answer::Never,
            [_] if index.is_none() => Answer::Into(vec![pages], Some(0)),
            // It is in there already.
            _ if onto == parent && index.is_none() => Answer::Never,
            _ => Answer::Into(onto.to_vec(), index),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_go_into_others_but_not_into_themselves() {
        let page = |id: &str| Row::new(id, []);
        let sidebar = Sidebar {
            rows: vec![
                Row::new("favourites", [page("star")]),
                Row::new("pages", [Row::new("a", [page("b"), page("c")]), page("d")]),
                Row::new("more", [page("bin")]),
            ],
            pages: "pages".into(),
        };
        assert_eq!(sidebar.row(&[1, 0, 1]).unwrap().id, "c");
        assert_eq!(sidebar.path("c"), Some(vec![1, 0, 1]));
        assert_eq!(sidebar.path("star"), None);
        let (a, b, d) = ([1, 0], [1, 0, 0], [1, 1]);
        let into = |path: &[usize], index| Answer::Into(path.to_vec(), index);
        // Onto a page, whether or not there are others in it.
        assert_eq!(sidebar.answer(&d, &a, None), into(&a, None));
        assert_eq!(sidebar.answer(&a, &d, None), into(&d, None));
        // Between those of another page, and out again.
        assert_eq!(sidebar.answer(&d, &a, Some(1)), into(&a, Some(1)));
        assert_eq!(sidebar.answer(&b, &[1], Some(2)), into(&[1], Some(2)));
        assert_eq!(sidebar.answer(&b, &[1], None), into(&[1], Some(0)));
        assert_eq!(sidebar.answer(&b, &[], None), into(&[1], Some(2)));
        // Among its neighbours.
        assert_eq!(sidebar.answer(&a, &[1], Some(2)), into(&[1], Some(2)));
        assert_eq!(sidebar.answer(&b, &a, None), Answer::Never);
        for own in [&a[..], &b[..]] {
            assert_eq!(sidebar.answer(&a, own, None), Answer::Never);
        }
        // Databases go into pages, and only pages into databases.
        let base = |id: &str, inner| Row {
            database: true,
            ..Row::new(id, inner)
        };
        let sidebar = Sidebar {
            rows: vec![Row::new(
                "pages",
                [
                    page("a"),
                    base("b", vec![base("c", vec![])]),
                    base("d", vec![]),
                ],
            )],
            pages: "pages".into(),
        };
        let (a, b, c, d) = ([0, 0], [0, 1], [0, 1, 0], [0, 2]);
        assert_eq!(sidebar.answer(&a, &d, None), into(&d, None));
        assert_eq!(sidebar.answer(&a, &b, Some(0)), Answer::Never);
        assert_eq!(sidebar.answer(&b, &d, None), Answer::Never);
        assert_eq!(sidebar.answer(&d, &b, Some(1)), Answer::Never);
        assert_eq!(sidebar.answer(&d, &a, None), into(&a, None));
        assert_eq!(sidebar.answer(&c, &[], None), into(&[0], Some(3)));
    }

    #[test]
    fn other_groups_are_left_alone() {
        let page = |id: &str| Row::new(id, []);
        let sidebar = Sidebar {
            rows: vec![
                Row::new("favourites", [page("star")]),
                Row::new("pages", [page("a"), page("d")]),
                Row::new("more", [page("bin")]),
            ],
            pages: "pages".into(),
        };
        let d = [1, 1];
        // Neither the favourites nor the bin.
        assert_eq!(sidebar.answer(&d, &[0], Some(0)), Answer::Never);
        assert_eq!(sidebar.answer(&d, &[2, 0], None), Answer::Never);
        assert_eq!(sidebar.answer(&[0, 0], &d, None), Answer::Never);
    }

    #[test]
    fn what_is_in_no_group_stays_there() {
        let page = |id: &str| Row::new(id, []);
        let sidebar = Sidebar {
            rows: vec![
                page("calendar"),
                page("tasks"),
                Row::new("pages", [page("a"), page("b")]),
            ],
            pages: "pages".into(),
        };
        let b = [2, 1];
        assert_eq!(sidebar.answer(&[0], &[], Some(2)), Answer::Never);
        assert_eq!(sidebar.answer(&[0], &b, None), Answer::Never);
        assert_eq!(sidebar.answer(&b, &[1], None), Answer::Never);
        // Between the two, the nearest place for a page is before all others.
        assert_eq!(
            sidebar.answer(&b, &[], Some(1)),
            Answer::Into(vec![2], Some(0))
        );
        assert_eq!(
            sidebar.answer(&b, &[], None),
            Answer::Into(vec![2], Some(2))
        );
    }
}
