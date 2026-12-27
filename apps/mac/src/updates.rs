//! New versions of Quire. Sparkle looks for them, shows them and puts them in the place of this one.
//!
//! It is in the app bundle, and only loaded once the app runs, so that Quire builds without it. What has
//! no key to check updates with, such as a build from before there was one, does without them.

use std::cell::OnceCell;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{msg_send, sel};
use objc2_foundation::{NSBundle, NSString, ns_string};

/// Of this Quire, as people see it.
pub const VERSION: &str = quire_core::version_shown(env!("CARGO_PKG_VERSION"));

thread_local! {
    /// What Sparkle calls the controller. It has the updater, and its windows.
    static CONTROLLER: OnceCell<Retained<AnyObject>> = const { OnceCell::new() };
}

/// Begins to look for updates now and then, and also at once if that is wanted. To be called once, when
/// the app is up.
pub fn start(at_once: bool) {
    if let Some(controller) = load() {
        CONTROLLER.with(|own| own.set(controller).ok());
    }
    // Sparkle wants this right after it has begun, or its own times would be upset.
    if at_once && checks() {
        with(|updater| unsafe {
            let _: () = msg_send![updater, checkForUpdatesInBackground];
        });
    }
}

fn load() -> Option<Retained<AnyObject>> {
    let own = NSBundle::mainBundle();
    own.objectForInfoDictionaryKey(ns_string!("SUPublicEDKey"))?;
    let folder = own.privateFrameworksPath()?;
    let place = NSString::from_str(&format!("{folder}/Sparkle.framework"));
    let framework = NSBundle::bundleWithPath(&place)?;
    if !unsafe { framework.load() } {
        eprintln!("could not load Sparkle, so there are no updates");
        return None;
    }
    let class = AnyClass::get(c"SPUStandardUpdaterController")?;
    let none = None::<&AnyObject>;
    unsafe {
        let new: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![
            new,
            initWithStartingUpdater: true,
            updaterDelegate: none,
            userDriverDelegate: none,
        ]
    }
}

fn with<T>(ask: impl FnOnce(&AnyObject) -> T) -> Option<T> {
    CONTROLLER.with(|own| {
        let updater: Retained<AnyObject> = unsafe { msg_send![&**own.get()?, updater] };
        Some(ask(&updater))
    })
}

/// Whether this Quire can be updated at all.
pub fn are_there() -> bool {
    CONTROLLER.with(|own| own.get().is_some())
}

/// Whether one can look for them now, and not while that is going on.
pub fn can_check() -> bool {
    with(|updater| unsafe { msg_send![updater, canCheckForUpdates] }).unwrap_or_default()
}

/// Looks for one, and says so also when there is none.
pub fn check() {
    CONTROLLER.with(|own| {
        let Some(controller) = own.get() else {
            return;
        };
        // It opens a window, of which GPUI wants to be told. It is busy with the click until later.
        let none = None::<&AnyObject>;
        let _: () = unsafe {
            msg_send![
                &**controller,
                performSelector: sel!(checkForUpdates:),
                withObject: none,
                afterDelay: 0f64,
            ]
        };
    });
}

/// Whether it looks for them by itself.
pub fn checks() -> bool {
    with(|updater| unsafe { msg_send![updater, automaticallyChecksForUpdates] }).unwrap_or_default()
}

pub fn set_checks(on: bool) {
    with(|updater| unsafe {
        let _: () = msg_send![updater, setAutomaticallyChecksForUpdates: on];
    });
}

/// Whether it also installs them by itself, when Quire is next quit.
pub fn installs() -> bool {
    with(|updater| unsafe { msg_send![updater, automaticallyDownloadsUpdates] }).unwrap_or_default()
}

pub fn set_installs(on: bool) {
    with(|updater| unsafe {
        let _: () = msg_send![updater, setAutomaticallyDownloadsUpdates: on];
    });
}
