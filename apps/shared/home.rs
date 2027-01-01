//! Home: a greeting, the pages one was at last, what comes up in the calendar, and what there is to do.

use chrono::Timelike;
use gpui::{linear_color_stop, linear_gradient, point, Corners};
use quire_core::home;
use quire_core::tabs::Place;

use crate::cover;

use super::*;

/// How many of each there are here. The rest is a click away.
const RECENTS: usize = 12;
const EVENTS: usize = 6;
const TASKS: usize = 8;

/// Of a card.
const WIDTH: f32 = 152.;
const HEIGHT: f32 = 148.;
/// The part of it that has the cover.
const STRIP: f32 = 46.;
const ICON: f32 = 26.;

/// The order of the tasks. What has no date can wait here.
const ORDER: [Due; 5] = [
    Due::Overdue,
    Due::Today,
    Due::Soon,
    Due::Later,
    Due::Never,
];

/// What is beside an event: the label at `index`, if it is the first of its day. All of these are as wide as
/// the widest of the labels, which depends on how dates are written.
fn day_beside(index: Option<usize>, labels: &[(String, String)], is_today: bool) -> Div {
    let name = |name: &str| {
        div()
            .font_weight(FontWeight::MEDIUM)
            .child(name.to_owned())
    };
    let widest = labels.iter().map(|(day, written)| {
        div()
            .h_0()
            .overflow_hidden()
            .invisible()
            .child(name(day))
            .child(written.clone())
    });
    let own = index.and_then(|index| labels.get(index));
    div()
        .flex_none()
        .min_w(px(96.))
        .pr_2()
        .whitespace_nowrap()
        .text_size(px(12.))
        .line_height(px(17.))
        .children(own.map(|(day, _)| {
            name(day).when(is_today, |name| name.text_color(theme::alarm()))
        }))
        .children(own.map(|(_, written)| {
            div()
                .text_color(theme::secondary())
                .child(written.clone())
        }))
        .children(widest)
}

/// What comes up in the databases that the calendar shows, from now on, and the day each is listed under.
fn coming<'a>(
    workspace: &'a Workspace,
    sources: &[Source<'a>],
    now: Stamp,
) -> Vec<(NaiveDate, DateRange, Item<'a>)> {
    let chosen = sources.iter().filter(|source| source.chosen);
    let mut coming: Vec<_> = chosen
        .flat_map(|source| items(workspace, *source, now.date))
        .filter(|item| !item.is_done())
        .filter_map(|item| {
            let date = item.date.filter(|date| !home::is_over(*date, now))?;
            Some((home::day_of(date, now.date), date, item))
        })
        .collect();
    coming.sort_by_cached_key(|(day, date, item)| {
        (*day, *date, title_of(item.row).to_lowercase())
    });
    coming
}

/// The first of what comes up, as the large button of Home has it.
#[derive(Clone, Debug, PartialEq)]
pub struct Next {
    pub when: String,
    pub title: String,
}

impl Next {
    /// When it is, for where there is little room. That it is today goes without saying.
    pub fn brief(&self) -> &str {
        self.when.strip_prefix("Today, ").unwrap_or(&self.when)
    }

    /// All of it, for where there is enough.
    pub fn full(&self) -> String {
        format!("{}: {}", self.when, self.title)
    }
}

pub fn next(workspace: &Workspace) -> Option<Next> {
    let now = Stamp::now();
    let sources = sources(workspace, Overview::Calendar);
    let coming = coming(workspace, &sources, now).into_iter();
    // What lasts all day, or for several, would else hide what is at a time on it.
    let (_, date, item) = coming.min_by_key(|(day, date, _)| {
        let start = date.start;
        (*day, start.time.is_none() || start.date < now.date)
    })?;
    Some(Next {
        when: home::when(date, now),
        title: title_of(item.row).replace('\n', " "),
    })
}

impl Agenda {
    pub(super) fn draw_home(&self, cx: &Context<Self>) -> AnyElement {
        let now = Stamp::now();
        let hour = now.time.map_or(12, |time| time.hour());
        div()
            .flex()
            .flex_col()
            .gap_6()
            .child(big_title(home::greeting(hour)))
            .child(self.draw_recents(cx))
            .child(self.draw_events(now, cx))
            .child(self.draw_next_tasks(now.date, cx))
            .into_any_element()
    }

