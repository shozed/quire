//! The Settings window: a sidebar with its pages and a field to find settings by, as Windows' own has them.
//! All that is chosen in it holds at once.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, Entity, FocusHandle, FontWeight, Global,
    Hsla, Image, ImageFormat, KeyDownEvent, Pixels, Render, Role, ScrollHandle, SharedString,
    WeakEntity, Window, WindowBounds, WindowOptions, canvas, div, img, point, prelude::*, px, size,
};
use gpui_winui::common::accelerator::KeyboardAccelerator;
use gpui_winui::icons::{Glyph, glyphs};
use gpui_winui::theme::keys;
use gpui_winui::{
    AutoSuggestBox, ColorPicker, ComboBox, NavigationView, NavigationViewBackButtonVisible,
    NavigationViewPaneDisplayMode, SystemBackdrop, TextChangeReason, TitleBar, ToggleSwitch,
    WinUiRoot,
};
use quire_core::date::DateFormat;
use quire_core::Color;
use quire_core::settings::{Found, Page, find};

use crate::controls::{button, scroll_bar, strong};
use crate::float::{self, Floating, Layer, Side, SurfaceAnchor, anchor};
use crate::icon_picker::{self, IconEvent, IconPicker, Kinds};
use crate::keys::{CloseTab, CloseWindow, Escape};
use crate::line::Face;
use crate::menu::MenuEntry;
use crate::page::icon;
use crate::pane::{self, Marker};
use crate::permissions::{self, Permissions};
use crate::prefs::{Fill, Opening, Prefs, TileStyle};
use crate::shell::Shell;
use crate::shortcuts::{self, Shortcuts};
use crate::theme::Appearance;
use crate::theme::SystemColor;
use crate::{controls, prefs, theme, themes, updates};

const WIDTH: f32 = 840.;
/// Enough for all pages but Shortcuts and About, which scroll. On a small screen the window is lower.
const HEIGHT: f32 = 800.;
/// Left free around the window on a small screen, for the taskbar.
const ROOM: f32 = 80.;
const SIDEBAR: f32 = 260.;
/// All drop-downs are as wide.
const CHOICE: f32 = 220.;

/// The two that colours can be chosen for, by `prefs::side`.
const SIDES: [(Appearance, &str); 2] = [(Appearance::Light, "Light"), (Appearance::Dark, "Dark")];

const APPEARANCES: [Option<Appearance>; 3] =
    [None, Some(Appearance::Light), Some(Appearance::Dark)];

/// What the app is made with, and where that is from.
const PARTS: [(&str, &str, &str); 2] = [
    (
        "GPUI",
        "Draws the pages",
        "https://github.com/zed-industries/zed",
    ),
    (
        "gpui-winui",
        "Brings in the controls of Windows",
        "https://github.com/wangdiandao/gpui-winui",
    ),
];

/// How large the pictures of the testers are.
const PORTRAIT: f32 = 36.;

/// Someone's name, page, and picture.
type Person = (&'static str, &'static str, &'static str, &'static [u8]);

const MAKER: Person = (
    "ben",
    "shoze.co",
    "https://shoze.co",
    include_bytes!("../../../assets/shozed.png"),
);

/// Who tried it out before others did, with their pages and pictures.
const TESTERS: [Person; 4] = [
    (
        "Alex",
        "thealonealex.dev",
        "https://thealonealex.dev",
        include_bytes!("../../../assets/testers/alex.png"),
    ),
    (
        "Ben",
        "ben.mt",
        "https://ben.mt",
        include_bytes!("../../../assets/testers/ben.png"),
    ),
    (
        "Laura",
        "laurathiel.com",
        "https://laurathiel.com",
        include_bytes!("../../../assets/testers/laura.png"),
    ),
    (
        "Luiggi",
        "luiggi.nekoweb.org",
        "https://luiggi.nekoweb.org",
        include_bytes!("../../../assets/testers/luiggi.png"),
    ),
];

/// The pictures of those named here, round. What is behind one is for where it has no background of its own.
fn portraits() -> impl Iterator<Item = AnyElement> {
    static PICTURES: LazyLock<Vec<Arc<Image>>> = LazyLock::new(|| {
        let people = std::iter::once(MAKER).chain(TESTERS);
        people
            .map(|person| Arc::new(Image::from_bytes(ImageFormat::Png, person.3.to_vec())))
            .collect()
    });
    PICTURES.iter().map(|picture| {
        let picture = img(picture.clone()).size_full().rounded_full();
        let round = div()
            .flex_none()
            .size(px(PORTRAIT))
            .rounded_full()
            .bg(theme::label().opacity(0.08));
        round.child(picture).into_any_element()
    })
}

