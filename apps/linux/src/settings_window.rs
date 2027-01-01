//! The settings: a sidebar with their pages and a field to find one by, and beside it what is on the page. All
//! that is chosen there holds at once. They have a window of their own, but on GNOME are a dialog.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight, Global,
    Image, ImageFormat, KeyDownEvent, Pixels, Render, Role, ScrollHandle, SharedString, Subscription, WeakEntity,
    Window, WindowBounds, WindowOptions, canvas, div, img, point, prelude::*, px, size,
};
use gpui_component::TitleBar;
use gpui_component::slider::{SliderEvent, SliderState};
use native_theme_gpui::widgets::Slider;
use quire_core::date::DateFormat;
use quire_core::Color;
use quire_core::settings::{Found, Page, find};

use crate::controls::{Bar, button, scroll_bar, strong, text_box};
use crate::dictionaries;
use crate::field::{Field, FieldEvent};
use crate::float::{self, Floating, Layer, Side, SurfaceAnchor, anchor};
use crate::icon_picker::{self, IconEvent, IconPicker, Kinds};
use crate::keys::{CloseTab, CloseWindow, Escape, FindInPage};
use crate::line::Face;
use crate::menu::MenuEntry;
use crate::page::icon;
use crate::permissions::{self, Permissions};
use crate::theme::Appearance;
use crate::prefs::{Fill, Opening, Prefs, TileStyle};
use crate::shell::Shell;
use crate::shortcuts::{self, Shortcuts};
use crate::theme::SystemColor;
use crate::{about, controls, prefs, theme, themes, updates};

const WIDTH: f32 = 860.;
/// Enough for all pages but Shortcuts and About, which scroll. On a small screen the window is lower.
const HEIGHT: f32 = 760.;
const SIDEBAR: f32 = 230.;
const BAR: f32 = 46.;
/// Left free above and below the window on a small screen, for the panels of the desktop.
const ROOM: f32 = 120.;
/// How round a box of GNOME is, and what its rows have beside them.
const ROUND: f32 = 12.;
const INSET: f32 = 14.;
/// All drop-downs are as wide.
const CHOICE: f32 = 220.;

/// The two that colours can be chosen for, by `prefs::side`.
const SIDES: [(Appearance, &str); 2] = [(Appearance::Light, "Light"), (Appearance::Dark, "Dark")];

const APPEARANCES: [Option<Appearance>; 3] = [None, Some(Appearance::Light), Some(Appearance::Dark)];

/// What the app is made with, and where that is from.
const PARTS: [(&str, &str, &str); 3] = [
    ("GPUI", "Draws the pages", "https://github.com/zed-industries/zed"),
    ("gpui-component", "Brings in the controls", "https://github.com/longbridge/gpui-kit"),
    ("native-theme", "Has them look like the desktop", "https://github.com/tiborgats/native-theme"),
];

/// How large the pictures of the testers are.
const PORTRAIT: f32 = 36.;

/// Someone's name, page, and picture.
type Person = (&'static str, &'static str, &'static str, &'static [u8]);

const MAKER: Person = ("ben", "shoze.co", "https://shoze.co", include_bytes!("../../../assets/shozed.png"));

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
        people.map(|person| Arc::new(Image::from_bytes(ImageFormat::Png, person.3.to_vec()))).collect()
    });
    PICTURES.iter().map(|picture| {
        let picture = img(picture.clone()).size_full().rounded_full();
        let round = div().flex_none().size(px(PORTRAIT)).rounded_full().bg(theme::label().opacity(0.08));
        round.child(picture).into_any_element()
    })
}

