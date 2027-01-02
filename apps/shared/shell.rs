//! What the window does in the same way in all three apps: going from page to page, its tabs, and what is
//! beside them. The rest of it is in the `shell.rs` of each.

use futures::StreamExt;
use futures::channel::mpsc;
use futures::future::select;
use gpui::{AsyncApp, WeakEntity};
use quire_core::statistics::Statistics;
use quire_core::tabs::Tab;
use quire_core::unused::Unused;

use super::*;

/// What a page's menu can do, at the side and above the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    NewTab,
    /// Shows it beside what is shown.
    Beside,
    CloseBeside,
    NewPage,
    NewDatabase,
    Favorite,
    /// The colour of its large button at the side.
    Color(Option<Color>),
    /// The view whose rows are counted for the number beside it there.
    Count(Option<String>),
    Duplicate,
    Move,
    CopyLink,
    Reveal,
    Trash,
    Icon,
    FullWidth,
    Statistics,
    SmallText,
    Font(Typeface),
    Template,
    Markdown,
    Html,
    Pdf,
}

/// What the palette is open for.
#[derive(Clone, Debug, PartialEq)]
pub enum Aim {
    Open,
    /// To move this page into what is picked.
    Move(String),
    /// To make a page like the one that is picked.
    Template,
    /// To have what is picked beside what is shown.
    Beside,
}

#[derive(Clone)]
pub enum Found {
    Page {
        id: String,
        path: SharedString,
        excerpt: SharedString,
    },
    TopLevel,
    Create(String),
}

