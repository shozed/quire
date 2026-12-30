//! Shows the equations that `quire_core::latex` sets. What comes out is kept as a PDF and drawn from that at
//! any size and in any colour.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Bounds, Context, Corners, Entity, Global, Hsla, IntoElement, Pixels, RenderImage, Rgba,
    Size, Task, Window, canvas, div, point, prelude::*, px, size,
};
use image::Frame;
use quire_core::latex::{MARGIN, Typeset, typeset};
pub use quire_core::latex::{Problem, SITE};
use quire_core::{RichText, Style};

use crate::line::Look;
use crate::raster;

/// How long an equation has to have been left alone before what is typed of it is set.
const PAUSE: Duration = Duration::from_millis(120);
/// How many are set at once.
const ATONCE: usize = 4;
/// Computer Modern is small for its size, beside the fonts of the system.
const ENLARGED: f32 = 1.2;
/// The longest side a picture may have, in pixels.
const LONGEST: f32 = 8192.;

/// An equation as HTML that browsers understand. Where LaTeX does not get along with it, there is none.
/// This waits for LaTeX.
pub fn html(source: &str, display: bool) -> Option<String> {
    let Typeset { pdf, width, height, depth } = typeset(source, display).ok()?;
    // Fine enough for paper.
    const ZOOM: f32 = 8.;
    let (wide, high) = (width + 2. * MARGIN, height + depth + 2. * MARGIN);
    let zoom = ZOOM.min(LONGEST / wide.max(high));
    let (kind, picture) = raster::embedded(pdf, (wide * zoom).ceil() as u32, (high * zoom).ceil() as u32)?;
    let picture = quire_core::html::base64(&picture);
    // In parts of the size of the text, which LaTeX has as ten points.
    let em = |points: f32| points / 10. * ENLARGED;
    Some(format!(
        "<img style=\"width:{:.3}em;height:{:.3}em;vertical-align:{:.3}em;margin:0 {:.3}em;border-radius:0\" \
         src=\"data:{kind};base64,{picture}\">",
        em(wide),
        em(high),
        -em(depth + MARGIN),
        -em(MARGIN),
    ))
}

// ---------------------------------------------------------------- pictures

/// An equation ready to be put on screen.
#[derive(Clone)]
pub struct Drawn {
    image: Arc<RenderImage>,
    /// The picture, with the margin around the equation.
    size: Size<Pixels>,
    margin: Pixels,
    /// From the top of the picture to the baseline.
    baseline: Pixels,
}

impl Drawn {
    /// How much room it takes in a line of text.
    pub fn advance(&self) -> Pixels {
        self.size.width - self.margin * 2.
    }

    /// The same at a share of its size.
    pub fn scaled(&self, by: f32) -> Self {
        Self {
            image: self.image.clone(),
            size: self.size.map(|side| side * by),
            margin: self.margin * by,
            baseline: self.baseline * by,
        }
    }

    /// Draws it with its left edge and its baseline where `at` is.
    pub fn paint_at(&self, at: gpui::Point<Pixels>, window: &mut Window) {
        let origin = point(at.x - self.margin, at.y - self.baseline);
        self.paint(Bounds::new(origin, self.size), window);
    }

    /// Draws it in the middle of `bounds`, smaller if it would not fit.
    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let fit = (bounds.size.width / self.size.width)
            .min(bounds.size.height / self.size.height)
            .min(1.);
        let size = self.size.map(|side| side * fit);
        // On whole pixels, or it would be blurred.
        let scale = window.scale_factor();
        let whole = |at: Pixels| px((f32::from(at) * scale).round() / scale);
        let origin = point(
            whole(bounds.left() + (bounds.size.width - size.width) / 2.),
            whole(bounds.top() + (bounds.size.height - size.height) / 2.),
        );
        let place = Bounds::new(origin, size);
        window.paint_image(place, place, Corners::default(), self.image.clone(), 0, false).ok();
    }

    /// As an element of its own.
    pub fn element(self) -> impl IntoElement {
        let size = self.size;
        div().w(size.width).max_w_full().h(size.height).child(
            canvas(|_, _, _| (), move |bounds, _, window, _| self.paint(bounds, window)).size_full(),
        )
    }
}

/// Black turns into the colour of the text, and other colours stay what they are.
fn tint(pixel: [u8; 4], ink: Rgba) -> [u8; 4] {
    let [blue, green, red, alpha] = pixel;
    if alpha == 0 {
        return [0; 4];
    }
    // As drawn, the colours are already multiplied by the alpha.
    let own = [blue, green, red].map(|part| (f32::from(part) / f32::from(alpha)).min(1.));
    let dark = 1. - own.iter().fold(0_f32, |most, &part| most.max(part));
    let mix = |own: f32, ink: f32| ((own + ink * dark).clamp(0., 1.) * 255.).round() as u8;
    let solid = 1. + (ink.a - 1.) * dark;
    [
        mix(own[0], ink.b),
        mix(own[1], ink.g),
        mix(own[2], ink.r),
        (f32::from(alpha) * solid).round() as u8,
    ]
}

