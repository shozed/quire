//! The Settings window. All that is chosen in it holds at once.

use std::path::Path;

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, FontWeight, Render, ScrollHandle,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use native_gpui::tokens::{Appearance, SystemColor, system_color, system_font_family};
use native_gpui::{
    ColorWellStyle, MenuEntry, SurfaceAnchor, native_anchor, native_button, native_color_well,
    native_popup, native_root, native_segmented, window_options,
};
use quire_core::Color;

use crate::bounce::Bounce;
use crate::icon_picker::{self, IconEvent, IconPicker};
use crate::keys::{CloseTab, CloseWindow, Escape};
use crate::line::Face;
use crate::page::icon;
use crate::permissions::{self, Permissions};
use crate::{prefs, theme};

const WIDTH: f32 = 520.;
const HEIGHT: f32 = 784.;
/// Left free above and below the window on a small screen, for the menu bar and the Dock.
const ROOM: f32 = 140.;
/// All pop-up buttons are as wide.
const CHOICE: f32 = 220.;

const APPEARANCES: [Option<Appearance>; 3] = [None, Some(Appearance::Light), Some(Appearance::Dark)];

pub struct SettingsView {
    /// Font families, all and those for code.
    families: Vec<String>,
    mono: Vec<String>,
    icons: Option<IconPicker>,
    /// The button that opens them.
    icon_place: SurfaceAnchor,
    permissions: Entity<Permissions>,
    scroll: ScrollHandle,
    bounce: Bounce,
    focus: FocusHandle,
}

/// Opens the window, or brings it to the front.
pub fn open(cx: &mut App) {
    let there = cx.windows().into_iter().find_map(|window| window.downcast::<SettingsView>());
    if let Some(window) = there {
        window.update(cx, |_, window, _| window.activate_window()).ok();
        return;
    }
    let screen = cx.primary_display().map_or(px(HEIGHT + ROOM), |screen| screen.bounds().size.height);
    let height = px(HEIGHT).min(screen - px(ROOM));
    let bounds = Bounds::centered(None, size(px(WIDTH), height), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some("Settings".into()), ..Default::default() }),
        is_resizable: false,
        is_minimizable: false,
        ..window_options()
    };
    let opened = cx.open_window(options, |window, cx| {
        window.observe_window_appearance(|window, _| window.refresh()).detach();
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let permissions = cx.new(|cx| Permissions::new(window, cx));
            cx.observe(&permissions, |_, _, cx| cx.notify()).detach();
            SettingsView {
                families: prefs::families(false),
                mono: prefs::families(true),
                icons: None,
                icon_place: SurfaceAnchor::new(),
                permissions,
                scroll: ScrollHandle::new(),
                bounce: Bounce::default(),
                focus,
            }
        })
    });
    if let Err(error) = opened {
        eprintln!("could not open the settings: {error}");
    }
}

/// Rows in a box of their own.
pub fn group(rows: Vec<AnyElement>) -> gpui::Div {
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .when(index > 0, |row| row.border_t_1().border_color(theme::separator()))
            .child(row)
    });
    div().rounded(px(10.)).px(px(12.)).bg(theme::label().opacity(0.04)).children(rows)
}

/// The same under what they are about.
fn section(title: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(div().px(px(10.)).font_weight(FontWeight::SEMIBOLD).child(title))
        .child(group(rows))
}

fn row(title: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(40.))
        .child(div().flex_1().min_w_0().child(title))
        .child(control)
}

impl SettingsView {
    fn draw_font(&self, face: Face) -> AnyElement {
        let (title, id, usual, all) = match face {
            Face::System => ("System", "font", "San Francisco", &self.families),
            Face::Serif => ("Serif", "serif-font", "New York", &self.families),
            Face::Mono => ("Mono", "mono-font", face.usual(), &self.mono),
        };
        let own = prefs::get().fonts[face as usize].clone();
        let mut names: Vec<Option<String>> = vec![None, None];
        names.extend(all.iter().filter(|name| **name != usual).cloned().map(Some));
        let chosen = own.and_then(|own| {
            names.iter().position(|name| name.as_deref() == Some(own.as_ref()))
        });
        // The usual one, a line, and then all others.
        let entries = names.iter().enumerate().map(|(index, name)| match name {
            Some(name) => MenuEntry::item(name.clone()),
            None if index == 0 => MenuEntry::item(format!("Default ({usual})")),
            None => MenuEntry::separator(),
        });
        let popup = native_popup(id, chosen.unwrap_or(0))
            .entries(entries.collect::<Vec<_>>())
            .width(px(CHOICE))
            .on_change(move |index, _, cx| {
                let font = names.get(*index).cloned().flatten();
                prefs::change(cx, |prefs| prefs.fonts[face as usize] = font.map(Into::into));
            });
        let sample = div()
            .font_family(prefs::font(face))
            .text_size(px(12.))
            .text_color(theme::secondary())
            .truncate()
            .child("The quick brown fox");
        div()
            .flex()
            .items_center()
            .gap_3()
            .py(px(6.))
            .child(div().flex_1().min_w_0().child(title).child(sample))
            .child(popup)
            .into_any_element()
    }

