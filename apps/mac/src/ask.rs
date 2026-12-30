//! What macOS shows as an alert on the window: a question before something goes that cannot be brought
//! back, and word of what went wrong.

use block2::RcBlock;
use futures::FutureExt;
use futures::channel::oneshot;
use gpui::AsyncApp;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSMenu, NSMenuItem,
    NSModalResponse, NSPopUpButton, NSWindow,
};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use std::cell::Cell;

use crate::permissions::Permission;

/// True if it is to be done. Return does not do it, as it would with the first button of an alert.
///
/// To be awaited within a task of its own: AppKit tells the window at once that it is no longer the
/// key one, which GPUI must be free to hear.
pub async fn destroys(message: String, detail: &str, verb: &str, _: &AsyncApp) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(window) = app.mainWindow().or_else(|| app.keyWindow()) else {
        return false;
    };
    let answered = {
        let alert = alert(&message, detail, mtm);
        let does = alert.addButtonWithTitle(&NSString::from_str(verb));
        does.setHasDestructiveAction(true);
        does.setKeyEquivalent(&NSString::new());
        // AppKit gives a button of this name the Escape key by itself.
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        show(&alert, &window)
    };
    answered.await.unwrap_or(false)
}

/// Something that there is to do, which Return does. True if it is to be done. As above, for a task of its own.
pub async fn offers(title: String, detail: String, verb: &str, close: &str, _: &AsyncApp) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(window) = app.mainWindow().or_else(|| app.keyWindow()) else {
        return false;
    };
    let answered = {
        let alert = alert(&title, &detail, mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert.addButtonWithTitle(&NSString::from_str(verb));
        alert.addButtonWithTitle(&NSString::from_str(close));
        show(&alert, &window)
    };
    answered.await.unwrap_or(false)
}

/// Has one of two things picked, of which Return does the first. True for that, and `None` if it is to be
/// neither. As above, for a task of its own.
pub async fn picks(
    title: String,
    detail: String,
    verbs: [&str; 2],
    _: &AsyncApp,
) -> Option<bool> {
    let mtm = MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    let window = app.mainWindow().or_else(|| app.keyWindow())?;
    let answered = {
        let alert = alert(&title, &detail, mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        for verb in verbs.into_iter().chain(["Cancel"]) {
            alert.addButtonWithTitle(&NSString::from_str(verb));
        }
        show_all(&alert, &window)
    };
    match answered.await.unwrap_or(2) {
        0 => Some(true),
        1 => Some(false),
        _ => None,
    }
}

/// Something that is only to be known. As above, for a task of its own.
pub async fn says(title: String, detail: String, _: &AsyncApp) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(window) = app.mainWindow().or_else(|| app.keyWindow()) else {
        return;
    };
    let answered = {
        let alert = alert(&title, &detail, mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        show_all(&alert, &window)
    };
    answered.await.ok();
}

/// Has one of several things picked from a pop-up menu, which has them under headings. The answer counts
/// them from the first to the last, and is `None` if it is not to be done. As above, for a task of its own.
pub async fn chooses(
    message: String,
    detail: &str,
    verb: &str,
    groups: Vec<(String, Vec<String>)>,
    first: usize,
    _: &AsyncApp,
) -> Option<usize> {
    let mtm = MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    let window = app.mainWindow().or_else(|| app.keyWindow())?;
    let area = NSRect::new(NSPoint::ZERO, NSSize::new(228., 26.));
    let button = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm), area, false);
    let answered = {
        let menu = NSMenu::new(mtm);
        let mut count = 0;
        for (heading, titles) in groups {
            let heading = NSMenuItem::sectionHeaderWithTitle(&NSString::from_str(&heading), mtm);
            // Or it would be taken for the first of them.
            heading.setTag(-1);
            menu.addItem(&heading);
            for title in titles {
                let item = NSMenuItem::new(mtm);
                item.setTitle(&NSString::from_str(&title));
                item.setTag(count);
                menu.addItem(&item);
                count += 1;
            }
        }
        button.setMenu(Some(&menu));
        button.selectItemWithTag(first as isize);
        let alert = alert(&message, detail, mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert.setAccessoryView(Some(&button));
        alert.addButtonWithTitle(&NSString::from_str(verb));
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        show(&alert, &window)
    };
    let does = answered.await.unwrap_or(false);
    does.then(|| button.selectedTag())
        .and_then(|tag| usize::try_from(tag).ok())
}

/// Something that went wrong, or that macOS does not let the app do.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub title: String,
    pub detail: String,
    /// What it takes to put it right.
    missing: Option<Permission>,
}

impl Trouble {
    pub fn new(title: impl Into<String>, detail: impl ToString) -> Self {
        Self {
            title: title.into(),
            detail: sentence(&detail.to_string()),
            missing: None,
        }
    }

    pub fn refused(permission: Permission) -> Self {
        let (title, detail) = permission.refusal();
        Self {
            missing: Some(permission),
            ..Self::new(title, detail)
        }
    }
}

/// Errors come as anything from a few words to whole sentences.
pub fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut letters = text.chars();
    let Some(first) = letters.next() else {
        return String::new();
    };
    let end = if text.ends_with(['.', '!', '?', '…']) {
        ""
    } else {
        "."
    };
    format!("{}{}{end}", first.to_uppercase(), letters.as_str())
}

/// Tells of it on the window, until it is dismissed. As above, for a task of its own.
pub async fn tell(trouble: Trouble, window: &NSWindow, cx: &AsyncApp) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let answered = {
        let alert = alert(&trouble.title, &trouble.detail, mtm);
        if trouble.missing.is_some() {
            alert.addButtonWithTitle(&NSString::from_str("Open System Settings…"));
            let later = alert.addButtonWithTitle(&NSString::from_str("Not Now"));
            later.setKeyEquivalent(&NSString::from_str("\u{1b}"));
        } else {
            alert.addButtonWithTitle(&NSString::from_str("OK"));
        }
        show(&alert, window)
    };
    let first = answered.await.unwrap_or(false);
    if let Some(permission) = trouble.missing.filter(|_| first) {
        cx.update(|cx| cx.open_url(&permission.place()));
    }
}

fn alert(message: &str, detail: &str, mtm: MainThreadMarker) -> Retained<NSAlert> {
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Warning);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(detail));
    alert
}

/// Shows it on the window, and says whether its first button was pressed.
fn show(
    alert: &NSAlert,
    window: &NSWindow,
) -> impl Future<Output = Result<bool, oneshot::Canceled>> + use<> {
    show_all(alert, window).map(|button| Ok(button? == 0))
}

/// Shows it on the window, and says which of its buttons was pressed.
fn show_all(alert: &NSAlert, window: &NSWindow) -> oneshot::Receiver<isize> {
    let (tell, answered) = oneshot::channel();
    let tell = Cell::new(Some(tell));
    let done = RcBlock::new(move |response: NSModalResponse| {
        if let Some(tell) = tell.take() {
            tell.send(response - NSAlertFirstButtonReturn).ok();
        }
    });
    alert.beginSheetModalForWindow_completionHandler(window, Some(&done));
    answered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(
            sentence("permission denied (os error 13)"),
            "Permission denied (os error 13)."
        );
        assert_eq!(sentence("There is no room."), "There is no room.");
        assert_eq!(sentence("übrig"), "Übrig.");
        assert_eq!(sentence(" "), "");
    }
}
