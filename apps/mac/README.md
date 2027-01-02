# Quire

Pages and databases in the manner of Notion, as a native Mac app. Written in Rust with
[GPUI](https://github.com/zed-industries/zed) and
[NativeGPUI](https://github.com/Cafekery/NativeGPUI).

Commands and paths below are from this folder, `apps/mac`.

## Build

```sh
scripts/bundle.sh          # makes dist/Quire.app
open dist/Quire.app
```

## Install
```sh
rm -rf /Applications/Quire.app && cp -R dist/Quire.app /Applications/
```

Needs macOS, Rust and the Xcode Command Line Tools. Start it as an app bundle: a bare
`cargo run` binary does not get keyboard focus from macOS.

`cargo test` runs the tests of the app, and in `../../crates/core` those of what it shares with the others.

## Icon

`assets/Quire.icon` opens in Icon Composer. After changing it, run `scripts/icon.sh`, which turns it into
`assets/Assets.car`, the file macOS draws the icon from. It doesn't need Xcode. It only knows what this icon
uses, and says so if there is more to one, such as another kind of shadow.

Windows and Linux have the same book without its background. `swift scripts/icon.swift` at the top of the
repository draws it from this one, with the colours of the drawings and where they were moved to. Fills and
shadows chosen in Icon Composer do not reach it.

## Release

Updates are brought by [Sparkle](https://sparkle-project.org). Quire looks for them once a day in
[the releases](https://github.com/shozed/quire/releases) of this repository, and installs them when it is next quit. Settings
has switches for both, and one to look for them each time Quire is opened too. Quire > Check for Updates…
looks at once.

All systems are released at once by [`../../scripts/release.sh`](../../README.md#release). For the Mac alone:

1. Give `Cargo.toml` the next version, commit that and push `main`.
2. Run `scripts/release.sh "- What is new, in Markdown"`. The text is shown with the update, and can be
   left out, or changed on GitHub later.

The script builds Quire, signs the update and pushes both to a branch `release/<version>`. The workflow
[`publish.yml`](../../.github/workflows/publish.yml) makes the release of it and removes that branch. If that
version has a release already, as for Windows or Linux, the files are added to it. It also keeps the branch
`updates`, which has nothing but the `appcast.xml` that Sparkle reads.

A release without an `appcast.xml` is passed over by Quire. Deleting a release brings back the one before
it, but does not take the update from those who have it.

This has to be set up once:

- `scripts/release.sh --key` makes the key that updates are signed with. It stays in the Keychain, and its
  public half, `../../scripts/update-key.pub`, goes into Git. Keep a copy: without the key, no Quire that is out
  there can be updated. Without the public half, Quire is built without updates.
- `scripts/release.sh --certificate` makes what the app is signed with, which stays in the Keychain as well. By it,
  macOS knows a new version for the one that was given access to the calendars and to folders, and does not ask
  again after every update. Keep a copy of this one too. Without it, Quire is built all the same, and macOS asks.

## Where things are

You choose the folder on first launch, and can change it with File > Choose Folder… (⌘O).

| In the folder | What it is |
| --- | --- |
| `Page.md` | A page, as Markdown with its properties at the top |
| `Page/` | What is inside that page |
| `Name.base` | A database: its properties and views |
| `Name/*.md` | The rows of that database, each a page |
| `Attachments/` | Pictures and files, called by when they were added and the id of the page: `2026-12-28-140533_<id>.png` |
| `.quire/` | The order of pages, favourites and the colours of their buttons, which pages are templates, and the bin |

Files can be changed by other apps while Quire is open. If a page was changed in both places at
once, the other version is kept beside it as a page of its own.

## Getting started

A new, empty folder starts with a guide: pages to try things on, and a small database of tasks. It is made
of the files in `../../crates/core/src/welcome`, and can be deleted like any page. A folder with something
in it is left as it is, but Help > Add Welcome Guide… puts the guide in there too, after asking. It comes
beside what is there: nothing is overwritten or deleted, and where a page of the guide is called like one of
yours, links to yours say which one is meant.

Help > Quire Help (⌘?) opens the [wiki](https://github.com/shozed/quire/wiki/About-Quire), which says more.

## Tables

The cells of a table take the same formatting as other text, and `/` has what else fits there: lists, boxes to
tick, links and equations. Tab goes to the next cell, Return to the one below, and Shift+Return breaks a line within
one. Drag the line between two columns to share the room, and double-click it to have all as wide again. Rows and
columns are added, moved and removed in the menu of a right click. Pictures, headings and databases do not go
into a cell, as Markdown has no place for them there.

## Finding text

⌘F finds text on the page, and ⌥⌘F also replaces it, one by one or all at once.

## Databases

Click the name of a column to change the name, its icon and what else there is to it. To pick several entries,
drag a frame over them from beside their names, in any view, or click them with Shift or ⌘ held. A right click then
is for all of them, and Backspace moves them to the bin.

Drag the line at the end of a column's name to make the column wider or narrower, and double-click it to have the
column as wide as what is in it.

`/view` in a page shows a view of a database that there is already. Changes there are made in the database itself.

## Equations

Equations are set with the LaTeX on your Mac, of which
[BasicTeX](https://www.tug.org/mactex/morepackages.html) is enough. Type `$x^2$` for one within a
line, and `$$` and a space, or `/equation`, for one on a line of its own. Its source shows while the
caret is in it, with a preview below. Return ends it and ⇧Return breaks a line within it.

Packages such as `mhchem`, `siunitx`, `physics`, `cancel` and `tikz-cd` are loaded for equations that
use them. If one is not installed, Quire shows the `tlmgr install` command to run.

## Dates

A date can be typed as `2026-01-31`, `20260131`, `31012026` or `31/01/2026`, with the day before the
month, or as `tomorrow`. A time may follow, as in `31/01/2026 09:30`, and `→` or `to` makes a range.
The switches below the calendar do the same. With an end date, drag over the days or click the last one.
Files always have it as `2026-01-31`.

Settings has other ways to write dates, under General. With the month first, as in `01/31/2026`, dates are
also read like that. Dates that were put into text before stay as they were written.

The date a row is due by can also have a reminder and come round again; both are set where its date is, and
in the row's menu. With Custom Date, the reminder comes on a day and at a time of its own. macOS gives it,
also while Quire is closed. When a row that repeats is ticked off, the next one is made below it.

macOS has to allow the reminders, and the calendars below. Quire asks when it is first opened, and
Settings has both under Permissions.

## Sidebar

Settings can also turn on Home, at the top of the sidebar, and turn Calendar and Tasks off. Home has the
pages you visited last, what comes up in the databases that Calendar shows, and what is left to do in those
that Tasks shows. Which pages were visited is only remembered on this computer.
The View menu opens all three, also those that are off.
Quire opens with the tabs that were there last or, if General in Settings says so, with Home and nothing else.

If a database has several dates, right-click its name in Calendar and choose with Show By which one its rows
are there by. Home goes by the same one; tasks and reminders do not.

Settings has large buttons for Home, Calendar and Tasks, and for favourites, as in Reminders. The calendar's says
how much there is today, that of the tasks how many are left, and that of a database how many rows it has
that are not done; Settings can leave the numbers out, and the next event on Home's. They are all in their colour, or, if Settings
says so, grey cards with it behind the icon only, and all in it while they are open. Home is above the
others and as wide as two of them, and says what comes up next in the calendar, and when. Right-click one to
give it another colour. The plain rows can show the same numbers and the next event at their end, if Settings
says so. Count in the menu of a favourite database has its number go by one of its views, and so by the
filters of that.

Tasks also shows the to-do lists of pages and what `TASK` queries on them find, once Add there has added
them. What is on them has no date.

## Colours

Settings has the colours of text and tags, and the text and background of inline code. It also imports the
colours of themes for the terminal [kitty](https://github.com/dexpota/kitty-themes), as `.conf` files: those of a dark
one are for while Quire is dark, and those of a light one for while it is light. When you import one alone, Quire
asks which of the two to use it for. Reset takes them out again.

## Attachments that nothing uses

A picture stays in `Attachments/` when it is taken out of a page. Clean Up… under Pages in Settings looks for files
there that nothing names any more, and moves them to the Bin once you agree. It goes by every text in the folder, or in
the whole vault if the folder is in one of Obsidian's, and also by the pages in the Bin. If one of them cannot be read,
nothing is moved. In the Bin they are one entry, which puts them all back or deletes them for good.

## Statistics

Page > Page Statistics counts the words, characters and paragraphs of a page, and says how long it
takes to read. Its title, equations, queries and the names of pages inside it are not counted.

## Templates

Page > Use as Template makes a page one to start others from, with File > New from Template… (⌥⌘N). In
a database, the templates are in the menu beside New, and are left out of its views.

## Tabs

⌘T opens a tab and ⌘W closes it; ⇧⌘W closes the window. The toolbar shows the tabs once there are two.
⌘-click a link or a page in the sidebar to open it in a tab behind this one. ⌃⇥ and ⌃⇧⇥ go through the
tabs, ⌘1 to ⌘8 show one by its place, and ⌘9 the last. Drag tabs to put them in order. They are there
again when Quire is next opened.

View > Open Split View… (⇧⌘D) shows another page beside what the tab shows, and so does Open in Split View
in the sidebar's menu. Drag the line between the two to share the room. A link opens on its own side, and
menus are about the side that was clicked last. A page is only ever on one side: opened on the other, the
two change places.

## Shortcuts

Settings has all shortcuts under Shortcuts. Click one and press the new keys; Delete removes it, and Esc
leaves it as it is. If another command has them already, Quire asks before it takes them from there. Export…
writes those you have changed into a file, which Import… reads on any system, with ⌘ on a Mac where others
have Ctrl. Keys that type or move through text, and those that belong to the system, can't be chosen.

## Spelling

Words are checked by macOS, in the languages that are set up there. Right-click one with red dots under it
for corrections, or to ignore or learn it. Edit > Spelling goes to the next one (⌘;) and turns the marks
off, as does Settings. Code, equations, links and addresses are left out.

## PDF

File > Export > PDF… asks for the paper, its orientation and the size of the text, and remembers them.

## Apple Calendar

A calendar view can be shown in Apple Calendar: choose Show in Apple Calendar… in the view's options, and then
whether it goes into a new calendar or one that there is already, whose own events stay as they are. That can be
one of Google, but a new one there has to be made on its website first. Quire keeps it up to date while it is
open. An event that is moved there, or made longer or shorter, changes the date of its page as well, and one that is
renamed changes its title, also if Quire is only opened later. If the same was changed in Quire too, that counts. An
event that is deleted there is put back. Which views are shown is remembered on this Mac.

## Spotlight

Spotlight finds pages by their titles and by what is in them, and opens them in Quire. For Quire's alone,
type `Quire` there and press Tab. It has the pages of the folder that is open, but not the templates.
System Settings > Spotlight turns this off.

## Queries

Type `/query` in a page for a table of all notes, to be narrowed down with filters. It is a code block
with the language `base`. Click Query above the table to see its text. Two other languages are read as
well, for those who know them from Obsidian's plugins:

- `dataview`: `TABLE`, `LIST` and `TASK`, with `FROM`, `WHERE`, `SORT`, `GROUP BY` and `LIMIT`.
  There is no `CALENDAR` or `FLATTEN`, and fields within the text (`key:: value`) are only found in
  tasks.

  `TASK` finds the to-do lines of notes. Ticking one off ticks it off in its note, and a click on
  its text opens that. Conditions can ask for `text`, `completed`, `tags`, `section` and `due`,
  among others, and for the properties of the note. Dates are read from `[due:: 2026-01-31]` and
  from 📅 2026-01-31. Only `[ ]` and `[x]` count as to-do lines, and not marks of other themes such
  as `[/]`.
- `sqlseal`: `SELECT … FROM files`, with `WHERE`, `GROUP BY`, `ORDER BY` and `LIMIT`, over the
  properties of all notes. There are no joins, and no sums. A block with the language `sql` stays code.

## Obsidian

The folder is also an Obsidian vault, and a vault can be opened in Quire. Both can be open at once.

- Pages link by name (`[[Page]]`), and links follow when a page is renamed or moved in Quire. Notes
  made in Obsidian are only rewritten where you change them.
- Databases are [Bases](https://help.obsidian.md/bases): columns, filters, sorting, groups, totals,
  formulas and rollups work in both, and changes made in either show in the other. Boards need an
  Obsidian that has the Kanban view; checked against 1.16.2.
- A base that gathers notes, by tag, folder, link or any other filter, finds the same ones in Quire.
  Its rows stay where they are; what is changed in a column is written to the note. Bases within a
  page work too, as ` ```base ` or `![[Name.base#View]]`.
- What Obsidian has no place for is kept under `quire:` in the `.base` file: colours of options,
  the calendar and timeline (tables in Obsidian), the order of rows set by hand, the default view
  (Obsidian opens the first).

Where the two differ:

- A formula that Obsidian cannot express, such as one with `sqrt` or `upper`, is left out of the
  base, and so are filters on it. An empty number counts as 0 in Quire and as nothing in Obsidian.
- Sorting by status goes by the order of the options in Quire and by the alphabet in Obsidian.
- The last day of a date range is a property of its own, `Due (end)`.
- Filters Quire has no words for are shown as they are, and can be removed.
- Plugins of Obsidian do not run in Quire; what they need stays in the text. Queries are the exception.

The app used to be called Sheaf. A `.sheaf/` folder is renamed when it is first opened, and `sheaf:`
in a `.base` file is read, and becomes `quire:` when the database is next changed.

A folder from before this, with `Name.database.json` files, is converted when it is first opened.
What was there before is kept in `.quire/before Obsidian …`.

## Source

- `../../crates/core`: documents, Markdown, links, databases, bases, formulas, files, settings, shortcuts, the guide.
  Nothing about the UI.
- `../shared`: the screens that all three apps have in common, such as the page, its editor and databases.
- `src`: the app. `cargo` feature `snapshot` adds a script driver (`src/snapshot.rs`) for testing.
