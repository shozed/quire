//! The paper of a PDF, as Windows and Linux have it.

use super::*;

impl Paper {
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
}

impl Sheet {
    /// The width and the height as it lies, in points.
    pub fn size(self) -> (f64, f64) {
        let (width, height) = self.paper().size();
        if self.landscape {
            (height, width)
        } else {
            (width, height)
        }
    }
}
