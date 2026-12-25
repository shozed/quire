//! Asking before something goes that cannot be brought back.

use block2::RcBlock;
use futures::channel::oneshot;
use gpui::AsyncApp;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertStyle, NSApplication, NSModalResponse,
};
use objc2_foundation::NSString;
use std::cell::Cell;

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
        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Warning);
        alert.setMessageText(&NSString::from_str(&message));
        alert.setInformativeText(&NSString::from_str(detail));
        let does = alert.addButtonWithTitle(&NSString::from_str(verb));
        does.setHasDestructiveAction(true);
        does.setKeyEquivalent(&NSString::new());
        // AppKit gives a button of this name the Escape key by itself.
        alert.addButtonWithTitle(&NSString::from_str("Cancel"));
        let (tell, answered) = oneshot::channel();
        let tell = Cell::new(Some(tell));
        let done = RcBlock::new(move |response: NSModalResponse| {
            if let Some(tell) = tell.take() {
                tell.send(response == NSAlertFirstButtonReturn).ok();
            }
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&done));
        answered
    };
    answered.await.unwrap_or(false)
}
