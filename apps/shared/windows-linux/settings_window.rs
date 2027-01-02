//! What the settings do in the same way on Windows and on Linux.

use super::*;

impl SettingsView {
    pub(super) fn toggle_icons(&mut self, new: New, window: &mut Window, cx: &mut Context<Self>) {
        if self.icons.take().is_some() {
            return;
        }
        let current = new.icon(&mut (*prefs::get()).clone()).clone();
        let view = cx.weak_entity();
        let place = self.icon_places[new as usize].clone();
        let tell = move |event: &IconEvent, _: &mut Window, cx: &mut App| {
            let icon = match event {
                IconEvent::Picked { icon, .. } => Some(Some(icon.clone())),
                IconEvent::Removed => Some(None),
                _ => None,
            };
            if let Some(icon) = icon {
                prefs::change(cx, |prefs| *new.icon(prefs) = icon);
            }
            let done = !matches!(event, IconEvent::Picked { done: false, .. });
            view.update(cx, |view, cx| {
                if done {
                    view.icons = None;
                }
                cx.notify();
            })
            .ok();
        };
        self.icons = icon_picker::open(&place, current, Kinds::Signs, window, cx, tell);
        cx.notify();
    }

    pub(super) fn draw_themes(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let browse = button("themes-browse", "Browse…").on_click(|_, _, cx| cx.open_url(THEMES));
        let import = button("themes-import", "Import…").on_click(cx.listener(|view, _, _, cx| view.import(cx)));
        let what: SharedString = match &self.trouble {
            Some(trouble) => trouble.clone(),
            None => "Colours for light or dark, from a .conf file".into(),
        };
        let what = div().text_size(px(12.)).text_color(theme::secondary()).child(what);
        let words = div().flex_1().min_w_0().child("Kitty Themes").child(what);
        let row = div().flex().items_center().gap_3().py(px(6.)).child(words).child(browse).child(import);
        vec![row.into_any_element()]
    }

    pub(super) fn draw_icon(&self, new: New, cx: &Context<Self>) -> AnyElement {
        let own = new.icon(&mut (*prefs::get()).clone()).clone();
        let shown = match &own {
            // Only a picture would need the folder, and that cannot be chosen here.
            Some(own) => icon(own, Path::new(""), px(20.)),
            None => theme::symbol("doc.text", px(16.), SystemColor::SecondaryLabel),
        };
        let button = button(new.title(), if own.is_some() { "Change…" } else { "Choose…" })
            .on_click(cx.listener(move |view, _, window, cx| view.toggle_icons(new, window, cx)));
        let control = div()
            .flex()
            .items_center()
            .gap_3()
            .child(shown)
            .child(anchor(&self.icon_places[new as usize], button));
        row(new.title(), control).into_any_element()
    }
}

pub(super) fn row(title: &'static str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(56.))
        .child(div().flex_1().min_w_0().child(title))
        .child(control)
}
