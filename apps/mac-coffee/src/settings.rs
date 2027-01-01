//! The settings, in a window of their own.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

use block2::RcBlock;
use coffee::*;
use coffee_settings::{Page, Row, Section, Settings, tint};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSFontManager};
use quire_core::Color as Ink;
use quire_core::date::DateFormat;
use quire_core::keybinds::{self, Chooser, IMPORTS, Key};
use quire_core::kitty::Scheme;
use quire_core::unused::Unused;

use crate::prefs::{self, Fill, Prefs, TileStyle};
use crate::shell::{self, SYSTEM};

#[derive(Default)]
struct State {
    chooser: Chooser,
    unused: Option<Result<Unused, String>>,
    looking: bool,
}

thread_local! {
    static STATE: Cell<Option<Entity<State>>> = const { Cell::new(None) };
    /// What listens for keys while some are chosen.
    static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
}

const SITE: &str = "https://github.com/shozed/quire";
const COFFEE: &str = "https://instant.coffee";

/// Opens the settings, on a page if one is named.
pub fn show(page: Option<&str>, cx: &mut Cx) {
    let state = STATE.get().unwrap_or_else(|| cx.new(State::default()));
    STATE.set(Some(state));
    let settings = Settings::new("Settings")
        .page(Page::new("general", "General", "gearshape.fill", tint::GRAY, &state, |_, _| general()))
        .page(Page::new("sidebar", "Sidebar", "sidebar.left", tint::BLUE, &state, |_, _| sidebar()))
        .page(Page::new("looks", "Fonts & Colours", "paintpalette.fill", tint::PINK, &state, |_, _| looks()))
        .page(Page::new("keys", "Keybinds", "keyboard.fill", tint::INDIGO, &state, keys))
        .page(Page::new("pages", "Pages", "folder.fill", tint::TEAL, &state, folder))
        .gap()
        .page(Page::new("about", "About", "info.circle.fill", tint::GRAY, &state, |_, _| about()))
        .on_page(&state, |state: &mut State, _, _| state.stop());
    match page {
        Some(page) => settings.show_page(page, cx),
        None => settings.show(cx),
    };
}