/// What the entries of the menu for it stand for: two, a line, and then the colours.
fn fill_at(index: usize) -> Fill {
    match index {
        0 => Fill::Usual,
        1 => Fill::Nothing,
        _ => index
            .checked_sub(3)
            .and_then(|index| Color::ALL.get(index).copied())
            .map_or(Fill::Usual, Fill::Of),
    }
}

/// What is new, and gets an icon.
#[derive(Clone, Copy)]
enum New {
    Page,
    /// Of a database.
    Entry,
}

impl New {
    fn title(self) -> &'static str {
        match self {
            Self::Page => "New Pages",
            Self::Entry => "New Database Entries",
        }
    }

    fn icon(self, prefs: &mut Prefs) -> &mut Option<String> {
        match self {
            Self::Page => &mut prefs.icon,
            Self::Entry => &mut prefs.row_icon,
        }
    }
}

/// Where there are more than enough themes.
const THEMES: &str = "https://github.com/dexpota/kitty-themes";

fn glyph(page: Page) -> Glyph {
    match page {
        Page::General => glyphs::SETTINGS,
        Page::Pages => glyphs::DOCUMENT,
        Page::Sidebar => glyphs::OPEN_PANE,
        Page::Fonts => glyphs::FONT,
        Page::Colors => glyphs::COLOR,
        Page::Shortcuts => glyphs::KEYBOARD_CLASSIC,
        Page::Permissions => glyphs::SHIELD,
        Page::Updates => glyphs::SYNC,
        Page::About => glyphs::INFO,
    }
}

pub struct SettingsView {
    page: Page,
    marker: Marker,
    /// Which row of the page was looked for.
    found: Option<usize>,
    /// What is in the field to find settings by.
    typed: SharedString,
    /// Font families, all and those for code.
    families: Vec<String>,
    mono: Vec<String>,
    icons: Option<IconPicker>,
    /// What was wrong with the theme that was to be imported.
    trouble: Option<SharedString>,
    /// The button that opens them.
    icon_places: [SurfaceAnchor; 2],
    /// The colour that is being chosen, and whether for light or for dark.
    mixing: Option<(Color, Appearance, Floating)>,
    color_places: [[SurfaceAnchor; Color::ALL.len()]; 2],
    code_place: SurfaceAnchor,
    fill_place: SurfaceAnchor,
    permissions: Entity<Permissions>,
    shortcuts: Entity<Shortcuts>,
    scroll: ScrollHandle,
    /// Whether the row that was looked for is still to be brought into sight.
    seeks: Rc<Cell<bool>>,
    focus: FocusHandle,
}

struct There(AnyWindowHandle, WeakEntity<SettingsView>);

impl Global for There {}

/// Opens the window, or brings it to the front. Without a page to show, that is the first one, or the one
/// that is there.
pub fn open(page: Option<Page>, cx: &mut App) {
    // The window that this comes from is busy until then, and can be this one.
    cx.defer(move |cx| {
        let there = cx
            .try_global::<There>()
            .map(|there| (there.0, there.1.clone()));
        let shown = there.is_some_and(|(window, view)| {
            let show = |window: &mut Window, cx: &mut App| {
                if let Some(page) = page {
                    view.update(cx, |view, cx| view.show(page, None, window, cx))
                        .ok();
                }
                window.activate_window();
            };
            window.update(cx, |_, window, cx| show(window, cx)).is_ok()
        });
        if !shown {
            open_window(page.unwrap_or(Page::General), cx);
        }
    });
}

fn open_window(page: Page, cx: &mut App) {
    let screen = cx.primary_display().map(|screen| screen.bounds().size);
    let room = screen.map_or(size(px(WIDTH), px(HEIGHT)), |screen| {
        screen.map(|side| side - px(ROOM))
    });
    let bounds = Bounds::centered(
        None,
        size(px(WIDTH).min(room.width), px(HEIGHT).min(room.height)),
        cx,
    );
    let options = WindowOptions {
        window_min_size: Some(size(px(660.), px(400.))),
        ..crate::window_options("Settings", WindowBounds::Windowed(bounds))
    };
    let opening = WinUiRoot::open_window(options, SystemBackdrop::Mica, cx, move |window, cx| {
        let own = window.window_handle();
        let view = cx.new(|cx| {
            // Tab leads back to it, for up and down to change the page.
            let focus = cx.focus_handle().tab_stop(true);
            window.focus(&focus, cx);
            let permissions = cx.new(|cx| Permissions::new(window, cx));
            cx.observe(&permissions, |_, _, cx| cx.notify()).detach();
            let shortcuts = cx.new(|_| Shortcuts::default());
            cx.observe(&shortcuts, |_, _, cx| cx.notify()).detach();
            SettingsView {
                page,
                marker: Marker::default(),
                found: None,
                typed: SharedString::default(),
                families: prefs::families(false, cx),
                mono: prefs::families(true, cx),
                icons: None,
                trouble: None,
                icon_places: std::array::from_fn(|_| SurfaceAnchor::new()),
                mixing: None,
                color_places: std::array::from_fn(|_| {
                    std::array::from_fn(|_| SurfaceAnchor::new())
                }),
                code_place: SurfaceAnchor::new(),
                fill_place: SurfaceAnchor::new(),
                permissions,
                shortcuts,
                scroll: ScrollHandle::new(),
                seeks: Rc::default(),
                focus,
            }
        });
        cx.set_global(There(own, view.downgrade()));
        view
    });
    cx.spawn(async move |_| {
        if let Err(error) = opening.await {
            eprintln!("could not open the settings: {error}");
        }
    })
    .detach();
}