/// What the entries of the menu for it stand for: two, a line, and then the colours.
fn fill_at(index: usize) -> Fill {
    match index {
        0 => Fill::Usual,
        1 => Fill::Nothing,
        _ => index.checked_sub(3).and_then(|index| Color::ALL.get(index).copied()).map_or(Fill::Usual, Fill::Of),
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

fn symbol(page: Page) -> &'static str {
    match page {
        Page::General => "gearshape",
        Page::Pages => "doc.text",
        Page::Sidebar => "sidebar.leading",
        Page::Fonts => "textformat",
        Page::Colors => "paintpalette",
        Page::Shortcuts => "keyboard",
        Page::Permissions => "checkmark.shield.fill",
        Page::Updates => "arrow.triangle.2.circlepath",
        Page::About => "info.circle",
    }
}

pub struct SettingsView {
    page: Page,
    /// Which row of the page was looked for.
    found: Option<usize>,
    /// The field to find settings by.
    search: Entity<Field>,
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
    look_place: SurfaceAnchor,
    dates_place: SurfaceAnchor,
    opening_place: SurfaceAnchor,
    style_place: SurfaceAnchor,
    font_places: [SurfaceAnchor; 3],
    permissions: Entity<Permissions>,
    shortcuts: Entity<Shortcuts>,
    scroll: ScrollHandle,
    /// Whether the row that was looked for is still to be brought into sight.
    seeks: Rc<Cell<bool>>,
    focus: FocusHandle,
    _typing: Subscription,
}

struct There(AnyWindowHandle, WeakEntity<SettingsView>);

impl Global for There {}

/// Shows them, on a page if one is given. Otherwise that is the first, or the one that is there.
pub fn show(page: Option<Page>, cx: &mut App) {
    // The window that this comes from is busy until then, and can be this one.
    cx.defer(move |cx| match (theme::adwaita(), page) {
        (true, Some(Page::About)) => crate::in_main(cx, about::show),
        (true, _) => crate::in_main(cx, move |window, cx| show_in(page.unwrap_or(Page::General), window, cx)),
        (false, _) => {
            let there = cx.try_global::<There>().map(|there| (there.0, there.1.clone()));
            let shown = there.is_some_and(|(window, view)| {
                let show = |window: &mut Window, cx: &mut App| {
                    if let Some(page) = page {
                        view.update(cx, |view, cx| view.turn_to(page, None, window, cx)).ok();
                    }
                    window.activate_window();
                };
                window.update(cx, |_, window, cx| show(window, cx)).is_ok()
            });
            if !shown {
                open_window(page.unwrap_or(Page::General), cx);
            }
        }
    });
}

fn open_window(page: Page, cx: &mut App) {
    let screen = cx.primary_display().map_or(px(HEIGHT + ROOM), |screen| screen.bounds().size.height);
    let height = px(HEIGHT).min(screen - px(ROOM));
    let bounds = Bounds::centered(None, size(px(WIDTH), height), cx);
    let options = WindowOptions {
        window_min_size: Some(size(px(680.), px(400.))),
        ..crate::window_options("Settings", WindowBounds::Windowed(bounds))
    };
    let opening = crate::open_root(options, cx, move |window, cx| {
        let view = cx.new(|cx| SettingsView::new(page, window, cx));
        cx.set_global(There(window.window_handle(), view.downgrade()));
        window.focus(&view.read(cx).focus.clone(), cx);
        view
    });
    cx.spawn(async move |_| {
        if let Err(error) = opening.await {
            eprintln!("could not open the settings: {error}");
        }
    })
    .detach();
}

/// Shows them in the window that is there, as apps of GNOME do.
fn show_in(page: Page, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsView::new(page, window, cx));
    let focus = view.read(cx).focus.clone();
    float::show_bare(crate::menus::settings(), size(px(WIDTH), px(HEIGHT)), view, &focus, window, cx);
}

/// Mixes one of the colours, for light or for dark: its hue, how strong it is, and how light.
struct Mixer {
    color: Color,
    appearance: Appearance,
    parts: [Entity<SliderState>; 3],
    _changes: Vec<gpui::Subscription>,
}

impl Mixer {
    fn new(color: Color, appearance: Appearance, cx: &mut Context<Self>) -> Self {
        let now = theme::ink_in(color, appearance);
        let part = |value: f32, cx: &mut Context<Self>| {
            cx.new(|_| SliderState::new().min(0.).max(100.).step(1.).default_value(value * 100.))
        };
        let parts = [part(now.h, cx), part(now.s, cx), part(now.l, cx)];
        let changes = parts.iter().map(|part| {
            cx.subscribe(part, |mixer: &mut Self, _, _: &SliderEvent, cx| {
                let [h, s, l] = mixer.values(cx);
                let (side, color) = (prefs::side(mixer.appearance), mixer.color as usize);
                prefs::change(cx, |prefs| prefs.colors[side][color] = Some(gpui::hsla(h, s, l, 1.)));
                cx.notify();
            })
        });
        let changes = changes.collect();
        Self { color, appearance, parts, _changes: changes }
    }

    fn values(&self, cx: &App) -> [f32; 3] {
        [0, 1, 2].map(|part| self.parts[part].read(cx).value().end() / 100.)
    }
}

impl Render for Mixer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let [h, s, l] = self.values(cx);
        // What each would make of the colour, from one end to the other.
        let way = |part: usize| {
            let bits = (0..24).map(move |bit| {
                let at = bit as f32 / 23.;
                let color = match part {
                    0 => gpui::hsla(at, s.max(0.4), l.clamp(0.35, 0.65), 1.),
                    1 => gpui::hsla(h, at, l, 1.),
                    _ => gpui::hsla(h, s, at, 1.),
                };
                div().flex_1().h_full().bg(color)
            });
            div().flex().h(px(6.)).rounded_full().overflow_hidden().children(bits)
        };
        let rows = ["Hue", "Strength", "Lightness"].into_iter().enumerate().map(|(part, name)| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().text_size(px(12.)).text_color(theme::secondary()).child(name))
                .child(way(part))
                .child(Slider::new(&self.parts[part]).accessibility_label(name))
        });
        let (red, green, blue) = prefs::bytes(gpui::hsla(h, s, l, 1.));
        let name = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(div().size(px(28.)).rounded(theme::corner()).bg(gpui::hsla(h, s, l, 1.)))
            .child(div().flex_1().child(self.color.label()))
            .child(
                div()
                    .font_family(theme::mono())
                    .text_size(px(12.))
                    .text_color(theme::secondary())
                    .child(format!("#{red:02x}{green:02x}{blue:02x}")),
            );
        div()
            .w(px(260.))
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(controls::text())
            .line_height(px(20.))
            .text_color(theme::label())
            .child(name)
            .children(rows)
    }
}