fn set(change: impl Fn(&mut Prefs, usize) + 'static) -> impl Fn(&mut State, usize, &mut Cx) + 'static {
    move |_, chosen, cx| prefs::change(cx, |prefs| change(prefs, chosen))
}

fn flip(change: impl Fn(&mut Prefs, bool) + 'static) -> impl Fn(&mut State, bool, &mut Cx) + 'static {
    move |_, on, cx| prefs::change(cx, |prefs| change(prefs, on))
}

// ------------------------------------------------------------ pages

fn general() -> Vec<Section<State>> {
    let prefs = prefs::get();
    let ways = [None, Some(false), Some(true)];
    let way = ways.iter().position(|way| *way == prefs.dark).unwrap_or(0);
    let formats = DateFormat::ALL.map(|format| format.sample());
    let formats: Vec<&str> = formats.iter().map(AsRef::as_ref).collect();
    let format = DateFormat::ALL.iter().position(|format| *format == prefs.dates).unwrap_or(0);
    vec![
        Section::new()
            .row(Row::popup("Appearance", &["Automatic", "Light", "Dark"], way, set(move |prefs, at| prefs.dark = ways[at])))
            .row(Row::popup("Dates", &formats, format, set(|prefs, at| prefs.dates = DateFormat::ALL[at])))
            .row(Row::popup(
                "Open With",
                &["Where I Left Off", "Home"],
                usize::from(prefs.opens_home),
                set(|prefs, at| prefs.opens_home = at == 1),
            )),
        Section::new().title("Writing").row(Row::toggle(
            "Check Spelling While Typing",
            prefs.spelling,
            flip(|prefs, on| prefs.spelling = on),
        )),
    ]
}

fn sidebar() -> Vec<Section<State>> {
    let tiles = prefs::get().tiles;
    let styles = TileStyle::ALL.map(TileStyle::label);
    let style = TileStyle::ALL.iter().position(|style| *style == tiles.style).unwrap_or(0);
    vec![
        Section::new()
            .footer("What is off here can still be opened with its shortcut or from the View menu.")
            .row(Row::toggle("Home", tiles.home, flip(|prefs, on| prefs.tiles.home = on)).icon("house.fill", tint::ORANGE))
            .row(
                Row::toggle("Calendar", tiles.calendar, flip(|prefs, on| prefs.tiles.calendar = on))
                    .icon("calendar", tint::RED),
            )
            .row(
                Row::toggle("Tasks", tiles.tasks, flip(|prefs, on| prefs.tiles.tasks = on))
                    .icon("checklist", tint::BLUE),
            ),
        Section::new()
            .title("Large Buttons")
            .footer("Right-click a large button to change its colour.")
            .row(
                Row::toggle(
                    "Large Buttons for Home, Calendar and Tasks",
                    tiles.has_large(),
                    flip(|prefs, on| prefs.tiles.overviews = on),
                )
                .enabled(tiles.has_any()),
            )
            .row(Row::toggle("Large Buttons for Favourites", tiles.favorites, flip(|prefs, on| prefs.tiles.favorites = on)))
            .row(Row::popup("Style of Large Buttons", &styles, style, set(|prefs, at| prefs.tiles.style = TileStyle::ALL[at])))
            .row(
                Row::toggle("Numbers on Large Buttons", tiles.counts, flip(|prefs, on| prefs.tiles.counts = on))
                    .enabled(tiles.has_large() || tiles.favorites),
            )
            .row(
                Row::toggle("Next Event on the Home Button", tiles.next, flip(|prefs, on| prefs.tiles.next = on))
                    .enabled(tiles.has_large() && tiles.home),
            ),
    ]
}

fn families() -> Vec<String> {
    let Some(main) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let all = NSFontManager::sharedFontManager(main).availableFontFamilies();
    // Those with a dot are the system's own, and not for others.
    all.iter().map(|name| name.to_string()).filter(|name| !name.starts_with('.')).collect()
}

fn looks() -> Vec<Section<State>> {
    let prefs = prefs::get();
    let families = families();
    let mut names = vec!["Standard"];
    names.extend(families.iter().map(String::as_str));
    let mut fonts = Section::new().title("Fonts");
    for (index, title) in ["Text", "Serif", "Mono"].into_iter().enumerate() {
        let own = prefs.fonts[index].as_ref();
        let at = own.and_then(|own| families.iter().position(|family| family == own)).map_or(0, |at| at + 1);
        let families = families.clone();
        fonts = fonts.row(Row::popup(title, &names, at, set(move |prefs, at| {
            prefs.fonts[index] = at.checked_sub(1).and_then(|at| families.get(at)).cloned();
        })));
    }
    let inks: Vec<&str> = Ink::ALL.iter().map(|color| color.label()).collect();
    let mut texts = vec!["As the Text"];
    texts.extend(&inks);
    let text = prefs.code.and_then(|own| Ink::ALL.iter().position(|color| *color == own)).map_or(0, |at| at + 1);
    let mut fills = vec!["Standard", "None"];
    fills.extend(&inks);
    let fill = match prefs.code_fill {
        Fill::Usual => 0,
        Fill::Nothing => 1,
        Fill::Of(own) => Ink::ALL.iter().position(|color| *color == own).map_or(0, |at| at + 2),
    };
    let code = Section::new()
        .title("Code Within Text")
        .row(Row::popup("Text Colour", &texts, text, set(|prefs, at| {
            prefs.code = at.checked_sub(1).and_then(|at| Ink::ALL.get(at)).copied();
        })))
        .row(Row::popup("Background", &fills, fill, set(|prefs, at| {
            prefs.code_fill = match at {
                0 => Fill::Usual,
                1 => Fill::Nothing,
                at => Ink::ALL.get(at - 2).copied().map_or(Fill::Usual, Fill::Of),
            };
        })));
    let mut sections = vec![fonts, code];
    for (dark, title) in [(false, "Colours in Light"), (true, "Colours in Dark")] {
        let look = crate::look::Look { dark, accent: rgb(0x007aff), key: true };
        let mut section = Section::new().title(title);
        for (index, color) in Ink::ALL.into_iter().enumerate() {
            let well = native::color_well(look.ink(color)).key(format!("{dark}-{index}")).w(44).h(24).on_change(
                move |_: &mut AnyView, e, cx| {
                    let hex = e.text.get(..7).unwrap_or(e.text).to_owned();
                    prefs::change(cx, |prefs| prefs.colors[usize::from(dark)][index] = Some(hex));
                },
            );
            section = section.row(Row::custom(color.label(), well));
        }
        section = section.row(Row::button("Go Back to the Usual Colours", "Reset", move |_: &mut State, cx| {
            prefs::change(cx, |prefs| prefs.colors[usize::from(dark)] = Default::default());
        }));
        sections.push(section);
    }
    let import = Row::button("Colour Theme from kitty", "Import…", |_: &mut State, cx| {
        let state: Entity<State> = cx.entity();
        cx.open_panel(OpenPanel::files(), &state, move |_: &mut State, e, cx| {
            let text = std::fs::read_to_string(&*e.paths[0]).unwrap_or_default();
            let Some(theme) = Scheme::read(&text) else {
                return tell("That is not a colour theme of kitty's", "", cx);
            };
            // A theme has one set of colours, and only its owner knows what for.
            let first = if theme.dark { "Dark" } else { "Light" };
            let other = if theme.dark { "Light" } else { "Dark" };
            let alert = Alert::new("Where should these colours be used?")
                .message(&format!("They look made for {}.", first.to_lowercase()))
                .button(first)
                .button(other)
                .button("Cancel");
            cx.alert(alert, &state, move |_: &mut State, e, cx| {
                if e.button < 2 {
                    let dark = (e.button == 0) == theme.dark;
                    prefs::change(cx, |prefs| prefs.dress(&Scheme { dark, ..theme.clone() }));
                }
            });
        });
    });
    sections.insert(2, Section::new().title("Theme").row(import));
    sections
}

fn tell(title: &str, detail: &str, cx: &mut Cx) {
    if let Some(state) = STATE.get() {
        cx.alert(Alert::new(title).message(detail).button("OK"), &state, |_: &mut State, _, _| {});
    }
}

fn keys(state: &Entity<State>, cx: &mut Cx) -> Vec<Section<State>> {
    let all = prefs::get().keybinds.clone();
    let chooser = &state.read(cx).chooser;
    let mut sections = vec![
        Section::new()
            .footer(if chooser.told().is_empty() { IMPORTS } else { chooser.told() })
            .row(Row::button("Export Shortcuts", "Export…", |_: &mut State, cx| {
                let state: Entity<State> = cx.entity();
                cx.save_panel(SavePanel::new().name("Quire Shortcuts.json"), &state, |this: &mut State, e, _| {
                    let done = std::fs::write(&*e.paths[0], prefs::get().keybinds.export());
                    this.chooser.tell(match done {
                        Ok(()) => "Your shortcuts were exported.".into(),
                        Err(error) => format!("They could not be exported. {error}"),
                    });
                });
            }))
            .row(Row::button("Import Shortcuts", "Import…", |_: &mut State, cx| {
                let state: Entity<State> = cx.entity();
                cx.open_panel(OpenPanel::files().types(&["json"]), &state, |this: &mut State, e, cx| {
                    let path = std::path::PathBuf::from(&*e.paths[0]);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let text = std::fs::read_to_string(&path).unwrap_or_default();
                    let new = this.chooser.import(&name, &text, SYSTEM);
                    give(new, cx);
                });
            })),
    ];
    let mut group = "";
    for command in keybinds::commands(SYSTEM) {
        if command.group != group {
            group = command.group;
            sections.push(Section::new().title(group));
        }
        let own = chooser.row(command.id, &all);
        let id = command.id;
        let look = |says: &str, press: fn(&mut State, &'static str, &mut Cx)| {
            native::button(says).key(format!("{id}{says}")).on_change(move |_: &mut AnyView, e, cx| {
                if e.value > 0.5 && let Some(state) = STATE.get() {
                    state.update(cx, |state, cx| press(state, id, cx));
                }
            })
        };
        let mut control = coffee::row().gap(6).items_center();
        if own.asks {
            control = control.child(look("Use Here", |state, _, cx| {
                let new = state.chooser.agree(&prefs::get().keybinds);
                state.stop();
                give(new, cx);
            }));
            control = control.child(look("Cancel", |state, _, _| state.stop()));
        } else {
            if own.changed && !own.listening {
                control = control.child(look("Reset", |state, id, cx| {
                    let new = state.chooser.reset(id, &prefs::get().keybinds);
                    give(new, cx);
                }));
            }
            control = control.child(look(&own.keys, State::listen));
        }
        let mut row = Row::custom(command.title(SYSTEM), control);
        if let Some(note) = &own.note {
            row = row.subtitle(note);
        }
        if let Some(section) = sections.pop() {
            sections.push(section.row(row));
        }
    }
    sections
}

fn give(new: Option<keybinds::Keybinds>, cx: &mut Cx) {
    if let Some(new) = new {
        prefs::change(cx, |prefs| prefs.keybinds = new);
        if let Some(shell) = shell::here() {
            crate::menus::install(&shell, cx);
        }
    }
}

fn folder(state: &Entity<State>, cx: &mut Cx) -> Vec<Section<State>> {
    let State { unused, looking, .. } = state.read(cx);
    let (says, some) = match unused {
        _ if *looking => ("Looking…".to_owned(), false),
        None => ("Pictures and files that no page has any more.".to_owned(), false),
        Some(Err(error)) => (error.clone(), false),
        Some(Ok(found)) if found.files.is_empty() => ("All of them are used.".to_owned(), false),
        Some(Ok(found)) => (found.summary(), true),
    };
    let library = shell::here().and_then(|shell| shell.read(cx).library);
    let path = library.map(|library| library.read(cx).workspace.root().to_string_lossy().into_owned());
    let there = path.is_some();
    let clean = if some {
        Row::button("Unused Attachments", "Move to Bin", |this: &mut State, cx| {
            let library = shell::here().and_then(|shell| shell.read(cx).library);
            if let (Some(library), Some(Ok(found))) = (library, this.unused.take()) {
                library.update(cx, |library, _| {
                    library.attempt("move them to the Bin", |workspace| workspace.throw_out(&found.files));
                });
            }
        })
    } else {
        Row::button("Unused Attachments", "Look", |this: &mut State, cx| {
            let library = shell::here().and_then(|shell| shell.read(cx).library);
            let Some(library) = library else {
                return;
            };
            this.looking = true;
            let search = library.read(cx).workspace.look_for_unused(Vec::new());
            let me: Entity<State> = cx.entity();
            cx.spawn(&me, move || search.run().map_err(|error| error.to_string()), |this: &mut State, found, _| {
                (this.looking, this.unused) = (false, Some(found));
            });
        })
    };
    vec![
        Section::new()
            .footer("Everything is kept there as plain Markdown and .base files.")
            .row(Row::value("Folder", "").subtitle(path.as_deref().unwrap_or("None is open.")))
            .row(Row::button("Open Another Folder", "Choose…", |_: &mut State, _| {
                shell::later(|shell, cx| shell.act("OpenFolder", cx));
            }))
            .row(
                Row::button("Show in Finder", "Show", |_: &mut State, cx| {
                    let library = shell::here().and_then(|shell| shell.read(cx).library);
                    if let Some(library) = library {
                        shell::reveal(library.read(cx).workspace.root());
                    }
                })
                .enabled(there),
            ),
        Section::new().title("Attachments").row(clean.subtitle(&says).enabled(there && !looking)),
    ]
}

fn about() -> Vec<Section<State>> {
    vec![
        Section::new()
            .row(Row::value("Quire", env!("CARGO_PKG_VERSION")).subtitle("Notes, lists and databases in plain files."))
            .row(Row::button("Source and Help", "Open", |_: &mut State, cx| cx.open_url(SITE))),
        Section::new()
            .footer("This is a trial of the Mac app on another foundation. It keeps its own settings.")
            .row(Row::button("Made with Coffee", "instant.coffee", |_: &mut State, cx| cx.open_url(COFFEE))),
    ]
}

// ------------------------------------------------------------ listening for keys

impl State {
    fn stop(&mut self) {
        self.chooser.stop();
        silence();
    }

    fn listen(&mut self, id: &'static str, _: &mut Cx) {
        if self.chooser.is_listening() {
            return self.stop();
        }
        self.chooser.listen(id);
        silence();
        // The menu bar would else have the keys before anything here.
        let hear = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit gives an event that is there for as long as this runs.
            let Some(key) = key_of(unsafe { event.as_ref() }) else {
                return event.as_ptr();
            };
            coffee::on_main(move |cx| {
                let Some(state) = STATE.get() else {
                    return;
                };
                state.update(cx, |state, cx| {
                    if key.name == "escape" && key == (Key { name: "escape".into(), ..Key::default() }) {
                        return state.stop();
                    }
                    let new = state.chooser.press(key, &prefs::get().keybinds);
                    if !state.chooser.is_listening() {
                        silence();
                    }
                    give(new, cx);
                });
            });
            std::ptr::null_mut()
        });
        // SAFETY: the block takes an event and gives none back, which is what stops it.
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &hear) };
        MONITOR.set(monitor);
    }
}

