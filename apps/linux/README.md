# Quire

Pages and databases in the manner of Notion, as a native Linux app. Written in Rust with
[GPUI](https://github.com/zed-industries/zed), and with the colours, fonts, icons and controls of the desktop
from [native-theme-gpui](https://crates.io/crates/native-theme-gpui): it looks like GNOME on GNOME and like
Plasma on Plasma, and follows when they change. On GNOME it is laid out as libadwaita apps
are, with the preferences in the window itself. Runs on Wayland and X11.

Commands and paths below are from this folder, `apps/linux`.

## Install

On Fedora, with `rpm-build` installed:

```sh
sudo dnf builddep packaging/fedora/quire.spec
scripts/bundle.sh --fedora              # makes an RPM in dist
sudo dnf install dist/quire-*.$(uname -m).rpm
```

On Arch Linux, with `base-devel` installed:

```sh
scripts/bundle.sh --arch -s             # makes a package in dist; -s installs what it takes to build it
sudo pacman -U dist/quire-*-$(uname -m).pkg.tar.*
```

On Debian 13, Ubuntu 24.04, Linux Mint 22 and later ones, with the packages installed that are listed further down:

```sh
scripts/bundle.sh --debian              # makes a package in dist
sudo apt install ./dist/quire_*_$(dpkg --print-architecture).deb
```

On a Mac, or for another system or processor than the one you are on, the same script builds in a container:

```sh
brew install orbstack                   # on a Mac, and open it once; elsewhere, Podman or Docker
scripts/bundle.sh --fedora --arch --debian                 # all three packages, for the processor of this computer
scripts/bundle.sh --fedora --arch --debian --x64           # for Intel and AMD
scripts/bundle.sh --fedora --arch --debian --x64 --arm64   # all six
```

The packages are in `dist`. The first time takes some minutes, as it fetches the tools and compiles everything;
after that, all six take one or two. What is asked for at once is only compiled once for each processor, and
always at the full speed of this one. The tools are in the image `quire-build`, and what was compiled is in the
volume of that name; `docker volume rm quire-build` gives the room back. The container stops when the build is
done, fails or is ended with Ctrl-C, and so does OrbStack, unless it was running before.

How much is compiled at once depends on the memory that OrbStack may use, 2 GB for each. It is set in its settings,
or with `orb config set memory_mib 24576` for 24 GB.

`scripts/container.sh` runs anything else in the same container, so that a Mac is enough to work on it:

```sh
scripts/container.sh cargo test
scripts/container.sh cargo test --manifest-path ../../crates/core/Cargo.toml
scripts/container.sh cargo clippy --all-targets
```

Elsewhere, or without a package:

```sh
scripts/bundle.sh                       # makes dist/quire, to be put anywhere
scripts/bundle.sh --install             # or installs it for you, in ~/.local
```

That needs [Rust](https://rustup.rs), a C++ compiler, clang, CMake, pkg-config, and the development files of
Fontconfig, FreeType, Wayland, XCB and xkbcommon with their parts for X11. On Debian and Ubuntu:

```sh
sudo apt install build-essential clang cmake pkg-config libfontconfig-dev libfreetype-dev libwayland-dev \
  libx11-xcb-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
```

`cargo test` runs the tests of the app, and in `../../crates/core` those of what it shares with the others. A
debug build is an app of its own, with its own settings.

Some of it is done by other programs, which only have to be there for that:

| For | What does it |
| --- | --- |
| Choosing files and folders | `xdg-desktop-portal`, with the part of it for your desktop |
| Equations | LaTeX, and `pdftocairo` from Poppler |
| Pages as PDFs | Chromium or a browser made of it, or WeasyPrint |
| Reminders while Quire is closed | systemd |
| Spelling | The dictionaries of Hunspell for your languages |
| Updates | `curl`, and `pkexec` where Quire is installed as a package |

## Release

Quire looks once a day for a newer version in [the releases](https://github.com/shozed/quire/releases) of this
repository, where the versions for the Mac and for Windows are as well. If it was installed as a package, the new one goes to dnf,
pacman or apt, once you have said so and given your password. Otherwise it is put in place when Quire is next quit.
Settings has switches for that, and one to look each time Quire is opened too. Check for Updates… in the main
menu looks at once. A Quire in a folder that you may not write to, or on an image-based Fedora, is not updated by
itself.

All systems are released at once by [`../../scripts/release.sh`](../../README.md#release). For Linux alone:

1. Give `Cargo.toml` the next version, commit that and push `main`.
2. Run `scripts/bundle.sh --fedora --arch --debian --x64 --arm64`. It makes the six packages, and the programs alone.
3. On the Mac that has the key of the updates in its Keychain, run
   `scripts/release.sh "- What is new, in Markdown"`. The text can be left out.

The script signs all eight and pushes them to GitHub, where a workflow makes the release, or adds the files to the
one that this version has already, as for the Mac. How the key is set up is said in the README of the Mac version.

A file without its `.sig` beside it in the release is passed over by Quire, and one with a wrong signature is
refused. Versions for Linux before 2027.1.19 do not look for updates.

## Where things are

You choose the folder on first launch, and can change it with Choose Folder… (Ctrl+O) in the main menu.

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
in it is left as it is, but Add Welcome Guide… in the main menu (under Help outside GNOME) puts the guide in
there too, after asking. It comes beside what is there: nothing is overwritten or deleted, and where a page
of the guide is called like one of yours, links to yours say which one is meant.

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

Equations are set with the LaTeX on your computer, from your distribution or from
[TeX Live](https://tug.org/texlive/) itself.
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
in the row's menu. With Custom Date, the reminder comes on a day and at a time of its own.
When a row that repeats is ticked off, the next one is made below it.

A timer of systemd (`quire-reminders.timer`, among those of your user) gives the reminders while Quire is closed.
It is there only as long as something is to come. Without systemd, they come while Quire is open.
Settings (Preferences on GNOME) says under Permissions whether the desktop lets them through.

## Sidebar

Settings can also turn on Home, at the top of the sidebar, and turn Calendar and Tasks off. Home has the
pages you visited last, what comes up in the databases that Calendar shows, and what is left to do in those
that Tasks shows. Which pages were visited is only remembered on this computer.
Ctrl+Shift+H opens Home even if it is off. Outside GNOME, View in the main menu opens all three.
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

Page Statistics, in a page's menu, counts the words, characters and paragraphs of a page, and says how long
it takes to read. Its title, equations, queries and the names of pages inside it are not counted.

## Templates

Use as Template, in a page's menu, makes it one to start others from, with New from Template… (Ctrl+Alt+N). In
a database, the templates are in the menu beside New, and are left out of its views.

## Tabs

Ctrl+T opens a tab and Ctrl+W closes it; Ctrl+Shift+W closes the window. Ctrl+click a link or a page in the
pane to open it in a tab behind this one. Ctrl+Tab and Ctrl+Shift+Tab go through the tabs, Ctrl+1 to Ctrl+8
show one by its place, and Ctrl+9 the last. Drag tabs to put them in order. They are there again when Quire is
next opened. They are only shown if there are several.

View > Open Split View… (Ctrl+Shift+D) shows another page beside what the tab shows, and so does Open in Split
View in the sidebar's menu. Drag the line between the two to share the room. A link opens on its own side, and
menus are about the side that was clicked last. A page is only ever on one side: opened on the other, the
two change places.

## Shortcuts

Settings (Preferences on GNOME) has all shortcuts under Shortcuts. Click one and press the new keys;
Backspace removes it, and Esc leaves it as it is. If another command has them already, Quire asks before it
takes them from there. Export… writes those you have changed into a file, which Import… reads on any system,
with ⌘ on a Mac where others have Ctrl. Keys that type or move through text, and those that belong to the
system, can't be chosen.

## Spelling

Words are checked with the dictionaries of Hunspell that are installed for the languages of your system, and
for English. They are packages of their own, such as `hunspell-de` on Fedora and Arch Linux, and `hunspell-de-de` on Debian and Ubuntu.
Words that you add are also known to other apps that check with Enchant. Right-click one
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
- `src`: the app. `linux.rs` has what it asks of the desktop: reminders, `quire:` links, and the programs for PDFs.
  `theme.rs` has the look of the desktop, and `glyphs.rs` finds an icon for each of the symbols that pages from a
  Mac can have. `dictionaries.rs` reads those of Hunspell, and `updates.rs` brings new versions.
- `packaging`: what makes packages for Arch Linux and Fedora, and the desktop file, by which `quire:` links open.
  `co.shoze.quire.metainfo.xml` is what apps such as GNOME Software tell about Quire. The packages
  for Debian and Ubuntu are made by `scripts/debian.sh`.
- `vendor/gpui-pre-wgpu`: the part of GPUI that draws, changed so that variable fonts can be bold.
