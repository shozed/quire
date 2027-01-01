//! What the window does in the same way on Windows and on Linux.

use super::*;

impl Shell {
    /// Follows what was done to the folder, which is `change` if that is known.
    pub(super) fn refresh(&mut self, change: Option<&Change>, cx: &mut Context<Self>) {
        if let Some(library) = &self.library {
            library.update(cx, |library, cx| library.refresh(change, cx));
        }
        let gone = match (&self.tabs.here().place, &self.library) {
            (Place::Page(id), Some(library)) => library.read(cx).workspace.node(id).is_none(),
            _ => false,
        };
        // Another day may have begun, which the calendar's large button shows, and numbers are for.
        if self.tiles.has_time() && self.day != tiles::today() {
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

    /// Before the window goes.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        self.settings.save();
    }

    /// Goes where a click leads: with the Control key held, in a new tab behind this one.
    pub(super) fn follow(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        if window.modifiers().secondary(cx) {
            self.open_behind(place, cx);
        } else {
            self.go(place, window, cx);
        }
    }

    /// Makes the page of the tab that is shown. Those of the others are not kept, since a page that
    /// is open twice would write over itself.
    pub(super) fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.hint = None;
        self.stale = true;
        // It was open until now.
        if self.page.take().is_some()
            && let Some(id) = self.settings.page.take()
        {
            self.settings.visit(&id);
        }
        self.agenda = None;
        self.page_events = None;
        // It went with the page that it was in.
        self.last = None;
        if self.side.as_ref().is_some_and(|side| side.tab.place == self.tabs.here().place) {
            self.side = None;
        }
        if let Some(side) = &mut self.side {
            side.active = false;
        }
        let tab = self.tabs.here();
        let gathers = matches!(tab.place, Place::Home | Place::Calendar | Place::Tasks);
        if let Some(library) = self.library.as_ref().filter(|_| gathers) {
            let agenda = cx.new(|cx| Agenda::new(library.clone(), &tab.place, cx));
            agenda.read(cx).scroll.set_offset(at(tab.scroll));
            let events = cx.subscribe_in(&agenda, window, |shell, _, event, window, cx| match event {
                AgendaEvent::Open(id) => shell.follow_page(id, window, cx),
                AgendaEvent::Show(place) => shell.follow(place.clone(), window, cx),
            });
            self.page_events = Some(events);
            self.agenda = Some(agenda);
        }
        if let (Place::Page(id), Some(library)) = (tab.place.clone(), &self.library) {
            if library.read(cx).workspace.node(&id).is_none() {
                self.trouble = Some(Trouble::new("That page is no longer here.", "It may have been moved or deleted."));
                self.tabs.here_mut().place = Place::Nothing;
                return cx.notify();
            }
            let page = cx.new(|cx| PageView::new(library.clone(), &id, window, cx));
            page.read(cx).scroll.set_offset(at(tab.scroll));
            let events = cx.subscribe_in(&page, window, |shell, _, event, window, cx| match event {
                PageEvent::Open(id) => shell.follow_page(id, window, cx),
                PageEvent::Renamed => {
                    if let Some(side) = &shell.side {
                        side.page.update(cx, |page, cx| page.read_again(cx));
                    }
                }
            });
            self.page_events = Some(events);
            self.page = Some(page);
            self.settings.visit(&id);
            self.settings.page = Some(id);
        }
        self.show_visits(cx);
        self.remember_tabs();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// To be called when one of the two is clicked, before what is in it hears of that.
    pub(super) fn activate(&mut self, beside: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(side) = self.side.as_mut().filter(|side| side.active != beside) else {
            return;
        };
        side.active = beside;
        let focus = if beside { &side.focus } else { &self.focus };
        window.focus(focus, cx);
        // What had the keys is on the other side.
        self.last = None;
        self.stale = true;
        cx.notify();
    }

    /// Goes where a click in the page beside leads, and stays there.
    pub(super) fn follow_beside(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if window.modifiers().secondary(cx) {
            return self.open_behind(Place::Page(id.to_owned()), cx);
        }
        if self.current().as_deref() == Some(id) {
            // It is there already.
            return self.activate(false, window, cx);
        }
        self.open_beside(id, window, cx);
        let library = self.library.as_ref().map(|library| library.read(cx));
        let node = library.and_then(|library| library.workspace.node(id));
        if node.is_some_and(|node| node.row.title.is_empty())
            && let Some(side) = &self.side
        {
            side.page.update(cx, |page, cx| page.focus_title(window, cx));
        }
    }

    /// Both of them, with the line between them that can be moved. `first` is what the tab shows.
    pub(super) fn draw_split(&self, first: AnyElement, side: &Side, cx: &mut Context<Self>) -> AnyElement {
        let room = self.room.get().map_or(px(0.), |room| room.size.width);
        let width = (room * self.settings.share.unwrap_or(0.5)).round();
        for (page, width) in [(self.page.as_ref(), width), (Some(&side.page), room - width)] {
            if let Some(page) = page {
                page.update(cx, |page, _| page.narrow = width < NARROW);
            }
        }
        let shell = cx.entity();
        let run = |act: fn(&mut Shell, &mut Window, &mut Context<Shell>)| {
            let shell = shell.clone();
            move |window: &mut Window, cx: &mut App| {
                shell.update(cx, |shell, cx| act(shell, window, cx));
            }
        };
        let back = self.beside_at(-1, cx).is_some().then(|| {
            tool("beside-back", "chevron.left", "Back", true, run(|shell, window, cx| {
                shell.step_beside(-1, window, cx);
            }))
        });
        let close = tool("beside-close", "xmark", "Close split view", true, run(Shell::close_beside));
        let part = div()
            .id("part")
            .absolute()
            .top_0()
            .bottom_0()
            .left(width - px(4.))
            .w(px(8.))
            .occlude()
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, _, _, cx| {
                    shell.parting = true;
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        div()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .w(width)
                    .overflow_hidden()
                    .child(first)
                    .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
                        shell.activate(false, window, cx);
                    })),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(width)
                    .right_0()
                    .overflow_hidden()
                    .border_l_1()
                    .border_color(theme::separator())
                    .track_focus(&side.focus)
                    .child(side.page.clone())
                    .child(
                        plate()
                            .absolute()
                            .top(px(6.))
                            .right(px(14.))
                            .flex()
                            .child(div().flex().children(back).child(close)),
                    )
                    .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
                        shell.activate(true, window, cx);
                    })),
            )
            .child(part)
            .children(self.parting.then(|| self.follow_part(cx)))
            .into_any_element()
    }

    /// While it is held, the line goes with the pointer, which can also be elsewhere in the window.
    pub(super) fn follow_part(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let shell = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let released = shell.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        shell.update(cx, |shell, cx| {
                            let Some(room) = shell.room.get() else {
                                return;
                            };
                            let least = (LEAST / room.size.width).min(0.5);
                            let share = (event.position.x - room.left()) / room.size.width;
                            shell.settings.share = Some(share.clamp(least, 1. - least));
                            cx.notify();
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        released.update(cx, |shell, cx| {
                            shell.parting = false;
                            shell.settings.save();
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    pub(super) fn remember_tabs(&mut self) {
        self.settings.beside = self.side.as_ref().and_then(|side| side.tab.place.id()).map(str::to_owned);
        (self.settings.tabs, self.settings.tab) = self.tabs.places();
        self.settings.save();
    }

    pub(super) fn tab_event(&mut self, event: TabEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            TabEvent::New => self.new_tab(window, cx),
            TabEvent::Show(index) => self.show_tab(index, window, cx),
            TabEvent::Close(index) if self.tabs.len() > 1 => self.close_tab(index, window, cx),
            TabEvent::Close(_) => {}
            TabEvent::CloseOthers(index) => {
                self.show_tab(index, window, cx);
                for other in (0..self.tabs.len()).rev() {
                    if other != self.tabs.shown() {
                        self.tabs.close(other);
                    }
                }
                self.remember_tabs();
                self.stale = true;
                cx.notify();
            }
            TabEvent::Move(from, to) => {
                self.hint = None;
                self.tabs.shift(from, to);
                self.remember_tabs();
                self.stale = true;
                cx.notify();
            }
            // The one that was left can tell of it after the one that was entered.
            TabEvent::Hover(None) => {
                self.hint = None;
                cx.notify();
            }
            TabEvent::Hover(over) => {
                let ready = self.hint.as_ref().is_some_and(|hint| hint.ready);
                self.hint = over.map(|(tab, x)| Hint {
                    tab,
                    x: px(x),
                    ready,
                    _wait: cx.spawn(async move |shell, cx| {
                        cx.background_executor().timer(HINT_AFTER).await;
                        shell
                            .update(cx, |shell, cx| {
                                if let Some(hint) = &mut shell.hint {
                                    hint.ready = true;
                                    cx.notify();
                                }
                            })
                            .ok();
                    }),
                });
                cx.notify();
            }
        }
    }

    pub(super) fn draw_tabs(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let workspace = self.library.as_ref().map(|library| &library.read(cx).workspace);
        let face = |tab: &Tab| {
            let place = &tab.place;
            let node = match place {
                Place::Page(id) => workspace.and_then(|workspace| workspace.node(id)),
                _ => None,
            };
            let icon = match (place, node, workspace) {
                (_, Some(node), Some(workspace)) => icon_of(node, workspace),
                _ => Icon::Symbol(place.label().map_or("plus.square.dashed", |(_, symbol)| symbol)),
            };
            let title = match place.label() {
                Some((name, _)) => name.to_owned(),
                None => node.map_or("New Tab", Node::title).to_owned(),
            };
            Face { key: tab.key, icon, title }
        };
        let faces: Vec<Face> = self.tabs.iter().map(face).collect();
        let shell = cx.entity();
        tab_bar(faces, self.tabs.shown(), window, cx, move |event, window, cx| {
            shell.update(cx, |shell, cx| shell.tab_event(event, window, cx));
        })
        .into_any_element()
    }

    pub(super) fn create(
        &mut self,
        parent: Option<String>,
        title: &str,
        database: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let made = self.attempt("make a page", cx, |workspace| {
            if database {
                workspace.add_database(parent.as_deref(), title)
            } else {
                workspace.add_page(parent.as_deref(), title)
            }
        });
        if let Some(id) = made {
            if let (Some(parent), Some(pane)) = (parent, &self.pane) {
                pane.update(cx, |pane, cx| pane.unfold(&parent, cx));
            }
            self.go(Place::Page(id), window, cx);
            if let Some(page) = &self.page {
                page.update(cx, |page, cx| page.focus(window, cx));
            }
        }
    }

    pub(super) fn open_palette(
        &mut self,
        aim: Aim,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.library.is_none() {
            return;
        }
        let hint = match aim {
            Aim::Open => "Search or open a page…",
            Aim::Move(_) => "Move to…",
            Aim::Template => "New page from…",
            Aim::Beside => "Open in split view…",
        };
        let look = Look { line_height: px(24.), ..Look::new(px(16.)) };
        let field = cx.new(|cx| Field::new("", look, window, cx).placeholder(hint).single());
        let typed = cx.subscribe_in(&field, window, |shell, _, event, window, cx| {
            shell.typed(event, window, cx);
        });
        // What the page has selected is not to be cut or styled from here.
        window.focus(&field.focus_handle(cx), cx);
        self.palette = Some(Palette { field, index: 0, aim, _typed: typed });
        cx.notify();
    }

    pub(super) fn typed(&mut self, event: &FieldEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(palette) = &mut self.palette else {
            return;
        };
        match event {
            FieldEvent::Changed => {
                palette.index = 0;
                cx.notify();
            }
            FieldEvent::Submitted => {
                let index = palette.index;
                self.pick_at(index, window, cx);
            }
            FieldEvent::Left(down) => self.step_palette(*down, cx),
            // Another tab to go back to has nothing else to ask, but an empty one asks again at once.
            FieldEvent::Cancelled => self.close_palette(window, cx),
            // Tab has nowhere to go from here.
            FieldEvent::Tabbed(_) | FieldEvent::Blurred => {}
        }
    }

    pub(super) fn found(&self, cx: &App) -> Vec<Found> {
        let (Some(palette), Some(library)) = (&self.palette, &self.library) else {
            return Vec::new();
        };
        let workspace = &library.read(cx).workspace;
        let query = palette.field.read(cx).text().trim().to_owned();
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
        if palette.aim == Aim::Template {
            let templates = workspace.templates(None).into_iter();
            let fitting = templates.filter(|node| matches(node.title(), &query).is_some());
            return fitting.map(|node| entry(&node.row.id, String::new())).collect();
        }
        if let Aim::Move(moving) = &palette.aim {
            let database = workspace.node(moving).is_some_and(Node::is_database);
            let mut list: Vec<(usize, &Node)> = workspace
                .nodes()
                .filter(|node| !workspace.is_inside(&node.row.id, moving))
                .filter(|node| !(database && node.is_database()))
                .filter_map(|node| Some((matches(node.title(), &query)?, node)))
                .collect();
            list.sort_by_key(|(score, node)| (*score, node.title().to_lowercase()));
            let top = matches("Top Level", &query).map(|_| Found::TopLevel);
            let pages = list.into_iter().take(50);
            return top
                .into_iter()
                .chain(pages.map(|(_, node)| entry(&node.row.id, String::new())))
                .collect();
        }
        // One cannot be beside itself.
        let here = self.current().filter(|_| palette.aim == Aim::Beside);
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
        let hits = workspace.search(&query);
        hits.into_iter()
            .filter(|hit| is_free(&hit.id))
            .take(50)
            .map(|hit| entry(&hit.id, hit.excerpt))
            .chain([Found::Create(query)])
            .collect()
    }

    pub(super) fn pane_event(
        &mut self,
        pane: &Entity<Pane>,
        event: &PaneEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            PaneEvent::Open(id) => self.follow(Place::of(id), window, cx),
            PaneEvent::Act(id, act) => self.act(act.clone(), id, window, cx),
            PaneEvent::Move { id, parent, index } => {
                self.stale = true;
                self.attempt("move the page", cx, |workspace| {
                    workspace.move_to(id, parent.as_deref(), index.unwrap_or(usize::MAX))
                });
                cx.notify();
            }
            PaneEvent::Unfolded => {
                self.settings.expanded = pane.read(cx).unfolded().to_vec();
                self.settings.save();
                self.stale = true;
                cx.notify();
            }
            PaneEvent::Width(width) => self.settings.pane = Some(*width),
        }
    }

    pub(super) fn toggle_pane(&mut self, cx: &mut Context<Self>) {
        self.settings.hidden = !self.settings.hidden;
        self.settings.save();
        if let Some(pane) = &self.pane {
            pane.update(cx, |pane, cx| pane.turn(!self.settings.hidden, cx));
        }
        cx.notify();
    }

    pub(super) fn fill_pane(&self, cx: &mut Context<Self>) {
        if let (Some(pane), Some(library)) = (&self.pane, &self.library) {
            let (library, here) = (library.clone(), self.tabs.here().place.id());
            pane.update(cx, |pane, cx| pane.fill(&library, here, cx));
        }
    }

    /// The menu above the page, for the one that is open.
    pub(super) fn menu_here(&self, cx: &App) -> Menu<Act> {
        let id = self.active_id().unwrap_or_default();
        let workspace = self.library.as_ref().map(|library| &library.read(cx).workspace);
        let node = workspace.and_then(|workspace| workspace.node(&id));
        let favorite = workspace.is_some_and(|workspace| workspace.is_favorite(&id));
        let template = workspace.is_some_and(|workspace| workspace.is_template(&id));
        let split = self.side.is_some();
        page_menu(node, node.is_some_and(Node::is_database), favorite, template, true, split, Menu::new())
    }

    pub(super) fn open_page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.menu_place.bounds().map(menu::below).unwrap_or_default();
        let shell = cx.entity();
        self.menu_here(cx).open(at, window, cx, move |act, window, cx| {
            shell.update(cx, |shell, cx| shell.act_here(act.clone(), window, cx));
        });
    }

    /// Tells what went wrong, one thing at a time.
    pub(super) fn tell_trouble(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Before there is a library, the welcome screen says it.
        let Some(library) = self.library.clone().filter(|_| !self.telling) else {
            return;
        };
        let own = window.window_handle();
        let trouble = self.trouble.take();
        let trouble = trouble.or_else(|| library.update(cx, |library, _| library.trouble.take()));
        let Some(trouble) = trouble else {
            return;
        };
        self.telling = true;
        cx.spawn(async move |shell, cx| {
            ask::tell(trouble, own, cx).await;
            shell
                .update(cx, |shell, cx| {
                    shell.telling = false;
                    // There may be more by now.
                    cx.notify();
                })
                .ok();
        })
        .detach();
    }
}
