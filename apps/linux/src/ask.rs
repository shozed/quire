//! Dialogs on the window: a question before something goes that cannot be brought back, and word of what
//! went wrong.

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, AsyncApp};

use crate::float::{self, Dialog};
use crate::permissions::Permission;

/// True if it is to be done. Enter does not do it.
pub async fn destroys(message: String, detail: &str, verb: &str, cx: &mut AsyncApp) -> bool {
    let dialog = Dialog {
        title: message.into(),
        detail: detail.to_owned().into(),
        verb: Some(verb.to_owned().into()),
        close: "Cancel".into(),
        eager: false,
    };
    show_in_front(dialog, cx).await
}

/// Something that there is to do, which Enter does. True if it is to be done.
pub async fn offers(title: String, detail: String, verb: &str, close: &str, cx: &mut AsyncApp) -> bool {
    let dialog = Dialog {
        title: title.into(),
        detail: detail.into(),
        verb: Some(verb.to_owned().into()),
        close: close.to_owned().into(),
        eager: true,
    };
    show_in_front(dialog, cx).await
}

/// Something that is only to be known.
pub async fn says(title: String, detail: String, cx: &mut AsyncApp) {
    let dialog = Dialog {
        title: title.into(),
        detail: detail.into(),
        verb: None,
        close: "OK".into(),
        eager: false,
    };
    show_in_front(dialog, cx).await;
}

async fn show_in_front(dialog: Dialog, cx: &mut AsyncApp) -> bool {
    match cx.update(|cx| cx.active_window().or_else(|| cx.windows().first().copied())) {
        Some(window) => show(dialog, window, cx).await,
        None => false,
    }
}

/// Something that went wrong, or that the desktop does not let the app do.
#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub title: String,
    pub detail: String,
    /// What it takes to put it right.
    missing: Option<Permission>,
}

impl Trouble {
    pub fn new(title: impl Into<String>, detail: impl ToString) -> Self {
        Self { title: title.into(), detail: sentence(&detail.to_string()), missing: None }
    }

    pub fn refused(permission: Permission) -> Self {
        let (title, detail) = permission.refusal();
        Self { missing: Some(permission), ..Self::new(title, detail) }
    }
}

/// Errors come as anything from a few words to whole sentences.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut letters = text.chars();
    let Some(first) = letters.next() else {
        return String::new();
    };
    let end = if text.ends_with(['.', '!', '?', '…']) { "" } else { "." };
    format!("{}{}{end}", first.to_uppercase(), letters.as_str())
}

/// Tells of it on the window, until it is dismissed.
/// What was picked in a dialog of the desktop, or nothing. Such dialogs come from a program of their own, and
/// without it nothing would seem to happen.
pub async fn picked<T>(asked: oneshot::Receiver<gpui::Result<Option<T>>>, cx: &mut AsyncApp) -> Option<T> {
    match asked.await {
        Ok(Ok(picked)) => picked,
        Ok(Err(error)) => {
            let detail = format!(
                "It needs xdg-desktop-portal, and the part of it for your desktop, such as \
                 xdg-desktop-portal-gtk. ({error})"
            );
            let trouble = Trouble::new("The desktop could not ask for files.", detail);
            cx.update(|cx| crate::report(trouble, cx));
            None
        }
        Err(_) => None,
    }
}

pub async fn tell(trouble: Trouble, window: AnyWindowHandle, cx: &mut AsyncApp) {
    let place = trouble.missing.filter(|missing| missing.has_place());
    let dialog = Dialog {
        title: trouble.title.into(),
        detail: trouble.detail.into(),
        verb: place.is_some().then(|| "Open Settings".into()),
        close: if place.is_some() { "Not now" } else { "OK" }.into(),
        eager: place.is_some(),
    };
    if show(dialog, window, cx).await && let Some(place) = place {
        place.open_place();
    }
}

async fn show(dialog: Dialog, window: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    match window.update(cx, |_, window, cx| float::ask(dialog, window, cx)) {
        Ok(answered) => answered.await.unwrap_or(false),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_as_sentences() {
        assert_eq!(sentence("permission denied (os error 13)"), "Permission denied (os error 13).");
        assert_eq!(sentence("There is no room."), "There is no room.");
        assert_eq!(sentence("übrig"), "Übrig.");
        assert_eq!(sentence(" "), "");
    }
}
