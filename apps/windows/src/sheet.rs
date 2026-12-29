//! The sheets that a page is put on as a PDF, and what Windows shows to choose them: its own dialog to
//! save a file, with the sheets below the name.

use std::path::PathBuf;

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

    #[cfg_attr(not(windows), allow(dead_code))]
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
        dialog::usual().unwrap_or(Self::A4)
    }
}

/// How large text is unless something else is chosen, in points.
pub const TEXT: u8 = 12;
#[cfg_attr(not(windows), allow(dead_code))]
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

/// Asks where a PDF goes, and on which sheets. Nothing if that is cancelled.
///
/// To be called from a task of its own: the window goes on being drawn while the dialog is open, for which
/// GPUI must not be busy with anything else.
pub fn ask(name: &str, folder: PathBuf, last: Sheet) -> Result<Option<(PathBuf, Sheet)>, String> {
    dialog::ask(name, folder, last)
}

#[cfg(windows)]
mod dialog {
    use std::path::PathBuf;

    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IPAPERSIZE};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
    use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FileSaveDialog, IFileDialogCustomize, IFileSaveDialog, IShellItem,
        SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
    };
    use windows::core::{HRESULT, HSTRING, Interface, PCWSTR, Result, w};

    use super::{Paper, Sheet, TEXTS};

    const PAPER: u32 = 1;
    const WAY: u32 = 2;
    const TEXT: u32 = 3;
    /// What the groups are called that these are in.
    const GROUP: u32 = 10;

    pub fn usual() -> Option<Paper> {
        let mut own = [0; 8];
        // SAFETY: it writes no more than there is room for.
        let length = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IPAPERSIZE, Some(&mut own)) };
        let own = String::from_utf16_lossy(own.get(..usize::try_from(length).ok()?)?);
        // As printers count them.
        match own.trim_end_matches('\0') {
            "1" => Some(Paper::Letter),
            "5" => Some(Paper::Legal),
            "8" => Some(Paper::A3),
            "9" => Some(Paper::A4),
            _ => None,
        }
    }

    pub fn ask(
        name: &str,
        folder: PathBuf,
        last: Sheet,
    ) -> std::result::Result<Option<(PathBuf, Sheet)>, String> {
        show(name, folder, last).map_err(|error| error.message())
    }

    fn add(
        to: &IFileDialogCustomize,
        id: u32,
        name: PCWSTR,
        rows: &[String],
        chosen: usize,
    ) -> Result<()> {
        // SAFETY: the texts live until each call returns.
        unsafe {
            to.StartVisualGroup(GROUP + id, name)?;
            to.AddComboBox(id)?;
            for (index, row) in rows.iter().enumerate() {
                to.AddControlItem(id, index as u32, &HSTRING::from(row))?;
            }
            to.SetSelectedControlItem(id, chosen as u32)?;
            to.EndVisualGroup()
        }
    }

    fn show(name: &str, folder: PathBuf, last: Sheet) -> Result<Option<(PathBuf, Sheet)>> {
        let mut texts = TEXTS.to_vec();
        if !texts.contains(&last.text) {
            // Someone wrote another into the preferences.
            texts.push(last.text);
            texts.sort_unstable();
        }
        // SAFETY: all that is handed over lives until each call returns.
        unsafe {
            let dialog: IFileSaveDialog =
                CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
            let place: Result<IShellItem> =
                SHCreateItemFromParsingName(&HSTRING::from(folder.as_path()), None);
            if let Ok(place) = place {
                dialog.SetFolder(&place).ok();
            }
            dialog.SetFileName(&HSTRING::from(name))?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("PDF"),
                pszSpec: w!("*.pdf"),
            }])?;
            dialog.SetDefaultExtension(w!("pdf"))?;
            let own: IFileDialogCustomize = dialog.cast()?;
            let paper = Paper::ALL
                .iter()
                .position(|paper| *paper == last.paper())
                .unwrap_or_default();
            add(
                &own,
                PAPER,
                w!("Paper size:"),
                &Paper::ALL.map(|paper| paper.label().to_owned()),
                paper,
            )?;
            let ways = ["Portrait".to_owned(), "Landscape".to_owned()];
            add(
                &own,
                WAY,
                w!("Orientation:"),
                &ways,
                usize::from(last.landscape),
            )?;
            let sizes: Vec<String> = texts.iter().map(|text| format!("{text} pt")).collect();
            let size = texts
                .iter()
                .position(|text| *text == last.text)
                .unwrap_or_default();
            add(&own, TEXT, w!("Text size:"), &sizes, size)?;
            if let Err(error) = dialog.Show(Some(GetActiveWindow())) {
                let cancelled = error.code() == HRESULT::from_win32(ERROR_CANCELLED.0);
                return if cancelled { Ok(None) } else { Err(error) };
            }
            let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let to = PathBuf::from(path.to_string()?);
            CoTaskMemFree(Some(path.0 as *const _));
            let picked = |id| own.GetSelectedControlItem(id).map(|index| index as usize);
            let paper = Paper::ALL.get(picked(PAPER)?).copied();
            let sheet = Sheet {
                // What is usual here may be another one day.
                paper: paper.filter(|paper| last.paper.is_some() || *paper != Paper::usual()),
                landscape: picked(WAY)? == 1,
                text: texts.get(picked(TEXT)?).copied().unwrap_or(last.text),
            };
            Ok(Some((to, sheet)))
        }
    }
}

/// Elsewhere, where the app is only built to be tested, there is none.
#[cfg(not(windows))]
mod dialog {
    use std::path::PathBuf;

    use super::{Paper, Sheet};

    pub fn usual() -> Option<Paper> {
        None
    }

    pub fn ask(_: &str, _: PathBuf, _: Sheet) -> Result<Option<(PathBuf, Sheet)>, String> {
        Err("There is no dialog for this here".into())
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
        assert_eq!(Sheet::default().scale(), 1.);
        let lying = Sheet {
            paper: Some(Paper::A4),
            landscape: true,
            text: TEXT,
        };
        assert_eq!(lying.size(), (842., 595.));
    }
}
