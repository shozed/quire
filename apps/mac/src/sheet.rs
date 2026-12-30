//! The sheets that a page is put on as a PDF, and what macOS shows to choose them: its own panel to
//! save a file, with the sheets below the name.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use block2::RcBlock;
use futures::channel::oneshot;
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSGridCellPlacement, NSGridRowAlignment, NSGridView, NSModalResponse, NSModalResponseOK,
    NSPopUpButton, NSPrintInfo, NSSavePanel, NSTextField, NSView, NSWindow,
};
use objc2_foundation::{NSArray, NSRect, NSSize, NSString, NSURL};

use crate::ink::rect;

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
            Self::Letter => "US Letter",
            Self::Legal => "US Legal",
            Self::Tabloid => "Tabloid",
        }
    }

    /// Upright, in points.
    pub fn size(self) -> NSSize {
        let (width, height) = match self {
            Self::A3 => (842., 1191.),
            Self::A4 => (595., 842.),
            Self::A5 => (420., 595.),
            Self::Letter => (612., 792.),
            Self::Legal => (612., 1008.),
            Self::Tabloid => (792., 1224.),
        };
        NSSize::new(width, height)
    }

    /// The one that this Mac usually prints on, or what comes closest to it.
    fn usual() -> Self {
        let own = NSPrintInfo::sharedPrintInfo().paperSize();
        let apart = |paper: &Self| {
            let size = paper.size();
            (size.width - own.width).abs() + (size.height - own.height).abs()
        };
        Self::ALL
            .into_iter()
            .min_by(|one, other| apart(one).total_cmp(&apart(other)))
            .unwrap_or(Self::A4)
    }
}

/// How large text is unless something else is chosen, in points.
pub const TEXT: u8 = 12;
const TEXTS: [u8; 9] = [8, 9, 10, 11, 12, 13, 14, 16, 18];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sheet {
    /// None is what the Mac usually prints on.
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

    /// How much larger than usual text is.
    pub fn scale(self) -> f64 {
        f64::from(self.text) / f64::from(TEXT)
    }
}

fn pop_up(titles: &[String], chosen: usize, main: MainThreadMarker) -> Retained<NSPopUpButton> {
    let button = NSPopUpButton::new(main);
    for title in titles {
        button.addItemWithTitle(&NSString::from_str(title));
    }
    button.selectItemAtIndex(chosen as isize);
    button
}

fn picked<T: Copy>(button: &NSPopUpButton, from: &[T]) -> Option<T> {
    from.get(usize::try_from(button.indexOfSelectedItem()).ok()?)
        .copied()
}

/// Asks on the window where a PDF goes, and on which sheets. Nothing if that is cancelled.
///
/// To be awaited within a task of its own: AppKit tells the window at once that it is no longer the
/// key one, which GPUI must be free to hear.
pub async fn ask(
    name: &str,
    folder: &Path,
    last: Sheet,
    window: &NSWindow,
) -> Option<(PathBuf, Sheet)> {
    let main = MainThreadMarker::from(window);
    let mut texts = TEXTS.to_vec();
    if !texts.contains(&last.text) {
        // Someone wrote another into the preferences.
        texts.push(last.text);
        texts.sort_unstable();
    }
    let place = |found: Option<usize>| found.unwrap_or_default();
    let paper = Paper::ALL.iter().position(|paper| *paper == last.paper());
    let papers = pop_up(
        &Paper::ALL.map(|paper| paper.label().to_owned()),
        place(paper),
        main,
    );
    let ways = ["Portrait".to_owned(), "Landscape".to_owned()];
    let ways = pop_up(&ways, usize::from(last.landscape), main);
    let sizes: Vec<String> = texts.iter().map(|text| format!("{text} pt")).collect();
    let sizes = pop_up(
        &sizes,
        place(texts.iter().position(|text| *text == last.text)),
        main,
    );

    let (told, answered) = oneshot::channel();
    let panel = NSSavePanel::savePanel(main);
    panel.setNameFieldStringValue(&NSString::from_str(name));
    panel.setDirectoryURL(Some(&NSURL::fileURLWithPath(&NSString::from_str(
        &folder.to_string_lossy(),
    ))));
    #[allow(deprecated)]
    panel.setAllowedFileTypes(Some(&NSArray::from_retained_slice(&[NSString::from_str(
        "pdf",
    )])));
    panel.setCanCreateDirectories(true);
    let rows = [
        ("Paper Size:", &papers),
        ("Orientation:", &ways),
        ("Text Size:", &sizes),
    ];
    panel.setAccessoryView(Some(&form(&rows, main)));
    let told = Cell::new(Some(told));
    let done = RcBlock::new(move |answer: NSModalResponse| {
        if let Some(told) = told.take() {
            told.send(answer == NSModalResponseOK).ok();
        }
    });
    panel.beginSheetModalForWindow_completionHandler(window, &done);
    if !answered.await.unwrap_or(false) {
        return None;
    }
    let path = panel.URL()?.path()?.to_string();
    let sheet = Sheet {
        // What the Mac usually prints on may be another one day.
        paper: picked(&papers, &Paper::ALL)
            .filter(|paper| last.paper.is_some() || *paper != Paper::usual()),
        landscape: ways.indexOfSelectedItem() == 1,
        text: picked(&sizes, &texts).unwrap_or(last.text),
    };
    Some((path.into(), sheet))
}

/// Names on the left, and what belongs to them on the right.
fn form(rows: &[(&str, &Retained<NSPopUpButton>)], main: MainThreadMarker) -> Retained<NSView> {
    let rows: Vec<Retained<NSArray<NSView>>> = rows
        .iter()
        .map(|(name, button)| {
            let name = NSTextField::labelWithString(&NSString::from_str(name), main);
            let (name, button): (&NSView, &NSView) = (&name, button);
            NSArray::from_slice(&[name, button])
        })
        .collect();
    let grid = NSGridView::gridViewWithViews(&NSArray::from_retained_slice(&rows), main);
    grid.setRowAlignment(NSGridRowAlignment::FirstBaseline);
    grid.setRowSpacing(8.);
    grid.setColumnSpacing(8.);
    grid.columnAtIndex(0)
        .setXPlacement(NSGridCellPlacement::Trailing);
    grid.columnAtIndex(1)
        .setXPlacement(NSGridCellPlacement::Fill);
    let size = grid.fittingSize();
    let around = 16.;
    let all = rect(0., 0., size.width + 2. * around, size.height + 2. * around);
    let view = NSView::initWithFrame(NSView::alloc(main), all);
    let own: NSRect = rect(around, around, size.width, size.height);
    grid.setTranslatesAutoresizingMaskIntoConstraints(true);
    grid.setFrame(own);
    view.addSubview(&grid);
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn papers_have_names_to_be_found_by() {
        for paper in Paper::ALL {
            assert_eq!(Paper::parse(paper.name()), Some(paper));
            assert!(paper.size().width < paper.size().height);
        }
        assert_eq!(Paper::parse("a9"), None);
        assert_eq!(Sheet::default().scale(), 1.);
    }
}
