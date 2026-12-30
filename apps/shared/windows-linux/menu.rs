//! Menus as they are on Windows and on Linux alike, where the app draws them itself.

use super::*;

#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item {
        title: String,
        symbol: Option<String>,
        dot: Option<Hsla>,
        checked: bool,
        enabled: bool,
        /// The keys that do the same, as they are to be read.
        key: Option<String>,
        submenu: Vec<MenuEntry>,
    },
    Separator,
}

impl MenuEntry {
    pub fn item(title: impl Into<String>) -> Self {
        Self::Item {
            title: title.into(),
            symbol: None,
            dot: None,
            checked: false,
            enabled: true,
            key: None,
            submenu: Vec::new(),
        }
    }

    pub fn separator() -> Self {
        Self::Separator
    }

    pub fn symbol(mut self, name: impl Into<String>) -> Self {
        if let Self::Item { symbol, .. } = &mut self {
            *symbol = Some(name.into()).filter(|name| !name.is_empty());
        }
        self
    }

    pub fn dot(mut self, color: Hsla) -> Self {
        if let Self::Item { dot, .. } = &mut self {
            *dot = Some(color);
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        if let Self::Item { checked, .. } = &mut self {
            *checked = on;
        }
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        if let Self::Item { enabled, .. } = &mut self {
            *enabled = on;
        }
        self
    }

    pub fn disabled(self) -> Self {
        self.enabled(false)
    }

    pub fn key(mut self, keys: impl Into<String>) -> Self {
        if let Self::Item { key, .. } = &mut self {
            *key = Some(keys.into()).filter(|key| !key.is_empty());
        }
        self
    }

    pub fn submenu(mut self, entries: Vec<MenuEntry>) -> Self {
        if let Self::Item { submenu, .. } = &mut self {
            *submenu = entries;
        }
        self
    }

    /// Its title, if it is what is chosen.
    pub fn checked_title(&self) -> Option<&str> {
        match self {
            Self::Item { title, checked: true, .. } => Some(title),
            _ => None,
        }
    }

    pub(super) fn inner(&self) -> &[MenuEntry] {
        match self {
            Self::Item { submenu, .. } => submenu,
            Self::Separator => &[],
        }
    }

    pub(super) fn can_be_chosen(&self) -> bool {
        matches!(self, Self::Item { enabled: true, .. })
    }

    /// How many rows it is with those in it.
    pub(super) fn count(&self) -> usize {
        1 + self.inner().iter().map(Self::count).sum::<usize>()
    }
}

pub struct Menu<T> {
    pub entries: Vec<MenuEntry>,
    /// What each row picks, counted depth first with separators and submenus.
    pub picks: Vec<Option<T>>,
}

impl<T> Default for Menu<T> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            picks: Vec::new(),
        }
    }
}

impl<T> Menu<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entry(mut self, entry: MenuEntry, pick: T) -> Self {
        self.entries.push(entry);
        self.picks.push(Some(pick));
        self
    }

    pub fn item(self, title: impl Into<String>, symbol: &str, pick: T) -> Self {
        self.entry(MenuEntry::item(title).symbol(symbol), pick)
    }

    /// A row that only says something.
    pub fn note(mut self, title: impl Into<String>) -> Self {
        self.entries.push(MenuEntry::item(title).disabled());
        self.picks.push(None);
        self
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(MenuEntry::separator());
        self.picks.push(None);
        self
    }

    /// Left out altogether if there is nothing in it.
    pub fn submenu(mut self, title: impl Into<String>, symbol: &str, inner: Menu<T>) -> Self {
        if inner.entries.is_empty() {
            return self;
        }
        self.entries.push(MenuEntry::item(title).symbol(symbol).submenu(inner.entries));
        self.picks.push(None);
        self.picks.extend(inner.picks);
        self
    }

    /// All rows of another menu below these.
    pub fn then(mut self, other: Menu<T>) -> Self {
        self.entries.extend(other.entries);
        self.picks.extend(other.picks);
        self
    }

    pub fn when(self, on: bool, add: impl FnOnce(Self) -> Self) -> Self {
        if on { add(self) } else { self }
    }

    pub fn each<I: IntoIterator>(self, items: I, add: impl Fn(Self, I::Item) -> Self) -> Self {
        items.into_iter().fold(self, add)
    }
}

impl<T: 'static> Menu<T> {
    /// Opens it with its corner at `at`.
    pub fn open(
        self,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut App,
        act: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) {
        let picks = self.picks;
        float::open_menu(self.entries, at, window, cx, move |index, window, cx| {
            if let Some(Some(pick)) = picks.get(index) {
                act(pick, window, cx);
            }
        });
    }
}

/// Every colour, and none.
pub fn colors<T>(current: Option<Color>, pick: impl Fn(Option<Color>) -> T) -> Menu<T> {
    let none = MenuEntry::item("Default").checked(current.is_none());
    Menu::new()
        .entry(none, pick(None))
        .each(Color::ALL, |menu, color| {
            let entry = MenuEntry::item(color.label())
                .dot(theme::ink(color))
                .checked(current == Some(color));
            menu.entry(entry, pick(Some(color)))
        })
}

/// Where a menu goes that belongs to a button.
pub fn below(button: Bounds<Pixels>) -> Point<Pixels> {
    point(button.left(), button.bottom() + px(4.))
}

