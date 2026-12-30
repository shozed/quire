//! Colours and symbols, all from the theme of the desktop, so that light, dark and the accent just work:
//! those of GNOME, of Plasma, or of whatever else there is, as `native_theme_gpui` finds them.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use gpui::{
    div, img, point, px, rgb, svg, AnyElement, App, BoxShadow, FontWeight, Global, Hsla, Image,
    ImageFormat, IntoElement, ParentElement, Pixels, SharedString, Styled, Window,
};
use native_theme_gpui::icons::{ThemeIcons, WidgetIcons};
use native_theme_gpui::native_theme::{
    detect, Color as Shade, Contrast, CornerRadius, DialogButtonOrder, Paint, Preset,
    ResolvedTheme, Scheme, Theme, WidgetState,
};
use native_theme_gpui::{to_hsla, ThemeSubscription};
use quire_core::icon::Symbol;
use quire_core::Color;

use crate::glyphs;
use crate::prefs::{self, Fill};

pub const BODY: Pixels = px(15.);
/// What may not be as it was meant.
pub const CAUTION: SystemColor = SystemColor::Caution;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

/// The colours that symbols and texts have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemColor {
    Label,
    SecondaryLabel,
    TertiaryLabel,
    ControlAccent,
    /// On something in the accent colour.
    OnAccent,
    /// What may not be as it was meant.
    Caution,
}

/// What the app takes from the theme. Much is drawn where there is no `App` to ask for it, such as while text
/// is laid out, so it is kept beside that.
pub struct Look {
    dark: bool,
    /// Whether it is that of GNOME, whose apps are laid out in a way of their own.
    adwaita: bool,
    label: Hsla,
    secondary: Hsla,
    tertiary: Hsla,
    disabled: Hsla,
    separator: Hsla,
    paper: Hsla,
    bar: Hsla,
    side: Hsla,
    /// The same while another window has the keys.
    side_behind: Hsla,
    /// Between what is beside the pages and them, and between the rows of a box.
    shade: Hsla,
    /// Behind a dialog, and over what is behind that.
    ground: Hsla,
    dim: Hsla,
    raised: Hsla,
    accent: Hsla,
    on_accent: Hsla,
    accent_text: Hsla,
    alarm: Hsla,
    field: Hsla,
    stroke: Hsla,
    card: Hsla,
    side_chosen: Hsla,
    pub side_chosen_ink: Hsla,
    corner: Pixels,
    overlay_corner: Pixels,
    font: SharedString,
    mono: SharedString,
    pub menu: MenuLook,
    /// Whether the button that does it is at the left of the one that does not.
    pub verb_first: bool,
}

/// How rows of menus look.
#[derive(Clone)]
pub struct MenuLook {
    pub row_corner: Pixels,
    pub row_x: Pixels,
    pub row_height: Pixels,
    pub padding: Pixels,
    pub chosen: Hsla,
    pub chosen_ink: Hsla,
    pub key_ink: Hsla,
}

/// The first of these that has a colour at all.
fn fill(paints: &[&Paint]) -> Option<Hsla> {
    paints
        .iter()
        .find_map(|paint| paint.fallback_color())
        .map(to_hsla)
        .filter(|color| color.a > 0.)
}

fn radius(corner: CornerRadius, otherwise: f32) -> Pixels {
    px(match corner {
        CornerRadius::None => 0.,
        CornerRadius::Uniform(radius) => radius,
        CornerRadius::PerCorner { top_left, .. } => top_left,
        _ => otherwise,
    })
}