/// Mixes one of the colours, for light or for dark.
struct Mixer(Color, Appearance, Rc<RefCell<Hsla>>);

impl Render for Mixer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (color, side, mixed) = (self.0, prefs::side(self.1), self.2.clone());
        let (red, green, blue) = prefs::bytes(*mixed.borrow());
        let now = u32::from_be_bytes([255, red, green, blue]);
        let mixer = cx.entity().downgrade();
        let picker = ColorPicker::new(("mixer", well_id(color, side)))
            .color(gpui_winui::theme::Color::from_argb(now))
            .alpha_enabled(false)
            .on_change(move |own, _, cx| {
                let own = gpui_winui::paint::hsla(own);
                mixed.replace(own);
                prefs::change(cx, |prefs| prefs.colors[side][color as usize] = Some(own));
                mixer.update(cx, |_, cx| cx.notify()).ok();
            });
        div().p(px(16.)).child(picker)
    }
}

/// One number for each colour in light and in dark.
fn well_id(color: Color, side: usize) -> usize {
    side * Color::ALL.len() + color as usize
}

/// Rows in a box of their own.
pub fn group(rows: Vec<AnyElement>) -> gpui::Div {
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .when(index > 0, |row| {
                row.border_t_1().border_color(theme::separator())
            })
            .child(row)
    });
    div()
        .rounded(theme::corner())
        .px(px(16.))
        .bg(theme::key(keys::CARD_BACKGROUND_FILL_COLOR_DEFAULT))
        .border_1()
        .border_color(theme::key(keys::CARD_STROKE_COLOR_DEFAULT))
        .children(rows)
}

/// The same under what they are about.
fn section(title: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(strong(title).px(px(2.)))
        .child(group(rows))
}

fn row(title: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(56.))
        .child(div().flex_1().min_w_0().child(title))
        .child(control)
}

/// One that is on or off, which it says beside the switch, as in Windows' own settings.
fn switch(
    id: &'static str,
    title: &'static str,
    on: bool,
    enabled: bool,
    change: impl Fn(&mut Prefs, bool) + 'static,
) -> AnyElement {
    let switch = ToggleSwitch::new(id)
        .is_on(on)
        .on_content("")
        .off_content("")
        .disabled(!enabled)
        .accessibility_label(title)
        .on_change(move |on, _, cx| prefs::change(cx, |prefs| change(prefs, on)))
        .min_w_0()
        .w(px(40.));
    let says = div()
        .when(!enabled, |says| says.text_color(theme::tertiary()))
        .child(if on { "On" } else { "Off" });
    row(
        title,
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(says)
            .child(switch),
    )
    .when(!enabled, |row| row.text_color(theme::tertiary()))
    .into_any_element()
}

/// What the sidebar has above the pages.
fn draw_places() -> Vec<AnyElement> {
    let tiles = prefs::get().tiles;
    vec![
        switch("show-home", "Home", tiles.home, true, |prefs, on| {
            prefs.tiles.home = on;
        }),
        switch("show-calendar", "Calendar", tiles.calendar, true, |prefs, on| {
            prefs.tiles.calendar = on;
        }),
        switch("show-tasks", "Tasks", tiles.tasks, true, |prefs, on| {
            prefs.tiles.tasks = on;
        }),
    ]
}

