//! The sheets that a page is put on as a PDF, and the dialog to choose them.

use std::sync::OnceLock;

use futures::channel::oneshot;
use gpui::{
    div, prelude::*, px, size, AnyElement, App, Context, FocusHandle, KeyDownEvent, Render,
    ScrollHandle, Window,
};

use crate::controls::button;
use crate::float::{self, SurfaceAnchor};
use crate::linux;
use crate::menu::MenuEntry;
use crate::settings_window::{choice_row, group, sheet_page};
use crate::theme;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    A3,
    A4,
    A5,
    Letter,
    Legal,
    Tabloid,
}

impl Paper {
    pub const ALL: [Self; 6] = [
        Self::A3,
        Self::A4,
        Self::A5,
        Self::Letter,
        Self::Legal,
        Self::Tabloid,
    ];

    /// What it is called in the preferences.
    pub fn name(self) -> &'static str {
        match self {
            Self::A3 => "a3",
            Self::A4 => "a4",
            Self::A5 => "a5",
            Self::Letter => "letter",
            Self::Legal => "legal",
            Self::Tabloid => "tabloid",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|paper| paper.name() == name)
    }

    fn label(self) -> &'static str {
        match self {
            Self::A3 => "A3",
            Self::A4 => "A4",
            Self::A5 => "A5",
            Self::Letter => "Letter",
            Self::Legal => "Legal",
            Self::Tabloid => "Tabloid",
        }
    }

    /// Its width and height when it is upright, in points.
    pub fn size(self) -> (f64, f64) {
        match self {
            Self::A3 => (842., 1191.),
            Self::A4 => (595., 842.),
            Self::A5 => (420., 595.),
            Self::Letter => (612., 792.),
            Self::Legal => (612., 1008.),
            Self::Tabloid => (792., 1224.),
        }
    }

    /// The one that is usual where this computer is set up for.
    fn usual() -> Self {
        static USUAL: OnceLock<Paper> = OnceLock::new();
        *USUAL.get_or_init(|| linux::paper().and_then(Self::fitting).unwrap_or(Self::A4))
    }

    /// The one that is about as large, in millimetres.
    fn fitting((width, height): (f64, f64)) -> Option<Self> {
        let is_near = |points: f64, own: f64| (points / 72. * 25.4 - own).abs() < 2.;
        Self::ALL
            .into_iter()
            .find(|paper| is_near(paper.size().0, width) && is_near(paper.size().1, height))
    }
}

/// How large text is unless something else is chosen, in points.
pub const TEXT: u8 = 12;
const TEXTS: [u8; 9] = [8, 9, 10, 11, 12, 13, 14, 16, 18];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sheet {
    /// None is what is usual here.
    pub paper: Option<Paper>,
    pub landscape: bool,
    pub text: u8,
}

impl Default for Sheet {
    fn default() -> Self {
        Self {
            paper: None,
            landscape: false,
            text: TEXT,
        }
    }
}

impl Sheet {
    pub fn paper(self) -> Paper {
        self.paper.unwrap_or_else(Paper::usual)
    }

    /// The width and the height as it lies, in points.
    pub fn size(self) -> (f64, f64) {
        let (width, height) = self.paper().size();
        if self.landscape {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// How much larger than usual text is.
    pub fn scale(self) -> f64 {
        f64::from(self.text) / f64::from(TEXT)
    }
}

/// Asks on which sheets a page goes. Where it goes is asked by the desktop after that. Nothing comes of it if
/// it is closed.
pub fn ask(last: Sheet, window: &mut Window, cx: &mut App) -> oneshot::Receiver<Sheet> {
    let (tell, told) = oneshot::channel();
    let view = cx.new(|cx| Options {
        sheet: last,
        tell: Some(tell),
        places: Default::default(),
        scroll: ScrollHandle::new(),
        focus: cx.focus_handle(),
    });
    let focus = view.read(cx).focus.clone();
    let height = px(if theme::adwaita() { 328. } else { 314. });
    float::show_sheet(
        "Export as PDF",
        size(px(440.), height),
        view,
        &focus,
        window,
        cx,
    );
    told
}

struct Options {
    sheet: Sheet,
    tell: Option<oneshot::Sender<Sheet>>,
    places: [SurfaceAnchor; 3],
    scroll: ScrollHandle,
    focus: FocusHandle,
}

impl Options {
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tell) = self.tell.take() {
            tell.send(self.sheet).ok();
        }
        float::close_sheet(window, cx);
    }

