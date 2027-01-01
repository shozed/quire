//! The Settings window: a sidebar with its pages, as in System Settings. All that is chosen in it holds
//! at once.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FocusHandle, FontWeight, Image, ImageFormat,
    KeyDownEvent, Pixels, Render, ScrollHandle, SharedString, TitlebarOptions, Window,
    WindowBounds, WindowOptions, canvas, div, img, point, prelude::*, px, size,
};
use native_gpui::tokens::{Appearance, SystemColor, system_color, system_font_family};
use native_gpui::{
    ColorWellStyle, ControlSize, Layer, MenuEntry, NativeHost, NativeSidebar, SidebarOptions,
    SurfaceAnchor, chrome_host, focus_gpui, native_anchor, native_button, native_color_well,
    native_popup, native_root, native_scroll_bars, native_segmented, native_switch, window_options,
};
use objc2::MainThreadOnly;
use objc2_app_kit::{
    NSImage, NSImageNameApplicationIcon, NSImageScaling, NSImageView, NSToolbar, NSWindow,
    NSWindowTitleVisibility, NSWindowToolbarStyle,
};
use objc2_foundation::ns_string;
use quire_core::Color;
use quire_core::date::DateFormat;
use quire_core::settings::Page;

use crate::bounce::Bounce;
use crate::icon_picker::{self, IconEvent, IconPicker, Kinds};
use crate::keys::{CloseTab, CloseWindow, Escape, FindInPage};
use crate::line::Face;
use crate::page::icon;
use crate::permissions::{self, Permissions};
use crate::prefs::{Fill, Opening, Prefs, TileStyle};
use crate::settings_sidebar::{self, SettingsSidebar, SidebarEvent};
use crate::shell::Shell;
use crate::shortcuts::{self, Shortcuts};
use crate::{prefs, theme, themes, updates};

const WIDTH: f32 = 725.;
/// Enough for all pages but Shortcuts and About, which scroll. On a small screen the window is lower.
const HEIGHT: f32 = 723.;
/// What is left free of a small screen, above and below the window together.
const MARGIN: f32 = 40.;
const SIDEBAR: f32 = settings_sidebar::WIDTH as f32;
/// All pop-up buttons are as wide.
const CHOICE: f32 = 220.;

const APPEARANCES: [Option<Appearance>; 3] =
    [None, Some(Appearance::Light), Some(Appearance::Dark)];

/// What the app is made with, and where that is from.
const PARTS: [(&str, &str, &str); 3] = [
    (
        "GPUI",
        "Draws the pages",
        "https://github.com/zed-industries/zed",
    ),
    (
        "NativeGPUI",
        "Brings in the controls of the Mac",
        "https://github.com/Cafekery/NativeGPUI",
    ),
    (
        "Sparkle",
        "Brings new versions",
        "https://github.com/sparkle-project/Sparkle",
    ),
];
/// How large the pictures of the testers are.
const PORTRAIT: f32 = 32.;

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
/// Tells the app's icon apart from the other native views of the window.
const ICON: u64 = u64::from_be_bytes(*b"quireapp");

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

pub struct SettingsView {
    pane: Page,
    /// Which row of the page was looked for.
    found: Option<usize>,
    /// The sidebar itself, and what is in it.
    frame: NativeSidebar,
    sidebar: Option<SettingsSidebar>,
    /// Font families, all and those for code.
    families: Vec<String>,
    mono: Vec<String>,
    icons: Option<IconPicker>,
    /// What was wrong with the theme that was to be imported.
    trouble: Option<SharedString>,
    /// The button that opens them.
    icon_places: [SurfaceAnchor; 2],
    permissions: Entity<Permissions>,
    shortcuts: Entity<Shortcuts>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    bounce: Bounce,
    /// Whether the row that was looked for is still to be brought into sight.
    seeks: Rc<Cell<bool>>,
}