/// What the sidebar has large buttons for, and how they look.
fn draw_tiles() -> Vec<AnyElement> {
    let tiles = prefs::get().tiles;
    let style = ComboBox::new("large-style")
        .items(TileStyle::ALL.map(TileStyle::label))
        .selected_index(TileStyle::ALL.iter().position(|one| *one == tiles.style))
        .width(CHOICE)
        .on_selection_changed(|index, _, cx| {
            let style = index.and_then(|index| TileStyle::ALL.get(index).copied());
            prefs::change(cx, |prefs| prefs.tiles.style = style.unwrap_or_default());
        });
    vec![
        switch(
            "large-overviews",
            "Large buttons for Home, Calendar and Tasks",
            tiles.has_large(),
            tiles.has_any(),
            |prefs, on| {
                prefs.tiles.overviews = on;
            },
        ),
        switch(
            "large-favourites",
            "Large buttons for Favourites",
            tiles.favorites,
            true,
            |prefs, on| {
                prefs.tiles.favorites = on;
            },
        ),
        row("Style of large buttons", style).into_any_element(),
    ]
}

/// What is said in the sidebar beside the names.
fn draw_details() -> Vec<AnyElement> {
    let tiles = prefs::get().tiles;
    vec![
        switch(
            "row-details",
            "Show details without large buttons too",
            tiles.details,
            true,
            |prefs, on| {
                prefs.tiles.details = on;
            },
        ),
        switch(
            "large-counts",
            "Numbers",
            tiles.counts,
            tiles.has_large() || tiles.favorites || tiles.details,
            |prefs, on| {
                prefs.tiles.counts = on;
            },
        ),
        switch(
            "large-next",
            "Next event on Home",
            tiles.next,
            tiles.home && (tiles.has_large() || tiles.details),
            |prefs, on| {
                prefs.tiles.next = on;
            },
        ),
    ]
}

fn draw_spelling() -> AnyElement {
    let on = prefs::get().spelling;
    switch(
        "spelling",
        "Check spelling while typing",
        on,
        true,
        |prefs, on| prefs.spelling = on,
    )
}

fn draw_unused() -> AnyElement {
    let clean = button("unused", "Clean Up…").on_click(|_, _, cx| Shell::clean_up(cx));
    let what = div()
        .text_size(px(12.))
        .text_color(theme::secondary())
        .child("Moves files that nothing uses to the Bin");
    let words = div().flex_1().min_w_0().child("Unused Attachments").child(what);
    div()
        .flex()
        .items_center()
        .gap_3()
        .py(px(6.))
        .child(words)
        .child(clean)
        .into_any_element()
}

fn draw_updates(cx: &App) -> Vec<AnyElement> {
    let (there, own) = (updates::are_there(cx), prefs::get().updates);
    let now = button("updates-now", "Check Now")
        .disabled(!updates::can_check(cx))
        .on_click(|_, _, cx| updates::check(cx));
    let status = div()
        .text_size(px(12.))
        .text_color(theme::secondary())
        .truncate();
    let version = div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(60.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(format!("Quire {}", updates::VERSION))
                .children(updates::status(cx).map(|doing| status.child(doing))),
        )
        .child(now);
    vec![
        version.into_any_element(),
        switch(
            "updates-check",
            "Check for updates automatically",
            there && own.check,
            there,
            |prefs, on| {
                prefs.updates.check = on;
            },
        ),
        switch(
            "updates-open",
            "Also check each time Quire is opened",
            there && own.check && own.on_open,
            there && own.check,
            |prefs, on| prefs.updates.on_open = on,
        ),
        switch(
            "updates-install",
            "Install updates automatically",
            there && own.check && own.install,
            there && own.check,
            |prefs, on| prefs.updates.install = on,
        ),
    ]
}

fn draw_look() -> AnyElement {
    let own = prefs::get().appearance;
    let look = APPEARANCES.iter().position(|one| *one == own).unwrap_or(0);
    let look = ComboBox::new("appearance")
        .items(["Use system setting", "Light", "Dark"])
        .selected_index(Some(look))
        .width(CHOICE)
        .on_selection_changed(|index, _, cx| {
            let appearance = index
                .and_then(|index| APPEARANCES.get(index).copied())
                .flatten();
            prefs::change(cx, |prefs| prefs.appearance = appearance);
        });
    row("Theme", look).into_any_element()
}

/// How days are written, each shown with one that cannot be taken for a month.
fn draw_dates() -> AnyElement {
    let own = prefs::get().dates;
    let format = ComboBox::new("date-format")
        .items(DateFormat::ALL.map(DateFormat::sample))
        .selected_index(DateFormat::ALL.iter().position(|one| *one == own))
        .width(CHOICE)
        .on_selection_changed(|index, _, cx| {
            let format = index.and_then(|index| DateFormat::ALL.get(index).copied());
            prefs::change(cx, |prefs| prefs.dates = format.unwrap_or_default());
        });
    row("Date format", format).into_any_element()
}

