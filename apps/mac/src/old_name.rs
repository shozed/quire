//! Until 27.2 macOS knew Quire by another bundle identifier. What it keeps by that is carried over once,
//! and then goes.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, thread};

use objc2_foundation::{NSBundle, NSString, NSUserDefaults};

const OLD: &str = "app.quire.Quire";
const NEW: &str = "co.shoze.quire";

/// To be called before anything asks for the defaults, of which Sparkle has some: whether to look for
/// updates, and whether to install them.
pub fn leave() {
    // While it is being worked on it is no app, and leaves those of the one that is installed alone.
    if !NSBundle::mainBundle().bundleIdentifier().is_some_and(|own| own.to_string() == NEW) {
        return;
    }
    let defaults = NSUserDefaults::standardUserDefaults();
    let old = NSString::from_str(OLD);
    let Some(kept) = defaults.persistentDomainForName(&old) else {
        // Not right after an update, as Sparkle has its own files there until it is done.
        remove_files();
        return;
    };
    let own = defaults.persistentDomainForName(&NSString::from_str(NEW));
    for key in kept.allKeys() {
        let is_set = own.as_ref().is_some_and(|own| own.objectForKey(&key).is_some());
        if let Some(value) = kept.objectForKey(&key).filter(|_| !is_set) {
            // SAFETY: it was in defaults before, so it is of a kind that can be there.
            unsafe { defaults.setObject_forKey(Some(&value), &key) };
        }
    }
    thread::spawn(|| {
        // Those are what tells that this is still to be done, so they stay until it is.
        if take_back_reminders() {
            let old = NSString::from_str(OLD);
            NSUserDefaults::standardUserDefaults().removePersistentDomainForName(&old);
        }
    });
}

/// macOS goes on showing the reminders that it was given by the old name, beside the same ones by the new.
/// Only an app with the old name can take them back, so there is a small one within this. It is run as a copy
/// that goes again, as macOS would remember where an app with that name is. That is beside the settings, as
/// macOS does not listen to an app in the folder for temporary files.
fn take_back_reminders() -> bool {
    let kept = NSBundle::mainBundle().resourcePath();
    let Some(kept) = kept.map(|path| Path::new(&path.to_string()).join("Old Name")).filter(|kept| kept.exists())
    else {
        return true;
    };
    let Some(folder) = quire_core::system::home().map(|home| home.join("old-name")) else {
        return true;
    };
    let app = folder.join("Quire.app");
    let went_well = |command: &mut Command| command.status().is_ok_and(|status| status.success());
    let done = went_well(Command::new("/usr/bin/ditto").arg("--noqtn").arg(&kept).arg(&app))
        && went_well(&mut Command::new(app.join("Contents/MacOS/Quire")));
    fs::remove_dir_all(&folder).ok();
    done
}

/// Only what macOS and Sparkle make again by themselves.
fn remove_files() {
    let Some(library) = env::var_os("HOME").map(|home| PathBuf::from(home).join("Library")) else {
        return;
    };
    for place in ["Caches", "HTTPStorages"] {
        fs::remove_dir_all(library.join(place).join(OLD)).ok();
    }
    fs::remove_dir_all(library.join(format!("Saved Application State/{OLD}.savedState"))).ok();
}
