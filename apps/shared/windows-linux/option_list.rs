//! Picks from the options of a property, or from the pages that one may link to, with a field to find
//! them by.

use std::rc::Rc;

use gpui::{
    div, prelude::*, px, uniform_list, AnyElement, App, ClickEvent, Context, Entity, Focusable,
    MouseButton, Pixels, Render, ScrollStrategy, SharedString, Subscription,
    UniformListScrollHandle, Window,
};
use quire_core::Color;

use crate::controls::{field_look, text, text_box};
use crate::field::{Field, FieldEvent};
use crate::float::{self, Floating, Side, SurfaceAnchor};
use crate::ink::Icon;
use crate::theme;

/// A row to pick.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub title: String,
    pub mark: Mark,
    /// Whether it is picked already.
    pub on: bool,
}

/// What a row has in front of its title.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Dot(Option<Color>),
    Icon(Icon),
    /// It does not exist yet, and is made by picking it.
    New,
}

#[derive(Clone, Copy, Debug)]
pub enum OptionEvent {
    /// Something else is to be found.
    Typed,
    Pick(usize),
    /// A right click, for what can be done with an option.
    Menu(usize),
    Tabbed(bool),
    Closed,
    /// There was a click beside it, which has its own thing to do.
    Left,
}

const WIDTH: Pixels = px(280.);
/// Around the field.
const MARGIN: Pixels = px(12.);
/// From the edge to what marks the chosen row.
const INSET: Pixels = px(4.);
const ROW: f32 = 32.;
/// How many rows there are to see at once. The half says that there are more.
const DOWN: f32 = 9.5;

type Tell = Rc<dyn Fn(OptionEvent, &mut Window, &mut App)>;

/// Closes with it.
pub struct OptionList {
    _floating: Floating,
    view: Entity<List>,
}

/// Opens it beside `anchor`. Whoever asked keeps it for as long as it is to be there.
pub fn open(
    anchor: &SurfaceAnchor,
    hint: &str,
    offers: Vec<Offer>,
    window: &mut Window,
    cx: &mut App,
    tell: impl Fn(OptionEvent, &mut Window, &mut App) + 'static,
) -> Option<OptionList> {
    let tell: Tell = Rc::new(tell);
    let view = cx.new(|cx| List::new(hint, offers, tell.clone(), window, cx));
    let left = move |window: &mut Window, cx: &mut App| tell(OptionEvent::Left, window, cx);
    let floating = float::open(anchor, Side::Below, view.clone(), window, cx, left);
    let field = view.read(cx).field.focus_handle(cx);
    window.focus(&field, cx);
    Some(OptionList {
        _floating: floating,
        view,
    })
}

impl OptionList {
    /// What is looked for.
    pub fn typed(&self, cx: &App) -> String {
        self.view.read(cx).typed(cx)
    }

    pub fn show(&self, offers: Vec<Offer>, cx: &mut App) {
        self.view.update(cx, |list, cx| list.show(offers, cx));
    }

    /// Goes back to all there is, to pick another.
    pub fn clear(&self, cx: &mut App) {
        let field = self.view.read(cx).field.clone();
        field.update(cx, |field, cx| field.set_text("", cx));
    }
}

/// The row that an arrow leads to, round at both ends.
fn step(from: Option<usize>, count: usize, down: bool) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match (from, down) {
        (None, true) => 0,
        (None, false) => last,
        (Some(from), true) if from >= last => 0,
        (Some(from), true) => from + 1,
        (Some(from), false) => from.checked_sub(1).unwrap_or(last),
    })
}

/// What a row says. One that is not there yet says that it will be.
fn title(offer: &Offer) -> String {
    match offer.mark {
        Mark::New => format!("Create “{}”", offer.title),
        _ => offer.title.clone(),
    }
}

struct List {
    field: Entity<Field>,
    offers: Vec<Offer>,
    /// What was looked for when they were shown last.
    sought: String,
    chosen: Option<usize>,
    /// The most rows there have been, as it does not get smaller while someone types.
    most: usize,
    scroll: UniformListScrollHandle,
    tell: Tell,
    _field: Subscription,
}

impl List {
    fn new(
        hint: &str,
        offers: Vec<Offer>,
        tell: Tell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint: SharedString = hint.to_owned().into();
        let field = cx.new(|cx| {
            Field::new("", field_look(), window, cx)
                .placeholder(hint)
                .single()
        });
        let events = cx.subscribe_in(&field, window, Self::field_event);
        let scroll = UniformListScrollHandle::new();
        // What is picked is to be seen, however long the list.
        if let Some(picked) = offers.iter().position(|offer| offer.on) {
            scroll.scroll_to_item(picked, ScrollStrategy::Center);
        }
        let most = offers.len();
        Self {
            field,
            offers,
            sought: String::new(),
            chosen: None,
            most,
            scroll,
            tell,
            _field: events,
        }
    }