/// What there is to see in a new window.
fn draw_opening() -> AnyElement {
    let own = prefs::get().opening;
    let opening = ComboBox::new("opening")
        .items(Opening::ALL.map(Opening::label))
        .selected_index(Opening::ALL.iter().position(|one| *one == own))
        .width(CHOICE)
        .on_selection_changed(|index, _, cx| {
            let opening = index.and_then(|index| Opening::ALL.get(index).copied());
            prefs::change(cx, |prefs| prefs.opening = opening.unwrap_or_default());
        });
    row("Quire opens with", opening).into_any_element()
}

impl SettingsView {
    /// Shows a page, and has the row stand out that was looked for.
    fn show(
        &mut self,
        page: Page,
        found: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.page != page {
            self.icons = None;
            self.mixing = None;
        }
        self.shortcuts
            .update(cx, |shortcuts, cx| shortcuts.stop(cx));
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.seeks.set(found.is_some());
        (self.page, self.found) = (page, found);
        self.typed = SharedString::default();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Has the row stand out that was looked for. `before` is how many rows are above these.
    fn mark(&self, before: usize, rows: Vec<AnyElement>) -> Vec<AnyElement> {
        let mark = |(index, row): (usize, AnyElement)| {
            if self.found != Some(before + index) {
                return row;
            }
            let shade = theme::accent().opacity(0.16);
            div()
                .relative()
                .mx(px(-12.))
                .px(px(12.))
                .rounded(theme::corner())
                .bg(shade)
                .child(self.seeker())
                .child(row)
                .into_any_element()
        };
        rows.into_iter().enumerate().map(mark).collect()
    }

    /// Brings the row into sight that this is in. How far down it is, is only known once it is drawn.
    fn seeker(&self) -> impl IntoElement + use<> {
        let (seeks, scroll) = (self.seeks.clone(), self.scroll.clone());
        let seek = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let sight = scroll.bounds();
            if !seeks.replace(false) || bounds.bottom() <= sight.bottom() {
                return;
            }
            let down = bounds.center().y - sight.center().y;
            scroll.set_offset(scroll.offset() - point(px(0.), down));
            window.on_next_frame(|window, _| window.refresh());
        };
        canvas(seek, |_, _, _, _| ()).absolute().inset_0()
    }

    fn draw_font(&self, face: Face) -> AnyElement {
        let (title, id, usual, all) = match face {
            Face::System => ("System", "font", face.usual(), &self.families),
            Face::Serif => ("Serif", "serif-font", face.usual(), &self.families),
            Face::Mono => ("Mono", "mono-font", face.usual(), &self.mono),
        };
        let own = prefs::get().fonts[face as usize].clone();
        let mut names: Vec<SharedString> = vec![format!("Default ({usual})").into()];
        names.extend(
            all.iter()
                .filter(|name| **name != usual)
                .cloned()
                .map(Into::into),
        );
        let chosen = own
            .and_then(|own| names.iter().position(|name| *name == own))
            .unwrap_or(0);
        let popup = ComboBox::new(id)
            .items(names.clone())
            .selected_index(Some(chosen))
            .width(CHOICE)
            .on_selection_changed(move |index, _, cx| {
                let font = index
                    .filter(|index| *index > 0)
                    .and_then(|index| names.get(index).cloned());
                prefs::change(cx, |prefs| prefs.fonts[face as usize] = font);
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
        // None, a line, and then the colours.
        let entries = move |_: &App| {
            let none = MenuEntry::item("Same as Text").checked(own.is_none());
            let colors = Color::ALL.map(|color| {
                MenuEntry::item(color.label())
                    .dot(theme::ink(color))
                    .checked(own == Some(color))
            });
            [none, MenuEntry::separator()]
                .into_iter()
                .chain(colors)
                .collect()
        };
        let title = own.map_or("Same as Text", Color::label);
        let popup = controls::drop_down(
            "code-color",
            title,
            true,
            &self.code_place,
            entries,
            |index, _, cx| {
                let color = index
                    .checked_sub(2)
                    .and_then(|index| Color::ALL.get(index).copied());
                prefs::change(cx, |prefs| prefs.code = color);
            },
        );
        let popup = div().w(px(CHOICE)).child(popup);
        let sample = div().flex().pt(px(2.)).child(
            div()
                .px(px(3.))
                .when_some(theme::code_fill(), |sample, fill| sample.bg(fill))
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

    fn mix(
        &mut self,
        color: Color,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let again = self
            .mixing
            .take()
            .is_some_and(|(before, side, _)| (before, side) == (color, appearance));
        if !again {
            let mixer = cx.new(|_| {
                let now = theme::ink_in(color, appearance);
                Mixer(color, appearance, Rc::new(RefCell::new(now)))
            });
            let view = cx.weak_entity();
            let left = move |_: &mut Window, cx: &mut App| {
                let close = |view: &mut Self, cx: &mut Context<Self>| {
                    // Another may have been opened by the same click.
                    view.mixing
                        .take_if(|(open, side, _)| (*open, *side) == (color, appearance));
                    cx.notify();
                };
                view.update(cx, close).ok();
            };
            let place = &self.color_places[prefs::side(appearance)][color as usize];
            let open = float::open(place, Side::Below, mixer, window, cx, left);
            self.mixing = Some((color, appearance, open));
        }
        cx.notify();
    }

    fn draw_colors(&self, cx: &mut Context<Self>) -> AnyElement {
        let changed = prefs::get().colors.iter().flatten().any(Option::is_some);
        let small = |text: &'static str| {
            div()
                .text_size(px(11.))
                .text_color(theme::secondary())
                .child(text)
        };
        // The wells are as wide as the row, so what they are for stands above them.
        let sides = SIDES.map(|(appearance, name)| {
            let side = prefs::side(appearance);
            let wells = Color::ALL.map(|color| {
                let well = div()
                    .id(("color", well_id(color, side)))
                    .size(px(36.))
                    .rounded(theme::corner())
                    .bg(theme::ink_in(color, appearance))
                    .border_1()
                    .border_color(theme::key(keys::CONTROL_STROKE_COLOR_DEFAULT))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{}, {name}", color.label()))
                    .hover(|well| well.opacity(0.88))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.mix(color, appearance, window, cx)
                    }));
                let well = anchor(&self.color_places[side][color as usize], well);
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(well)
                    .child(small(color.label()))
            });
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(name)
                .child(div().flex().justify_between().children(wells))
        });
        let reset = button("reset-colors", "Reset")
            .disabled(!changed)
            .on_click(|_, _, cx| prefs::change(cx, |prefs| prefs.colors = Default::default()));
        div()
            .pb(px(16.))
            .child(row("Text, backgrounds, tags and icons", reset))
            .child(div().flex().flex_col().gap(px(12.)).children(sides))
            .into_any_element()
    }