/// One number for each colour in light and in dark.
fn well_id(color: Color, side: usize) -> usize {
    side * Color::ALL.len() + color as usize
}

/// Rows in a box of their own.
pub fn group(rows: Vec<AnyElement>) -> gpui::Div {
    if theme::adwaita() {
        let rows = rows.into_iter().enumerate().map(|(index, row)| {
            div()
                .px(px(INSET))
                .when(index > 0, |row| row.border_t_1().border_color(theme::shade()))
                .child(row)
        });
        return div().rounded(px(ROUND)).bg(theme::card()).shadow(theme::card_shadow()).children(rows);
    }
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .when(index > 0, |row| row.border_t_1().border_color(theme::separator()))
            .child(row)
    });
    div()
        .rounded(theme::overlay_corner())
        .px(px(16.))
        .bg(theme::card())
        .border_1()
        .border_color(theme::separator())
        .children(rows)
}

/// The same under what they are about.
fn section(title: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(if theme::adwaita() { 12. } else { 6. }))
        .child(strong(title).when(!theme::adwaita(), |title| title.px(px(2.))))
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

/// One that is on or off. `more` says something about it below its title.
fn switch(
    id: &'static str,
    title: &'static str,
    more: Option<String>,
    on: bool,
    enabled: bool,
    change: impl Fn(&mut Prefs, bool) + 'static,
) -> AnyElement {
    let more = more.map(|more| small().text_color(theme::secondary()).child(more));
    let text = div().flex_1().min_w_0().child(title).children(more);
    let switch = controls::switch(id, title, on, enabled, move |on, _, cx| {
        prefs::change(cx, |prefs| change(prefs, on));
    });
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(56.))
        .py(px(6.))
        .when(!enabled, |row| row.text_color(theme::tertiary()))
        .child(text)
        .child(switch)
        .into_any_element()
}

/// Text that says more about something.
fn small() -> gpui::Div {
    div().text_size(px(if theme::adwaita() { 12.5 } else { 12. }))
}

/// What the sidebar has above the pages.
fn draw_places() -> Vec<AnyElement> {
    let tiles = prefs::get().tiles;
    vec![
        switch("show-home", "Home", None, tiles.home, true, |prefs, on| {
            prefs.tiles.home = on;
        }),
        switch("show-calendar", "Calendar", None, tiles.calendar, true, |prefs, on| {
            prefs.tiles.calendar = on;
        }),
        switch("show-tasks", "Tasks", None, tiles.tasks, true, |prefs, on| {
            prefs.tiles.tasks = on;
        }),
    ]
}

/// What is said in the sidebar beside the names.
fn draw_details() -> Vec<AnyElement> {
    let tiles = prefs::get().tiles;
    let any = tiles.has_large() || tiles.favorites || tiles.details;
    let next = tiles.home && (tiles.has_large() || tiles.details);
    vec![
        switch("row-details", "Show details without large buttons too", None, tiles.details, true, |prefs, on| {
            prefs.tiles.details = on;
        }),
        switch("large-counts", "Numbers", None, tiles.counts, any, |prefs, on| {
            prefs.tiles.counts = on;
        }),
        switch("large-next", "Next event on Home", None, tiles.next, next, |prefs, on| {
            prefs.tiles.next = on;
        }),
    ]
}

fn draw_spelling() -> AnyElement {
    let languages = dictionaries::languages();
    let there = !languages.is_empty();
    let more = match there {
        true => format!("With the dictionaries that are installed: {}", languages.join(", ")),
        false => "Install a dictionary of Hunspell for your language first, and open Quire again".into(),
    };
    let on = there && prefs::get().spelling;
    switch("spelling", "Check spelling while typing", Some(more), on, there, |prefs, on| prefs.spelling = on)
}

