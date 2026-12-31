//! Equations as LaTeX sets them, once each.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
use std::path::PathBuf;

use coffee::Cx;
use quire_core::latex::{self, Problem};

#[derive(Clone, Debug)]
pub struct Drawn {
    pub file: PathBuf,
    pub width: f32,
    pub height: f32,
    pub depth: f32,
}

enum State {
    Waiting,
    Done(Drawn),
    Wrong(String, Option<String>),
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
                Err(problem) => State::Wrong(problem.text(), problem.command()),
            };
            KNOWN.with_borrow_mut(|known| known.insert(key, state));
            cx.refresh_windows();
        },
    );
    None
}

/// What is wrong with an equation, and the command that would help, if there is one.
pub fn fault(source: &str, display: bool) -> Option<(String, Option<String>)> {
    KNOWN.with_borrow(|known| match known.get(&(source.trim().to_owned(), display)) {
        Some(State::Wrong(text, command)) => Some((text.clone(), command.clone())),
        _ => None,
    })
}

fn set(source: &str, display: bool) -> Result<Drawn, Problem> {
    let set = latex::typeset(source, display)?;
    let failed = |error: std::io::Error| Problem::Wrong(error.to_string());
    let folder = std::env::temp_dir().join("quire-coffee-equations");
    std::fs::create_dir_all(&folder).map_err(failed)?;
    let name = BuildHasherDefault::<DefaultHasher>::default().hash_one((source, display));
    let file = folder.join(format!("{name:016x}.pdf"));
    std::fs::write(&file, &set.pdf).map_err(failed)?;
    Ok(Drawn { file, width: set.width, height: set.height, depth: set.depth })
}

/// An equation as HTML that WebKit understands. Where LaTeX does not get along with it, there is none. This waits
/// for LaTeX.
pub fn html(source: &str, display: bool) -> Option<String> {
    let latex::Typeset { pdf, width, height, depth } = latex::typeset(source, display).ok()?;
    let margin = latex::MARGIN;
    let picture = quire_core::html::base64(&pdf);
    // In parts of the size of the text, which LaTeX has as ten points.
    let em = |points: f32| points / 10. * 1.2;
    Some(format!(
        "<img style=\"width:{:.3}em;height:{:.3}em;vertical-align:{:.3}em;margin:0 {:.3}em;border-radius:0\" \
         src=\"data:application/pdf;base64,{picture}\">",
        em(width + 2. * margin),
        em(height + depth + 2. * margin),
        -em(depth + margin),
        -em(margin),
    ))
}