    fn toggle_icons(&mut self, new: New, window: &mut Window, cx: &mut Context<Self>) {
        if self.icons.take().is_some() {
            return;
        }
        let current = new.icon(&mut (*prefs::get()).clone()).clone();
        let view = cx.weak_entity();
        let place = self.icon_places[new as usize].clone();
        let tell = move |event: &IconEvent, _: &mut Window, cx: &mut App| {
            let icon = match event {
                IconEvent::Picked { icon, .. } => Some(Some(icon.clone())),
                IconEvent::Removed => Some(None),
                _ => None,
            };
            if let Some(icon) = icon {
                prefs::change(cx, |prefs| *new.icon(prefs) = icon);
            }
            let done = !matches!(event, IconEvent::Picked { done: false, .. });
            view.update(cx, |view, cx| {
                if done {
                    view.icons = None;
                }
                cx.notify();
            })
            .ok();
        };
        self.icons = icon_picker::open(&place, current, Kinds::Signs, window, cx, tell);
        cx.notify();
    }

    fn draw_code_fill(&self) -> AnyElement {
        let own = prefs::get().code_fill;
        let entries = move |_: &App| {
            let first = [Fill::Usual, Fill::Nothing]
                .map(|fill| MenuEntry::item(fill.label()).checked(own == fill));
            let colors = Color::ALL.map(|color| {
                let entry = MenuEntry::item(color.label()).dot(theme::ink(color));
                entry.checked(own == Fill::Of(color))
            });
            first
                .into_iter()
                .chain([MenuEntry::separator()])
                .chain(colors)
                .collect()
        };
        let act = |index: usize, _: &mut Window, cx: &mut App| {
            prefs::change(cx, |prefs| prefs.code_fill = fill_at(index));
        };
        let popup = controls::drop_down(
            "code-fill",
            own.label(),
            true,
            &self.fill_place,
            entries,
            act,
        );
        row("Background", div().w(px(CHOICE)).child(popup)).into_any_element()
    }

