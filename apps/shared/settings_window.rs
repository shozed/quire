//! What the settings do in the same way in all three apps.

use super::*;

impl New {
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Page => "New Pages",
            Self::Entry => "New Database Entries",
        }
    }

    pub(super) fn icon(self, prefs: &mut Prefs) -> &mut Option<String> {
        match self {
            Self::Page => &mut prefs.icon,
            Self::Entry => &mut prefs.row_icon,
        }
    }
}

impl SettingsView {
    /// Brings the row into sight that this is in. How far down it is, is only known once it is drawn.
    pub(super) fn seeker(&self) -> impl IntoElement + use<> {
        let (seeks, scroll) = (self.seeks.clone(), self.scroll.clone());
        let seek = move |bounds: Bounds<Pixels>, window: &mut Window, _: &mut App| {
            let sight = scroll.bounds();
            if !seeks.replace(false) || bounds.bottom() <= sight.bottom() {
                return;
            }
            let down = bounds.center().y - sight.center().y;
            scroll.set_offset(scroll.offset() - point(px(0.), down));
            window.on_next_frame(|window, _| window.refresh());
        };
        canvas(seek, |_, _, _, _| ()).absolute().inset_0()
    }

    pub(super) fn import(&mut self, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = asked.await else {
                return;
            };
            let trouble = themes::import(paths, cx).await;
            view.update(cx, |view, cx| {
                view.trouble = trouble.map(Into::into);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

/// The pictures of those named here, round. What is behind one is for where it has no background of its own.
pub(super) fn portraits() -> impl Iterator<Item = AnyElement> {
    static PICTURES: LazyLock<Vec<Arc<Image>>> = LazyLock::new(|| {
        let people = std::iter::once(MAKER).chain(TESTERS);
        people.map(|person| Arc::new(Image::from_bytes(ImageFormat::Png, person.3.to_vec()))).collect()
    });
    PICTURES.iter().map(|picture| {
        let picture = img(picture.clone()).size_full().rounded_full();
        let round = div().flex_none().size(px(PORTRAIT)).rounded_full().bg(theme::label().opacity(0.08));
        round.child(picture).into_any_element()
    })
}

/// What the entries of the menu for it stand for: two, a line, and then the colours.
pub(super) fn fill_at(index: usize) -> Fill {
    match index {
        0 => Fill::Usual,
        1 => Fill::Nothing,
        _ => index.checked_sub(3).and_then(|index| Color::ALL.get(index).copied()).map_or(Fill::Usual, Fill::Of),
    }
}