/// Opens the window, or brings it to the front. Without a page to show, that is the first one, or the one
/// that is there.
pub fn open(pane: Option<Page>, cx: &mut App) {
    let there = cx
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<SettingsView>());
    if let Some(window) = there {
        let show =
            move |view: &mut SettingsView, window: &mut Window, cx: &mut Context<SettingsView>| {
                if let Some(pane) = pane {
                    view.show(pane, None, window, cx);
                }
                window.activate_window();
            };
        // What is chosen in the menu bar goes through the front window, which is busy until then.
        cx.defer(move |cx| {
            window.update(cx, show).ok();
        });
        return;
    }
    let pane = pane.unwrap_or(Page::General);
    let room = cx
        .primary_display()
        .map(|display| display.visible_bounds().size.height - px(MARGIN));
    let height = room.map_or(px(HEIGHT), |room| room.min(px(HEIGHT)));
    let bounds = Bounds::centered(None, size(px(WIDTH), height), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(pane.title().into()),
            appears_transparent: true,
            ..Default::default()
        }),
        is_resizable: false,
        is_minimizable: false,
        ..window_options()
    };
    let opened = cx.open_window(options, |window, cx| {
        window
            .observe_window_appearance(|window, _| window.refresh())
            .detach();
        cx.new(|cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let permissions = cx.new(|cx| Permissions::new(window, cx));
            cx.observe(&permissions, |_, _, cx| cx.notify()).detach();
            let shortcuts = cx.new(|_| Shortcuts::default());
            cx.observe(&shortcuts, |_, _, cx| cx.notify()).detach();
            let (frame, sidebar) = install_sidebar(pane, window, cx);
            SettingsView {
                pane,
                found: None,
                frame,
                sidebar,
                families: prefs::families(false, cx),
                mono: prefs::families(true, cx),
                icons: None,
                trouble: None,
                icon_places: std::array::from_fn(|_| SurfaceAnchor::new()),
                permissions,
                shortcuts,
                focus,
                scroll: ScrollHandle::new(),
                bounce: Bounce::default(),
                seeks: Rc::default(),
            }
        })
    });
    if let Err(error) = opened {
        eprintln!("could not open the settings: {error}");
    }
}

fn install_sidebar(
    pane: Page,
    window: &mut Window,
    cx: &mut Context<SettingsView>,
) -> (NativeSidebar, Option<SettingsSidebar>) {
    let own = chrome_host(window).window();
    if let Some(own) = &own {
        give_toolbar(own);
    }
    let options = SidebarOptions {
        thickness: px(SIDEBAR),
        min_thickness: px(SIDEBAR),
        toolbar: false,
        ..SidebarOptions::default()
    };
    let frame = NativeSidebar::install(window, cx, options);
    let tell = cx.listener(|view, event: &SidebarEvent, window, cx| match *event {
        SidebarEvent::Show(pane, found) => view.show(pane, found, window, cx),
        SidebarEvent::Left => focus_gpui(window),
    });
    let sidebar = own.and_then(|own| {
        SettingsSidebar::install(&own, pane, window, cx, move |event, window, cx| {
            tell(&event, window, cx)
        })
    });
    (frame, sidebar)
}

/// With nothing in it. It makes the title bar as high as that of other windows with a sidebar, and has
/// the title beside the sidebar.
fn give_toolbar(window: &NSWindow) {
    let toolbar =
        NSToolbar::initWithIdentifier(NSToolbar::alloc(window.mtm()), ns_string!("QuireSettings"));
    toolbar.setAllowsDisplayModeCustomization(false);
    window.setToolbarStyle(NSWindowToolbarStyle::Unified);
    window.setToolbar(Some(&toolbar));
    // GPUI hides it in a title bar that shines through.
    window.setTitleVisibility(NSWindowTitleVisibility::Visible);
}

/// The app's own icon, as in the Dock.
fn app_icon(side: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, window, cx| {
            let mask = window.content_mask().bounds;
            let host = NativeHost::get(window, cx);
            host.place(ICON, Layer::Above, bounds, mask, |mtm, _| {
                let view = NSImageView::new(mtm);
                view.setImage(
                    NSImage::imageNamed(unsafe { NSImageNameApplicationIcon }).as_deref(),
                );
                view.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
                view
            });
        },
    )
    .size(px(side))
}