fn draw_unused() -> AnyElement {
    let clean = button("unused", "Clean Up…").on_click(|_, _, cx| Shell::clean_up(cx));
    let what = small()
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
    let (there, quiet, own) = (updates::are_there(cx), updates::are_quiet(cx), prefs::get().updates);
    let now = button("updates-now", "Check Now")
        .disabled(!updates::can_check(cx))
        .on_click(|_, _, cx| updates::check(cx));
    let status = updates::status(cx).or_else(|| (!there).then(|| "This one is not updated by itself".into()));
    let status = status.map(|doing| small().text_color(theme::secondary()).truncate().child(doing));
    let version = div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(60.))
        .child(div().flex_1().min_w_0().child(format!("Quire {}", updates::VERSION)).children(status))
        .child(now);
    // Of a package, only the system can make another.
    let asks = (there && !quiet).then(|| "Your system asks for your password for that".to_owned());
    let (check, install) = (there && own.check, there && quiet && own.check);
    vec![
        version.into_any_element(),
        switch("updates-check", "Check for updates automatically", None, check, there, |prefs, on| {
            prefs.updates.check = on;
        }),
        switch("updates-open", "Also check each time Quire is opened", None, check && own.on_open, check, |prefs, on| {
            prefs.updates.on_open = on;
        }),
        switch("updates-install", "Install updates automatically", asks, install && own.install, install, |prefs, on| {
            prefs.updates.install = on;
        }),
    ]
}

/// Something by others, or someone, with a button that leads there.
fn credit(
    face: Option<AnyElement>,
    name: &'static str,
    what: &'static str,
    does: &'static str,
    place: &'static str,
) -> AnyElement {
    let button = button(name, does).on_click(move |_, _, cx| cx.open_url(place));
    let what = small().text_color(theme::secondary()).child(what);
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(60.))
        .children(face)
        .child(div().flex_1().min_w_0().child(name).child(what))
        .child(button)
        .into_any_element()
}

/// Who made the app and with what, and who tried it out.
pub fn credits(mark: impl Fn(usize, Vec<AnyElement>) -> Vec<AnyElement>) -> gpui::Div {
    let parts = PARTS.map(|(name, what, place)| credit(None, name, what, "View on GitHub", place));
    let mut people = std::iter::once(MAKER).chain(TESTERS).zip(portraits()).map(|((name, page, place, _), face)| {
        credit(Some(face), name, page, "Visit Website", place)
    });
    let maker = people.next().into_iter().collect();
    let testers = people.collect();
    div()
        .flex()
        .flex_col()
        .gap(px(24.))
        .child(section("Made By", mark(0, maker)))
        .child(section("Made With", mark(1, parts.into())))
        .child(section("Early Testers", mark(1 + PARTS.len(), testers)))
}

/// A row that says what is chosen, and opens a menu to choose something else. On GNOME the whole row does.
/// `ends` is whether it is the first and the last in its box.
pub fn choice_row(
    id: &'static str,
    text: impl IntoElement,
    chosen: SharedString,
    ends: (bool, bool),
    place: &SurfaceAnchor,
    entries: impl Fn(&App) -> Vec<MenuEntry> + 'static,
    act: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    let text = div().flex_1().min_w_0().child(text);
    let row = div().flex().items_center().gap_3().min_h(px(56.)).py(px(6.));
    if !theme::adwaita() {
        let popup = controls::drop_down(id, chosen, true, place, entries, act);
        return row.child(text).child(div().w(px(CHOICE)).child(popup)).into_any_element();
    }
    let at = place.clone();
    let value = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .max_w(px(CHOICE + 60.))
        .child(div().min_w_0().truncate().child(chosen))
        .child(theme::symbol_in("disclosure.open", px(16.), theme::label()));
    row.id(id)
        .mx(px(-INSET))
        .px(px(INSET))
        .when(ends.0, |row| row.rounded_t(px(ROUND)))
        .when(ends.1, |row| row.rounded_b(px(ROUND)))
        .role(gpui::Role::ComboBox)
        .hover(|row| row.bg(theme::label().opacity(0.04)))
        .active(|row| row.bg(theme::label().opacity(0.08)))
        .on_click(move |_, window, cx| {
            let bounds = at.bounds().unwrap_or_default();
            float::open_choice_below(entries(cx), bounds, window, cx, act.clone());
        })
        .child(text)
        .child(anchor(place, value))
        .into_any_element()
}

