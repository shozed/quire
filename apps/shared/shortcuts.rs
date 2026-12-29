//! The page of the settings where the keys of all commands can be changed.

use gpui::{AnyElement, App, Context, Entity, Subscription, Window, div, prelude::*, px};
use quire_core::keybinds::{Chooser, Command, Keybinds, System, commands};
use quire_core::system::MAC;

use crate::controls::{ShortcutKind, button, shortcut_button, small_button, when_useful};
use crate::{ask, keys, prefs, system, theme};

const FILE: &str = "Quire Shortcuts.json";

#[derive(Default)]
pub struct Shortcuts {
    chooser: Chooser,
    /// Hears of all keys while they are chosen, before what they are for does.
    hears: Option<Subscription>,
}

/// What can be done with all of them.
pub fn first_rows(shortcuts: &Entity<Shortcuts>, cx: &App) -> Vec<AnyElement> {
    let changes = prefs::get().keybinds.changes();
    let line = |title: &'static str, what: String| {
        let what = div().text_size(px(12.)).text_color(theme::secondary()).child(what);
        let words = div().flex_1().min_w_0().child(title).child(what);
        div().flex().items_center().gap_3().min_h(px(if MAC { 0. } else { 56. })).py(px(8.)).child(words)
    };
    let act = |act: fn(&mut Shortcuts, &mut Context<Shortcuts>)| {
        let shortcuts = shortcuts.clone();
        move |_: &_, _: &mut Window, cx: &mut App| shortcuts.update(cx, act)
    };
    let how = if MAC {
        "Click a shortcut and press the new keys. Esc leaves it as it is, and Delete removes it."
    } else {
        "Click a shortcut and press the new keys. Esc leaves it as it is, and Backspace removes it."
    };
    let reset = when_useful(button("reset-shortcuts", "Reset All"), changes > 0).on_click(act(Shortcuts::reset_all));
    let import = button("import-shortcuts", "Import…").on_click(act(Shortcuts::import));
    let export = when_useful(button("export-shortcuts", "Export…"), changes > 0).on_click(act(Shortcuts::export));
    let told = shortcuts.read(cx).chooser.told().to_owned();
    vec![
        line("Your Shortcuts", how.to_owned()).child(reset).into_any_element(),
        line("Import and Export", told).child(import).child(export).into_any_element(),
    ]
}

/// The commands under the names of their groups.
pub fn groups(shortcuts: &Entity<Shortcuts>, cx: &App) -> Vec<(&'static str, Vec<AnyElement>)> {
    let all = &prefs::get().keybinds;
    let mut groups: Vec<(&'static str, Vec<AnyElement>)> = Vec::new();
    for (index, command) in commands(System::HERE).enumerate() {
        let row = draw(index, command, all, shortcuts, cx);
        match groups.last_mut().filter(|(group, _)| *group == command.group) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((command.group, vec![row])),
        }
    }
    groups
}

fn draw(
    index: usize,
    command: &'static Command,
    all: &Keybinds,
    shortcuts: &Entity<Shortcuts>,
    cx: &App,
) -> AnyElement {
    let row = shortcuts.read(cx).chooser.row(command.id, all);
    let title = command.title(System::HERE);
    let small = |name: &'static str, text: &'static str| small_button((name, index), text);
    let (listens, stops) = (shortcuts.clone(), shortcuts.clone());
    let kind = match (row.listening, all.keys(command.id).is_empty()) {
        (true, _) => ShortcutKind::Listening,
        (_, true) => ShortcutKind::Nothing,
        _ => ShortcutKind::Usual,
    };
    let keys = shortcut_button(index, title, row.keys, kind).on_click(move |_, window, cx| {
        listens.update(cx, |shortcuts, cx| shortcuts.listen(command, window, cx));
    });
    let chip = div().flex_none().child(keys).when(row.listening, |chip| {
        chip.on_mouse_down_out(move |_, _, cx| stops.update(cx, |shortcuts, cx| shortcuts.stop(cx)))
    });
    let resets = shortcuts.clone();
    let reset = (row.changed && !row.listening && !row.asks).then(|| {
        small("reset", "Reset").on_click(move |_, _, cx| {
            resets.update(cx, |shortcuts, cx| shortcuts.change(cx, |chooser, all| chooser.reset(command.id, all)));
        })
    });
    let line = div().flex().items_center().gap_3().min_h(px(if MAC { 38. } else { 48. }));
    let line = line.child(div().flex_1().min_w_0().child(title)).children(reset).child(chip);
    let note = row.note.map(|note| {
        let (takes, leaves) = (shortcuts.clone(), shortcuts.clone());
        let buttons = row.asks.then(|| {
            let take = small("take", "Use Here Instead").on_click(move |_, _, cx| {
                takes.update(cx, |shortcuts, cx| shortcuts.change(cx, Chooser::agree));
            });
            let leave = small("leave", "Cancel")
                .on_click(move |_, _, cx| leaves.update(cx, |shortcuts, cx| shortcuts.stop(cx)));
            div().flex().flex_none().gap_2().child(leave).child(take)
        });
        let note = div().flex_1().min_w_0().text_size(px(12.)).text_color(theme::secondary()).child(note);
        div().flex().items_center().gap_3().pb(px(10.)).child(note).children(buttons)
    });
    div().child(line).children(note).into_any_element()
}

impl Shortcuts {
    fn listen(&mut self, command: &'static Command, window: &mut Window, cx: &mut Context<Self>) {
        // A field may have the keys, of which nothing would be heard here.
        system::take_keys(window);
        self.chooser.listen(command.id);
        let (own, view) = (window.window_handle(), cx.weak_entity());
        self.hears = Some(cx.intercept_keystrokes(move |event, window, cx| {
            if window.window_handle() != own {
                return;
            }
            let key = keys::pressed(&event.keystroke);
            let heard = view.update(cx, |view, cx| {
                let listening = view.chooser.is_listening();
                if listening {
                    view.change(cx, |chooser, all| chooser.press(key, all));
                }
                listening
            });
            if heard.unwrap_or_default() {
                cx.stop_propagation();
            }
        }));
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.chooser.stop();
        self.hears = None;
        cx.notify();
    }

    /// Does something that may change them, and has that hold at once.
    fn change(&mut self, cx: &mut Context<Self>, act: impl FnOnce(&mut Chooser, &Keybinds) -> Option<Keybinds>) {
        if let Some(new) = act(&mut self.chooser, &prefs::get().keybinds) {
            prefs::change(cx, |prefs| prefs.keybinds = new);
        }
        if !self.chooser.is_listening() {
            self.hears = None;
        }
        cx.notify();
    }

    fn reset_all(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        cx.spawn(async move |_, cx| {
            let what = "Do you want to reset all shortcuts?".to_owned();
            if ask::destroys(what, "Those you have changed will be as they were at first.", "Reset", cx).await {
                cx.update(|cx| prefs::change(cx, |prefs| prefs.keybinds = Keybinds::default()));
            }
        })
        .detach();
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            let Some(path) = paths.first() else {
                return;
            };
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let text = std::fs::read(path).unwrap_or_default();
            view.update(cx, |view, cx| {
                view.change(cx, |chooser, _| chooser.import(&name, &String::from_utf8_lossy(&text), System::HERE));
            })
            .ok();
        })
        .detach();
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        let asked = cx.prompt_for_new_path(&system::downloads(), Some(FILE));
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(path))) = asked.await
                && let Err(error) = std::fs::write(&path, prefs::get().keybinds.export())
            {
                view.update(cx, |view, cx| {
                    view.chooser.tell(format!("Quire could not export them: {error}"));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }
}
