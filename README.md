# Quire

Pages and databases in the manner of Notion, kept as Markdown in a folder of your own. There is an app for
each system, made with the controls of that system:

| | |
| --- | --- |
| [`apps/mac`](apps/mac) | For macOS |
| [`apps/windows`](apps/windows) | For Windows |
| [`apps/linux`](apps/linux) | For Linux, with packages for Arch and Fedora |
| [`crates/core`](crates/core) | What all of them share: documents, Markdown, databases, formulas, files |
| `scripts` | Builds all of them at once, and has what all releases need: the key that updates are signed with, and Sparkle, which signs them |

The README of each says how it is built, tested and released. Everything there is run from the folder of the
app, such as

```sh
cd apps/mac
scripts/bundle.sh
```

A Mac can build all of them at once, with [Rust](https://rustup.rs) and `brew install container`:

```sh
scripts/bundle.sh                # the Mac app, both programs for Windows, all four packages for Linux
scripts/bundle.sh mac windows    # or only some
```

It says where everything is when it is done, and installs and releases nothing. The first time takes some
minutes, as the tools for Windows and Linux are fetched. Tests are not run by it.

Each app has a workspace, a `Cargo.lock` and a version of its own, as they are drawn by different versions of
GPUI; `crates/core` has none. A change to it is one to all three apps, so test it there, with `cargo test`, and
build each app before it is next released.