impl Look {
    fn of(theme: &ResolvedTheme) -> Self {
        let colors = &theme.colors;
        let (window, view) = (&colors.window, &colors.view);
        let first = |shades: &[Option<Shade>], otherwise: Hsla| {
            shades
                .iter()
                .flatten()
                .next()
                .copied()
                .map_or(otherwise, to_hsla)
        };
        let dark = theme.is_dark();
        let (black, white) = (gpui::black(), gpui::white());
        let label = first(
            &[view.foreground, window.foreground],
            if dark { white } else { black },
        );
        let paper = first(
            &[view.background, window.background],
            if dark { black } else { white },
        );
        let ground = first(&[window.background], paper);
        let accent = to_hsla(colors.accent.fill);
        let metrics = &theme.layout;

        let menu = &theme.menu;
        let row = menu.item(WidgetState::NONE);
        let chosen = menu.item(WidgetState::HOVER);
        // Rows are as tall as their text and what is around it, but no lower than can be hit.
        let text = menu.item_label(WidgetState::NONE).line_height;
        let height =
            (text + row.padding.top + row.padding.bottom).max(row.min_size[1].unwrap_or(0.));
        let side = &theme.sidebar;
        let side_chosen = fill(&[&side.item(WidgetState::SELECTED).fill]);
        // Those of GNOME are plain, where the theme says that they are as strong as in its lists.
        let plain = side_chosen.is_none() || theme.preset == Preset::Adwaita;
        let side_chosen = side_chosen.filter(|_| !plain).unwrap_or(label.opacity(0.1));
        let font = native_theme_gpui::font_family(&theme.typography.body.family);
        let faint = first(
            &[view.foreground_muted, window.foreground_muted],
            label.opacity(0.65),
        );
        let raised = first(&[colors.popover.background, view.background], paper);
        let side_fill = first(&[colors.sidebar.background], ground);
        let separator = first(&[window.divider, window.border], label.opacity(0.15));
        let look = Self {
            dark,
            adwaita: theme.preset == Preset::Adwaita,
            label,
            secondary: faint,
            tertiary: label.opacity(0.42),
            disabled: to_hsla(colors.disabled_text),
            separator,
            paper,
            bar: first(&[colors.header.background], ground),
            side: side_fill,
            side_behind: side_fill,
            shade: separator,
            ground,
            dim: black.opacity(0.35),
            raised,
            accent,
            on_accent: to_hsla(colors.accent.foreground),
            accent_text: first(&[colors.accent.standalone], accent),
            alarm: first(&[colors.error.standalone], to_hsla(colors.error.fill)),
            field: fill(&[&theme.input.field(WidgetState::NONE).fill]).unwrap_or(paper),
            stroke: label.opacity(if dark { 0.18 } else { 0.16 }),
            side_chosen,
            side_chosen_ink: if plain {
                label
            } else {
                to_hsla(side.item_label(WidgetState::SELECTED).color)
            },
            card: first(&[colors.card.background], raised),
            corner: px(metrics.corner_radius.min(8.)),
            overlay_corner: px(metrics.corner_radius_lg.clamp(metrics.corner_radius, 14.)),
            font: font.clone(),
            // The same for both is what it falls back to.
            mono: match native_theme_gpui::font_family(&theme.typography.monospace.family) {
                mono if mono == font => crate::linux::mono(),
                mono => mono,
            },
            menu: MenuLook {
                row_corner: radius(row.corners.radius, metrics.corner_radius),
                row_x: px(row.padding.left.clamp(6., 14.)),
                row_height: px(height.clamp(28., 34.)),
                padding: px(menu.panel(WidgetState::NONE).padding.top.clamp(4., 8.)),
                chosen: fill(&[&chosen.fill]).unwrap_or(label.opacity(0.1)),
                chosen_ink: to_hsla(menu.item_label(WidgetState::HOVER).color),
                key_ink: faint,
            },
            verb_first: theme.dialog.button_order == Some(DialogButtonOrder::PrimaryLeft),
        };
        // With more contrast the theme knows better.
        if look.adwaita && theme.context.contrast == Contrast::Normal {
            look.like_libadwaita()
        } else {
            look
        }
    }

