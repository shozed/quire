//! Dialogs on the window: a question before something goes that cannot be brought back, and word of what
//! went wrong.

use gpui::{AnyWindowHandle, AsyncApp};

use crate::float::{self, Answer, Dialog};
use crate::permissions::Permission;

/// True if it is to be done. Enter does not do it.
pub async fn destroys(message: String, detail: &str, verb: &str, cx: &mut AsyncApp) -> bool {
    let dialog = Dialog {
        title: message.into(),
        detail: detail.to_owned().into(),
        verb: Some(verb.to_owned().into()),
        other: None,
        close: "Cancel".into(),
        eager: false,
    };
    show_in_front(dialog, cx).await == Answer::Verb
}

/// Something that there is to do, which Enter does. True if it is to be done.
pub async fn offers(title: String, detail: String, verb: &str, close: &str, cx: &mut AsyncApp) -> bool {
    let dialog = Dialog {
        title: title.into(),
        detail: detail.into(),
        verb: Some(verb.to_owned().into()),
        other: None,
        close: close.to_owned().into(),
        eager: true,
    };
    show_in_front(dialog, cx).await == Answer::Verb
}

/// Has one of two things picked, of which Enter does the first. True for that, and `None` if it is to be neither.
pub async fn picks(
    title: String,
    detail: String,
    [first, second]: [&str; 2],
    cx: &mut AsyncApp,
) -> Option<bool> {
    let dialog = Dialog {
        title: title.into(),
        detail: detail.into(),
        verb: Some(first.to_owned().into()),
        other: Some(second.to_owned().into()),
        close: "Cancel".into(),
        eager: true,
    };
    match show_in_front(dialog, cx).await {
        Answer::Verb => Some(true),
        Answer::Other => Some(false),
        Answer::Close => None,
    }
}

/// Something that is only to be known.
pub async fn says(title: String, detail: String, cx: &mut AsyncApp) {
    let dialog = Dialog {
        title: title.into(),
        detail: detail.into(),
        verb: None,
        other: None,
        close: "OK".into(),
        eager: false,
    };
    show_in_front(dialog, cx).await;
}

async fn show_in_front(dialog: Dialog, cx: &mut AsyncApp) -> Answer {
    match cx.update(|cx| cx.active_window().or_else(|| cx.windows().first().copied())) {
        Some(window) => show(dialog, window, cx).await,
        None => Answer::Close,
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
pub async fn tell(trouble: Trouble, window: AnyWindowHandle, cx: &mut AsyncApp) {
    let place = trouble.missing.filter(|missing| missing.has_place());
    let dialog = Dialog {
        title: trouble.title.into(),
        detail: trouble.detail.into(),
        verb: place.is_some().then(|| "Open Settings".into()),
        other: None,
        close: if place.is_some() { "Not now" } else { "OK" }.into(),
        eager: place.is_some(),
    };
    if show(dialog, window, cx).await == Answer::Verb
        && let Some(place) = place
    {
        cx.update(|cx| place.open_place(cx));
    }
}

async fn show(dialog: Dialog, window: AnyWindowHandle, cx: &mut AsyncApp) -> Answer {
    match window.update(cx, |_, window, cx| float::ask(dialog, window, cx)) {
        Ok(answered) => answered.await.unwrap_or_default(),
        Err(_) => Answer::Close,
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
