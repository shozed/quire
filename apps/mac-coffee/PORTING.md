# Quire on Coffee

The Mac app, rebuilt on [Coffee](https://instant.coffee) instead of GPUI. It lives beside today's app in `apps/mac`, which stays as it is and is still the one that is released. Both open the same notes, through the same `crates/core`.

It is an app of its own for now: “Quire Coffee”, `co.shoze.quire.coffee`, with its own settings. It can be installed next to Quire. Having both open on one folder at the same time has not been tried.

This list was last gone through on 31 December 2026, against Quire 27.2.2 and Coffee 0.1.2.

## Build and test

Needs Rust and the `coffee` command (`cargo install instant-coffee`).

| To | Run in `apps/mac-coffee` |
| --- | --- |
| try it | `cargo run` |
| build the app | `coffee build --release` |
| test it | `cargo test` |

`tests/ui.rs` drives the whole app in windows that never come on screen, with notes of its own. `QUIRE_SHOTS=<folder>` keeps pictures of what it saw. `QUIRE_COFFEE_HOME=<folder>` gives the app another place for its settings.

## Moved

“Tried” means used with a real mouse and keyboard on the test Mac (macOS 27.3.1). “Tested” means that `cargo test` goes through it. “Written” means that it is there and builds, but nobody has used it yet.

| What | State |
| --- | --- |
| Window, sidebar, toolbar, tabs, closing and opening again | Tried |
| Menu bar and keybinds, also recording new ones | Tried |
| Light and dark | Tried |
| Dragging pages in the sidebar | Tried |
| Writing, Markdown as you type, saving, undo | Tried |
| The `/` menu, the bar over selected text, find in page | Tried |
| Headings, lists, tables, pictures, links, code within text | Tried |
| Quick Open | Tried, tested |
| Table, board | Tried, tested |
| List, gallery, calendar, timeline | Tested |
| Dragging a card to another column | Tried |
| Renaming, changing values, undoing that | Tested |
| Choosing options and dates in a cell | Tried |
| Filter and sort | Opens, rules are written |
| Home, Calendar, Tasks, Bin | Tested, only that they draw |
| Settings: all six pages | Tested, only that they draw. Keybinds tried |
| PDF and HTML export | Tried |
| Markdown and CSV export, import | Written |
| Equations drawn by LaTeX, spelling, replacing, input methods such as Japanese | Written |
| Dragging blocks, choosing an icon | Tried |
| Dragging columns and table edges | Written |
| Dragging entries in the calendar and timeline | Written |
| Covers, files dropped on a page | Written |
| Importing a kitty theme, shortcuts, cleaning up attachments | Written |
| Folders that change while Quire is open | Written |

## Still to move

### Pages

- [ ] Split View (⇧⌘D), and “Open in Split View”
- [ ] Titles that wrap onto a second line
- [ ] “Save Image As…”, “Show as Bookmark”, “Remove Link”
- [ ] “Even Column Widths” for tables
- [ ] The tint of the bar at the top while a page scrolls under it

### Databases

- [ ] Templates for new entries, and which one is the default
- [ ] Selecting several entries, and setting a value for all of them
- [ ] Putting entries in an order of one's own by dragging
- [ ] “Reverse Order” for choices, and “Default View”
- [ ] “Choose Pages…”
- [ ] Help and errors while a formula is written
- [ ] Undo on Home, Calendar and Tasks

### Sidebar and settings

- [ ] The large buttons for Home, Calendar, Tasks and favourites, with their styles, colours and numbers
- [ ] The next event on Home's button
- [ ] The icons that pages and entries have when they have none of their own
- [ ] Paper size, direction and text size for PDFs
- [ ] The page for permissions, and the welcome that asks for them

### The Mac around it

- [ ] Reminders. They can be set, but **nothing tells you** yet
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
- [ ] Compare speed and memory with today's app on a large folder
- [ ] VoiceOver

## Written twice

These could move to `crates/core`, so that all of the apps share them:

- `src/agenda.rs` has what `apps/shared/agenda.rs` and `apps/shared/home.rs` work out, without their drawing
- `src/pdf.rs` follows `apps/mac/src/pdf.rs`
- `src/spelling.rs` follows `apps/mac/src/spelling.rs`

`src/symbols.rs` is not here: it is taken from `apps/mac` as it is.

## Good to know about Coffee

- The system's own controls (`native::button` and so on) tell of a press with `on_change`. `on_click` does nothing on them.
- Rows of a menu that opens from the toolbar need `.item(.., &entity, ..)`. With `.action(..)` the app crashes.
- What AppKit calls on another thread has to come back with `coffee::post`, not `coffee::on_main`.
- Closing a window lets go of its view. What has to outlive it needs an entity of its own, as `Doorkeeper` in `src/shell.rs`.
- Glass that the page cuts off loses its shadow, so what floats has to fit into the page.