    fn typed(&self, cx: &App) -> String {
        self.field.read(cx).text().trim().to_owned()
    }

    fn show(&mut self, offers: Vec<Offer>, cx: &mut Context<Self>) {
        let typed = self.typed(cx);
        let other = self.sought != typed;
        let gone = self.chosen.is_some_and(|chosen| chosen >= offers.len());
        if other || gone {
            // What Enter picks before anything is pointed at. It is not to be a surprise, so without
            // something to look for there is none.
            self.chosen = (!typed.is_empty() && !offers.is_empty()).then_some(0);
        }
        if other {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        self.most = self.most.max(offers.len());
        self.offers = offers;
        self.sought = typed;
        cx.notify();
    }

    fn field_event(
        &mut self,
        _: &Entity<Field>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let event = match event {
            FieldEvent::Changed => OptionEvent::Typed,
            FieldEvent::Submitted => self.chosen.map_or(OptionEvent::Closed, OptionEvent::Pick),
            FieldEvent::Cancelled => OptionEvent::Closed,
            FieldEvent::Tabbed(forward) => OptionEvent::Tabbed(*forward),
            FieldEvent::Left(down) => {
                self.chosen = step(self.chosen, self.offers.len(), *down);
                if let Some(chosen) = self.chosen {
                    self.scroll.scroll_to_item(chosen, ScrollStrategy::Nearest);
                }
                return cx.notify();
            }
            FieldEvent::Blurred => return,
        };
        self.tell(event, window, cx);
    }

    /// Whoever hears of it may well ask this for more, and so only once this is done.
    fn tell(&self, event: OptionEvent, window: &mut Window, cx: &mut App) {
        let tell = self.tell.clone();
        window.defer(cx, move |window, cx| tell(event, window, cx));
    }

    fn draw_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(offer) = self.offers.get(index) else {
            return div().into_any_element();
        };
        let ink = theme::label();
        let mark = match &offer.mark {
            Mark::Dot(Some(color)) => Icon::Dot(*color).draw(px(16.), ink),
            Mark::Dot(None) => div()
                .size(px(16.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px(12.))
                        .rounded_full()
                        .border_1()
                        .border_color(theme::tertiary()),
                )
                .into_any_element(),
            Mark::Icon(icon) => icon.draw(px(16.), ink),
            Mark::New => Icon::Symbol("plus").draw(px(16.), theme::secondary()),
        };
        let row = div()
            .id(index)
            .role(gpui::Role::ListItem)
            .aria_label(title(offer))
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(ROW - 2.))
            .px(px(11.))
            .rounded(theme::corner())
            .when(self.chosen == Some(index), |row| row.bg(theme::hover()))
            .child(mark)
            .child(div().flex_1().min_w_0().truncate().child(title(offer)))
            .when(offer.on, |row| {
                row.child(theme::symbol_in("checkmark", px(12.), theme::accent_text()))
            })
            .on_mouse_move(cx.listener(move |list, _, _, cx| {
                if list.chosen != Some(index) {
                    list.chosen = Some(index);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |list, _: &ClickEvent, window, cx| {
                list.tell(OptionEvent::Pick(index), window, cx);
            }))
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |list, _, window, cx| {
                    list.tell(OptionEvent::Menu(index), window, cx)
                }),
            );
        div()
            .h(px(ROW))
            .px(INSET)
            .py(px(1.))
            .child(row)
            .into_any_element()
    }
}

impl Render for List {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let height = px((self.most.max(1) as f32).min(DOWN) * ROW);
        let none = self.offers.is_empty().then(|| {
            let none = if self.sought.is_empty() {
                "Type to make the first one"
            } else {
                "Nothing found"
            };
            let none = div()
                .px(px(15.))
                .py(px(6.))
                .text_color(theme::secondary())
                .child(none);
            div().absolute().top_0().left_0().child(none)
        });
        let rows = uniform_list(
            "options",
            self.offers.len(),
            cx.processor(|list, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|index| list.draw_row(index, cx))
                    .collect::<Vec<_>>()
            }),
        );
        let field = text_box(&self.field, true, window, cx);
        div()
            .w(WIDTH)
            .text_size(text())
            .line_height(px(20.))
            .text_color(theme::label())
            .child(div().p(MARGIN).pb(px(8.)).child(field))
            .child(
                div()
                    .relative()
                    .h(height)
                    .mb(INSET)
                    .children(none)
                    .child(rows.track_scroll(&self.scroll).size_full()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_go_round_and_start_at_the_end_they_come_from() {
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(1), 3, true), Some(2));
        assert_eq!(step(None, 0, true), None);
    }

    #[test]
    fn what_is_to_be_made_says_so() {
        let offer = |mark| Offer {
            title: "Poetry".into(),
            mark,
            on: false,
        };
        assert_eq!(title(&offer(Mark::New)), "Create “Poetry”");
        assert_eq!(title(&offer(Mark::Dot(None))), "Poetry");
    }
}