    /// With the colours and measures that are in the style sheet of libadwaita.
    fn like_libadwaita(self) -> Self {
        let dark = self.dark;
        let pick =
            |light: u32, night: u32| -> Hsla { rgb(if dark { night } else { light }).into() };
        let ink: Hsla = rgb(0x000006).into();
        let label = if dark {
            gpui::white()
        } else {
            ink.opacity(0.8)
        };
        let faint = label.opacity(0.55);
        let ground = pick(0xfafafb, 0x222226);
        let raised = pick(0xffffff, 0x36363a);
        Self {
            label,
            secondary: faint,
            tertiary: label.opacity(0.4),
            disabled: label.opacity(0.35),
            separator: label.opacity(0.15),
            paper: pick(0xffffff, 0x1d1d20),
            bar: pick(0xffffff, 0x2e2e32),
            side: pick(0xebebed, 0x2e2e32),
            side_behind: pick(0xf2f2f4, 0x28282c),
            shade: ink.opacity(if dark { 0.36 } else { 0.07 }),
            ground,
            dim: ink.opacity(if dark { 0.5 } else { 0.14 }),
            raised,
            field: label.opacity(0.1),
            stroke: label.opacity(0.15),
            side_chosen: label.opacity(0.1),
            side_chosen_ink: label,
            card: if dark {
                gpui::white().opacity(0.08)
            } else {
                gpui::white()
            },
            corner: px(9.),
            overlay_corner: px(15.),
            menu: MenuLook {
                row_corner: px(9.),
                row_x: px(12.),
                row_height: px(32.),
                padding: px(6.),
                chosen: label.opacity(0.1),
                chosen_ink: label,
                key_ink: faint,
            },
            ..self
        }
    }
}

impl Look {
    /// Behind a row beside the pages: as it is, with the pointer over it, and pressed.
    pub fn side_row(&self, chosen: bool) -> (Hsla, Hsla, Hsla) {
        if chosen {
            let more = self.side_chosen;
            (
                more,
                more.blend(self.label.opacity(0.04)),
                more.blend(self.label.opacity(0.08)),
            )
        } else {
            (gpui::transparent_black(), hover(), pressed())
        }
    }
}

thread_local! {
    static LOOK: RefCell<Rc<Look>> = RefCell::new(Rc::new(Look::of(&Theme::preset(Preset::Adwaita).resolve_current())));
}

pub fn look() -> Rc<Look> {
    LOOK.with_borrow(Rc::clone)
}

// ---------------------------------------------------------------- the theme of the desktop

struct Desktop {
    theme: Theme,
    icons: WidgetIcons,
}

impl Global for Desktop {}

/// Reads the theme. To be called before anything else here, and once the widgets are there.
pub fn init(icons: WidgetIcons, cx: &mut App) {
    icons.install(cx);
    cx.set_global(Desktop {
        theme: Theme::from_system_or_default(),
        icons,
    });
}

/// Puts the theme on, light or dark as was chosen, or as the desktop is.
pub fn dress(appearance: Option<Appearance>, cx: &mut App) {
    // There is none in tests.
    let Some(desktop) = cx.try_global::<Desktop>() else {
        return;
    };
    let (theme, icons) = (desktop.theme.clone(), desktop.icons.clone());
    let now = theme.context().clone();
    let light = theme.resolve(&now.clone().with_scheme(Scheme::Light));
    let dark = theme.resolve(&now.clone().with_scheme(Scheme::Dark));
    let is_dark = match appearance {
        Some(appearance) => appearance == Appearance::Dark,
        None => now.scheme == Scheme::Dark,
    };
    // Both are known to the widgets then, and that which came last is shown.
    let (shown, other) = if is_dark {
        (&dark, &light)
    } else {
        (&light, &dark)
    };
    for theme in [other, shown] {
        if let Err(error) = native_theme_gpui::apply(theme, cx) {
            eprintln!("the theme of the desktop could not be put on: {error}");
        }
    }
    let (in_light, in_dark) = (light.icons.theme.as_deref(), dark.icons.theme.as_deref());
    icons.set_theme_icons(ThemeIcons::new(shown.icons.set, in_light, in_dark), cx);
    glyphs::set_theme(shown.icons.theme.as_deref());
    glyphs::set_strong(shown.preset == Preset::Adwaita);
    LOOK.set(Rc::new(Look::of(shown)));
    if adwaita() {
        cx.global_mut::<gpui_component::Theme>().window_radius = px(15.);
    }
    cx.refresh_windows();
}