    /// What a part is called, which leads to the view that has all of it.
    fn heading(
        &self,
        symbol: &'static str,
        title: &'static str,
        to: Option<Place>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let head = div()
            .id(title)
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::secondary())
            .child(theme::symbol(symbol, px(12.), SystemColor::SecondaryLabel))
            .child(title);
        let Some(to) = to else {
            return head;
        };
        head.cursor(CursorStyle::PointingHand)
            .hover(|style| style.text_color(theme::label()))
            .child(theme::symbol(
                "chevron.right",
                px(8.),
                SystemColor::TertiaryLabel,
            ))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(AgendaEvent::Show(to.clone()))))
    }

    fn draw_recents(&self, cx: &Context<Self>) -> AnyElement {
        let workspace = &self.library.read(cx).workspace;
        let now = chrono::Local::now().timestamp();
        let visits = self.visits.iter();
        let visits = visits.filter_map(|(id, then)| Some((workspace.node(id)?, *then)));
        let cards: Vec<_> = visits
            .take(RECENTS)
            .map(|(node, then)| {
                let when = home::ago(then, now);
                self.draw_recent(node, workspace, when, cx)
            })
            .collect();
        let body = if cards.is_empty() {
            card().child(hint("The pages you open will be here."))
        } else {
            let (at, most) = (-self.recents.offset().x, self.recents.max_offset().x);
            div()
                .relative()
                .group("recents")
                .child(
                    div()
                        .id("recents")
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&self.recents)
                        .flex()
                        .gap_3()
                        .children(cards),
                )
                .when(at > px(1.), |row| row.child(self.edge(false, cx)))
                .when(most - at > px(1.), |row| row.child(self.edge(true, cx)))
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(self.heading("clock.arrow.circlepath", "Recently Visited", None, cx))
            .child(body)
            .into_any_element()
    }

    fn draw_recent(
        &self,
        node: &Node,
        workspace: &Workspace,
        when: String,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = node.row.id.clone();
        // The card does not cut off what is in its corners. This is inside of its border.
        let round = theme::block_corner() - px(1.);
        let strip = div()
            .w_full()
            .h(px(STRIP))
            .flex_none()
            .rounded_t(round)
            .overflow_hidden()
            .bg(theme::label().opacity(0.06));
        let corners = Corners {
            top_left: round,
            top_right: round,
            ..Default::default()
        };
        let root = workspace.root();
        let strip = match &node.look.cover {
            Some(cover) => cover::on_card(strip, cover, node.look.cover_at, root, corners),
            None => strip,
        };
        div()
            .id(SharedString::from(format!("recent-{id}")))
            .relative()
            .flex_none()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .flex()
            .flex_col()
            .rounded(theme::block_corner())
            .bg(theme::raised())
            .border_1()
            .border_color(theme::separator())
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.border_color(theme::label().opacity(0.25)))
            .child(strip)
            .child(
                div()
                    .absolute()
                    .left(px(12.))
                    .top(px(STRIP - ICON / 2.))
                    .child(small_icon(node, root, px(ICON))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(12.))
                    .pt(px(ICON / 2. + 6.))
                    .pb(px(10.))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(17.))
                            .line_clamp(2)
                            .text_ellipsis()
                            .when(node.row.title.is_empty(), |title| {
                                title.text_color(theme::tertiary())
                            })
                            .child(node.title().to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(theme::secondary())
                            .child(when),
                    ),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(AgendaEvent::Open(id.clone()))))
            .into_any_element()
    }

    /// Where the cards go on, they fade. A mouse without a wheel for that has a button there.
    fn edge(&self, right: bool, cx: &Context<Self>) -> AnyElement {
        let paper = theme::paper();
        let (angle, symbol, id) = if right {
            (90., "chevron.right", "recents-on")
        } else {
            (270., "chevron.left", "recents-back")
        };
        let button = div()
            .id(id)
            .invisible()
            .group_hover("recents", |style| style.visible())
            .flex()
            .items_center()
            .justify_center()
            .size(px(26.))
            .rounded_full()
            .bg(theme::raised())
            .border_1()
            .border_color(theme::separator())
            .shadow_sm()
            .cursor(CursorStyle::PointingHand)
            .child(theme::symbol(symbol, px(10.), SystemColor::Label))
            .on_click(cx.listener(move |agenda, _, _, cx| {
                cx.stop_propagation();
                let scroll = &agenda.recents;
                let step = scroll.bounds().size.width * 0.8;
                let at = scroll.offset().x + if right { -step } else { step };
                let at = at.max(-scroll.max_offset().x).min(px(0.));
                scroll.set_offset(point(at, scroll.offset().y));
                cx.notify();
            }));
        div()
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(48.))
            .map(|edge| if right { edge.right_0() } else { edge.left_0() })
            .flex()
            .items_center()
            .map(|edge| if right { edge.justify_end() } else { edge })
            .bg(linear_gradient(
                angle,
                linear_color_stop(paper.opacity(0.), 0.),
                linear_color_stop(paper, 1.),
            ))
            .child(button)
            .into_any_element()
    }

    /// What is in the databases that the calendar shows, from now on.
    fn draw_events(&self, now: Stamp, cx: &Context<Self>) -> AnyElement {
        let workspace = &self.library.read(cx).workspace;
        let today = now.date;
        let sources = sources(workspace, Overview::Calendar);
        let coming = coming(workspace, &sources, now);
        let body = if coming.is_empty() {
            let none = if sources.is_empty() {
                "What has a date in your databases will be here."
            } else if !sources.iter().any(|source| source.chosen) {
                "Add a database to Calendar to see what comes up in it."
            } else {
                "Nothing is coming up."
            };
            card().child(hint(none))
        } else {
            // Each day is only said once, beside the first of what is on it.
            let days: Vec<NaiveDate> = coming.iter().map(|(day, ..)| *day).collect();
            let labels = days.iter().take(EVENTS);
            let labels: Vec<_> = labels.map(|day| home::day_label(*day, today)).collect();
            let rows = coming.iter().take(EVENTS).enumerate();
            let rows = rows.map(|(index, (day, date, item))| {
                let first = index == 0 || days[index - 1] != *day;
                let label = day_beside(first.then_some(index), &labels, *day == today);
                self.draw_event(*day, *date, item, label, cx)
            });
            card()
                .py(px(8.))
                .children(rows.collect::<Vec<_>>())
                .children(self.more(coming.len(), EVENTS, Place::Calendar, cx))
        };
        let head = self.heading("calendar", "Upcoming Events", Some(Place::Calendar), cx);
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .child(head)
            .child(body)
            .into_any_element()
    }

    fn draw_event(
        &self,
        day: NaiveDate,
        date: DateRange,
        item: &Item,
        label: Div,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = item.row.id.clone();
        let place = item.source.node.title();
        let menu = Self::row_menu(&self.library, &id, None);
        let line = div()
            .id(SharedString::from(format!("event-{id}")))
            .flex_1()
            .min_w_0()
            .flex()
            .gap(px(10.))
            .px(px(6.))
            .py(px(4.))
            .rounded(theme::corner())
            .cursor(CursorStyle::PointingHand)
            .hover(|style| style.bg(theme::hover()))
            .child(
                div()
                    .flex_none()
                    .w(px(3.))
                    .rounded_full()
                    .bg(theme::ink(item.source.color)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .line_height(px(18.))
                            .font_weight(FontWeight::MEDIUM)
                            .when(item.row.title.is_empty(), |title| {
                                title.text_color(theme::tertiary())
                            })
                            .child(title_of(item.row).to_owned()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(theme::secondary())
                            .child(format!("{} · {place}", home::hours(date, day))),
                    ),
            )
            .on_click(cx.listener({
                let id = id.clone();
                move |_, _, _, cx| cx.emit(AgendaEvent::Open(id.clone()))
            }));
        let line = self.menu(format!("event-menu-{id}"), line, menu, cx);
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .py(px(2.))
            .child(label)
            .child(div().flex_1().min_w_0().child(line))
            .into_any_element()
    }

    /// What is left to do of all that Tasks shows, the most urgent first.
    fn draw_next_tasks(&self, today: NaiveDate, cx: &Context<Self>) -> AnyElement {
        let workspace = &self.library.read(cx).workspace;
        // A database has the same colour here as among the events above.
        let above = sources(workspace, Overview::Calendar);
        let mut sources = sources(workspace, Overview::Tasks);
        for source in &mut sources {
            let same = above
                .iter()
                .find(|other| other.id() == source.id());
            source.color = same.map_or(source.color, |other| other.color);
        }
        let place = |due: Due| ORDER.iter().position(|other| *other == due);
        let mut left: Vec<(usize, Due, Task)> = tasks(workspace, &sources, today)
            .into_iter()
            .filter_map(|task| {
                let due = task.due(today);
                Some((place(due)?, due, task))
            })
            .collect();
        left.sort_by_cached_key(|(place, _, task)| (*place, task.order()));
        let body = if left.is_empty() {
            let none = if sources.is_empty() {
                "What there is to do in your databases and pages will be here."
            } else if !sources.iter().any(|source| source.chosen) {
                "Add a database or a page to Tasks to see what there is to do in it."
            } else {
                "Nothing is left to do."
            };
            card().child(hint(none))
        } else {
            let rows = left.iter().take(TASKS);
            let rows = rows.map(|(_, due, task)| self.draw_task(task, *due, today, cx));
            card()
                .py(px(6.))
                .children(rows.collect::<Vec<_>>())
                .children(self.more(left.len(), TASKS, Place::Tasks, cx))
        };
        let new = new_button("new-task", "New Task");
        let new = self.adds(new, "new-task-menu".into(), None, &sources, cx);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(self.heading("checklist", "My Tasks", Some(Place::Tasks), cx))
                    .children(new),
            )
            .child(body)
            .into_any_element()
    }

    /// Below a list that was cut short, with a click to all of it.
    fn more(
        &self,
        all: usize,
        shown: usize,
        to: Place,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let left = all.checked_sub(shown).filter(|left| *left > 0)?;
        let name = to.label()?.0;
        let line = div()
            .id(SharedString::from(format!("more-{name}")))
            .py(px(6.))
            .text_size(px(12.))
            .text_color(theme::accent())
            .cursor(CursorStyle::PointingHand)
            .child(format!("{left} More in {name}"))
            .on_click(cx.listener(move |_, _, _, cx| cx.emit(AgendaEvent::Show(to.clone()))));
        Some(line.into_any_element())
    }
}

/// What the events are on, and the tasks.
fn card() -> Div {
    div()
        .w_full()
        .px(px(14.))
        .rounded(theme::block_corner())
        .bg(theme::raised())
        .border_1()
        .border_color(theme::separator())
}
