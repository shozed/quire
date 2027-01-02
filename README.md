# Quire

Pages and databases in the manner of Notion, kept as Markdown in a folder of your own. There is an app for
each system, made with the controls of that system:

| | |
| --- | --- |
| [`apps/mac`](apps/mac) | For macOS |
| [`apps/windows`](apps/windows) | For Windows |
| [`apps/linux`](apps/linux) | For Linux, with packages for Arch, Fedora, Debian and Ubuntu |
| [`apps/shared`](apps/shared) | The screens that are the same in all of them, or in those for Windows and Linux |
| [`crates/core`](crates/core) | What all of them share and is not about the screen: documents, Markdown, databases, formulas, files, settings, shortcuts, the welcome guide |
| `scripts` | Builds and releases all of them at once, and has what all releases need: the key that updates are signed with, and Sparkle, which signs them |

The README of each says how it is built, tested and released. Everything there is run from the folder of the
app, such as

```sh
cd apps/mac
scripts/bundle.sh
```

A Mac can build all of them at once, with [Rust](https://rustup.rs) and [OrbStack](https://orbstack.dev), which
`brew install orbstack` installs, and which has to be opened once:

```sh
scripts/bundle.sh                # the Mac app, both programs and the installer for Windows, all six packages for Linux
scripts/bundle.sh mac windows    # or only some
```

It says where everything is when it is done, and installs and releases nothing. The first time takes some
minutes, as the tools for Windows and Linux are fetched. Tests are not run by it.

Each app has a workspace, a `Cargo.lock` and a version of its own, as they are drawn by different versions of
GPUI; `crates/core` has none. A change to it is one to all three apps, so test it there, with `cargo test`, and
build each app before it is next released.

`apps/shared` is no crate, as its files need the GPUI of the app they are in. Each app takes them in as modules of
its own, by a `#[path]` in its `main.rs`, and those in `apps/shared/windows-linux` are only for these two. What a
system has its own of, such as `menu.rs`, stays in the app under the same name, and the shared files ask that. Where
only a part of a file is the same, as in `shell.rs`, `theme.rs` and `controls.rs`, that part is in the shared file of
the same name, which the app's own takes in by a `#[path]` at its top. So a change there has to compile, and its
tests to pass, in every app that has the file.

## Versions

A version is the year, a number that goes up when there is something new, and one for what is only repaired:
`27.1`, `27.1.1`, `27.2`. Cargo wants all three, so `27.1` is `27.1.0` in each `Cargo.toml`, and without the nought
everywhere else.

Until `27.1` they were like `2027.1.22`, and releases were in
[quire-releases](https://github.com/shozed/quire-releases). For those who still have one of these, `27.1` is there
too, as `2027.1.23`. So that it counts as newer, the Mac app has a build number such as `2700.1.0`, and the package
for Fedora an epoch. Both have to stay.

## Release

On the Mac that has the key of the updates in its Keychain:

1. Give the `Cargo.toml` of all three apps the same next version, commit that and push `main`.
2. Run `scripts/release.sh "- What is new, in Markdown"`. The text is shown with the update, and can be left out,
   or changed on GitHub later.

That builds everything, signs it, and puts it into one release in [the
releases](https://github.com/shozed/quire/releases) of this repository with a single push, tagged with the last
commit. If one app does not build, nothing is released. To try the builds first, run `scripts/bundle.sh`, and
then `scripts/release.sh --built "…"`, which releases what that has made and builds nothing. How the key is set
up is said in the [README of the Mac app](apps/mac/README.md#release). Each app has a `scripts/release.sh` of
its own too, for a version that is only for that system.