    fn draw_code(&self) -> AnyElement {
        let own = prefs::get().code;
        let place = own.map_or(0, |own| own as usize + 2);
        let colors = Color::ALL.map(|color| MenuEntry::item(color.label()).dot(theme::dot(color)));
        // None, a line, and then the colours.
        let none = [MenuEntry::item("Same as Text"), MenuEntry::separator()];
        let popup = native_popup("code-color", place)
            .entries(none.into_iter().chain(colors))
            .width(px(CHOICE))
            .on_change(|index, _, cx| {
                let color = index.checked_sub(2).and_then(|index| Color::ALL.get(index).copied());
                prefs::change(cx, |prefs| prefs.code = color);
            });
        let sample = div().flex().pt(px(2.)).child(
            div()
                .px(px(3.))
                .bg(theme::inset())
                .font_family(prefs::font(Face::Mono))
                .text_size(px(12.))
                .text_color(own.map_or(theme::label(), theme::ink))
                .child("quick_brown_fox"),
        );
        div()
            .flex()
            .items_center()
            .gap_3()
            .py(px(6.))
            .child(div().flex_1().min_w_0().child("Text Colour").child(sample))
            .child(popup)
            .into_any_element()
    }

    fn draw_colors(&self) -> AnyElement {
        let changed = prefs::get().colors.iter().any(Option::is_some);
        let wells = Color::ALL.map(|color| {
            let well = native_color_well(color.name(), theme::ink(color))
                .style(ColorWellStyle::Minimal)
                .supports_alpha(false)
                .on_change(move |own, _, cx| {
                    // AppKit has a field there for no colour, which leaves the system's.
                    let own = Some(*own).filter(|own| own.a > 0.);
                    prefs::change(cx, |prefs| prefs.colors[color as usize] = own);
                });
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .child(well)
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::secondary())
                        .child(color.label()),
                )
        });
        let reset = native_button("reset-colors", "Reset")
            .enabled(changed)
            .on_click(|_, _, cx| prefs::change(cx, |prefs| prefs.colors = Default::default()));
        div()
            .pb(px(10.))
            .child(row("Text, backgrounds, tags and icons", reset))
            .child(div().flex().justify_between().children(wells))
            .into_any_element()
    }

    fn toggle_icons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.icons.take().is_some() {
            return;
        }
        let current = prefs::get().icon.clone();
        let view = cx.weak_entity();
        let place = self.icon_place.clone();
        self.icons = icon_picker::open(&place, current, false, window, cx, move |event, _, cx| {
            let icon = match event {
                IconEvent::Picked { icon, .. } => Some(Some(icon.clone())),
                IconEvent::Removed => Some(None),
                _ => None,
            };
            if let Some(icon) = icon {
                prefs::change(cx, |prefs| prefs.icon = icon);
            }
            let done = !matches!(event, IconEvent::Picked { done: false, .. });
            view.update(cx, |view, cx| {
                if done {
                    view.icons = None;
                }
                cx.notify();
            })
            .ok();
        });
    }

    fn draw_icon(&self, cx: &Context<Self>) -> AnyElement {
        let own = prefs::get().icon.clone();
        let shown = match &own {
            // Only a picture would need the folder, and that cannot be chosen here.
            Some(own) => icon(own, Path::new(""), px(20.)),
            None => theme::symbol("doc.text", px(16.), SystemColor::SecondaryLabel),
        };
        let button = native_button("icon", if own.is_some() { "Change…" } else { "Choose…" })
            .on_click(cx.listener(|view, _, window, cx| view.toggle_icons(window, cx)));
        let control = div()
            .flex()
            .items_center()
            .gap_3()
            .child(shown)
            .child(native_anchor(&self.icon_place, button));
        row("Icon", control).into_any_element()
    }

    fn draw_sections(&self, cx: &Context<Self>) -> AnyElement {
        let prefs = prefs::get();
        let look = APPEARANCES.iter().position(|one| *one == prefs.appearance).unwrap_or(0);
        let look = native_segmented("appearance", look)
            .segments(["System", "Light", "Dark"])
            .on_change(|index, _, cx| {
                let appearance = APPEARANCES.get(*index).copied().flatten();
                prefs::change(cx, |prefs| prefs.appearance = appearance);
            });
        let fonts = [Face::System, Face::Serif, Face::Mono].map(|face| self.draw_font(face));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(section("Appearance", vec![row("Look", look).into_any_element()]))
            .child(section("Fonts of Pages", fonts.into()))
            .child(section("Inline Code", vec![self.draw_code()]))
            .child(section("Colours", vec![self.draw_colors()]))
            .child(section("New Pages", vec![self.draw_icon(cx)]))
            .child(section("Permissions", permissions::rows(&self.permissions, cx)))
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stretch = self.bounce.stretch(self.scroll.bounds().size.height, window);
        // Only a small screen has less room than all of it takes.
        let all = div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_scroll_wheel(cx.listener(|view, event, _, cx| {
                if view.bounce.wheel(event, &view.scroll) {
                    cx.notify();
                }
            }))
            .child(div().relative().top(stretch).p(px(20.)).child(self.draw_sections(cx)));
        native_root(
            div()
                .size_full()
                .track_focus(&self.focus)
                .key_context("Settings")
                .bg(system_color(SystemColor::WindowBackground))
                .font_family(system_font_family())
                .text_size(px(13.))
                .text_color(theme::label())
                .on_action(|_: &CloseTab, window, _| window.remove_window())
                .on_action(|_: &CloseWindow, window, _| window.remove_window())
                .on_action(|_: &Escape, window, _| window.remove_window())
                .child(all),
        )
    }
}