/// Puts a menu on `child`, for a right click; `.opens_on_click()` makes that any click.
pub fn menu_on<T: 'static>(
    id: impl Into<ElementId>,
    child: impl IntoElement,
    build: impl Fn(&App) -> Menu<T> + 'static,
    act: impl Fn(&T, &mut Window, &mut App) + 'static,
) -> ContextMenu {
    let build = Rc::new(build);
    let again = build.clone();
    plain_menu_on(id, child, move |cx| build(cx).entries).on_select(move |index, window, cx| {
        if let Some(Some(pick)) = again(cx).picks.get(*index) {
            act(pick, window, cx);
        }
    })
}

/// The same for rows that are told apart by where they are.
pub fn plain_menu_on(
    _: impl Into<ElementId>,
    child: impl IntoElement,
    entries: impl Fn(&App) -> Vec<MenuEntry> + 'static,
) -> ContextMenu {
    ContextMenu {
        child: child.into_any_element(),
        entries: Rc::new(entries),
        act: Rc::new(|_, _, _| {}),
        any_click: false,
    }
}

pub(super) type Entries = Rc<dyn Fn(&App) -> Vec<MenuEntry>>;

pub(super) type Select = Rc<dyn Fn(&usize, &mut Window, &mut App)>;

/// Lays out and draws `child` as it is, and opens a menu for clicks on it.
pub struct ContextMenu {
    pub(super) child: AnyElement,
    pub(super) entries: Entries,
    pub(super) act: Select,
    pub(super) any_click: bool,
}

impl ContextMenu {
    pub fn opens_on_click(mut self) -> Self {
        self.any_click = true;
        self
    }

    pub fn on_select(mut self, act: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.act = Rc::new(act);
        self
    }
}

impl Element for ContextMenu {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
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
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        let place = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        place
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        place: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let open = {
            let (entries, act) = (self.entries.clone(), self.act.clone());
            move |at: Point<Pixels>, window: &mut Window, cx: &mut App| {
                let entries = entries(cx);
                if entries.is_empty() {
                    return false;
                }
                let act = act.clone();
                float::open_menu(entries, at, window, cx, move |index, window, cx| act(&index, window, cx));
                true
            }
        };
        // What was heard of last is asked first, so a menu on something within has to come after this.
        let (within, opens) = (place.clone(), open.clone());
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            let here = phase == DispatchPhase::Bubble && event.button == MouseButton::Right;
            if here && within.is_hovered(window) && opens(event.position, window, cx) {
                cx.stop_propagation();
            }
        });
        if self.any_click {
            let within = place.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                let here = phase == DispatchPhase::Bubble && event.button == MouseButton::Left;
                if here && within.is_hovered(window) && open(below(within.bounds), window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            });
        }
        self.child.paint(window, cx);
    }
}

pub enum Key {
    Stay,
    Close,
    Pick(usize),
}

/// Where each row is, by its level and its place there.
pub(super) type Rows = Rc<RefCell<HashMap<(usize, usize), Bounds<Pixels>>>>;

pub(super) const CHECK: Pixels = px(12.);

pub(super) const ICON: Pixels = px(16.);

impl OpenMenu {
    /// The rows of a level.
    pub(super) fn list(&self, level: usize) -> &[MenuEntry] {
        self.levels[..level].iter().fold(&self.entries[..], |list, level| {
            level.chosen.and_then(|chosen| list.get(chosen)).map_or(&[], MenuEntry::inner)
        })
    }

    /// The place of a row among all of them.
    pub(super) fn index(&self, level: usize, row: usize) -> usize {
        let before = |list: &[MenuEntry], row: usize| list[..row].iter().map(MenuEntry::count).sum::<usize>();
        let outer = (0..level).map(|level| {
            before(self.list(level), self.levels[level].chosen.unwrap_or_default()) + 1
        });
        outer.sum::<usize>() + before(self.list(level), row)
    }

    pub(super) fn open_inner(&mut self, level: usize, row: usize) {
        self.levels.truncate(level + 1);
        self.levels[level].chosen = Some(row);
        self.levels.push(Level::default());
    }

    /// The pointer has come to a row, which opens what is in it.
    pub(super) fn point(&mut self, level: usize, row: usize) {
        self.by_keys = false;
        if self.levels.get(level).is_none_or(|now| now.chosen == Some(row)) {
            return;
        }
        self.levels.truncate(level + 1);
        self.levels[level].chosen = Some(row);
        if let Some(MenuEntry::Item { enabled: true, submenu, .. }) = self.list(level).get(row)
            && !submenu.is_empty()
        {
            self.levels.push(Level::default());
        }
    }
}

/// The row that an arrow leads to, round at both ends and past what cannot be picked.
pub(super) fn step(list: &[MenuEntry], from: Option<usize>, down: bool) -> Option<usize> {
    let count = list.len();
    let start = match (from, down) {
        (Some(from), true) => from + 1,
        (Some(from), false) => from + count - 1,
        (None, true) => 0,
        (None, false) => count.wrapping_sub(1),
    };
    let way = |by: usize| if down { (start + by) % count } else { (start + count - by) % count };
    (0..count).map(way).find(|row| list[*row].can_be_chosen())
}
