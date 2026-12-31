//! Everything a key or a menu can ask for, and the keys that do.

use std::rc::Rc;

use gpui::{
    actions, Action, App, KeyBinding, KeyBindingContextPredicate, KeyBindingMetaIndex, Keystroke,
};
use quire_core::keybinds::Key;
use quire_core::system::MAC;

use crate::prefs;
use crate::system;

actions!(
    text,
    [
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        LineStart,
        LineEnd,
        SelectLineStart,
        SelectLineEnd,
        PageStart,
        PageEnd,
        SelectPageStart,
        SelectPageEnd,
        Backspace,
        Delete,
        DeleteWord,
        DeleteToStart,
        DeleteWordAfter,
        Enter,
        SoftEnter,
        Tab,
        BackTab,
        Escape,
        SelectAll,
        Copy,
        Cut,
        Paste,
        PastePlain,
        Undo,
        Redo,
    ]
);

actions!(
    format,
    [
        Bold,
        Italic,
        Underline,
        Strikethrough,
        InlineCode,
        InlineEquation,
        AddLink,
        PlainText,
        Heading1,
        Heading2,
        Heading3,
        TodoList,
        BulletList,
        NumberedList,
        ToggleList,
        QuoteBlock,
        CalloutBlock,
        CodeBlock,
        MoveUp,
        MoveDown,
        Duplicate,
        ToggleDone,
    ]
);

actions!(
    app,
    [
        NewPage,
        NewFromTemplate,
        ToggleTemplate,
        ExportPdf,
        NewSubpage,
        NewDatabase,
        OpenFolder,
        Import,
        ExportMarkdown,
        ExportHtml,
        QuickOpen,
        Back,
        Forward,
        ToggleFavorite,
        DuplicatePage,
        MovePage,
        CopyPageLink,
        MoveToTrash,
        ShowHome,
        ShowCalendar,
        ShowTasks,
        ShowTrash,
        OpenSettings,
        OpenAbout,
        AddGuide,
        OpenHelp,
        CheckForUpdates,
        Reveal,
        ToggleFullWidth,
        PageStatistics,
        ToggleSmallText,
        FontSystem,
        FontSerif,
        FontMono,
        EditIcon,
        NewTab,
        CloseTab,
        NextTab,
        PreviousTab,
        CloseWindow,
        FindInPage,
        ReplaceInPage,
        FindNext,
        NextMisspelt,
        ToggleSpelling,
        ToggleSplit,
        FindPrevious,
        TogglePane,
        OpenMainMenu,
        ShowShortcuts,
    ]
);

/// Shows a tab by its number, as ⌘1 or Ctrl+1 to 8 do. 9 is for the last, however many there are.
#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = app, no_json)]
pub struct ShowTab(pub usize);

/// Tells the bindings that are made here from those of the frameworks.
const OWN: KeyBindingMetaIndex = KeyBindingMetaIndex(u32::from_be_bytes(*b"quir"));

/// Where a command is heard.
type Places = &'static [Option<&'static str>];
/// Both the page and a lone field answer to these.
const TEXT: Places = &[Some("Editor"), Some("Field")];
const PAGE: Places = &[Some("Editor")];
const ALL: Places = &[None];
/// The window of the notes, and not a dialog over it.
const SHELL: Places = &[Some("Shell")];

const LINUX: bool = cfg!(target_os = "linux");

