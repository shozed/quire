//! The tabs of the window: what each shows, and where it has been.

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Place {
    #[default]
    Nothing,
    Page(String),
    /// Where one was last, what comes up, and what there is to do.
    Home,
    /// Several databases by date.
    Calendar,
    /// What there is to do in several databases.
    Tasks,
    Trash,
}

const HOME: &str = "place:home";
const CALENDAR: &str = "place:calendar";
const TASKS: &str = "place:tasks";
const TRASH: &str = "place:trash";

impl Place {
    /// What it is called where the sidebar and the settings tell places apart: the id of its page, or
    /// something that no page has for an id.
    pub fn id(&self) -> Option<&str> {
        match self {
            Place::Nothing => None,
            Place::Page(id) => Some(id),
            Place::Home => Some(HOME),
            Place::Calendar => Some(CALENDAR),
            Place::Tasks => Some(TASKS),
            Place::Trash => Some(TRASH),
        }
    }

    pub fn of(id: &str) -> Self {
        match id {
            HOME => Place::Home,
            CALENDAR => Place::Calendar,
            TASKS => Place::Tasks,
            TRASH => Place::Trash,
            page => Place::Page(page.to_owned()),
        }
    }

    /// The name and the symbol of one that is not a page.
    pub fn label(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Place::Nothing | Place::Page(_) => None,
            Place::Home => Some(("Home", "house")),
            Place::Calendar => Some(("Calendar", "calendar")),
            Place::Tasks => Some(("Tasks", "checklist")),
            Place::Trash => Some(("Bin", "trash")),
        }
    }
}

pub struct Tab {
    /// Tells it from all others, also from those with the same page.
    pub key: u64,
    pub place: Place,
    pub history: Vec<Place>,
    pub at: usize,
    /// How far its page was scrolled when another tab was shown.
    pub scroll: (f32, f32),
}

impl Tab {
    pub fn new(place: Place) -> Self {
        let history = match &place {
            Place::Nothing => Vec::new(),
            place => vec![place.clone()],
        };
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Self {
            key: NEXT.fetch_add(1, Ordering::Relaxed),
            place,
            history,
            at: 0,
            scroll: (0., 0.),
        }
    }

    /// Notes a place as the one after this in its history. What came after this before is forgotten.
    pub fn note(&mut self, place: &Place) {
        if self.place != *place {
            self.history.truncate(self.at + 1);
            self.history.push(place.clone());
            self.at = self.history.len() - 1;
        }
    }
}

/// Never without a tab, though that may be an empty one.
pub struct Tabs {
    list: Vec<Tab>,
    shown: usize,
}

impl Tabs {
    pub fn new(places: impl IntoIterator<Item = Place>, shown: usize) -> Self {
        let mut list: Vec<Tab> = places.into_iter().map(Tab::new).collect();
        if list.is_empty() {
            list.push(Tab::new(Place::Nothing));
        }
        let shown = shown.min(list.len() - 1);
        Self { list, shown }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Tab> {
        self.list.iter()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn shown(&self) -> usize {
        self.shown
    }

    pub fn here(&self) -> &Tab {
        &self.list[self.shown]
    }

    pub fn here_mut(&mut self) -> &mut Tab {
        &mut self.list[self.shown]
    }

    /// Adds a tab at the end, without showing it, and says which it is.
    pub fn add(&mut self, place: Place) -> usize {
        self.list.push(Tab::new(place));
        self.list.len() - 1
    }

    pub fn show(&mut self, index: usize) {
        if index < self.list.len() {
            self.shown = index;
        }
    }

    /// The tab that is `by` further on, going round at the ends.
    pub fn beside(&self, by: isize) -> usize {
        (self.shown as isize + by).rem_euclid(self.list.len() as isize) as usize
    }

    /// Closes a tab, unless it is the only one. If it was shown, the one after it is now.
    pub fn close(&mut self, index: usize) {
        if self.list.len() < 2 || index >= self.list.len() {
            return;
        }
        self.list.remove(index);
        if index < self.shown {
            self.shown -= 1;
        }
        self.shown = self.shown.min(self.list.len() - 1);
    }

    pub fn shift(&mut self, from: usize, to: usize) {
        if from >= self.list.len() || to >= self.list.len() {
            return;
        }
        let tab = self.list.remove(from);
        self.list.insert(to, tab);
        if self.shown == from {
            self.shown = to;
        } else if from < self.shown && self.shown <= to {
            self.shown -= 1;
        } else if to <= self.shown && self.shown < from {
            self.shown += 1;
        }
    }

    /// Closes the tabs in the background that show a page for which `exists` is false.
    pub fn prune(&mut self, exists: impl Fn(&str) -> bool) {
        for index in (0..self.list.len()).rev() {
            if index != self.shown
                && let Place::Page(id) = &self.list[index].place
                && !exists(id)
            {
                self.close(index);
            }
        }
    }

    /// What is in the tabs, by id, and which of those is shown, to open them again another time.
    pub fn places(&self) -> (Vec<String>, usize) {
        let kept = |tab: &Tab| {
            let place = Some(&tab.place).filter(|place| **place != Place::Trash)?;
            place.id().map(str::to_owned)
        };
        let before = self.list[..self.shown].iter().filter_map(kept).count();
        (self.list.iter().filter_map(kept).collect(), before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(names: &str, shown: usize) -> Tabs {
        Tabs::new(names.chars().map(|name| Place::Page(name.into())), shown)
    }

    fn look(tabs: &Tabs) -> (String, usize) {
        (tabs.places().0.concat(), tabs.shown())
    }

    #[test]
    fn closing_shows_a_neighbour() {
        let mut some = tabs("abcd", 1);
        some.close(1);
        assert_eq!(look(&some), ("acd".into(), 1));
        some.close(0);
        assert_eq!(look(&some), ("cd".into(), 0));
        some.show(1);
        some.close(1);
        assert_eq!(look(&some), ("c".into(), 0));
        some.close(0);
        assert_eq!(look(&some), ("c".into(), 0));
    }

    #[test]
    fn moving_keeps_the_same_tab_shown() {
        for shown in 0..4 {
            for from in 0..4 {
                for to in 0..4 {
                    let mut some = tabs("abcd", shown);
                    let before = some.here().place.clone();
                    let moved = some.list[from].place.clone();
                    some.shift(from, to);
                    assert_eq!(some.here().place, before);
                    assert_eq!(some.list[to].place, moved);
                }
            }
        }
    }

    #[test]
    fn pages_that_are_gone_lose_their_tabs() {
        let mut some = tabs("abcd", 2);
        some.prune(|id| id == "d");
        assert_eq!(look(&some), ("cd".into(), 0));
    }

    #[test]
    fn stepping_goes_round() {
        let some = tabs("abc", 2);
        assert_eq!((some.beside(1), some.beside(-1)), (0, 1));
    }

    #[test]
    fn all_but_the_bin_is_remembered() {
        let mut some = Tabs::new([Place::Trash, Place::Page("a".into()), Place::Tasks], 2);
        let (places, shown) = some.places();
        assert_eq!((places.len(), shown), (2, 1));
        let again: Vec<Place> = places.iter().map(|id| Place::of(id)).collect();
        assert_eq!(again, [Place::Page("a".into()), Place::Tasks]);
        some.show(0);
        assert_eq!(some.places().1, 0);
        assert_eq!(Tabs::new([], 5).len(), 1);
    }
}
