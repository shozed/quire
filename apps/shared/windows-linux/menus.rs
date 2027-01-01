//! What the menus of Windows and of Linux have in common.

use super::*;

pub(super) fn is_ticked(action: &dyn Action, here: &Here) -> Option<bool> {
    let action = action.as_any();
    let font = |face| here.text && here.look.typeface == face;
    if action.is::<ToggleSmallText>() {
        Some(here.text && here.look.small_text)
    } else if action.is::<ToggleFullWidth>() {
        Some(here.text && here.look.full_width)
    } else if action.is::<ToggleTemplate>() {
        Some(here.template)
    } else if action.is::<TogglePane>() {
        Some(here.pane)
    } else if action.is::<ToggleSpelling>() {
        Some(here.spelling)
    } else if action.is::<FontSystem>() {
        Some(font(Typeface::System))
    } else if action.is::<FontSerif>() {
        Some(font(Typeface::Serif))
    } else if action.is::<FontMono>() {
        Some(font(Typeface::Mono))
    } else {
        None
    }
}

pub(super) fn is_enabled(action: &dyn Action, here: &Here) -> bool {
    let action = action.as_any();
    macro_rules! any {
        ($($kind:ty),*) => { $(action.is::<$kind>())||* };
    }
    if action.is::<Back>() {
        here.back
    } else if action.is::<Forward>() {
        here.onward
    } else if action.is::<ToggleSplit>() {
        here.split || here.shown
    } else if action.is::<AddGuide>() {
        here.open
    } else if action.is::<CheckForUpdates>() {
        here.updates
    } else if any!(
        ToggleSmallText,
        ToggleFullWidth,
        PageStatistics,
        FontSystem,
        FontSerif,
        FontMono,
        Bold,
        Italic,
        Underline,
        Strikethrough,
        InlineCode,
        InlineEquation,
        AddLink,
        PlainText,
        Heading1,
        Heading2,
        Heading3,
        TodoList,
        BulletList,
        NumberedList,
        ToggleList,
        CodeBlock,
        QuoteBlock,
        CalloutBlock,
        ToggleDone,
        Duplicate,
        MoveUp,
        MoveDown,
        NextMisspelt
    ) {
        here.text
    } else if any!(
        ToggleFavorite,
        EditIcon,
        DuplicatePage,
        MovePage,
        CopyPageLink,
        MoveToTrash,
        NewSubpage,
        Reveal,
        ExportMarkdown,
        ExportHtml,
        ExportPdf,
        ToggleTemplate,
        FindInPage,
        ReplaceInPage
    ) {
        here.page
    } else {
        true
    }
}

pub(super) fn star(favorite: bool) -> &'static str {
    if favorite {
        "Remove from Favourites"
    } else {
        "Add to Favourites"
    }
}

pub fn split(open: bool) -> &'static str {
    if open {
        "Close Split View"
    } else {
        "Open Split View…"
    }
}