impl SettingsView {
    fn new(page: Page, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            Field::new("", controls::field_look(), window, cx).placeholder("Find a setting").single()
        });
        let typing = cx.subscribe_in(&search, window, |view, search, event, window, cx| match event {
            FieldEvent::Changed => cx.notify(),
            FieldEvent::Submitted => {
                // Enter is for the first.
                if let Some(found) = find(search.read(cx).text(), !theme::adwaita()).first() {
                    view.go(*found, window, cx);
                }
            }
            FieldEvent::Cancelled => view.leave(window, cx),
            _ => {}
        });
        let permissions = cx.new(|cx| Permissions::new(window, cx));
        cx.observe(&permissions, |_, _, cx| cx.notify()).detach();
        let shortcuts = cx.new(|_| Shortcuts::default());
        cx.observe(&shortcuts, |_, _, cx| cx.notify()).detach();
        Self {
            page,
            found: None,
            search,
            families: prefs::families(false, cx),
            mono: prefs::families(true, cx),
            icons: None,
            trouble: None,
            icon_places: std::array::from_fn(|_| SurfaceAnchor::new()),
            mixing: None,
            color_places: std::array::from_fn(|_| std::array::from_fn(|_| SurfaceAnchor::new())),
            code_place: SurfaceAnchor::new(),
            fill_place: SurfaceAnchor::new(),
            look_place: SurfaceAnchor::new(),
            dates_place: SurfaceAnchor::new(),
            opening_place: SurfaceAnchor::new(),
            style_place: SurfaceAnchor::new(),
            font_places: Default::default(),
            permissions,
            shortcuts,
            scroll: ScrollHandle::new(),
            seeks: Rc::default(),
            focus: cx.focus_handle(),
            _typing: typing,
        }
    }

    /// Shows a page, and has the row stand out that was looked for.
    fn turn_to(&mut self, page: Page, found: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != page {
            self.icons = None;
            self.mixing = None;
        }
        self.shortcuts.update(cx, |shortcuts, cx| shortcuts.stop(cx));
        self.scroll.set_offset(point(px(0.), px(0.)));
        self.seeks.set(found.is_some());
        (self.page, self.found) = (page, found);
        self.search.update(cx, |search, cx| search.set_text("", cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn go(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((page, row)) = found.goal() {
            self.turn_to(page, row, window, cx);
        }
    }

    /// What Escape does: it ends the search, or else closes the settings.
    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search.read(cx).text().is_empty() {
            self.search.update(cx, |search, cx| search.set_text("", cx));
            window.focus(&self.focus, cx);
            cx.notify();
        } else if theme::adwaita() {
            window.defer(cx, float::close_sheet);
        } else {
            window.remove_window();
        }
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
                .mx(px(-8.))
                .px(px(8.))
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
        names.extend(all.iter().filter(|name| **name != *usual).cloned().map(Into::into));
        let chosen = own.and_then(|own| names.iter().position(|name| *name == own)).unwrap_or(0);
        let now = names[chosen].clone();
        let place = &self.font_places[face as usize];
        let shown = names.clone();
        let entries = move |_: &App| {
            let entry = |(index, name): (usize, &SharedString)| {
                MenuEntry::item(name.to_string()).checked(index == chosen)
            };
            shown.iter().enumerate().map(entry).collect()
        };
        let act = move |index: usize, _: &mut Window, cx: &mut App| {
            let font = Some(index).filter(|index| *index > 0).and_then(|index| names.get(index).cloned());
            prefs::change(cx, |prefs| prefs.fonts[face as usize] = font);
        };
        let sample = div()
            .font_family(prefs::font(face))
            .text_size(px(12.))
            .text_color(theme::secondary())
            .truncate()
            .child("The quick brown fox");
        let ends = (face == Face::System, face == Face::Mono);
        choice_row(id, div().child(title).child(sample), now, ends, place, entries, act)
    }

    fn draw_code(&self) -> AnyElement {
        let own = prefs::get().code;
        // None, a line, and then the colours.
        let entries = move |_: &App| {
            let none = MenuEntry::item("Same as Text").checked(own.is_none());
            let colors = Color::ALL.map(|color| {
                MenuEntry::item(color.label()).dot(theme::ink(color)).checked(own == Some(color))
            });
            [none, MenuEntry::separator()].into_iter().chain(colors).collect()
        };
        let title = own.map_or("Same as Text", Color::label);
        let act = |index: usize, _: &mut Window, cx: &mut App| {
            let color = index.checked_sub(2).and_then(|index| Color::ALL.get(index).copied());
            prefs::change(cx, |prefs| prefs.code = color);
        };
        let sample = div().flex().pt(px(2.)).child(
            div()
                .px(px(3.))
                .when_some(theme::code_fill(), |sample, fill| sample.bg(fill))
                .font_family(prefs::font(Face::Mono))
                .text_size(px(12.))
                .text_color(own.map_or(theme::label(), theme::ink))
                .child("quick_brown_fox"),
        );
        let text = div().child("Text Colour").child(sample);
        choice_row("code-color", text, title.into(), (true, true), &self.code_place, entries, act)
    }

    fn mix(&mut self, color: Color, appearance: Appearance, window: &mut Window, cx: &mut Context<Self>) {
        let again = self.mixing.take().is_some_and(|(before, side, _)| (before, side) == (color, appearance));
        if !again {
            let mixer = cx.new(|cx| Mixer::new(color, appearance, cx));
            let view = cx.weak_entity();
            let left = move |_: &mut Window, cx: &mut App| {
                let close = |view: &mut Self, cx: &mut Context<Self>| {
                    // Another may have been opened by the same click.
                    view.mixing.take_if(|(open, side, _)| (*open, *side) == (color, appearance));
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
        let label = |color: Color| div().text_size(px(11.)).text_color(theme::secondary()).child(color.label());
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
                    .border_color(theme::stroke())
                    .role(gpui::Role::Button)
                    .aria_label(format!("{}, {name}", color.label()))
                    .hover(|well| well.opacity(0.88))
                    .on_click(cx.listener(move |view, _, window, cx| view.mix(color, appearance, window, cx)));
                let well = anchor(&self.color_places[side][color as usize], well);
                div().flex().flex_col().items_center().gap(px(4.)).child(well).child(label(color))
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
            let first = [Fill::Usual, Fill::Nothing].map(|fill| MenuEntry::item(fill.label()).checked(own == fill));
            let colors = Color::ALL.map(|color| {
                let entry = MenuEntry::item(color.label()).dot(theme::ink(color));
                entry.checked(own == Fill::Of(color))
            });
            first.into_iter().chain([MenuEntry::separator()]).chain(colors).collect()
        };
        let act = |index: usize, _: &mut Window, cx: &mut App| {
            prefs::change(cx, |prefs| prefs.code_fill = fill_at(index));
        };
        let text = div().child("Background");
        choice_row("code-fill", text, own.label().into(), (true, true), &self.fill_place, entries, act)
    }

    fn draw_themes(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let browse = button("themes-browse", "Browse…").on_click(|_, _, cx| cx.open_url(THEMES));
        let import = button("themes-import", "Import…").on_click(cx.listener(|view, _, _, cx| view.import(cx)));
        let what: SharedString = match &self.trouble {
            Some(trouble) => trouble.clone(),
            None => "Colours for light or dark, from a .conf file".into(),
        };
        let what = div().text_size(px(12.)).text_color(theme::secondary()).child(what);
        let words = div().flex_1().min_w_0().child("Kitty Themes").child(what);
        let row = div().flex().items_center().gap_3().py(px(6.)).child(words).child(browse).child(import);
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
        let button = button(new.title(), if own.is_some() { "Change…" } else { "Choose…" })
            .on_click(cx.listener(move |view, _, window, cx| view.toggle_icons(new, window, cx)));
        let control = div()
            .flex()
            .items_center()
            .gap_3()
            .child(shown)
            .child(anchor(&self.icon_places[new as usize], button));
        row(new.title(), control).into_any_element()
    }

    fn draw_look(&self) -> AnyElement {
        let own = prefs::get().appearance;
        let look = APPEARANCES.iter().position(|one| *one == own).unwrap_or(0);
        const LOOKS: [&str; 3] = ["Like the system", "Light", "Dark"];
        let entries = move |_: &App| {
            let entry = |index: usize| MenuEntry::item(LOOKS[index]).checked(index == look);
            (0..LOOKS.len()).map(entry).collect()
        };
        let choose = |index: usize, _: &mut Window, cx: &mut App| {
            let appearance = APPEARANCES.get(index).copied().flatten();
            prefs::change(cx, |prefs| prefs.appearance = appearance);
        };
        choice_row("appearance", "Theme", LOOKS[look].into(), (true, false), &self.look_place, entries, choose)
    }

    /// How days are written, each shown with one that cannot be taken for a month.
    fn draw_dates(&self) -> AnyElement {
        let own = prefs::get().dates;
        let entries = move |_: &App| {
            let entry = |format: DateFormat| MenuEntry::item(format.sample()).checked(format == own);
            DateFormat::ALL.map(entry).into()
        };
        let choose = |index: usize, _: &mut Window, cx: &mut App| {
            let format = DateFormat::ALL.get(index).copied().unwrap_or_default();
            prefs::change(cx, |prefs| prefs.dates = format);
        };
        let (chosen, place) = (own.sample().into(), &self.dates_place);
        choice_row("date-format", "Date format", chosen, (false, true), place, entries, choose)
    }

    /// What there is to see in a new window.
    fn draw_opening(&self) -> AnyElement {
        let own = prefs::get().opening;
        let entries = move |_: &App| {
            let entry = |opening: Opening| MenuEntry::item(opening.label()).checked(opening == own);
            Opening::ALL.map(entry).into()
        };
        let choose = |index: usize, _: &mut Window, cx: &mut App| {
            let opening = Opening::ALL.get(index).copied().unwrap_or_default();
            prefs::change(cx, |prefs| prefs.opening = opening);
        };
        let (chosen, place) = (own.label().into(), &self.opening_place);
        choice_row("opening", "Quire opens with", chosen, (true, true), place, entries, choose)
    }

    /// What the sidebar of the app has large buttons for, and how they look.
    fn draw_tiles(&self) -> Vec<AnyElement> {
        let tiles = prefs::get().tiles;
        let entries = move |_: &App| {
            let entry = |style: TileStyle| MenuEntry::item(style.label()).checked(style == tiles.style);
            TileStyle::ALL.map(entry).into()
        };
        let choose = |index: usize, _: &mut Window, cx: &mut App| {
            let style = TileStyle::ALL.get(index).copied().unwrap_or_default();
            prefs::change(cx, |prefs| prefs.tiles.style = style);
        };
        let (chosen, place) = (tiles.style.label().into(), &self.style_place);
        vec![
            switch("large-overviews", "Large buttons for Home, Calendar and Tasks", None, tiles.has_large(), tiles.has_any(), |prefs, on| {
                prefs.tiles.overviews = on;
            }),
            switch("large-favourites", "Large buttons for Favourites", None, tiles.favorites, true, |prefs, on| {
                prefs.tiles.favorites = on;
            }),
            choice_row("large-style", "Style of large buttons", chosen, (false, false), place, entries, choose),
        ]
    }

    fn draw_about(&self) -> AnyElement {
        let name = div().text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child("Quire");
        let version = format!("Version {}", updates::VERSION);
        let words = div()
            .flex_1()
            .min_w_0()
            .child(name)
            .child(div().text_color(theme::secondary()).child(version))
            .child(div().pt(px(4.)).child(concat!(env!("CARGO_PKG_DESCRIPTION"), ".")));
        let about = div().flex().items_center().gap(px(20.)).child(theme::emblem(px(80.))).child(words);
        let credits = credits(|before, rows| self.mark(before, rows));
        div().flex().flex_col().gap(px(24.)).child(about).child(credits).into_any_element()
    }

    fn draw_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let sections = match self.page {
            Page::General => {
                let rows = vec![self.draw_look(), self.draw_dates(), self.draw_opening()];
                vec![group(self.mark(0, rows)).into_any_element()]
            }
            Page::Pages => vec![
                section("Icons", self.mark(0, vec![self.draw_icon(New::Page, cx), self.draw_icon(New::Entry, cx)])).into_any_element(),
                section("Writing", self.mark(2, vec![draw_spelling()])).into_any_element(),
                section("Attachments", self.mark(3, vec![draw_unused()])).into_any_element(),
            ],
            Page::Sidebar => vec![
                section("Show in Sidebar", self.mark(0, draw_places())).into_any_element(),
                section("Large Buttons", self.mark(3, self.draw_tiles())).into_any_element(),
                section("Details", self.mark(6, draw_details())).into_any_element(),
            ],
            Page::Fonts => {
                let fonts = [Face::System, Face::Serif, Face::Mono].map(|face| self.draw_font(face));
                vec![section("Fonts of Pages", self.mark(0, fonts.into())).into_any_element()]
            }
            Page::Colors => {
                let colors = self.draw_colors(cx);
                vec![
                    group(self.mark(0, vec![colors])).into_any_element(),
                    section("Inline Code", self.mark(1, vec![self.draw_code(), self.draw_code_fill()])).into_any_element(),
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
        let gap = px(if theme::adwaita() { 24. } else { 16. });
        div().flex().flex_col().gap(gap).children(sections).into_any_element()
    }

    /// A row of the sidebar: a page, or a setting that was found, with the page that it is on.
    fn draw_side_row(&self, index: usize, found: Found, cx: &Context<Self>) -> AnyElement {
        let (chosen, symbol) = match found {
            Found::Page(page) => (page == self.page && self.search.read(cx).text().is_empty(), symbol(page)),
            _ => (false, found.place().map_or("magnifyingglass", symbol)),
        };
        let look = theme::look();
        let (fill, over, pressed) = look.side_row(chosen);
        let ink = if chosen { look.side_chosen_ink } else { theme::label() };
        let place = found.place().map(|page| small().text_color(theme::secondary()).truncate().child(page.title()));
        let row = div()
            .id(("settings-page", index))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .min_h(px(36.))
            .py(px(4.))
            .px(px(12.))
            .rounded(theme::corner())
            .text_color(ink)
            .bg(fill)
            .role(Role::Tab)
            .aria_label(found.title())
            .aria_selected(chosen);
        if found.goal().is_none() {
            return row.text_color(theme::secondary()).child(found.title()).into_any_element();
        }
        row.hover(move |row| row.bg(over))
            .active(move |row| row.bg(pressed))
            .on_click(cx.listener(move |view, _, window, cx| view.go(found, window, cx)))
            .child(theme::symbol_in(symbol, px(16.), ink))
            .child(div().flex_1().min_w_0().child(div().truncate().child(found.title())).children(place))
            .into_any_element()
    }

    /// The field that finds settings, and below it the pages, or what was found.
    fn draw_side(&self, window: &Window, cx: &Context<Self>) -> gpui::Div {
        let about = !theme::adwaita();
        let typed = self.search.read(cx).text();
        let rows = match typed.trim().is_empty() {
            true => Page::all(about).iter().copied().map(Found::Page).collect(),
            false => find(typed, about),
        };
        let rows = rows.into_iter().enumerate().map(|(index, found)| self.draw_side_row(index, found, cx));
        let list = div()
            .id("settings-pages")
            .flex()
            .flex_1()
            .flex_col()
            .min_h_0()
            .gap(px(2.))
            .overflow_y_scroll()
            .role(Role::TabList)
            .children(rows);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(10.))
            .px(px(6.))
            .pt(px(2.))
            .pb(px(6.))
            .child(text_box(&self.search, true, window, cx))
            .child(list)
    }

    /// What is on the page, below its title.
    fn draw_content(&self, cx: &mut Context<Self>) -> gpui::Div {
        let inner = div().w_full().max_w(px(600.)).mx_auto().px(px(24.)).pt(px(12.)).pb(px(24.));
        let all = div()
            .id("settings")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(inner.child(self.draw_page(cx)));
        div().relative().flex_1().min_h_0().child(all).child(scroll_bar("settings-bar", &self.scroll))
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let plain = theme::adwaita();
        let side = self.draw_side(window, cx);
        let content = self.draw_content(cx);
        let root = div()
            .relative()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .key_context("Settings")
            .font_family(theme::font())
            .text_size(controls::text())
            .line_height(px(20.))
            .text_color(theme::label())
            .on_action(cx.listener(|view, _: &FindInPage, window, cx| {
                window.focus(&view.search.focus_handle(cx), cx);
            }))
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if matches!(key, "up" | "down") && view.focus.is_focused(window) {
                    view.turn_to(view.page.beside(key == "down", !plain), None, window, cx);
                }
            }));
        if plain {
            let bar = |id, title: &'static str, end| {
                let title = title.into();
                controls::flat_bar(Bar { id, title, start: Vec::new(), end, edges: (false, false) }, px(BAR), window, cx)
            };
            let close = controls::window_button("sheet-close", "xmark", "Close", float::close_sheet);
            return root
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .flex_col()
                        .w(px(SIDEBAR))
                        .h_full()
                        .rounded_l(px(15.))
                        .bg(theme::side())
                        .border_r_1()
                        .border_color(theme::shade())
                        .child(bar("settings-side-bar", crate::menus::settings(), Vec::new()))
                        .child(side),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .min_w_0()
                        .h_full()
                        .child(bar("settings-page-bar", self.page.title(), vec![close]))
                        .child(content),
                )
                .into_any_element();
        }
        let title = TitleBar::new().h(px(BAR)).bg(theme::side()).border_color(gpui::transparent_black());
        let title = controls::header(title, controls::WINDOW_BUTTONS, "Settings");
        let corners = gpui_component::window_corner_radii(window, cx);
        let name = div()
            .w_full()
            .max_w(px(600.))
            .mx_auto()
            .px(px(24.))
            .pt(px(16.))
            .pb(px(4.))
            .text_size(px(20.))
            .line_height(px(28.))
            .font_weight(FontWeight::BOLD)
            .child(self.page.title());
        root.flex_col()
            .bg(theme::side())
            .rounded_tl(corners.top_left)
            .rounded_tr(corners.top_right)
            .rounded_bl(corners.bottom_left)
            .rounded_br(corners.bottom_right)
            .on_action(|_: &CloseTab, window, _| window.remove_window())
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(cx.listener(|view, _: &Escape, window, cx| {
                if !Layer::of(window, cx).update(cx, |layer, cx| layer.escape(window, cx)) {
                    view.leave(window, cx);
                }
            }))
            .child(title)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().flex().flex_none().w(px(SIDEBAR)).child(side))
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_col()
                            .min_w_0()
                            .bg(theme::ground())
                            .rounded_br(corners.bottom_right)
                            .border_l_1()
                            .border_color(theme::separator())
                            .child(name)
                            .child(content),
                    ),
            )
            .child(Layer::of(window, cx))
            .into_any_element()
    }
}

/// What is in a dialog of GNOME, below its bar.
pub fn sheet_page(
    id: &'static str,
    context: &'static str,
    focus: &FocusHandle,
    scroll: &ScrollHandle,
    content: impl IntoElement,
) -> gpui::Div {
    let inner = div().w_full().max_w(px(560.)).mx_auto().px(px(12.)).py(px(24.)).child(content);
    let all = div().id(id).size_full().overflow_y_scroll().track_scroll(scroll).child(inner);
    div()
        .relative()
        .size_full()
        .track_focus(focus)
        .key_context(context)
        .font_family(theme::font())
        .text_size(controls::text())
        .line_height(px(20.))
        .text_color(theme::label())
        .child(all)
        .child(scroll_bar(id, scroll))
}
