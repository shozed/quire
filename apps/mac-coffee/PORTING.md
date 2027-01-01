# Quire on Coffee

The Mac app, rebuilt on [Coffee](https://instant.coffee) instead of GPUI. It lives beside today's app in `apps/mac`, which stays as it is and is still the one that is released. Both open the same notes, through the same `crates/core`.

It is an app of its own for now: “Quire Coffee”, `co.shoze.quire.coffee`, with its own settings. It can be installed next to Quire. Having both open on one folder at the same time has not been tried.

`apps/mac` and `apps/shared` say how everything should look and behave. Where this app differs without a reason written here, this app is wrong.

This list was last gone through on 1 January 2027, against Quire 27.2.2 and Coffee 0.1.2.

## Build and test

Needs Rust and the `coffee` command (`cargo install instant-coffee`).

| To | Run in `apps/mac-coffee` |
| --- | --- |
| try it | `cargo run` |
| build the app | `coffee build --release` |
| test it | `cargo test` |

`tests/ui.rs` drives the whole app in windows that never come on screen, with notes of its own. `QUIRE_SHOTS=<folder>` keeps pictures of what it saw. `QUIRE_COFFEE_HOME=<folder>` gives the app another place for its settings.

`tests/audit.rs` comes from Noah, one of Coffee's authors. It measures what once went wrong: blank stretches in long pages, the caret at the ends of lines, the block handle, selecting past the edge, redrawing while nothing happens, and how long a key takes. Each of them is a check now, so the test fails if one comes back.

The tests cannot type into the system's own fields, and they do not notice everything that a real run loop does. `d.command("mods cmd")` holds a key for the clicks that follow. Keys and focus have to be tried in the running app as well.

## Moved

“Tried” means used with a real mouse and keyboard on the test Mac (macOS 27.3.1). “Tested” means that `cargo test` goes through it. “Written” means that it is there and builds, but nobody has used it yet.

“Compared” means looked at next to Quire 27.2.2 on the same Mac with the same notes.

| What | State |
| --- | --- |
| Sidebar, toolbar and tabs, which are AppKit's own | Compared |
| The bar that appears over a page while it scrolls | Compared |
| Large buttons in the sidebar: styles, colours, numbers, next event | Compared |
| Dragging a page into another, and the other ways in the sidebar | Tried, tested |
| Narrow windows, full screen, windows in the background | Compared |
| Menu bar and keybinds, also recording new ones | Tried |
| Light and dark, the system's colours | Compared |
| Writing, Markdown as you type, saving, undo | Tried, tested |
| A save that fails: says so, keeps what was written, tries again | Tested |
| `/`, `@` and `[[`, the plus and the handle beside a block | Tried, tested |
| The bar over selected text, its link field and colours | Compared |
| Selecting whole blocks: from beside the text, with Shift on handles | Tried, tested |
| Return, Tab and Down from the title, titles that wrap | Tried, tested |
| Links: a click sets the caret, with ⌘ they open | Tried, tested |
| Find and replace in a page, also in what is folded | Compared, tested |
| Headings, lists, tables, pictures, columns, toggles, contents, bookmarks, files | Compared |
| “Save Image As…”, “Show as Bookmark”, “Remove Link”, “Even Column Widths” | Written |
| Serif and the other typefaces | Compared, tested |
| Quick Open | Tried, tested |
| Table, board | Tried, tested |
| List, gallery, calendar, timeline | Tested |
| A database within a page | Compared |
| Dragging a card to another column | Tried |
| Renaming, changing values, undoing that | Tested |
| Choosing options and dates in a cell | Tried |
| Filter and sort | Tried |
| Templates for new entries | Opens, the rest is written |
| Icons that pages and entries have of their own | Tried |
| Home, Calendar, Tasks, Bin | Compared |
| Reminders | Tried: one arrived on time |
| Settings: all six pages | General, Sidebar, Fonts, Pages and About compared. Keybinds tried |
| PDF and HTML export, with paper size, direction and text size for PDFs | Tried |
| Markdown and CSV export, import | Written |
| Equations drawn by LaTeX, spelling, input methods such as Japanese | Written |
| Dragging blocks, choosing an icon | Tried |
| Dragging columns and table edges | Written |
| Dragging entries in the calendar and timeline | Written |
| Covers and moving them, files dropped on a page | Written |
| Importing a kitty theme, shortcuts, cleaning up attachments | Written |
| Folders that change while Quire is open | Tried |

## Still to move

Found by going through `apps/shared/editor.rs`, `page.rs` and `records.rs` and looking for what each function does here. Names of functions there are in brackets. Functions that are missing by name but whose work is done elsewhere are not listed.

### Pages

- [ ] Split View (⇧⌘D), and “Open in Split View”

### Databases

- [ ] Selecting several entries, with the mouse, Shift and the keyboard (`press_beside`, `picks`, `click_picks`, `unpick`)
- [ ] Setting a value for all of them, and moving them to the Bin together (`set_each`, `shared`, `picked_menu`, `trash_picked`)
- [ ] Putting entries in an order of one's own by dragging (`drop_before`)
- [ ] Moving views by dragging their tabs (`move_view`), “Move Left” and “Move Right” for views and columns, “Default View”
- [ ] Folding groups (`folded`)
- [ ] “Show More” in long calendars
- [ ] Dropping files into a cell, and “Choose File…”
- [ ] “Choose Pages…”
- [ ] “New Option…” in the menus of an entry
- [ ] “Reverse Order” for a sort
- [ ] Ready-made days for filters, such as “One Week Ago” (`rule_menu`)
- [ ] Help and errors while a formula is written (`try_formula`)
- [ ] The first picture or the first words on a gallery's card without a cover (`preview`)
- [ ] Undo on Home, Calendar and Tasks

### Sidebar and settings

- [ ] The page for permissions, and the welcome that asks for them

### The Mac around it

- [ ] Apple Calendar
- [ ] Spotlight
- [ ] Links that open a page (`quire://`)
- [ ] Updates with Sparkle. Coffee has an updater of its own, but that needs an Apple Team ID
- [ ] The app icon, and the live icon for the Dock
- [ ] Signing, `bundle.sh` and `release.sh`

### Before it can replace today's app

- [ ] Take over the settings from Quire's folder, and the identifier `co.shoze.quire`
- [ ] “Made with Coffee” with a link on a public page, which the licence asks for. The About page has it already
- [ ] Try everything above that is only “Written”
- [ ] VoiceOver
- [ ] Changing the accent colour and the size of sidebar icons while it runs

## Different on purpose

- Databases have one head with their views, search, filter and sort in it, and columns of a board have a ground. That came out of the first version here and is meant to stay.
- A picture from the web is shown as a link. Coffee only draws pictures from files.

## Still to decide

- When a page cannot be saved, it says so and tries again. If that fails even as the page is left, should the page stay open?

## Written twice

These could move to `crates/core`, so that all of the apps share them:

- `src/agenda.rs` has what `apps/shared/agenda.rs` and `apps/shared/home.rs` work out, without their drawing
- `src/pdf.rs` and `src/sheet.rs` follow those of `apps/mac`
- `src/spelling.rs` follows `apps/mac/src/spelling.rs`

`src/symbols.rs` is not here: it is taken from `apps/mac` as it is.

## Good to know about Coffee

- The system's own controls (`native::button` and so on) tell of a press with `on_change`. `on_click` does nothing on them.
- `cx.pop_up_menu` opens at the top of the place it is given, over the button. Give it the place below.
- `.edit_command` is asked while the field is still at work. Taking the focus away in there ends the app with “RefCell already borrowed”, which a test without a screen does not show. `coffee::post` does it right after.
- `native::search_field` does not tell of Tab and Escape, and `native::field` only tells of text once it is left. `src/finding.rs` has AppKit's own instead.
- A scroll bar is as tall as what it scrolls, also where a toolbar covers that. `src/scroll_bar.rs` moves it.
- A window that is asked to be wider than the screen opens as wide as the screen, but comes back from full screen as wide as it was asked to be. So `size_at_first` in `src/shell.rs` asks for no more than there is.
- Rows of a menu that opens from the toolbar need `.item(.., &entity, ..)`. With `.action(..)` the app crashes.
- What AppKit calls on another thread has to come back with `coffee::post`, not `coffee::on_main`.
- Closing a window lets go of its view. What has to outlive it needs an entity of its own, as `Doorkeeper` in `src/shell.rs`.
- `button(..)` has a faint white for its background while it is pressed, in place of its own, and that stays while a menu that it opened is there. One with a colour of its own needs `.active(..)` as well as `.hover(..)`.
- Whatever reads an entity is drawn again after each `update` of it, also when nothing in it changed. What runs every few seconds belongs in an entity that no view reads, as `Watch` in `src/library.rs`, or in `update_if`.
- A popover does not close on Escape by itself. The view in it has to do that, with `.on_key("escape", ..)` on its root.
- `cx.save_panel` takes no controls of one's own, so `src/sheet.rs` has AppKit's panel for PDFs.
- Glass that the page cuts off loses its shadow, so what floats has to fit into the page.