    fn draw_themes(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let browse = button("themes-browse", "Browse…").on_click(|_, _, cx| cx.open_url(THEMES));
        let import = button("themes-import", "Import…")
            .on_click(cx.listener(|view, _, _, cx| view.import(cx)));
        let what: SharedString = match &self.trouble {
            Some(trouble) => trouble.clone(),
            None => "Colours for light or dark, from a .conf file".into(),
        };
        let what = div()
            .text_size(px(12.))
            .text_color(theme::secondary())
            .child(what);
        let words = div().flex_1().min_w_0().child("Kitty Themes").child(what);
        let row = div()
            .flex()
            .items_center()
            .gap_3()
            .py(px(6.))
            .child(words)
            .child(browse)
            .child(import);
        vec![row.into_any_element()]
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            let trouble = themes::import(paths, cx).await;
            view.update(cx, |view, cx| {
                view.trouble = trouble.map(Into::into);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn draw_icon(&self, new: New, cx: &Context<Self>) -> AnyElement {
        let own = new.icon(&mut (*prefs::get()).clone()).clone();
        let shown = match &own {
            // Only a picture would need the folder, and that cannot be chosen here.
            Some(own) => icon(own, Path::new(""), px(20.)),
            None => theme::symbol("doc.text", px(16.), SystemColor::SecondaryLabel),
        };
        let button = button(
            new.title(),
            if own.is_some() {
                "Change…"
            } else {
                "Choose…"
            },
        )
        .on_click(cx.listener(move |view, _, window, cx| view.toggle_icons(new, window, cx)));
        let control = div()
            .flex()
            .items_center()
            .gap_3()
            .child(shown)
            .child(anchor(&self.icon_places[new as usize], button));
        row(new.title(), control).into_any_element()
    }

    fn draw_about(&self) -> AnyElement {
        let line = |face: Option<AnyElement>,
                    name: &'static str,
                    what: &'static str,
                    does: &'static str,
                    place: &'static str| {
            let button = button(name, does).on_click(move |_, _, cx| cx.open_url(place));
            let what = div()
                .text_size(px(12.))
                .text_color(theme::secondary())
                .child(what);
            div()
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(60.))
                .children(face)
                .child(div().flex_1().min_w_0().child(name).child(what))
                .child(button)
                .into_any_element()
        };
        let parts =
            PARTS.map(|(name, what, place)| line(None, name, what, "View on GitHub", place));
        let mut people = std::iter::once(MAKER).chain(TESTERS).zip(portraits()).map(
            |((name, page, place, _), face)| line(Some(face), name, page, "Visit Website", place),
        );
        let maker = people.next().into_iter().collect();
        let testers = people.collect();
        let name = div()
            .text_size(px(20.))
            .line_height(px(28.))
            .font_weight(FontWeight::SEMIBOLD)
            .child("Quire");
        let version = format!("Version {}", updates::VERSION);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(name)
            .child(div().text_color(theme::secondary()).child(version))
            .child(
                div()
                    .pt(px(4.))
                    .child(concat!(env!("CARGO_PKG_DESCRIPTION"), ".")),
            );
        let about = div()
            .flex()
            .items_center()
            .gap(px(20.))
            .child(theme::emblem(px(80.)))
            .child(words);
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(about)
            .child(section("Made By", self.mark(0, maker)))
            .child(section("Made With", self.mark(1, parts.into())))
            .child(section(
                "Early Testers",
                self.mark(1 + PARTS.len(), testers),
            ))
            .into_any_element()
    }

    fn draw_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let sections = match self.page {
            Page::General => {
                let rows = vec![draw_look(), draw_dates(), draw_opening()];
                vec![group(self.mark(0, rows)).into_any_element()]
            }
            Page::Pages => vec![
                section(
                    "Icons",
                    self.mark(
                        0,
                        vec![
                            self.draw_icon(New::Page, cx),
                            self.draw_icon(New::Entry, cx),
                        ],
                    ),
                )
                .into_any_element(),
                section("Writing", self.mark(2, vec![draw_spelling()])).into_any_element(),
                section("Attachments", self.mark(3, vec![draw_unused()])).into_any_element(),
            ],
            Page::Sidebar => vec![
                section("Show in Sidebar", self.mark(0, draw_places())).into_any_element(),
                section("Large Buttons", self.mark(3, draw_tiles())).into_any_element(),
                section("Details", self.mark(6, draw_details())).into_any_element(),
            ],
            Page::Fonts => {
                let fonts =
                    [Face::System, Face::Serif, Face::Mono].map(|face| self.draw_font(face));
                vec![section("Fonts of Pages", self.mark(0, fonts.into())).into_any_element()]
            }
            Page::Colors => {
                let colors = self.draw_colors(cx);
                vec![
                    group(self.mark(0, vec![colors])).into_any_element(),
                    section(
                        "Inline Code",
                        self.mark(1, vec![self.draw_code(), self.draw_code_fill()]),
                    )
                    .into_any_element(),
                    section("Colour Theme", self.mark(3, self.draw_themes(cx))).into_any_element(),
                ]
            }
            Page::Shortcuts => {
                let first = shortcuts::first_rows(&self.shortcuts, cx);
                let mut before = first.len();
                let mut sections = vec![group(self.mark(0, first)).into_any_element()];
                for (title, rows) in shortcuts::groups(&self.shortcuts, cx) {
                    let count = rows.len();
                    sections.push(section(title, self.mark(before, rows)).into_any_element());
                    before += count;
                }
                sections
            }
            Page::Permissions => {
                let rows = permissions::rows(&self.permissions, cx);
                vec![group(self.mark(0, rows)).into_any_element()]
            }
            Page::Updates => vec![group(self.mark(0, draw_updates(cx))).into_any_element()],
            Page::About => vec![self.draw_about()],
        };
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .children(sections)
            .into_any_element()
    }