fn silence() {
    if let Some(monitor) = MONITOR.take() {
        // SAFETY: this is what AppKit gave for it.
        unsafe { NSEvent::removeMonitor(&monitor) };
    }
}

/// Keys that have no letter, by their codes.
const CODES: [(u16, &str); 16] = [
    (126, "up"),
    (125, "down"),
    (123, "left"),
    (124, "right"),
    (36, "enter"),
    (76, "enter"),
    (48, "tab"),
    (49, "space"),
    (53, "escape"),
    (51, "backspace"),
    (117, "delete"),
    (115, "home"),
    (119, "end"),
    (116, "pageup"),
    (121, "pagedown"),
    (114, "insert"),
];
const FUNCTIONS: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];

fn key_of(event: &NSEvent) -> Option<Key> {
    let (code, held) = (event.keyCode(), event.modifierFlags());
    let name = CODES.iter().find(|(own, _)| *own == code).map(|(_, name)| (*name).to_owned());
    let function = || Some(format!("f{}", FUNCTIONS.iter().position(|own| *own == code)? + 1));
    // As if nothing was held, so that ⇧7 is that and no “/” or “&”.
    let letter = || {
        let plain = event.charactersByApplyingModifiers(NSEventModifierFlags::empty())?;
        Some(plain.to_string().to_lowercase()).filter(|letter| !letter.is_empty())
    };
    Some(Key {
        control: held.contains(NSEventModifierFlags::Control),
        alt: held.contains(NSEventModifierFlags::Option),
        shift: held.contains(NSEventModifierFlags::Shift),
        command: held.contains(NSEventModifierFlags::Command),
        name: name.or_else(function).or_else(letter)?,
    })
}