/// The picture of a PDF at `zoom` pixels to the point of TeX.
fn picture(pdf: &[u8], width: f32, height: f32, zoom: f32, ink: Rgba) -> Option<Arc<RenderImage>> {
    let (wide, high) = ((width * zoom).ceil() as u32, (height * zoom).ceil() as u32);
    let mut drawn = raster::equation(pdf, wide, high, height, zoom)?;
    for pixel in drawn.pixels_mut() {
        pixel.0 = tint(pixel.0, ink);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(drawn)])))
}

// ---------------------------------------------------------------- keeping them

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    source: String,
    display: bool,
}

/// A picture is for one size of the text, one screen and one colour.
type Tone = [u32; 6];

struct Made {
    result: Result<Typeset, Problem>,
    pictures: RefCell<HashMap<Tone, Drawn>>,
    /// Set only because it was passed through while typing.
    draft: bool,
    /// To be tried again, as something may have been installed.
    stale: bool,
}

/// Every equation set since the app was opened, shared by all pages.
pub struct Tex {
    made: HashMap<Key, Made>,
    waiting: VecDeque<(Key, bool)>,
    running: HashSet<Key>,
    /// What is being typed, until there is a pause.
    draft: Option<(Key, Task<()>)>,
    /// The last that worked of the equation being typed, by where that is.
    last: Option<(u64, Key)>,
}

struct Shared(Entity<Tex>);

impl Global for Shared {}

/// How an equation stands.
pub enum Shown {
    Waiting,
    Drawn(Drawn),
    Faulty(Problem),
}

/// Tells when an equation is done.
pub fn shared(cx: &mut App) -> Entity<Tex> {
    if !cx.has_global::<Shared>() {
        let tex = cx.new(|_| Tex {
            made: HashMap::new(),
            waiting: VecDeque::new(),
            running: HashSet::new(),
            draft: None,
            last: None,
        });
        cx.set_global(Shared(tex));
    }
    cx.global::<Shared>().0.clone()
}

/// How equations are to look: the size of the text around them, its colour, and the pixels to a
/// point of the screen.
#[derive(Clone, Copy)]
pub struct Tones {
    pub size: Pixels,
    pub color: Hsla,
    pub scale: f32,
}

/// The equation, or how far along it is. `typing` says where, if it is being typed there.
pub fn show(source: &str, display: bool, tones: Tones, typing: Option<u64>, cx: &mut App) -> Shown {
    let key = Key {
        source: source.trim().to_owned(),
        display,
    };
    shared(cx).update(cx, |tex, cx| {
        tex.ask(&key, typing.is_some(), cx);
        let Some(made) = tex.made.get(&key) else {
            return Shown::Waiting;
        };
        match &made.result {
            Ok(_) => {
                if let Some(place) = typing {
                    tex.last = Some((place, key.clone()));
                }
                made.draw(tones).map_or(Shown::Waiting, Shown::Drawn)
            }
            Err(problem) => Shown::Faulty(problem.clone()),
        }
    })
}

/// What there was of the equation being typed at `place` when it last worked.
pub fn last(place: u64, tones: Tones, cx: &mut App) -> Option<Drawn> {
    let tex = shared(cx);
    let tex = tex.read(cx);
    let (_, key) = tex.last.as_ref().filter(|(own, _)| *own == place)?;
    tex.made.get(key)?.draw(tones)
}

/// Why an equation that was asked for cannot be shown, if it cannot.
pub fn problem(source: &str, display: bool, cx: &mut App) -> Option<Problem> {
    let key = Key {
        source: source.trim().to_owned(),
        display,
    };
    shared(cx).read(cx).made.get(&key)?.result.as_ref().err().cloned()
}

/// Tries again what failed for want of something that may be there now.
pub fn retry(cx: &mut App) {
    shared(cx).update(cx, |tex, cx| {
        let mut any = false;
        for made in tex.made.values_mut() {
            if matches!(&made.result, Err(problem) if problem.wants_install()) {
                made.stale = true;
                any = true;
            }
        }
        if any {
            cx.notify();
        }
    });
}

/// The equations within a text, which are the runs of that style.
pub fn within(text: &RichText) -> impl Iterator<Item = (Range<usize>, &Style)> {
    text.ranges().filter(|(range, style)| style.math && !text.as_str()[range.clone()].trim().is_empty())
}

/// The height that lines of `text` need for the equations in it.
pub fn line_height(text: &RichText, look: &Look, cx: &App) -> Pixels {
    let Some(tex) = cx.try_global::<Shared>() else {
        return look.line_height;
    };
    let tex = tex.0.read(cx);
    let em = f32::from(look.size);
    let zoom = em * ENLARGED / 10.;
    let mut least = f32::from(look.line_height);
    for (range, _) in within(text) {
        let key = Key {
            source: text.as_str()[range].trim().to_owned(),
            display: false,
        };
        if let Some(Ok(set)) = tex.made.get(&key).map(|made| &made.result) {
            // Text stands about this much above the middle of its line.
            let rise = em * 0.36;
            least = least
                .max((set.height * zoom - rise) * 2. + 4.)
                .max((set.depth * zoom + rise) * 2. + 4.);
        }
    }
    px(least.ceil())
}

