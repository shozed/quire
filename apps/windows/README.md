# Quire

Pages and databases in the manner of Notion, as a native Windows app. Written in Rust with
[GPUI](https://github.com/zed-industries/zed) and WinUI 3 controls from
[gpui-winui](https://crates.io/crates/gpui-winui).

Commands and paths below are from this folder, `apps/windows`.

## Build

```powershell
powershell -ExecutionPolicy Bypass -File scripts\bundle.ps1            # makes dist\Quire\quire.exe
powershell -ExecutionPolicy Bypass -File scripts\bundle.ps1 -Install   # and installs it for you
powershell -ExecutionPolicy Bypass -File scripts\bundle.ps1 -For x64   # makes dist\Quire-x64\quire.exe
```

`-Install` puts it into `%LOCALAPPDATA%\Programs\Quire`, with a shortcut in the Start menu. The installer of a
release uses the same folder.

`-For x64` or `-For arm64` builds for PCs of that kind on either kind. That needs its target once, by
`rustup target add x86_64-pc-windows-msvc` or `aarch64-pc-windows-msvc`, and the C++ build tools for it.

Needs Windows 10 or 11 (Mica needs Windows 11 22H2), [Rust](https://rustup.rs), and the Visual Studio
Build Tools with “Desktop development with C++” and a Windows SDK.

`cargo test` runs the tests of the app, and in `..\..\crates\core` those of what it shares with the others.

### On a Mac or Linux

```sh
brew install orbstack       # on a Mac, and open it once; elsewhere, Podman or Docker
scripts/bundle.sh           # makes both programs and the installer, or one program with --x64 or --arm64
```

They come out in the same places in `dist`. This is done in a container, with
[llvm-mingw](https://github.com/mstorsjo/llvm-mingw) in place of Microsoft's compiler. The tools are in the
image `quire-build-windows`, and what was compiled is in the volume of that name; `docker volume rm
quire-build-windows` gives the room back. When the container stops, and how much memory it gets, is told in
[the README for Linux](../linux/README.md). The tests only run on Windows, and so does Quire, so try what comes
out there before it is released.

`dist/quire-windows-setup.exe` is the installer, for both kinds of processor. It needs no administrator, adds Quire to
the Start menu and to Settings > Apps, and leaves pages and settings alone when it removes Quire. Updates go on as
without it. [NSIS](https://nsis.sourceforge.io) makes it from `packaging/setup`. It is not signed for Windows, so
SmartScreen warns of it the first time, as it does of the programs.

`packaging/shaders` has the shaders of GPUI, as Microsoft's compiler for them only runs on Windows. When a new
GPUI has other ones, `scripts/bundle.sh` stops and says so. Then run
`powershell -ExecutionPolicy Bypass -File scripts\shaders.ps1` on Windows, and commit what it changed.

## Release

Quire looks once a day for a newer version in [the releases](https://github.com/shozed/quire/releases) of this
repository, where the Mac version is as well, and puts it in place when it is next quit. Settings has switches for both, and one
to look each time Quire is opened too. File > Check for Updates… looks at once.

All systems are released at once by [`../../scripts/release.sh`](../../README.md#release). For Windows alone:

1. Give `Cargo.toml` the next version, commit that and push `main`.
2. Run `scripts/bundle.sh`, or on Windows `scripts\bundle.ps1 -For arm64` and `scripts\bundle.ps1 -For x64`.
   They make `dist/quire-windows-arm64.exe` and `dist/quire-windows-x64.exe`.
3. On the Mac that has the key of the updates in its Keychain, run
   `scripts/release.sh dist/quire-windows-arm64.exe dist/quire-windows-x64.exe "- What is new, in Markdown"`.
   The text can be left out. Add `dist/quire-windows-setup.exe` before it if there is one.

The script signs both and pushes them to GitHub, where a workflow makes the release, or adds the files to the
one that this version has already, as for the Mac. How the key is set up is said in the README of the Mac version.

A program without its `.sig` file beside it in the release is passed over by Quire, and one with a wrong
signature is refused. Versions before 2027.1.17 do not look for updates.

## Where things are

You choose the folder on first launch, and can change it with File > Choose Folder… (Ctrl+O).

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

## Tables

The cells of a table take the same formatting as other text, and `/` has what else fits there: lists, boxes to
tick, links and equations. Tab goes to the next cell, Enter to the one below, and Shift+Enter breaks a line within
one. Drag the line between two columns to share the room, and double-click it to have all as wide again. Rows and
columns are added, moved and removed in the menu of a right click. Pictures, headings and databases do not go
into a cell, as Markdown has no place for them there.

## Finding text

Ctrl+F finds text on the page, and Ctrl+H also replaces it, one by one or all at once.

## Databases

Click the name of a column to change the name, its icon and what else there is to it. To pick several entries,
drag a frame over them from beside their names, in any view, or click them with Shift or Ctrl held. A right click then
is for all of them, and Backspace moves them to the bin.

Drag the line at the end of a column's name to make the column wider or narrower, and double-click it to have the
column as wide as what is in it.

`/view` in a page shows a view of a database that there is already. Changes there are made in the database itself.

## Equations

Equations are set with the LaTeX on your computer: [MiKTeX](https://miktex.org/download) or TeX Live.
Type `$x^2$` for one within a line, and `$$` and a space, or `/equation`, for one on a line of its own.
Its source shows while the caret is in it, with a preview below. Enter ends it and Shift+Enter breaks a line within it.

Packages such as `mhchem`, `siunitx`, `physics`, `cancel` and `tikz-cd` are loaded for equations that
use them. If one is not installed, Quire shows the command that installs it.

## Dates

A date can be typed as `2026-01-31`, `20260131`, `31012026` or `31/01/2026`, with the day before the
month, or as `tomorrow`. A time may follow, as in `31/01/2026 09:30`, and `→` or `to` makes a range.
The switches below the calendar do the same. With an end date, click the first day and then the last one.
Files always have it as `2026-01-31`.

Settings has other ways to write dates, under General. With the month first, as in `01/31/2026`, dates are
also read like that. Dates that were put into text before stay as they were written.

The date a row is due by can also have a reminder and come round again; both are set where its date is, and
in the row's menu. With Custom Date, the reminder comes on a day and at a time of its own. Windows gives it,
also while Quire is closed. When a row that repeats is ticked off, the next one is made below it.

Windows has to allow the reminders. Settings has that under Permissions.

## Sidebar

Settings can also turn on Home, at the top of the sidebar, and turn Calendar and Tasks off. Home has the
pages you visited last, what comes up in the databases that Calendar shows, and what is left to do in those
that Tasks shows. Which pages were visited is only remembered on this computer.
The View menu opens all three, also those that are off.
Quire opens with the tabs that were there last or, if General in Settings says so, with Home and nothing else.

If a database has several dates, right-click its name in Calendar and choose with Show By which one its rows
are there by. Home goes by the same one; tasks and reminders do not.

Settings has large buttons for Home, Calendar and Tasks, and for favourites. The calendar's says how much there is
today, that of the tasks how many are left, and that of a database how many rows it has that are not done;
Settings can leave the numbers out, and the next event on Home's. They are all in their colour, or, if Settings says so, grey cards with it
behind the icon only, and all in it while they are open. Home is above
the others and as wide as two of them, and says what comes up next in the calendar, and when. Right-click
one to give it another colour. The plain rows can show the same numbers and the next event at their end, if
Settings says so. Count in the menu of a favourite database has its number go by one of its views, and so by
the filters of that.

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

Page > Page Statistics counts the words, characters and paragraphs of a page, and says how long it takes to
read. Its title, equations, queries and the names of pages inside it are not counted.

## Templates

Page > Use as Template makes a page one to start others from, with File > New from Template… (Ctrl+Alt+N). In
a database, the templates are in the menu beside New, and are left out of its views.

## Tabs

Ctrl+T opens a tab and Ctrl+W closes it; Ctrl+Shift+W closes the window. Ctrl+click a link or a page in the
pane to open it in a tab behind this one. Ctrl+Tab and Ctrl+Shift+Tab go through the tabs, Ctrl+1 to Ctrl+8
show one by its place, and Ctrl+9 the last. Drag tabs to put them in order. They are there again when Quire is
next opened.

View > Open Split View… (Ctrl+Shift+D) shows another page beside what the tab shows, and so does Open in Split
View in the sidebar's menu. Drag the line between the two to share the room. A link opens on its own side, and
menus are about the side that was clicked last. A page is only ever on one side: opened on the other, the
two change places.

## Shortcuts

Settings has all shortcuts under Shortcuts. Click one and press the new keys; Backspace removes it, and Esc
leaves it as it is. If another command has them already, Quire asks before it takes them from there. Export…
writes those you have changed into a file, which Import… reads on any system, with ⌘ on a Mac where others
have Ctrl. Keys that type or move through text, and those that belong to the system, can't be chosen.

## Spelling

Words are checked by Windows, in the languages that are set up there and have a dictionary. Right-click one
with a red wave under it for corrections, or to ignore or learn it. Edit > Spelling goes to the next one (F7)
and turns the marks off, as does Settings. Code, equations, links and addresses are left out.

## PDF

File > Export > PDF… asks for the paper, its orientation and the size of the text, and remembers them.

## Calendar files

A calendar view can be kept in an `.ics` file: choose Keep in a Calendar File… in the view's options, and
subscribe to or import that file in another calendar app. Quire keeps it up to date while it is open. It goes
one way. Which views are kept is remembered on this computer.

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
- `../shared`: the screens that all three apps have in common, such as the page, its editor and databases. Those in
  `../shared/windows-linux` are the same on Windows and Linux.
- `src`: the app. `win.rs` has what only Windows can do: reminders, `quire:` links and pictures of
  equations. `spelling.rs` asks the dictionaries of Windows, `sheet.rs` has its dialog for a PDF, and
  `updates.rs` brings new versions.