/// Rows in a box of their own.
pub fn group(rows: Vec<AnyElement>) -> gpui::Div {
    let rows = rows.into_iter().enumerate().map(|(index, row)| {
        div()
            .when(index > 0, |line| {
                line.border_t_1().border_color(theme::separator())
            })
            .child(row)
    });
    div()
        .rounded(px(10.))
        .px(px(12.))
        .bg(theme::label().opacity(0.04))
        .children(rows)
}

/// The same under what they are about.
fn section(title: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .px(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(group(rows))
}

fn row(title: impl Into<SharedString>, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(40.))
        .child(div().flex_1().min_w_0().child(title.into()))
        .child(control)
}

impl SettingsView {
    /// Shows a page, and has the row stand out that was looked for.
    fn show(
        &mut self,
        pane: Page,
        found: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pane != pane {
            self.icons = None;
        }
        self.shortcuts
            .update(cx, |shortcuts, cx| shortcuts.stop(cx));
        (self.pane, self.found) = (pane, found);
        self.scroll.set_offset(Default::default());
        self.bounce = Bounce::default();
        self.seeks.set(found.is_some());
        if let Some(sidebar) = &self.sidebar {
            sidebar.show(pane);
        }
        window.set_window_title(pane.title());
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn draw_font(&self, face: Face) -> AnyElement {
        let (title, id, usual, all) = match face {
            Face::System => ("System", "font", "San Francisco", &self.families),
            Face::Serif => ("Serif", "serif-font", "New York", &self.families),
            Face::Mono => ("Mono", "mono-font", "Menlo", &self.mono),
        };
        let own = prefs::get().fonts[face as usize].clone();
        let mut names: Vec<Option<String>> = vec![None, None];
        names.extend(all.iter().filter(|name| **name != usual).cloned().map(Some));
        let chosen = own.and_then(|own| {
            names
                .iter()
                .position(|name| name.as_deref() == Some(own.as_ref()))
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
                prefs::change(cx, |prefs| {
                    prefs.fonts[face as usize] = font.map(Into::into)
                });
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
                let color = index
                    .checked_sub(2)
                    .and_then(|index| Color::ALL.get(index).copied());
                prefs::change(cx, |prefs| prefs.code = color);
            });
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

    fn draw_colors(&self) -> AnyElement {
        let changed = prefs::get().colors.iter().flatten().any(Option::is_some);
        let well = |color: Color, appearance: Appearance, side: usize| {
            let id = ("color", side * Color::ALL.len() + color as usize);
            native_color_well(id, theme::ink_in(color, appearance))
                .style(ColorWellStyle::Minimal)
                .supports_alpha(false)
                .on_change(move |own, _, cx| {
                    // AppKit has a field there for no colour, which leaves the system's.
                    let own = Some(*own).filter(|own| own.a > 0.);
                    prefs::change(cx, |prefs| prefs.colors[side][color as usize] = own);
                })
        };
        let small = |text: &'static str| {
            div()
                .text_size(px(11.))
                .text_color(theme::secondary())
                .child(text)
        };
        // The wells are as wide as the row, so what they are for stands above them.
        let sides =
            [("Light", Appearance::Light), ("Dark", Appearance::Dark)].map(|(name, appearance)| {
                let wells = Color::ALL.map(|color| {
                    let well = well(color, appearance, prefs::side(appearance));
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
        let reset = native_button("reset-colors", "Reset")
            .enabled(changed)
            .on_click(|_, _, cx| prefs::change(cx, |prefs| prefs.colors = Default::default()));
        div()
            .pb(px(10.))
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
        self.icons = icon_picker::open(
            &place,
            current,
            Kinds::Signs,
            window,
            cx,
            move |event, _, cx| {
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
            },
        );
    }

    fn draw_code_fill(&self) -> AnyElement {
        let own = prefs::get().code_fill;
        let place = match own {
            Fill::Usual => 0,
            Fill::Nothing => 1,
            Fill::Of(color) => color as usize + 3,
        };
        let first = [Fill::Usual, Fill::Nothing].map(|fill| MenuEntry::item(fill.label()));
        let colors = Color::ALL.map(|color| MenuEntry::item(color.label()).dot(theme::dot(color)));
        let popup = native_popup("code-fill", place)
            .entries(
                first
                    .into_iter()
                    .chain([MenuEntry::separator()])
                    .chain(colors),
            )
            .width(px(CHOICE))
            .on_change(|index, _, cx| prefs::change(cx, |prefs| prefs.code_fill = fill_at(*index)));
        row("Background", popup).into_any_element()
    }

    fn draw_themes(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let browse =
            native_button("themes-browse", "Browse…").on_click(|_, _, cx| cx.open_url(THEMES));
        let import = native_button("themes-import", "Import…")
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
        let button = native_button(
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
            .child(native_anchor(&self.icon_places[new as usize], button));
        row(new.title(), control).into_any_element()
    }

    fn draw_spelling() -> AnyElement {
        let switch = native_switch("spelling", prefs::get().spelling)
            .control_size(ControlSize::Small)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.spelling = *on));
        row("Check spelling while typing", switch).into_any_element()
    }

    fn draw_unused() -> AnyElement {
        let clean = native_button("unused", "Clean Up…").on_click(|_, _, cx| Shell::clean_up(cx));
        let what = div()
            .text_size(px(12.))
            .text_color(theme::secondary())
            .child("Moves files that nothing uses to the Bin");
        let words = div()
            .flex_1()
            .min_w_0()
            .child("Unused Attachments")
            .child(what);
        div()
            .flex()
            .items_center()
            .gap_3()
            .py(px(6.))
            .child(words)
            .child(clean)
            .into_any_element()
    }

    fn draw_updates() -> Vec<AnyElement> {
        let (there, checks) = (updates::are_there(), updates::checks());
        let now = native_button("updates-now", "Check Now")
            .enabled(there)
            .on_click(|_, _, _| updates::check());
        let check = native_switch("updates-check", checks)
            .control_size(ControlSize::Small)
            .enabled(there)
            .on_change(|on, window, _| {
                updates::set_checks(*on);
                window.refresh();
            });
        let open = native_switch("updates-open", checks && prefs::get().updates.on_open)
            .control_size(ControlSize::Small)
            .enabled(checks)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.updates.on_open = *on));
        let install = native_switch("updates-install", checks && updates::installs())
            .control_size(ControlSize::Small)
            .enabled(checks)
            .on_change(|on, window, _| {
                updates::set_installs(*on);
                window.refresh();
            });
        vec![
            row(format!("Quire {}", updates::VERSION), now).into_any_element(),
            row("Check for updates automatically", check).into_any_element(),
            row("Also check each time Quire is opened", open).into_any_element(),
            row("Install updates automatically", install).into_any_element(),
        ]
    }

    /// What the sidebar has above the pages.
    fn draw_places() -> Vec<AnyElement> {
        let tiles = prefs::get().tiles;
        let home = native_switch("show-home", tiles.home)
            .control_size(ControlSize::Small)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.home = *on));
        let calendar = native_switch("show-calendar", tiles.calendar)
            .control_size(ControlSize::Small)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.calendar = *on));
        let tasks = native_switch("show-tasks", tiles.tasks)
            .control_size(ControlSize::Small)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.tasks = *on));
        vec![
            row("Home", home).into_any_element(),
            row("Calendar", calendar).into_any_element(),
            row("Tasks", tasks).into_any_element(),
        ]
    }

    /// What the sidebar has large buttons for, and how they look.
    fn draw_tiles() -> Vec<AnyElement> {
        let tiles = prefs::get().tiles;
        let overviews = native_switch("large-overviews", tiles.has_large())
            .control_size(ControlSize::Small)
            .enabled(tiles.has_any())
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.overviews = *on));
        let favorites = native_switch("large-favourites", tiles.favorites)
            .control_size(ControlSize::Small)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.favorites = *on));
        let place = TileStyle::ALL.iter().position(|one| *one == tiles.style);
        let style = native_segmented("large-style", place.unwrap_or(0))
            .segments(TileStyle::ALL.map(TileStyle::label))
            .on_change(|index, _, cx| {
                let style = TileStyle::ALL.get(*index).copied().unwrap_or_default();
                prefs::change(cx, |prefs| prefs.tiles.style = style);
            });
        vec![
            row("Large buttons for Home, Calendar and Tasks", overviews).into_any_element(),
            row("Large buttons for Favourites", favorites).into_any_element(),
            row("Style of large buttons", style).into_any_element(),
        ]
    }

    /// What is said in the sidebar beside the names.
    fn draw_details() -> Vec<AnyElement> {
        let tiles = prefs::get().tiles;
        let counts = native_switch("large-counts", tiles.counts)
            .control_size(ControlSize::Small)
            .enabled(tiles.has_large() || tiles.favorites || tiles.details)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.counts = *on));
        let next = native_switch("large-next", tiles.next)
            .control_size(ControlSize::Small)
            .enabled(tiles.home && (tiles.has_large() || tiles.details))
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.next = *on));
        let details = native_switch("row-details", tiles.details)
            .control_size(ControlSize::Small)
            .on_change(|on, _, cx| prefs::change(cx, |prefs| prefs.tiles.details = *on));
        vec![
            row("Show details without large buttons too", details).into_any_element(),
            row("Numbers", counts).into_any_element(),
            row("Next event on Home", next).into_any_element(),
        ]
    }

    fn draw_look() -> AnyElement {
        let own = prefs::get().appearance;
        let place = APPEARANCES.iter().position(|one| *one == own).unwrap_or(0);
        let look = native_segmented("appearance", place)
            .segments(["System", "Light", "Dark"])
            .on_change(|index, _, cx| {
                let appearance = APPEARANCES.get(*index).copied().flatten();
                prefs::change(cx, |prefs| prefs.appearance = appearance);
            });
        row("Look", look).into_any_element()
    }

    /// How days are written, each shown with one that cannot be taken for a month.
    fn draw_dates() -> AnyElement {
        let own = prefs::get().dates;
        let place = DateFormat::ALL.iter().position(|one| *one == own);
        let entries = DateFormat::ALL.map(|format| MenuEntry::item(format.sample()));
        let popup = native_popup("date-format", place.unwrap_or(0))
            .entries(entries)
            .width(px(CHOICE))
            .on_change(|index, _, cx| {
                let format = DateFormat::ALL.get(*index).copied().unwrap_or_default();
                prefs::change(cx, |prefs| prefs.dates = format);
            });
        row("Date format", popup).into_any_element()
    }

    /// What there is to see in a new window.
    fn draw_opening() -> AnyElement {
        let own = prefs::get().opening;
        let place = Opening::ALL.iter().position(|one| *one == own);
        let entries = Opening::ALL.map(|opening| MenuEntry::item(opening.label()));
        let popup = native_popup("opening", place.unwrap_or(0))
            .entries(entries)
            .width(px(CHOICE))
            .on_change(|index, _, cx| {
                let opening = Opening::ALL.get(*index).copied().unwrap_or_default();
                prefs::change(cx, |prefs| prefs.opening = opening);
            });
        row("Quire opens with", popup).into_any_element()
    }

    /// Has the row stand out that was looked for. `before` is how many rows are above these.
    fn mark(&self, before: usize, rows: Vec<AnyElement>) -> Vec<AnyElement> {
        let mark = |(index, row): (usize, AnyElement)| {
            if self.found != Some(before + index) {
                return row;
            }
            let shade = system_color(SystemColor::ControlAccent).opacity(0.16);
            div()
                .relative()
                .mx(px(-8.))
                .px(px(8.))
                .rounded(px(7.))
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

    fn draw_about(&self) -> AnyElement {
        let line = |face: Option<AnyElement>,
                    name: &'static str,
                    what: &'static str,
                    does: &'static str,
                    place: &'static str| {
            let button = native_button(name, does).on_click(move |_, _, cx| cx.open_url(place));
            let what = div()
                .text_size(px(12.))
                .text_color(theme::secondary())
                .child(what);
            div()
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(48.))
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
            .text_size(px(26.))
            .font_weight(FontWeight::BOLD)
            .child("Quire");
        let version = format!("Version {}", updates::VERSION);
        let about = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(app_icon(96.))
            .child(name)
            .child(div().text_color(theme::secondary()).child(version))
            .child(
                div()
                    .pt(px(4.))
                    .child(concat!(env!("CARGO_PKG_DESCRIPTION"), ".")),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(about)
            .child(section("Made By", self.mark(0, maker)))
            .child(section("Made With", self.mark(1, parts.into())))
            .child(section(
                "Early Testers",
                self.mark(1 + PARTS.len(), testers),
            ))
            .into_any_element()
    }

    fn draw_pane(&self, cx: &Context<Self>) -> AnyElement {
        let sections = match self.pane {
            Page::General => {
                let rows = vec![Self::draw_look(), Self::draw_dates(), Self::draw_opening()];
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
                section("Writing", self.mark(2, vec![Self::draw_spelling()])).into_any_element(),
                section("Attachments", self.mark(3, vec![Self::draw_unused()])).into_any_element(),
            ],
            Page::Sidebar => vec![
                section("Show in Sidebar", self.mark(0, Self::draw_places())).into_any_element(),
                section("Large Buttons", self.mark(3, Self::draw_tiles())).into_any_element(),
                section("Details", self.mark(6, Self::draw_details())).into_any_element(),
            ],
            Page::Fonts => {
                let fonts =
                    [Face::System, Face::Serif, Face::Mono].map(|face| self.draw_font(face));
                vec![section("Fonts of Pages", self.mark(0, fonts.into())).into_any_element()]
            }
            Page::Colors => vec![
                group(self.mark(0, vec![self.draw_colors()])).into_any_element(),
                section(
                    "Inline Code",
                    self.mark(1, vec![self.draw_code(), self.draw_code_fill()]),
                )
                .into_any_element(),
                section("Colour Theme", self.mark(3, self.draw_themes(cx))).into_any_element(),
            ],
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
            Page::Updates => vec![group(self.mark(0, Self::draw_updates())).into_any_element()],
            Page::About => vec![self.draw_about()],
        };
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .pb(px(20.))
            .children(sections)
            .into_any_element()
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stretch = self
            .bounce
            .stretch(self.scroll.bounds().size.height, window);
        // The sidebar and the title bar lie over what is drawn here.
        let covered = self.frame.metrics();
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
                .on_action(cx.listener(|view, _: &FindInPage, _, _| {
                    if let Some(sidebar) = &view.sidebar {
                        sidebar.search();
                    }
                }))
                .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, _| {
                    let key = event.keystroke.key.as_str();
                    if let (Some(sidebar), "up" | "down") = (&view.sidebar, key) {
                        sidebar.walk(key == "down");
                    }
                }))
                .pl(covered.left)
                .pt(covered.top)
                .child(
                    div()
                        .id("pane")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.scroll)
                        .on_scroll_wheel(cx.listener(|view, event, _, cx| {
                            if view.bounce.wheel(event, &view.scroll) {
                                cx.notify();
                            }
                        }))
                        .px(px(20.))
                        .pt(px(4.))
                        .child(div().relative().top(stretch).child(self.draw_pane(cx))),
                )
                .child(
                    div()
                        .absolute()
                        .top(covered.top)
                        .left(covered.left)
                        .right_0()
                        .bottom_0()
                        .child(native_scroll_bars("pane-bars").vertical(&self.scroll)),
                ),
        )
    }
}