/// The keys for text, which nobody can change.
fn fixed() -> Vec<KeyBinding> {
    let mut all = Vec::new();
    for here in TEXT.iter().copied() {
        all.extend([
            KeyBinding::new("left", Left, here),
            KeyBinding::new("right", Right, here),
            KeyBinding::new("up", Up, here),
            KeyBinding::new("down", Down, here),
            KeyBinding::new("shift-left", SelectLeft, here),
            KeyBinding::new("shift-right", SelectRight, here),
            KeyBinding::new("shift-up", SelectUp, here),
            KeyBinding::new("shift-down", SelectDown, here),
            KeyBinding::new("home", LineStart, here),
            KeyBinding::new("end", LineEnd, here),
            KeyBinding::new("backspace", Backspace, here),
            KeyBinding::new("shift-backspace", Backspace, here),
            KeyBinding::new("delete", Delete, here),
            KeyBinding::new("enter", Enter, here),
            KeyBinding::new("tab", Tab, here),
            KeyBinding::new("shift-tab", BackTab, here),
            KeyBinding::new("escape", Escape, here),
        ]);
        if MAC {
            all.extend([
                KeyBinding::new("ctrl-b", Left, here),
                KeyBinding::new("ctrl-f", Right, here),
                KeyBinding::new("ctrl-p", Up, here),
                KeyBinding::new("ctrl-n", Down, here),
                KeyBinding::new("alt-left", WordLeft, here),
                KeyBinding::new("alt-right", WordRight, here),
                KeyBinding::new("alt-shift-left", SelectWordLeft, here),
                KeyBinding::new("alt-shift-right", SelectWordRight, here),
                KeyBinding::new("cmd-left", LineStart, here),
                KeyBinding::new("cmd-right", LineEnd, here),
                KeyBinding::new("ctrl-a", LineStart, here),
                KeyBinding::new("ctrl-e", LineEnd, here),
                KeyBinding::new("cmd-shift-left", SelectLineStart, here),
                KeyBinding::new("cmd-shift-right", SelectLineEnd, here),
                KeyBinding::new("ctrl-h", Backspace, here),
                KeyBinding::new("ctrl-d", Delete, here),
                KeyBinding::new("alt-backspace", DeleteWord, here),
                KeyBinding::new("cmd-backspace", DeleteToStart, here),
            ]);
        } else {
            all.extend([
                KeyBinding::new("ctrl-left", WordLeft, here),
                KeyBinding::new("ctrl-right", WordRight, here),
                KeyBinding::new("ctrl-shift-left", SelectWordLeft, here),
                KeyBinding::new("ctrl-shift-right", SelectWordRight, here),
                KeyBinding::new("shift-home", SelectLineStart, here),
                KeyBinding::new("shift-end", SelectLineEnd, here),
                KeyBinding::new("ctrl-backspace", DeleteWord, here),
                KeyBinding::new("ctrl-delete", DeleteWordAfter, here),
            ]);
        }
    }
    let here = Some("Editor");
    all.extend([
        KeyBinding::new("shift-enter", SoftEnter, here),
        KeyBinding::new("escape", Escape, Some("Settings")),
    ]);
    if MAC {
        all.extend([
            KeyBinding::new("cmd-up", PageStart, here),
            KeyBinding::new("cmd-down", PageEnd, here),
            KeyBinding::new("cmd-shift-up", SelectPageStart, here),
            KeyBinding::new("cmd-shift-down", SelectPageEnd, here),
        ]);
    } else {
        all.extend([
            KeyBinding::new("ctrl-home", PageStart, here),
            KeyBinding::new("ctrl-end", PageEnd, here),
            KeyBinding::new("ctrl-shift-home", SelectPageStart, here),
            KeyBinding::new("ctrl-shift-end", SelectPageEnd, here),
        ]);
    }
    if LINUX {
        all.push(KeyBinding::new("escape", Escape, Some("Popover")));
    }
    all
}