impl Made {
    fn draw(&self, tones: Tones) -> Option<Drawn> {
        let set = self.result.as_ref().ok()?;
        let ink = Rgba::from(tones.color);
        let tone = [f32::from(tones.size), tones.scale, ink.r, ink.g, ink.b, ink.a].map(f32::to_bits);
        if let Some(drawn) = self.pictures.borrow().get(&tone) {
            return Some(drawn.clone());
        }
        let (width, height) = (set.width + MARGIN * 2., set.height + set.depth + MARGIN * 2.);
        let zoom = f32::from(tones.size) * ENLARGED / 10.;
        // A picture that would be too large for the screen's memory is a coarser one.
        let fine = (zoom * tones.scale).min(LONGEST / width.max(height));
        let image = picture(&set.pdf, width, height, fine, ink)?;
        let pixels = image.size(0);
        let side = |pixels: gpui::DevicePixels| px(i32::from(pixels) as f32 * zoom / fine);
        let drawn = Drawn {
            size: size(side(pixels.width), side(pixels.height)),
            margin: px(MARGIN * zoom),
            baseline: px((set.height + MARGIN) * zoom),
            image,
        };
        self.pictures.borrow_mut().insert(tone, drawn.clone());
        Some(drawn)
    }
}

impl Tex {
    /// Sees to it that an equation is set, unless it has been.
    fn ask(&mut self, key: &Key, typing: bool, cx: &mut Context<Self>) {
        if let Some(made) = self.made.get_mut(key) {
            made.draft &= typing;
            if !std::mem::take(&mut made.stale) {
                return;
            }
        }
        if key.source.is_empty()
            || self.running.contains(key)
            || self.waiting.iter().any(|(waiting, _)| waiting == key)
            || self.draft.as_ref().is_some_and(|(draft, _)| draft == key)
        {
            return;
        }
        if !typing {
            self.waiting.push_back((key.clone(), false));
            return self.advance(cx);
        }
        let next = key.clone();
        let pause = cx.spawn(async move |tex, cx| {
            cx.background_executor().timer(PAUSE).await;
            tex.update(cx, |tex, cx| {
                // Ahead of the rest of the page, as someone is watching this one.
                tex.waiting.push_front((next, true));
                tex.advance(cx);
                tex.draft = None;
            })
            .ok();
        });
        // Which gives up on what was typed before.
        self.draft = Some((key.clone(), pause));
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        while self.running.len() < ATONCE
            && let Some((key, draft)) = self.waiting.pop_front()
        {
            self.running.insert(key.clone());
            let own = key.clone();
            let work = cx.background_spawn(async move { typeset(&own.source, own.display) });
            cx.spawn(async move |tex, cx| {
                let result = work.await;
                tex.update(cx, |tex, cx| tex.finish(key, draft, result, cx)).ok();
            })
            .detach();
        }
    }

    fn finish(
        &mut self,
        key: Key,
        draft: bool,
        result: Result<Typeset, Problem>,
        cx: &mut Context<Self>,
    ) {
        self.running.remove(&key);
        if draft {
            // Of all that was passed through on the way here only the last that worked is of use.
            let worked = result.is_ok();
            let last = self.last.as_ref().map(|(_, key)| key);
            let gone = self
                .made
                .extract_if(|key, made| made.draft && (worked || Some(key) != last))
                .map(|(_, made)| made);
            for made in gone {
                for drawn in made.pictures.into_inner().into_values() {
                    cx.drop_image(drawn.image, None);
                }
            }
        }
        let made = Made {
            result,
            pictures: RefCell::default(),
            draft,
            stale: false,
        };
        self.made.insert(key, made);
        self.advance(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_of_an_equation_stay_and_black_follows_the_text() {
        let white = Rgba { r: 1., g: 1., b: 1., a: 0.8 };
        assert_eq!(tint([0, 0, 0, 255], white), [255, 255, 255, 204]);
        assert_eq!(tint([0, 0, 255, 255], white), [0, 0, 255, 255]);
        assert_eq!(tint([0, 0, 128, 128], white), [0, 0, 255, 128]);
        assert_eq!(tint([0, 0, 0, 0], white), [0, 0, 0, 0]);
    }

    /// With the LaTeX that is there, if there is one.
    #[test]
    fn equations_are_drawn() {
        let Ok(made) = typeset("x", false) else {
            return;
        };
        let ink = Rgba { r: 0., g: 0., b: 0., a: 1. };
        assert_eq!(picture(&made.pdf, made.width, made.height, 4., ink).is_some(), raster::draws());
    }
}
