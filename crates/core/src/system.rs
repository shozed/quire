//! Where the system has things: the folder for what the app remembers, and other programs.

use std::env;
use std::path::PathBuf;

/// Whether this is the app for the Mac, for what looks or reads differently there.
pub const MAC: bool = cfg!(target_os = "macos");

/// What the folders of the app are called on Linux. One that is worked on has others than the one that is used.
pub const NAME: &str = if cfg!(debug_assertions) {
    "quire-devel"
} else {
    "quire"
};

/// The folder for what the app remembers on this computer.
pub fn home() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        Some(PathBuf::from(env::var_os("HOME")?).join("Library/Application Support/Quire"))
    } else if cfg!(windows) {
        Some(PathBuf::from(env::var_os("APPDATA")?).join("Quire"))
    } else {
        Some(folder("XDG_CONFIG_HOME", ".config")?.join(NAME))
    }
}

/// One of the folders of the XDG specification: what `variable` says, or else `usual` in the home folder.
pub fn folder(variable: &str, usual: &str) -> Option<PathBuf> {
    let own = env::var_os(variable)
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute());
    own.or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(usual)))
}

/// A program, if it is there.
pub fn program(name: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|place| place.join(name))
        .find(|file| file.is_file())
}