/// The commands whose keys can be changed.
fn commands() -> Vec<(Places, Box<dyn Action>)> {
    macro_rules! all {
        ($($places:ident: $($action:ident)*;)*) => { vec![$($(($places, Box::new($action) as Box<dyn Action>)),*),*] };
    }
    let mut all = all! {
        TEXT: SelectAll Copy Cut Paste;
        PAGE: PastePlain Bold Italic Underline Strikethrough InlineCode InlineEquation AddLink
            PlainText Heading1 Heading2 Heading3 TodoList BulletList NumberedList ToggleList
            QuoteBlock CalloutBlock CodeBlock ToggleDone Duplicate MoveUp MoveDown;
        ALL: NewPage NewSubpage NewFromTemplate NewDatabase QuickOpen OpenFolder Back Forward MovePage CopyPageLink
            Reveal DuplicatePage MoveToTrash ToggleFavorite EditIcon ToggleTemplate FontSystem FontSerif FontMono
            ToggleSmallText ToggleFullWidth PageStatistics Import ExportMarkdown ExportHtml ExportPdf
            NewTab CloseTab CloseWindow NextTab PreviousTab ToggleSplit
            ShowHome ShowCalendar ShowTasks ShowTrash OpenSettings AddGuide CheckForUpdates OpenAbout
            FindNext FindPrevious NextMisspelt ToggleSpelling;
    };
    all.extend(if MAC {
        all! { TEXT: Undo Redo; ALL: OpenHelp; }
    } else {
        all! { ALL: Undo Redo TogglePane; }
    });
    all.extend(if cfg!(windows) {
        all! { SHELL: FindInPage ReplaceInPage; }
    } else {
        all! { ALL: FindInPage ReplaceInPage; }
    });
    if LINUX {
        all.extend(all! { ALL: OpenMainMenu ShowShortcuts; });
    }
    all.extend((1..=9).map(|number| (ALL, Box::new(ShowTab(number)) as Box<dyn Action>)));
    all
}

/// What a command is called where its keys are kept.
pub fn id_of(action: &dyn Action) -> String {
    if let Some(ShowTab(number)) = action.as_any().downcast_ref() {
        return format!("ShowTab{number}");
    }
    action
        .name()
        .rsplit("::")
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// The keys of a command as people know them. Nothing if it has none.
pub fn shown(id: &str) -> String {
    prefs::get().keybinds.shown(id).unwrap_or_default()
}

/// What something is, with the keys that do the same.
pub fn hint(text: &str, id: &str) -> String {
    prefs::get().keybinds.hint(text, id)
}

/// What was pressed.
pub fn pressed(keystroke: &Keystroke) -> Key {
    let held = keystroke.modifiers;
    Key {
        control: held.control,
        alt: held.alt,
        shift: held.shift,
        command: held.platform,
        name: keystroke.key.clone(),
    }
}

/// Has the keys do what they are to do now, and no longer what they did before.
pub fn bind(cx: &mut App) {
    let all = prefs::get();
    let mut bindings: Vec<KeyBinding> = {
        let there = cx.key_bindings();
        let there = there.borrow();
        there
            .bindings()
            .filter(|binding| binding.meta() != Some(OWN))
            .cloned()
            .collect()
    };
    let mut own = fixed();
    for (places, action) in commands() {
        for keys in all
            .keybinds
            .keys(&id_of(&*action))
            .iter()
            .flat_map(Key::bound)
        {
            for place in places.iter() {
                let place = place
                    .and_then(|place| KeyBindingContextPredicate::parse(place).ok())
                    .map(Rc::new);
                own.extend(system::binding(&keys, action.boxed_clone(), place, cx));
            }
        }
    }
    bindings.extend(own.into_iter().map(|binding| binding.with_meta(OWN)));
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

#[cfg(test)]
mod tests {
    use super::*;
    use quire_core::keybinds::{self, System};

    /// AppKit does this one by itself on the Mac, with its keys in the menu bar.
    const ELSEWHERE: [&str; 1] = ["TogglePane"];

    #[test]
    fn all_commands_are_known_by_the_same_name() {
        let mut here: Vec<String> = commands()
            .iter()
            .map(|(_, action)| id_of(&**action))
            .collect();
        let mut there: Vec<String> = keybinds::commands(System::HERE)
            .map(|command| command.id.to_owned())
            .collect();
        there.retain(|id| !MAC || !ELSEWHERE.contains(&id.as_str()));
        here.sort();
        there.sort();
        assert_eq!(here, there);
    }

    #[test]
    fn nobody_can_choose_the_keys_for_text() {
        for binding in fixed() {
            let [keystroke] = binding.keystrokes() else {
                panic!("more than one");
            };
            let key = pressed(keystroke.inner());
            assert!(key.check(System::HERE).is_err(), "{key:?}");
        }
    }
}