/// Has the app change with the desktop for as long as this is kept. Not every desktop tells of changes.
pub fn follow(window: &mut Window, cx: &mut App) -> Option<ThemeSubscription> {
    let watching = native_theme_gpui::on_theme_change(window, cx, |_, _, cx| {
        detect::invalidate_caches();
        if let Ok(theme) = Theme::from_system() {
            cx.global_mut::<Desktop>().theme = theme;
            dress(prefs::get().appearance, cx);
        }
    });
    watching.ok()
}

// ---------------------------------------------------------------- colours

pub fn is_dark() -> bool {
    look().dark
}

/// Whether the app is to be laid out as those of GNOME are.
pub fn adwaita() -> bool {
    look().adwaita
}

/// The family of the system, and its family for code.
pub fn font() -> SharedString {
    look().font.clone()
}

pub fn mono() -> SharedString {
    look().mono.clone()
}

pub fn serif() -> SharedString {
    crate::linux::serif()
}

/// The family for emoji, where it has to be said.
pub fn emoji() -> Option<SharedString> {
    Some(crate::linux::emoji())
}

/// Around small things, such as a row that the pointer is over.
pub fn corner() -> Pixels {
    look().corner
}

/// Around what is set into a page, such as a picture or a block of code.
pub fn block_corner() -> Pixels {
    corner()
}

/// Around what floats over one, and cards.
pub fn overlay_corner() -> Pixels {
    look().overlay_corner
}

/// Whether the app is light or dark now, whatever that comes from.
fn appearance() -> Appearance {
    if is_dark() {
        Appearance::Dark
    } else {
        Appearance::Light
    }
}

pub fn system_color(color: SystemColor) -> Hsla {
    let look = look();
    match color {
        SystemColor::Label => look.label,
        SystemColor::SecondaryLabel => look.secondary,
        SystemColor::TertiaryLabel => look.tertiary,
        SystemColor::ControlAccent => look.accent,
        SystemColor::OnAccent => look.on_accent,
        SystemColor::Caution => system(Color::Yellow, appearance()),
    }
}

/// Text on the accent colour.
pub fn on_accent() -> Hsla {
    look().on_accent
}

pub fn label() -> Hsla {
    look().label
}

pub fn secondary() -> Hsla {
    look().secondary
}

pub fn tertiary() -> Hsla {
    look().tertiary
}

/// What cannot be used now.
pub fn disabled() -> Hsla {
    look().disabled
}

pub fn separator() -> Hsla {
    look().separator
}

/// What a page is written on.
pub fn paper() -> Hsla {
    look().paper
}

/// Of the bar at the top of a window.
pub fn bar() -> Hsla {
    look().bar
}

/// Of what is beside the pages.
pub fn side() -> Hsla {
    look().side
}

/// The same in a window that has the keys, or has not.
pub fn side_in(window: &Window) -> Hsla {
    let look = look();
    if window.is_window_active() {
        look.side
    } else {
        look.side_behind
    }
}

/// Between the rows of a box, and beside the pages.
pub fn shade() -> Hsla {
    look().shade
}

/// What a dialog is on.
pub fn ground() -> Hsla {
    look().ground
}

/// Over what is behind a dialog.
pub fn dim() -> Hsla {
    look().dim
}

/// Around a box in a page or a dialog, and around a chosen part of a switch.
pub fn card_shadow() -> Vec<BoxShadow> {
    vec![
        shadow(0., 0., 1., 0.03),
        shadow(1., 3., 1., 0.07),
        shadow(2., 6., 2., 0.03),
    ]
}

/// Around what floats over a page.
pub fn float_shadow() -> Vec<BoxShadow> {
    vec![
        shadow(0., 0., 1., 0.05),
        shadow(1., 5., 1., 0.09),
        shadow(2., 14., 3., 0.05),
    ]
}

/// Around what has the keys, on GNOME.
pub fn focus_ring() -> BoxShadow {
    BoxShadow {
        color: accent().opacity(0.5),
        ..shadow(0., 0., 3., 1.)
    }
}