    /// One of the three things to choose.
    fn draw_row(
        &self,
        index: usize,
        title: &'static str,
        rows: Vec<String>,
        chosen: usize,
        pick: impl Fn(&mut Sheet, usize) + Clone + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let now = rows.get(chosen).cloned().unwrap_or_default();
        let entries = move |_: &App| {
            let entry = |(index, row): (usize, &String)| {
                MenuEntry::item(row.clone()).checked(index == chosen)
            };
            rows.iter().enumerate().map(entry).collect()
        };
        let view = cx.entity();
        let act = move |index: usize, _: &mut Window, cx: &mut App| {
            view.update(cx, |view, cx| {
                pick(&mut view.sheet, index);
                cx.notify();
            });
        };
        let ends = (index == 0, index + 1 == self.places.len());
        choice_row(
            title,
            title,
            now.into(),
            ends,
            &self.places[index],
            entries,
            act,
        )
    }
}

impl Render for Options {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sheet = self.sheet;
        let mut texts = TEXTS.to_vec();
        if !texts.contains(&sheet.text) {
            // Someone wrote another into the preferences.
            texts.push(sheet.text);
            texts.sort_unstable();
        }
        let paper = Paper::ALL
            .iter()
            .position(|paper| *paper == sheet.paper())
            .unwrap_or_default();
        let papers = Paper::ALL.map(|paper| paper.label().to_owned()).into();
        let paper = self.draw_row(
            0,
            "Paper Size",
            papers,
            paper,
            |sheet, index| {
                let paper = Paper::ALL.get(index).copied();
                // What is usual here may be another one day.
                sheet.paper =
                    paper.filter(|paper| sheet.paper.is_some() || *paper != Paper::usual());
            },
            cx,
        );
        let ways = vec!["Portrait".to_owned(), "Landscape".to_owned()];
        let way = self.draw_row(
            1,
            "Orientation",
            ways,
            usize::from(sheet.landscape),
            |sheet, index| {
                sheet.landscape = index == 1;
            },
            cx,
        );
        let size = texts
            .iter()
            .position(|text| *text == sheet.text)
            .unwrap_or_default();
        let sizes = texts.iter().map(|text| format!("{text} pt")).collect();
        let text = self.draw_row(
            2,
            "Text Size",
            sizes,
            size,
            move |sheet, index| {
                sheet.text = texts.get(index).copied().unwrap_or(sheet.text);
            },
            cx,
        );
        let export = button("export", "Export…")
            .primary()
            .wide()
            .on_click(cx.listener(|view, _, window, cx| view.export(window, cx)));
        let content = div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .child(group(vec![paper, way, text]))
            .child(export);
        let enter = cx.listener(|view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "enter" && view.focus.is_focused(window) {
                view.export(window, cx);
            }
        });
        sheet_page(
            "pdf-options",
            "Settings",
            &self.focus,
            &self.scroll,
            content,
        )
        .on_key_down(enter)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn papers_have_names_to_be_found_by() {
        for paper in Paper::ALL {
            assert_eq!(Paper::parse(paper.name()), Some(paper));
            assert!(paper.size().0 < paper.size().1);
        }
        assert_eq!(Paper::parse("a9"), None);
        assert_eq!(Paper::fitting((210., 297.)), Some(Paper::A4));
        assert_eq!(Paper::fitting((216., 279.)), Some(Paper::Letter));
        assert_eq!(Paper::fitting((100., 100.)), None);
        assert_eq!(Sheet::default().scale(), 1.);
        let lying = Sheet {
            paper: Some(Paper::A4),
            landscape: true,
            text: TEXT,
        };
        assert_eq!(lying.size(), (842., 595.));
    }
}
