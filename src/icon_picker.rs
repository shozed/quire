//! Picks an icon: an emoji, a symbol of the system in a colour, or a picture.

use gpui::{
    AnyElement, Context, CursorStyle, Entity, EventEmitter, Focusable, Render, SharedString, Window,
    div, prelude::*, px,
};
use native_gpui::{native_segmented, tokens::SystemColor};
use quire_core::Color;
use quire_core::icon::Symbol;

use crate::editor::panel;
use crate::field::{Field, FieldEvent};
use crate::line::{Face, Look};
use crate::{icons, symbols, theme};

pub enum IconEvent {
    /// With `done`, there is nothing more to pick. Otherwise it was only given another colour.
    Picked { icon: String, done: bool },
    /// A picture is to be chosen.
    Picture,
    Removed,
    Closed,
    /// There was a click beside it, which has its own thing to do.
    Left,
}

pub struct IconPicker {
    field: Entity<Field>,
    /// The icon there is now.
    current: Option<String>,
    /// Whether it shows symbols, rather than emoji.
    symbols: bool,
    /// The colour to pick symbols in.
    color: Option<Color>,
    /// Whether it can be a picture as well.
    pictures: bool,
    _events: gpui::Subscription,
}

impl EventEmitter<IconEvent> for IconPicker {}

const CELL: f32 = 31.;

impl IconPicker {
    pub fn new(
        current: Option<String>,
        pictures: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| Field::new("", Look::new(px(13.)).face(Face::App), window, cx).single());
        let events = cx.subscribe(&field, |picker, _, event, cx| match event {
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Submitted => picker.submit(cx),
            FieldEvent::Cancelled => cx.emit(IconEvent::Closed),
            _ => {}
        });
        window.focus(&field.focus_handle(cx), cx);
        let symbol = current.as_deref().and_then(Symbol::parse);
        let (symbols, color) = (symbol.is_some(), symbol.and_then(|symbol| symbol.color));
        let mut picker =
            Self { field, current, symbols, color, pictures, _events: events };
        picker.turn(symbols, cx);
        picker
    }

    fn typed(&self, cx: &gpui::App) -> String {
        self.field.read(cx).text().trim().to_owned()
    }

    fn turn(&mut self, symbols: bool, cx: &mut Context<Self>) {
        self.symbols = symbols;
        let hint = if symbols { "Search symbols" } else { "Search, or paste an emoji" };
        self.field.update(cx, |field, cx| {
            field.set_placeholder(hint);
            cx.notify();
        });
        cx.notify();
    }

    /// The icon that something found stands for.
    fn icon(&self, found: &str) -> String {
        if self.symbols {
            Symbol { name: found, color: self.color }.to_string()
        } else {
            found.to_owned()
        }
    }

    fn found(&self, cx: &gpui::App) -> Vec<&'static str> {
        let typed = self.typed(cx);
        if self.symbols { symbols::find(&typed) } else { icons::find(&typed) }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.typed(cx).is_empty() {
            return cx.emit(IconEvent::Closed);
        }
        // Nothing to pick leaves it open, to search for something else.
        if let Some(first) = self.found(cx).first() {
            let icon = self.icon(first);
            cx.emit(IconEvent::Picked { icon, done: true });
        }
    }

    fn tint(&mut self, color: Option<Color>, cx: &mut Context<Self>) {
        self.color = color;
        if let Some(own) = self.current.as_deref().and_then(Symbol::parse) {
            let icon = Symbol { color, ..own }.to_string();
            self.current = Some(icon.clone());
            cx.emit(IconEvent::Picked { icon, done: false });
        }
        cx.notify();
    }

    fn draw_colors(&self, cx: &Context<Self>) -> AnyElement {
        let colors = [None].into_iter().chain(Color::ALL.map(Some));
        div()
            .flex()
            .pb_1()
            .children(colors.enumerate().map(|(index, color)| {
                let ink = color.map_or(theme::label(), theme::ink);
                let on = self.color == color;
                div()
                    .id(("color", index))
                    .size(px(CELL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::PointingHand)
                    .child(
                        div()
                            .size(px(22.))
                            .p(px(2.))
                            .rounded_full()
                            .border_2()
                            .border_color(if on { ink } else { gpui::transparent_black() })
                            .hover(|style| style.border_color(ink.opacity(0.4)))
                            .child(div().size_full().rounded_full().bg(ink)),
                    )
                    .on_click(cx.listener(move |picker, _, _, cx| picker.tint(color, cx)))
            }))
            .into_any_element()
    }
}

fn button(id: &'static str, title: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .cursor(CursorStyle::PointingHand)
        .text_color(theme::accent())
        .hover(|style| style.bg(theme::hover()))
        .child(title)
}

impl Render for IconPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let searching = !self.typed(cx).is_empty();
        let found = self.found(cx);
        let none = found.is_empty();
        // In a low window the rest of it has to fit as well.
        let most = (window.viewport_size().height - px(190.)).clamp(px(CELL * 3.), px(CELL * 9.));
        let cells = found.into_iter().enumerate().map(|(index, name)| {
            let icon = self.icon(name);
            let on = self.current.as_ref() == Some(&icon);
            div()
                .id(SharedString::from(icon.clone()))
                .size(px(CELL))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .cursor(CursorStyle::PointingHand)
                .hover(|style| style.bg(theme::hover()))
                // The one that Return picks.
                .when(index == 0 && searching, |cell| cell.bg(theme::hover()))
                .when(on, |cell| cell.bg(theme::accent().opacity(0.2)))
                .text_size(px(19.))
                .child(match Symbol::parse(&icon) {
                    Some(symbol) => theme::icon(symbol, px(22.)),
                    None => name.into_any_element(),
                })
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(IconEvent::Picked { icon: icon.clone(), done: true });
                }))
        });
        let cells: Vec<_> = cells.collect();
        panel()
            .w(px(CELL * 10. + 18.))
            .p_2()
            .font_family(Face::App.usual())
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(IconEvent::Left)))
            .child(
                div().flex().justify_center().pb_2().child(
                    native_segmented("icon-kinds", usize::from(self.symbols))
                        .segments(["Emoji", "Symbols"])
                        .on_change(cx.listener(|picker, index: &usize, _, cx| {
                            picker.turn(*index == 1, cx);
                        })),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .mb_1()
                    .rounded_md()
                    .bg(theme::inset())
                    .child(theme::symbol("magnifyingglass", px(12.), SystemColor::SecondaryLabel))
                    .child(div().flex_1().min_w_0().child(self.field.clone())),
            )
            .when(self.symbols, |panel| panel.child(self.draw_colors(cx)))
            .child(
                div()
                    .id("icons")
                    .flex()
                    .flex_wrap()
                    .max_h(most)
                    .overflow_y_scroll()
                    .when(none, |list| {
                        let text = if self.symbols { "No symbols found" } else { "No emoji found" };
                        list.child(
                            div().px_2().py_1().text_color(theme::secondary()).child(text),
                        )
                    })
                    .children(cells),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .pt_1()
                    .child(if self.pictures {
                        button("picture", "Choose Picture…")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(IconEvent::Picture)))
                            .into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .when(self.current.is_some(), |row| {
                        row.child(
                            button("remove", "Remove")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(IconEvent::Removed))),
                        )
                    }),
            )
    }
}