fn shadow(down: f32, blur: f32, spread: f32, strength: f32) -> BoxShadow {
    BoxShadow {
        color: gpui::black().opacity(strength),
        offset: point(px(0.), px(down)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: false,
    }
}

/// What lies over a page, which is a little lighter than it in the dark.
pub fn raised() -> Hsla {
    look().raised
}

/// Where something can be typed.
pub fn field() -> Hsla {
    look().field
}

/// Around fields, buttons and what floats.
pub fn stroke() -> Hsla {
    look().stroke
}

/// Behind settings that belong together.
pub fn card() -> Hsla {
    look().card
}

/// Has it on one of its own, for which it needs a border.
pub fn on_card<E: Styled>(it: E) -> E {
    match adwaita() {
        true => it.bg(card()).shadow(card_shadow()),
        false => it.bg(card()).border_color(separator()),
    }
}

pub fn accent() -> Hsla {
    look().accent
}

/// Text and links in the accent colour, which are a little darker or lighter than what is filled with it.
pub fn accent_text() -> Hsla {
    look().accent_text
}

/// Behind chosen text. The text keeps its colours, so it must be seen through.
pub fn selection() -> Hsla {
    accent().opacity(0.32)
}

/// Behind code within a line, if there is to be anything.
pub fn code_fill() -> Option<Hsla> {
    match prefs::get().code_fill {
        Fill::Usual => Some(inset()),
        Fill::Nothing => None,
        Fill::Of(color) => Some(wash(color)),
    }
}

/// Behind what the pointer is over.
pub fn hover() -> Hsla {
    label().opacity(0.07)
}

/// Behind what is pressed, or chosen without being where the keys go.
pub fn pressed() -> Hsla {
    label().opacity(0.12)
}

/// Where something is given another name right in its place: a text box as the others, but no higher than
/// what is around it.
pub fn name_box() -> gpui::Div {
    let shape = div()
        .relative()
        .flex()
        .items_center()
        .h(px(24.))
        .rounded(corner());
    let shape = match adwaita() {
        true => shape
            .border_2()
            .px(px(1.))
            .border_color(accent().opacity(0.5)),
        false => shape.border_1().px(px(2.)).border_color(accent()),
    };
    // What is under a field on GNOME is only a tint, and there may be other names behind it.
    shape.bg(paper().blend(field())).text_color(label())
}

/// Behind code, callouts and other blocks set apart from the text.
pub fn inset() -> Hsla {
    label().opacity(0.05)
}

pub fn alarm() -> Hsla {
    look().alarm
}

/// What a colour is unless another was chosen for it in the settings: near to those of GNOME, which in the
/// dark are lighter.
fn system(color: Color, appearance: Appearance) -> Hsla {
    let (light, dark) = shades(color);
    rgb(match appearance {
        Appearance::Light => light,
        Appearance::Dark => dark,
    })
    .into()
}

/// For what has white text on it. In the dark, the usual one would be too bright for that.
pub fn deep(color: Color) -> Hsla {
    prefs::color(color, appearance()).unwrap_or_else(|| system(color, Appearance::Light))
}

/// What is usual where the app is light and where it is dark.
fn shades(color: Color) -> (u32, u32) {
    match color {
        Color::Gray => (0x6f8396, 0xa4b4c4),
        Color::Brown => (0x865e3c, 0xcdab8f),
        Color::Orange => (0xc64600, 0xffa348),
        Color::Yellow => (0xae7b00, 0xf5c211),
        Color::Green => (0x1f8a4c, 0x57e389),
        Color::Blue => (0x1c71d8, 0x78aeed),
        Color::Purple => (0x9141ac, 0xdc8add),
        Color::Pink => (0xc2508a, 0xf08fc0),
        Color::Red => (0xc01c28, 0xff7b7f),
    }
}

pub fn ink(color: Color) -> Hsla {
    ink_in(color, appearance())
}

/// The same as it is in light or in dark, whichever of them there is now.
pub fn ink_in(color: Color, appearance: Appearance) -> Hsla {
    prefs::color(color, appearance).unwrap_or_else(|| system(color, appearance))
}

/// The same for menus.
pub fn dot(color: Color) -> Hsla {
    ink(color)
}

pub fn wash(color: Color) -> Hsla {
    ink(color).opacity(0.18)
}

// ---------------------------------------------------------------- symbols

/// A symbol in one of the colours that people can change.
pub fn symbol_inked(name: &str, size: Pixels, color: Color) -> AnyElement {
    symbol_in(name, size, ink(color))
}

/// A symbol on something in the accent colour.
pub fn symbol_white(name: &str, size: Pixels) -> AnyElement {
    symbol(name, size, SystemColor::OnAccent)
}

pub fn symbol(name: &str, size: Pixels, color: SystemColor) -> AnyElement {
    symbol_in(name, size, system_color(color))
}

/// A symbol as tall as a line of text of `size`. One that there is not leaves its place empty.
pub fn symbol_in(name: &str, size: Pixels, color: Hsla) -> AnyElement {
    drawn(glyphs::button_path(name), size, color)
}

/// A symbol that was chosen for a page, which is the same on all desktops.
pub fn symbol_chosen(name: &str, size: Pixels, color: Hsla) -> AnyElement {
    drawn(glyphs::path(name).map(glyphs::strong), size, color)
}

fn drawn(path: Option<SharedString>, size: Pixels, color: Hsla) -> AnyElement {
    match path {
        Some(path) => svg()
            .path(path)
            .size(size)
            .flex_none()
            .text_color(color)
            .into_any_element(),
        None => div().size(size).flex_none().into_any_element(),
    }
}

/// Text beside a symbol, or in a small box. That of other systems has to be moved to be in the middle.
pub fn level(text: impl IntoElement) -> gpui::Div {
    div().child(text)
}

pub fn symbol_weighted(name: &str, size: Pixels, _: FontWeight, color: SystemColor) -> AnyElement {
    // The icons have a single weight.
    symbol(name, size, color)
}

/// A ticked box in one of the colours that people can change.
pub fn tick_box_inked(color: Color) -> AnyElement {
    ticked(true, ink(color))
}

/// What a task in a page has before it, and one in a list, which can be in a colour of its own.
pub fn todo_tick(on: bool) -> AnyElement {
    tick_box(on)
}

pub fn task_tick(on: bool, color: Color) -> AnyElement {
    if on {
        tick_box_inked(color)
    } else {
        tick_box(false)
    }
}

/// A box to tick. A table has too many for each to be a control of its own.
pub fn tick_box(on: bool) -> AnyElement {
    ticked(on, accent())
}

fn ticked(on: bool, fill: Hsla) -> AnyElement {
    let (side, corner) = if adwaita() {
        (px(20.), px(6.))
    } else {
        (px(18.), corner().min(px(5.)))
    };
    let shape = div()
        .size(side)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(corner);
    if !on && adwaita() {
        return shape
            .border_2()
            .border_color(label().opacity(0.15))
            .into_any_element();
    }
    if !on {
        return shape
            .border_1()
            .border_color(label().opacity(0.4))
            .bg(field())
            .into_any_element();
    }
    shape
        .bg(fill)
        .child(symbol_in("checkmark", side * 0.72, on_accent()))
        .into_any_element()
}

/// A symbol that was chosen for an icon, in a square of `size`.
pub fn icon(symbol: Symbol, size: Pixels) -> AnyElement {
    let color = symbol.color.map_or_else(label, ink);
    let path = glyphs::path(symbol.name).or_else(|| glyphs::path("questionmark.square.dashed"));
    // About as large as an emoji there.
    div()
        .size(size)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .child(drawn(path, size * 0.88, color))
        .into_any_element()
}

/// The app's own icon.
pub fn emblem(size: Pixels) -> AnyElement {
    static ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../assets/quire.png").to_vec(),
        ))
    });
    img(ICON.clone()).size(size).flex_none().into_any_element()
}