impl Shell {
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        for page in self.pages().cloned().collect::<Vec<_>>() {
            page.update(cx, |page, cx| page.flush(cx));
        }
    }

    pub(super) fn open_folder(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        // From before it is read, so that nothing that is changed meanwhile is missed.
        let sight = Sight::of(&folder);
        let mut workspace = match Workspace::open(&folder) {
            Ok(workspace) => workspace,
            Err(error) => {
                self.trouble = Some(Trouble::new(
                    format!("Quire could not open {}.", folder.display()),
                    error,
                ));
                return cx.notify();
            }
        };
        if prefs::get().opening == Opening::Home {
            self.settings.go_home();
        }
        let mut tabs = self.settings.tabs.clone();
        let mut first = tabs.get(self.settings.tab).cloned().or(self.settings.page.clone());
        if workspace.nodes().next().is_none() {
            match welcome::fill(&mut workspace, menus::settings()) {
                Ok(id) => {
                    tabs.clear();
                    first = Some(id);
                }
                Err(error) => {
                    self.trouble = Some(Trouble::new(
                        format!("Quire could not write to {}.", folder.display()),
                        error,
                    ));
                    return cx.notify();
                }
            }
        }
        let library = cx.new(|cx| {
            let mut library = Library::new(workspace);
            library.calendars_soon(cx);
            library.reminders_soon(cx);
            library
        });
        self.subscriptions = vec![
            cx.observe(&library, |shell, _, cx| {
                shell.stale = true;
                if let Some(palette) = &shell.palette {
                    palette.found.take();
                }
                cx.notify();
            }),
            cx.observe_window_activation(window, |shell, window, cx| {
                if window.is_window_active() {
                    shell.come_back(cx);
                }
            }),
        ];
        self.trouble = None;
        self.palette = None;
        self.page = None;
        self.side = None;
        self.hint = None;
        self.settings.enter(folder.clone());
        self.settings.save();
        self.stale = true;
        let (pages, shown) = {
            let workspace = &library.read(cx).workspace;
            let exists = |id: &String| match Place::of(id) {
                Place::Page(id) => workspace.node(&id).is_some(),
                _ => true,
            };
            tabs.retain(exists);
            if tabs.is_empty() {
                let first = first
                    .clone()
                    .filter(exists)
                    .or_else(|| workspace.children(None).next().map(|node| node.row.id.clone()));
                tabs.extend(first);
            }
            let shown = tabs.iter().position(|id| Some(id) == first.as_ref());
            (tabs, shown.unwrap_or(0))
        };
        self.furnish(&library, window, cx);
        self.library = Some(library);
        self.tabs = Tabs::new(pages.iter().map(|id| Place::of(id)), shown);
        let beside = self.settings.beside.take();
        self.load(window, cx);
        if let Some(id) = beside.filter(|id| self.current().as_ref() != Some(id)) {
            self.fill_side(Tab::new(Place::Page(id)), window, cx);
        }
        self.keep_time(cx);
        self.keep_watch(folder, sight, cx);
        cx.notify();
    }

    /// Looks every other moment whether other apps, or sync services, wrote to the folder.
    fn keep_watch(&mut self, folder: PathBuf, sight: Sight, cx: &mut Context<Self>) {
        let (wake, mut woken) = mpsc::unbounded();
        self.wake = Some(wake);
        self.watch = Some(cx.spawn(async move |shell, cx| {
            let mut before = sight;
            loop {
                let root = folder.clone();
                let look = cx.background_executor().spawn(async move {
                    let now = Sight::of(&root);
                    let change = now.since(&before, &root);
                    (now, change)
                });
                let (now, change) = look.await;
                if let Some(change) = change
                    && shell.update(cx, |shell, cx| shell.refresh(Some(&change), cx)).is_err()
                {
                    break;
                }
                before = now;
                let wait = cx.background_executor().timer(Duration::from_secs(2));
                select(wait, woken.next()).await;
            }
        }));
    }

    /// The person is back, maybe from another app that wrote to the folder. Reading all of it again takes a
    /// while, so this only looks for changes at once.
    fn come_back(&mut self, cx: &mut Context<Self>) {
        if let Some(library) = &self.library {
            library.update(cx, |library, cx| {
                library.come_back(cx);
                library.retry_reminders(cx);
            });
        }
        if let Some(wake) = &self.wake {
            wake.unbounded_send(()).ok();
        }
        self.follow_library(cx);
    }

    /// Follows what was done to the folder, which is `change` if that is known.
    pub(super) fn refresh(&mut self, change: Option<&Change>, cx: &mut Context<Self>) {
        if let Some(library) = &self.library {
            library.update(cx, |library, cx| library.refresh(change, cx));
        }
        self.follow_library(cx);
    }

    /// Leaves what is no longer there.
    fn follow_library(&mut self, cx: &mut Context<Self>) {
        let gone = match (&self.tabs.here().place, &self.library) {
            (Place::Page(id), Some(library)) => library.read(cx).workspace.node(id).is_none(),
            _ => false,
        };
        // Another day may have begun, which the calendar's large button shows, and numbers are for.
        if self.tiles.has_time() && self.is_another_day() {
            self.stale = true;
            cx.notify();
        }
        if gone {
            self.page = None;
            self.tabs.here_mut().place = Place::Nothing;
            self.stale = true;
        }
        if let (Some(side), Some(library)) = (&self.side, &self.library)
            && library.read(cx).workspace.node(&side.page.read(cx).id).is_none()
        {
            self.side = None;
            self.stale = true;
        }
    }

    /// Follows a link that a reminder or an event in a calendar has.
    pub fn open_link(&mut self, link: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = crate::calendar::page_of(link) {
            self.go(Place::Page(page), window, cx);
        }
    }

    /// Keeps up with the time, which the sidebar tells of: the calendar's large button has the day, and Home what
    /// comes up next.
    pub(super) fn keep_time(&mut self, cx: &mut Context<Self>) {
        self.clock = Some(cx.spawn(async move |shell, cx| {
            let mut before = None;
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                let told = shell.update(cx, |shell, cx| {
                    let library = shell.library.as_ref().filter(|_| shell.tiles.has_time())?;
                    let next = match shell.tiles.has_next() {
                        true => agenda::next(&library.read(cx).workspace),
                        false => None,
                    };
                    Some((Stamp::today().date, next))
                });
                let Ok(told) = told else {
                    break;
                };
                // The first time, it may be different from what it was when the folder was opened.
                if before.replace(told.clone()) != Some(told) {
                    let again = shell.update(cx, |shell, cx| {
                        shell.stale = true;
                        cx.notify();
                    });
                    if again.is_err() {
                        break;
                    }
                }
            }
        }));
    }

    /// The second step on the way in, before the folder is opened.
    pub(super) fn set_up(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let permissions = cx.new(|cx| Permissions::new(window, cx));
        cx.observe(&permissions, |_, _, cx| cx.notify()).detach();
        self.setup = Some((folder, permissions));
        self.trouble = None;
        cx.notify();
    }

    /// What the button of a step on the way in does.
    pub(super) fn go_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.setup.take() {
            Some((folder, _)) => self.open_folder(folder, window, cx),
            None => self.ask_for_folder(window, cx),
        }
    }

    pub(super) fn go(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.here_mut().note(&place);
        self.show(place, window, cx);
    }

    /// As `follow`. One without a title has just been made, or still wants one.
    pub(super) fn follow_page(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.follow(Place::Page(id.to_owned()), window, cx);
        let library = self.library.as_ref().map(|library| library.read(cx));
        let untitled = library.is_some_and(|library| {
            library.workspace.node(id).is_some_and(|node| node.row.title.is_empty())
        });
        if untitled
            && self.current().as_deref() == Some(id)
            && let Some(page) = &self.page
        {
            page.update(cx, |page, cx| page.focus_title(window, cx));
        }
    }

    pub(super) fn show(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.here().place == place {
            self.palette = None;
            self.activate(false, window, cx);
            self.stale = true;
            return cx.notify();
        }
        self.flush(cx);
        let tab = self.tabs.here_mut();
        let old = std::mem::replace(&mut tab.place, place);
        tab.scroll = Default::default();
        // The page beside it cannot be shown twice, so the two change places.
        let trades = matches!(old, Place::Page(_))
            && self.side.as_ref().is_some_and(|side| side.tab.place == self.tabs.here().place);
        if let Some(side) = self.side.as_mut().filter(|_| trades) {
            side.tab.note(&old);
            side.tab.place = old;
        }
        self.load(window, cx);
        if trades {
            self.load_side(window, cx);
            self.activate(false, window, cx);
        }
    }

    pub(super) fn step_active(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_side() {
            Some(_) => self.step_beside(by, window, cx),
            None => self.step(by, window, cx),
        }
    }

    pub(super) fn step(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.here_mut();
        let Some(at) = tab.at.checked_add_signed(by) else {
            return;
        };
        if let Some(place) = tab.history.get(at).cloned() {
            tab.at = at;
            self.show(place, window, cx);
        }
    }

    /// Tells Home which pages were open last.
    pub(super) fn show_visits(&self, cx: &mut Context<Self>) {
        if let Some(agenda) = &self.agenda {
            agenda.update(cx, |agenda, cx| {
                agenda.visits = self.settings.visits.clone();
                cx.notify();
            });
        }
    }

    /// The pages that are shown.
    pub(super) fn pages(&self) -> impl Iterator<Item = &Entity<PageView>> {
        self.page.iter().chain(self.side.iter().map(|side| &side.page))
    }

    pub(super) fn active_side(&self) -> Option<&Side> {
        self.side.as_ref().filter(|side| side.active)
    }

    /// The page that commands are about: of two, the one that was clicked last.
    pub(super) fn active(&self) -> Option<&Entity<PageView>> {
        self.active_side().map(|side| &side.page).or(self.page.as_ref())
    }

    pub(super) fn active_id(&self) -> Option<String> {
        match self.active_side().map(|side| &side.tab.place) {
            Some(Place::Page(id)) => Some(id.clone()),
            _ => self.current(),
        }
    }

    /// Shows a page beside what is shown, which another one makes way for.
    pub(super) fn open_beside(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.here().place == Place::Nothing {
            return self.go(Place::Page(id.to_owned()), window, cx);
        }
        if self.current().as_deref() == Some(id) {
            // It cannot be beside itself.
            return self.open_palette(Aim::Beside, window, cx);
        }
        let place = Place::Page(id.to_owned());
        if self.side.as_ref().is_some_and(|side| side.tab.place == place) {
            return self.activate(true, window, cx);
        }
        self.flush(cx);
        let tab = match self.side.take() {
            Some(Side { mut tab, .. }) => {
                tab.note(&place);
                tab.place = place;
                tab
            }
            None => Tab::new(place),
        };
        self.fill_side(tab, window, cx);
        self.activate(true, window, cx);
    }

    pub(super) fn load_side(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(side) = self.side.take() {
            self.fill_side(side.tab, window, cx);
        }
    }

    pub(super) fn fill_side(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.stale = true;
        if let (Place::Page(id), Some(library)) = (&tab.place, &self.library)
            && library.read(cx).workspace.node(id).is_some()
        {
            let page = cx.new(|cx| PageView::new(library.clone(), id, window, cx));
            page.update(cx, |page, _| page.beside = true);
            let events = cx.subscribe_in(&page, window, |shell, _, event, window, cx| match event {
                PageEvent::Open(id) => shell.follow_beside(id, window, cx),
                PageEvent::Renamed => {
                    if let Some(page) = &shell.page {
                        page.update(cx, |page, cx| page.read_again(cx));
                    }
                }
            });
            self.side = Some(Side { tab, page, active: false, focus: cx.focus_handle(), _events: events });
        }
        self.remember_tabs();
        cx.notify();
    }

    /// Where a step back or forward in the page beside leads. What is gone is passed over, and so is
    /// what is shown already.
    pub(super) fn beside_at(&self, by: isize, cx: &App) -> Option<usize> {
        let tab = &self.side.as_ref()?.tab;
        let workspace = &self.library.as_ref()?.read(cx).workspace;
        let fits = |place: &Place| match place {
            Place::Page(id) => workspace.node(id).is_some() && *place != self.tabs.here().place,
            _ => false,
        };
        let mut at = tab.at.checked_add_signed(by)?;
        while !fits(tab.history.get(at)?) {
            at = at.checked_add_signed(by)?;
        }
        Some(at)
    }

    pub(super) fn step_beside(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.beside_at(by, cx) else {
            return;
        };
        self.flush(cx);
        if let Some(side) = &mut self.side {
            side.tab.at = at;
            side.tab.place = side.tab.history[at].clone();
        }
        self.load_side(window, cx);
        self.activate(true, window, cx);
    }

    pub(super) fn close_beside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        self.side = None;
        self.stale = true;
        self.remember_tabs();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn toggle_split(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.is_some() {
            self.close_beside(window, cx);
        } else if self.tabs.here().place != Place::Nothing {
            self.open_palette(Aim::Beside, window, cx);
        }
    }

    /// To be called before another tab is shown.
    pub(super) fn leave_tab(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        if let Some(page) = &self.page {
            self.tabs.here_mut().scroll = place(page.read(cx).scroll.offset());
        }
        if let Some(agenda) = &self.agenda {
            self.tabs.here_mut().scroll = place(agenda.read(cx).scroll.offset());
        }
    }

    pub(super) fn show_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.hint = None;
        if index == self.tabs.shown() || index >= self.tabs.len() {
            return cx.notify();
        }
        self.leave_tab(cx);
        self.tabs.show(index);
        self.load(window, cx);
    }

    /// An empty tab, which asks what to open in it.
    pub(super) fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.library.is_none() {
            return;
        }
        let index = self.tabs.add(Place::Nothing);
        self.show_tab(index, window, cx);
    }

    pub(super) fn open_behind(&mut self, place: Place, cx: &mut Context<Self>) {
        self.tabs.add(place);
        self.remember_tabs();
        self.stale = true;
        cx.notify();
    }

    pub(super) fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.hint = None;
        if index == self.tabs.shown() {
            self.leave_tab(cx);
            self.tabs.close(index);
            self.load(window, cx);
        } else {
            self.tabs.close(index);
            self.remember_tabs();
            self.stale = true;
            cx.notify();
        }
    }

    pub(super) fn current(&self) -> Option<String> {
        match &self.tabs.here().place {
            Place::Page(id) => Some(id.clone()),
            _ => None,
        }
    }

    pub(super) fn attempt<T>(
        &mut self,
        what: &str,
        cx: &mut Context<Self>,
        act: impl FnOnce(&mut Workspace) -> std::io::Result<T>,
    ) -> Option<T> {
        let library = self.library.clone()?;
        library.update(cx, |library, cx| library.attempt(what, cx, act))
    }

    pub(super) fn make_from(&mut self, template: &str, window: &mut Window, cx: &mut Context<Self>) {
        // What was just typed in it belongs in what is made from it.
        self.flush(cx);
        let made = self.attempt("make a page", cx, |workspace| workspace.make_from(template));
        if let Some(id) = made {
            self.go(Place::Page(id), window, cx);
            if let Some(page) = &self.page {
                page.update(cx, |page, cx| page.focus_title(window, cx));
            }
        }
    }

    /// Says how much there is on a page.
    pub(super) fn tell_statistics(&self, id: &str, cx: &mut Context<Self>) {
        let Some(library) = &self.library else {
            return;
        };
        let workspace = &library.read(cx).workspace;
        let Some(node) = workspace.node(id) else {
            return;
        };
        let title = format!("Statistics for “{}”", node.title());
        let detail = Statistics::of(&workspace.blocks(id)).in_words();
        cx.spawn(async move |_, cx| ask::says(title, detail, cx).await).detach();
    }

    /// Puts the guide that a new folder starts with into this one, once that was agreed to.
    pub(super) fn add_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(library) = &self.library else {
            return;
        };
        let mut detail = "It comes as a new page with others inside it, and a small database to try things on. \
            None of your data will be lost: your own pages and files are not deleted or overwritten. \
            You can move the guide to the Bin at any time."
            .to_owned();
        if welcome::is_there(&library.read(cx).workspace) {
            detail += "\n\nThere is a page called “Getting Started” already. It stays as it is, and the guide is added below.";
        }
        let title = "Add the welcome guide to your pages?".to_owned();
        cx.spawn_in(window, async move |shell, cx| {
            if ask::offers(title, detail, "Add Guide", "Cancel", cx).await {
                shell
                    .update_in(cx, |shell, window, cx| {
                        // Links in what was just typed may have to say more, if pages now share a name.
                        shell.flush(cx);
                        let settings = menus::settings();
                        let made = shell.attempt("add the guide", cx, |workspace| welcome::fill(workspace, settings));
                        if let Some(id) = made {
                            shell.go(Place::Page(id), window, cx);
                        }
                    })
                    .ok();
            }
        })
        .detach();
    }

    /// Undoes in a database that is open, when no text has the keys.
    pub(super) fn undo(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(agenda) = self.agenda.as_ref().filter(|_| self.active_side().is_none()) {
            agenda.update(cx, |agenda, cx| agenda.undo(back, cx));
        } else if let Some(page) = self.active() {
            page.update(cx, |page, cx| page.undo(back, window, cx));
        }
    }

    pub(super) fn look(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut quire_core::store::Look),
    ) {
        self.attempt("save the page", cx, |workspace| {
            workspace.update(id, |node| change(&mut node.look))
        });
    }

    pub(super) fn act(&mut self, act: Act, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // What was just typed belongs in a copy, an export, or the trash too.
        self.flush(cx);
        let Some(library) = self.library.clone() else {
            return;
        };
        match act {
            Act::NewTab => self.open_behind(Place::of(id), cx),
            Act::Beside => self.open_beside(id, window, cx),
            Act::CloseBeside => self.close_beside(window, cx),
            Act::NewPage => self.create(Some(id.to_owned()), "", false, window, cx),
            Act::NewDatabase => self.create(Some(id.to_owned()), "", true, window, cx),
            Act::Favorite => {
                let on = !library.read(cx).workspace.is_favorite(id);
                self.attempt("change the favourites", cx, |workspace| {
                    workspace.set_favorite(id, on)
                });
            }
            Act::Color(color) => {
                self.attempt("change the colour", cx, |workspace| {
                    workspace.set_tile_color(id, color)
                });
            }
            Act::Count(view) => {
                self.attempt("change the number", cx, |workspace| {
                    workspace.set_counted_view(id, view.as_deref())
                });
            }
            Act::Duplicate => {
                let copy = self.attempt("copy the page", cx, |workspace| workspace.duplicate(id));
                if let Some(copy) = copy {
                    self.go(Place::Page(copy), window, cx);
                }
            }
            Act::Move => self.open_palette(Aim::Move(id.to_owned()), window, cx),
            Act::CopyLink => {
                let workspace = &library.read(cx).workspace;
                if let Some(node) = workspace.node(id) {
                    let link = format!("[{}](page:{id})", node.title());
                    let link = workspace.markdown_of(None, &link);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                }
            }
            Act::Reveal => {
                if let Some(file) = library.read(cx).workspace.file(id) {
                    cx.reveal_path(&file);
                }
            }
            Act::Trash => {
                let inside = self
                    .current()
                    .is_some_and(|open| library.read(cx).workspace.is_inside(&open, id));
                let parent = library
                    .read(cx)
                    .workspace
                    .node(id)
                    .and_then(|node| node.parent.clone());
                let side = self.side.as_ref().map(|side| side.page.read(cx).id.clone());
                if side.is_some_and(|open| library.read(cx).workspace.is_inside(&open, id)) {
                    self.close_beside(window, cx);
                }
                if inside {
                    // Leaves first: an open page would write itself back.
                    self.page = None;
                    self.tabs.here_mut().place = Place::Nothing;
                }
                let done = self.attempt("move the page to the bin", cx, |workspace| {
                    workspace.move_to_trash(id)
                });
                if inside {
                    let place = match (done, parent) {
                        (None, _) => Place::Page(id.to_owned()),
                        (Some(()), Some(parent)) => Place::Page(parent),
                        (Some(()), None) => self
                            .library
                            .as_ref()
                            .and_then(|library| {
                                let workspace = &library.read(cx).workspace;
                                workspace
                                    .children(None)
                                    .next()
                                    .map(|node| node.row.id.clone())
                            })
                            .map_or(Place::Nothing, Place::Page),
                    };
                    self.go(place, window, cx);
                }
            }
            Act::Icon => {
                if let Some(page) = self.pages().find(|page| page.read(cx).id == id) {
                    page.update(cx, |page, cx| page.reveal_icons(window, cx));
                }
            }
            Act::Statistics => self.tell_statistics(id, cx),
            Act::FullWidth => self.look(id, cx, |look| look.full_width = !look.full_width),
            Act::SmallText => self.look(id, cx, |look| look.small_text = !look.small_text),
            Act::Font(font) => self.look(id, cx, |look| look.typeface = font),
            Act::Template => {
                let on = !library.read(cx).workspace.is_template(id);
                self.attempt("remember the template", cx, |workspace| {
                    workspace.set_template(id, on)
                });
            }
            Act::Markdown | Act::Html => self.export(id, act == Act::Html, cx),
            Act::Pdf => self.export_pdf(id, window, cx),
        }
        cx.notify();
    }

    pub(super) fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |shell, cx| {
            let Some(paths) = crate::system::picked(asked, cx).await else {
                return;
            };
            shell
                .update_in(cx, |shell, window, cx| {
                    let mut last = None;
                    for path in paths {
                        last = shell
                            .attempt("import a file", cx, |workspace| {
                                trade::import(workspace, &path)
                            })
                            .or(last);
                    }
                    if let Some(id) = last {
                        shell.go(Place::Page(id), window, cx);
                    }
                })
                .ok();
        })
        .detach();
    }

    pub(super) fn act_here(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.active_id() {
            self.act(act, &id, window, cx);
        }
    }

    /// What the palette has for what was typed in it. This is asked for each time it is drawn, so it is kept
    /// until something else is typed or the notes change.
    pub(super) fn found(&self, cx: &App) -> Rc<Vec<Found>> {
        let (Some(palette), Some(library)) = (&self.palette, &self.library) else {
            return Rc::default();
        };
        let query = palette.query(cx);
        if let Some((asked, found)) = &*palette.found.borrow()
            && *asked == query
        {
            return found.clone();
        }
        let found = Rc::new(self.look_for(&palette.aim, query.clone(), &library.read(cx).workspace));
        palette.found.replace(Some((query, found.clone())));
        found
    }

    fn look_for(&self, aim: &Aim, query: String, workspace: &Workspace) -> Vec<Found> {
        // More would hardly be looked through.
        const MOST: usize = 50;
        let entry = |id: &str, excerpt: String| {
            let path: Vec<&str> = workspace
                .ancestors(id)
                .into_iter()
                .map(Node::title)
                .collect();
            Found::Page {
                id: id.to_owned(),
                path: path.join(" › ").into(),
                excerpt: excerpt.into(),
            }
        };
        if *aim == Aim::Template {
            let templates = workspace.templates(None).into_iter();
            let fitting = templates.filter(|node| matches(node.title(), &query).is_some());
            return fitting.map(|node| entry(&node.row.id, String::new())).collect();
        }
        if let Aim::Move(moving) = aim {
            let database = workspace.node(moving).is_some_and(Node::is_database);
            let mut list: Vec<(usize, &Node)> = workspace
                .nodes()
                .filter(|node| !workspace.is_inside(&node.row.id, moving))
                .filter(|node| !(database && node.is_database()))
                .filter_map(|node| Some((matches(node.title(), &query)?, node)))
                .collect();
            list.sort_by_key(|(score, node)| (*score, node.title().to_lowercase()));
            let top = matches("Top Level", &query).map(|_| Found::TopLevel);
            let pages = list.into_iter().take(MOST);
            return top
                .into_iter()
                .chain(pages.map(|(_, node)| entry(&node.row.id, String::new())))
                .collect();
        }
        // One cannot be beside itself.
        let here = self.current().filter(|_| *aim == Aim::Beside);
        let is_free = |id: &str| here.as_deref() != Some(id);
        if query.is_empty() {
            let mut recent: Vec<&Node> = workspace.nodes().filter(|node| is_free(&node.row.id)).collect();
            recent.sort_by_key(|node| std::cmp::Reverse(node.row.edited));
            return recent
                .into_iter()
                .take(20)
                .map(|node| entry(&node.row.id, String::new()))
                .collect();
        }
        let hits = workspace.search(&query, MOST + 1);
        hits.into_iter()
            .filter(|hit| is_free(&hit.id))
            .take(MOST)
            .map(|hit| entry(&hit.id, hit.excerpt))
            .chain([Found::Create(query)])
            .collect()
    }

    pub(super) fn step_palette(&mut self, down: bool, cx: &mut Context<Self>) {
        let count = self.found(cx).len().max(1);
        if let Some(palette) = &mut self.palette {
            palette.index = (palette.index + if down { 1 } else { count - 1 }) % count;
        }
        cx.notify();
    }

    pub(super) fn pick_at(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picked) = self.found(cx).get(index).cloned() {
            self.pick(picked, window, cx);
        }
    }

    pub(super) fn pick(&mut self, picked: Found, window: &mut Window, cx: &mut Context<Self>) {
        let aim = self.palette.take().map_or(Aim::Open, |palette| palette.aim);
        let target = match (picked, aim) {
            (Found::Create(title), Aim::Beside) => {
                let made = self.attempt("make a page", cx, |workspace| workspace.add_page(None, &title));
                if let Some(id) = made {
                    self.open_beside(&id, window, cx);
                }
                return;
            }
            (Found::Page { id, .. }, Aim::Beside) => return self.open_beside(&id, window, cx),
            (Found::Create(title), _) => return self.create(None, &title, false, window, cx),
            (Found::Page { id, .. }, Aim::Open) => return self.go(Place::Page(id), window, cx),
            (Found::Page { id, .. }, Aim::Template) => return self.make_from(&id, window, cx),
            (Found::TopLevel, Aim::Open | Aim::Template | Aim::Beside) => return,
            (Found::Page { id, .. }, Aim::Move(moving)) => (Some(id), moving),
            (Found::TopLevel, Aim::Move(moving)) => (None, moving),
        };
        let (parent, moving) = target;
        self.attempt("move the page", cx, |workspace| {
            workspace.move_to(&moving, parent.as_deref(), usize::MAX)
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Puts something back from the Bin, and shows it if it is a page.
    pub(super) fn restore(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let library = self.library.as_ref().map(|library| library.read(cx));
        let mut trash = library.iter().flat_map(|library| library.workspace.trash());
        let is_page = trash.any(|thrown| thrown.id == id && !thrown.attachments);
        let what = if is_page { "restore the page" } else { "restore the attachments" };
        let done = self.attempt(what, cx, |workspace| workspace.restore(id));
        if done.is_some() && is_page {
            self.go(Place::Page(id.to_owned()), window, cx);
        }
    }

    /// As a button in Settings does, which can be there without the window of the notes.
    pub fn clean_up(cx: &mut App) {
        // That window can be at something else just now.
        cx.defer(|cx| {
            let shell = crate::main_shell(cx).filter(|shell| shell.read(cx).library.is_some());
            if let Some(shell) = shell {
                return shell.update(cx, |shell, cx| shell.throw_out_unused(cx));
            }
            cx.spawn(async move |cx| {
                let detail = "Open the window with your notes first, so that Quire knows where to look.";
                ask::says("There are no notes open".into(), detail.into(), cx).await;
            })
            .detach();
        });
    }

    /// Looks for attachments that nothing uses any more, and moves them to the Bin once that was agreed to.
    fn throw_out_unused(&mut self, cx: &mut Context<Self>) {
        let Some(library) = self.library.clone() else {
            return;
        };
        if library.update(cx, |library, _| std::mem::replace(&mut library.cleaning, true)) {
            return;
        }
        cx.spawn(async move |shell, cx| {
            match Self::find_unused(&shell, &library, cx).await {
                Ok(found) if found.files.is_empty() => {
                    let detail = "Everything in the Attachments folder is used somewhere in your notes.";
                    ask::says("There are no unused attachments".into(), detail.into(), cx).await;
                }
                Ok(found) => {
                    let title = match found.files.len() {
                        1 => "Move 1 unused attachment to the Bin?".to_owned(),
                        count => format!("Move {count} unused attachments to the Bin?"),
                    };
                    if ask::offers(title, describe(&found), "Move to Bin", "Cancel", cx).await {
                        // One of them may have been put into a page meanwhile.
                        match Self::find_unused(&shell, &library, cx).await {
                            Ok(mut still) => {
                                still.files.retain(|file| found.files.contains(file));
                                library.update(cx, |library, cx| {
                                    library.attempt("move the attachments to the Bin", cx, |workspace| {
                                        workspace.throw_out(&still.files)
                                    });
                                });
                            }
                            Err(error) => cannot_look(error, cx).await,
                        }
                    }
                }
                Err(error) => cannot_look(error, cx).await,
            }
            library.update(cx, |library, _| library.cleaning = false);
        })
        .detach();
    }

    async fn find_unused(
        shell: &WeakEntity<Self>,
        library: &Entity<Library>,
        cx: &mut AsyncApp,
    ) -> std::io::Result<Unused> {
        // What was just typed counts too.
        shell.update(cx, |shell, cx| shell.flush(cx)).ok();
        let search = library.read_with(cx, |library, _| {
            let prefs = prefs::get();
            let icons = [&prefs.icon, &prefs.row_icon].into_iter().flatten();
            library.workspace.look_for_unused(icons.cloned().collect())
        });
        cx.background_spawn(async move { search.run() }).await
    }

    pub(super) fn erase(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some(library) = &self.library else {
            return;
        };
        let trash = library.read(cx).workspace.trash();
        let title = |id: &String| {
            let thrown = trash.iter().find(|thrown| thrown.id == *id)?;
            Some(thrown.title.clone()).filter(|title| !title.is_empty())
        };
        let only_pages = !trash.iter().any(|thrown| thrown.attachments);
        let what = match &ids[..] {
            [] => return,
            [id] => title(id).map_or("this page".to_owned(), |title| format!("“{title}”")),
            _ if !only_pages => "everything in the Bin".to_owned(),
            ids => format!("the {} pages in the Bin", ids.len()),
        };
        let message = format!("Are you sure you want to permanently delete {what}?");
        cx.spawn(async move |shell, cx| {
            if ask::destroys(message, "You can’t undo this action.", "Delete", cx).await {
                shell
                    .update(cx, |shell, cx| {
                        for id in ids {
                            shell.attempt("delete what is in the Bin", cx, |workspace| workspace.erase(&id));
                        }
                    })
                    .ok();
            }
        })
        .detach();
    }

    pub(super) fn find(&mut self, step: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.active() {
            page.update(cx, |page, cx| page.find(step, window, cx));
        }
    }

    pub(super) fn title(&self, cx: &App) -> String {
        let library = self.library.as_ref().map(|library| library.read(cx));
        match (&self.tabs.here().place, library) {
            (Place::Page(id), Some(library)) => library
                .workspace
                .node(id)
                .map_or("Quire", Node::title)
                .to_owned(),
            (place, _) => place.label().map_or("Quire", |(name, _)| name).into(),
        }
    }
}

/// How far a page is scrolled, as the tabs keep it and as GPUI has it.
pub(super) fn at((x, y): (f32, f32)) -> gpui::Point<Pixels> {
    gpui::point(px(x), px(y))
}

pub(super) fn place(at: gpui::Point<Pixels>) -> (f32, f32) {
    (at.x.into(), at.y.into())
}

/// Names some of the files, and says what becomes of them.
fn describe(found: &Unused) -> String {
    const NAMED: usize = 5;
    let names = found.files.iter().take(NAMED);
    let mut names: Vec<_> = names
        .map(|file| file.file_name().unwrap_or_default().to_string_lossy().into_owned())
        .collect();
    if found.files.len() > NAMED {
        names.push(format!("and {} more", found.files.len() - NAMED));
    }
    format!(
        "Nothing in your notes uses {0} ({1}):\n{2}\n\nYou can restore {0} from the Bin. The space is only freed \
        when you delete {0} there.",
        if found.files.len() == 1 { "it" } else { "them" },
        found.summary(),
        names.join("\n"),
    )
}

async fn cannot_look(error: std::io::Error, cx: &mut AsyncApp) {
    let detail = format!("Nothing was moved, as something that could not be read may still use them.\n\n{error}");
    ask::says("Quire could not look for unused attachments".into(), detail, cx).await;
}