    /// The field that finds settings, which offers them below it.
    /// The pages. The view that these are in has rows for them too, but its marker is only ever seen within
    /// one of them, and so seems to jump.
    fn draw_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let row = |page: Page| {
            let icon = theme::glyph_in(Some(glyph(page)), px(16.), theme::label());
            pane::plain_row(page.title(), icon, self.page == page)
                .on_click(cx.listener(move |view, _, window, cx| view.show(page, None, window, cx)))
        };
        let rows = Page::ALL.map(|page| pane::framed(row(page)));
        let at = Page::ALL
            .iter()
            .position(|page| *page == self.page)
            .unwrap_or_default();
        div()
            .id("settings-pages-list")
            .relative()
            .flex()
            .flex_col()
            .role(Role::List)
            .children(rows)
            .child(self.marker.draw(at, window, cx))
            .into_any_element()
    }

    fn draw_search(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let found = find(&self.typed, true);
        let title = |found: &Found| match found.place() {
            Some(page) => format!("{} · {}", found.title(), page.title()),
            None => found.title().to_owned(),
        };
        let titles: Vec<String> = found.iter().map(title).collect();
        let (typing, going) = (cx.entity(), cx.entity());
        AutoSuggestBox::new("settings-search")
            .placeholder("Find a setting")
            .accessibility_label("Find a setting")
            .query_icon(glyphs::SEARCH)
            .keyboard_accelerator(KeyboardAccelerator::control("F"))
            .text(self.typed.clone())
            .suggestions(titles)
            // They are named otherwise than what was typed to find them.
            .update_text_on_select(false)
            .max_width(SIDEBAR)
            .on_text_changed(move |text, reason, _, cx| {
                if reason == TextChangeReason::UserInput {
                    typing.update(cx, |view, cx| {
                        view.typed = text.clone();
                        cx.notify();
                    });
                }
            })
            .on_query_submitted(move |query, window, cx| {
                // Enter without having chosen one is for the first.
                let found = found.get(query.chosen_suggestion.unwrap_or(0));
                if let Some((page, row)) = found.and_then(|found| found.goal()) {
                    going.update(cx, |view, cx| view.show(page, row, window, cx));
                }
            })
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        theme::refresh(cx);
        let title = TitleBar::new("settings-title")
            .window_title_bar(true)
            .icon(theme::emblem(px(16.)))
            .title("Settings");
        let name = div()
            .flex_none()
            .px(px(28.))
            .pt(px(20.))
            .pb(px(14.))
            .text_size(px(28.))
            .line_height(px(36.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.page.title());
        let all = div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(div().px(px(28.)).pb(px(24.)).child(self.draw_page(cx)));
        let content = div().size_full().flex().flex_col().child(name).child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(all)
                .child(scroll_bar("settings-bar", &self.scroll)),
        );
        let list = self.draw_pages(window, cx);
        let pages = NavigationView::new("settings-pages")
            .pane_display_mode(NavigationViewPaneDisplayMode::Left)
            .open_pane_length(SIDEBAR)
            .pane_toggle_button_visible(false)
            .back_button_visible(NavigationViewBackButtonVisible::Collapsed)
            .settings_visible(false)
            .auto_suggest_box(self.draw_search(cx))
            .pane_custom_content(list)
            .content(content);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context("Settings")
            .font_family(theme::font())
            .text_size(controls::text())
            .line_height(px(20.))
            .text_color(theme::label())
            .on_action(|_: &CloseTab, window, _| window.remove_window())
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                if Layer::of(window, cx).update(cx, |layer, cx| layer.escape(window, cx)) {
                    return;
                }
                if view.typed.is_empty() {
                    window.remove_window();
                } else {
                    view.typed = SharedString::default();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if matches!(key, "up" | "down") && view.focus.is_focused(window) {
                    view.show(view.page.beside(key == "down", true), None, window, cx);
                }
            }))
            .child(title)
            .child(div().flex_1().min_h_0().child(pages))
            .child(Layer::of(window, cx))
    }
}
