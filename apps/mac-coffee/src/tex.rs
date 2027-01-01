//! Equations as LaTeX sets them, once each.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::PathBuf;

use coffee::Cx;
use quire_core::RichText;
use quire_core::latex::{self, Problem};

/// LaTeX's letters are smaller than those of the system at the same size.
const ENLARGED: f32 = 1.2;

#[derive(Clone, Debug)]
pub struct Drawn {
    pub file: PathBuf,
    pub width: f32,
    /// How far it reaches above the line that the text stands on, and below it.
    pub height: f32,
    pub depth: f32,
    /// What the picture has around it.
    pub margin: f32,
}

impl Drawn {
    /// How large it is beside text of a size. LaTeX has set it for one of ten points.
    pub fn beside(&self, size: f32) -> Self {
        self.scaled(size * ENLARGED / 10.)
    }

    pub fn scaled(&self, by: f32) -> Self {
        Self {
            file: self.file.clone(),
            width: self.width * by,
            height: self.height * by,
            depth: self.depth * by,
            margin: self.margin * by,
        }
    }

    /// How large the picture is.
    pub fn frame(&self) -> (f32, f32) {
        (self.width + 2. * self.margin, self.height + self.depth + 2. * self.margin)
    }
}

enum State {
    Waiting,
    Done(Drawn),
    Wrong(Problem),
}

thread_local! {
    static KNOWN: RefCell<HashMap<(String, bool), State>> = RefCell::default();
}

/// The equation, if it has been set by now. The windows are drawn again once it is.
pub fn drawn(source: &str, display: bool, cx: &mut Cx) -> Option<Drawn> {
    let key = (source.trim().to_owned(), display);
    if key.0.is_empty() {
        return None;
    }
    let known = KNOWN.with_borrow(|known| match known.get(&key) {
        Some(State::Done(drawn)) => Some(Some(drawn.clone())),
        Some(_) => Some(None),
        None => None,
    });
    if let Some(known) = known {
        return known;
    }
    KNOWN.with_borrow_mut(|known| known.insert(key.clone(), State::Waiting));
    let source = key.0.clone();
    cx.spawn_app(
        move || set(&source, display),
        move |done, cx| {
            let state = match done {
                Ok(drawn) => State::Done(drawn),
                Err(problem) => State::Wrong(problem),
            };
            KNOWN.with_borrow_mut(|known| known.insert(key, state));
            cx.refresh_windows();
        },
    );
    None
}

/// The height that lines of `text` need for the equations in it.
pub fn line_height(text: &RichText, size: f32, line: f32) -> f32 {
    let mut least = line;
    for (range, _) in text.ranges().filter(|(_, style)| style.math) {
        let key = (text.as_str()[range].trim().to_owned(), false);
        KNOWN.with_borrow(|known| {
            if let Some(State::Done(drawn)) = known.get(&key) {
                let drawn = drawn.beside(size);
                // Text stands about this much above the middle of its line.
                let rise = size * 0.36;
                least = least.max((drawn.height - rise) * 2. + 4.).max((drawn.depth + rise) * 2. + 4.);
            }
        });
    }
    least.ceil()
}

/// What is wrong with an equation.
pub fn problem(source: &str, display: bool) -> Option<Problem> {
    KNOWN.with_borrow(|known| match known.get(&(source.trim().to_owned(), display)) {
        Some(State::Wrong(problem)) => Some(problem.clone()),
        _ => None,
    })
}

/// Tries again to set what could not be, now that something may have been installed.
pub fn retry(cx: &mut Cx) {
    KNOWN.with_borrow_mut(|known| {
        known.retain(|_, state| !matches!(state, State::Wrong(problem) if problem.wants_install()));
    });
    cx.refresh_windows();
}

fn set(source: &str, display: bool) -> Result<Drawn, Problem> {
    let set = latex::typeset(source, display)?;
    let failed = |error: std::io::Error| Problem::Wrong(error.to_string());
    let folder = std::env::temp_dir().join("quire-coffee-equations");
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let name = BuildHasherDefault::<DefaultHasher>::default().hash_one((source, display));
    let file = folder.join(format!("{name:016x}.pdf"));
    std::fs::write(&file, &set.pdf).map_err(failed)?;
    Ok(Drawn { file, width: set.width, height: set.height, depth: set.depth, margin: latex::MARGIN })
}

/// An equation as HTML that WebKit understands. Where LaTeX does not get along with it, there is none. This waits
/// for LaTeX.
pub fn html(source: &str, display: bool) -> Option<String> {
    let latex::Typeset { pdf, width, height, depth } = latex::typeset(source, display).ok()?;
    let margin = latex::MARGIN;
    let picture = quire_core::html::base64(&pdf);
    // In parts of the size of the text, which LaTeX has as ten points.
    let em = |points: f32| points / 10. * ENLARGED;
    Some(format!(
        "<img style=\"width:{:.3}em;height:{:.3}em;vertical-align:{:.3}em;margin:0 {:.3}em;border-radius:0\" \
         src=\"data:application/pdf;base64,{picture}\">",
        em(width + 2. * margin),
        em(height + depth + 2. * margin),
        -em(depth + margin),
        -em(margin),
    ))
}
