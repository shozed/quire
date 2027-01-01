//! Text with several styles in it, wrapped, and where each letter of it is.
//!
//! A text node of Coffee's has one style. So a line is laid out here, out of one node for each stretch that
//! looks the same, which also is what a caret and a selection need to know.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use coffee::*;
use objc2::AnyThread;
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSFont, NSFontAttributeName, NSFontDescriptor, NSFontDescriptorSymbolicTraits,
    NSFontFamilyAttribute,
};
use objc2_foundation::{NSDictionary, NSMutableAttributedString, NSRange, NSString};
use quire_core::marks::Mark;
use quire_core::{RichText, Style};
use unicode_segmentation::UnicodeSegmentation;

use crate::look::{self, Look};
use crate::tex::{self, Drawn};

/// How a text looks where it has no style of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub font: Font,
    pub size: f32,
    pub weight: u16,
    pub line: f32,
    pub color: Color,
    pub struck: bool,
}

impl Face {
    pub fn new(font: Font, size: f32, color: Color) -> Self {
        Self { font, size, weight: 400, line: (size * 1.5).round(), color, struck: false }
    }

    pub fn weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// The font, size and weight of a stretch of text.
    fn of(&self, style: &Style) -> (Font, f32, u16) {
        let weight = if style.bold { self.weight.max(700) } else { self.weight };
        if style.code || style.math {
            (look::font(quire_core::store::Typeface::Mono), self.size, weight)
        } else {
            (self.font, self.size, weight)
        }
    }
}

/// The icon of a page before a link to it.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    /// Where the link starts in the text.
    pub at: usize,
    /// The page's own icon, if it has one.
    pub icon: Option<String>,
    pub database: bool,
    pub root: Rc<Path>,
}

/// Text that is drawn as one.
#[derive(Clone, Debug)]
struct Piece {
    /// Where it is in the text. That of a mark is empty.
    range: Range<usize>,
    shown: String,
    style: Style,
    mark: bool,
    equation: Option<Drawn>,
    badge: Option<Badge>,
    x: f32,
    width: f32,
}

impl Piece {
    /// Whether there is something else than text, which a caret can only be before or behind.
    fn is_picture(&self) -> bool {
        self.equation.is_some() || self.badge.is_some()
    }
}

/// How large an icon is beside text, in parts of that.
const BADGE: f32 = 1.15;

/// How far text stands above the middle of its line, in the same.
const RISE: f32 = 0.37;

#[derive(Clone, Debug, Default)]
struct Line {
    range: Range<usize>,
    pieces: Vec<Piece>,
    width: f32,
    top: f32,
    height: f32,
}

#[derive(Clone, Debug)]
pub struct Flow {
    lines: Vec<Line>,
    face: Face,
    pub height: f32,
    width: f32,
    length: usize,
}

/// How wide a piece of text is, with the space at its end, which Coffee does not count.
fn advance(shown: &str, face: &Face, style: &Style) -> f32 {
    let (font, size, weight) = face.of(style);
    if style.italic || style.math {
        return italic(shown, font, size, weight);
    }
    let measure = |shown: &str| text_advance(shown, size, weight, font);
    if shown.ends_with(char::is_whitespace) {
        measure(&format!("{shown}|")) - measure("|")
    } else {
        measure(shown)
    }
}

/// The same for slanted letters, which Coffee can draw but does not measure.
fn italic(shown: &str, font: Font, size: f32, weight: u16) -> f32 {
    thread_local! {
        static KNOWN: RefCell<HashMap<(String, Option<String>, u32, u16), f32>> = RefCell::default();
    }
    let family = look::family(font);
    let key = (shown.to_owned(), family.clone(), size.to_bits(), weight);
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&key).copied()) {
        return known;
    }
    let plain = match weight {
        600.. => NSFont::boldSystemFontOfSize(size.into()),
        _ => NSFont::systemFontOfSize(size.into()),
    };
    let own = family.map(|family| {
        let family = NSString::from_str(&family);
        // SAFETY: The value is what the attribute is for, here and below.
        let named = NSDictionary::from_slices(&[unsafe { NSFontFamilyAttribute }], &[family.as_ref()]);
        unsafe { NSFontDescriptor::fontDescriptorWithFontAttributes(Some(&named)) }
    });
    let mut traits = NSFontDescriptorSymbolicTraits::TraitItalic;
    if weight >= 600 {
        traits |= NSFontDescriptorSymbolicTraits::TraitBold;
    }
    let slanted = own.unwrap_or_else(|| plain.fontDescriptor()).fontDescriptorWithSymbolicTraits(traits);
    let slanted = NSFont::fontWithDescriptor_size(&slanted, size.into()).unwrap_or(plain);
    let text = NSString::from_str(shown);
    let styled = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &text);
    // SAFETY: The value is what the attribute is for.
    unsafe {
        styled.addAttribute_value_range(NSFontAttributeName, &slanted, NSRange::new(0, text.length()));
    }
    let width = styled.size().width as f32;
    KNOWN.with_borrow_mut(|known| {
        if known.len() > 4000 {
            known.clear();
        }
        known.insert(key, width);
    });
    width
}

/// The parts of a text between which a line can end: words with the space after them, and single letters
/// where a language has no spaces.
fn words(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut spaced = false;
    for (at, letter) in text.char_indices() {
        let ends = spaced && !letter.is_whitespace();
        let wide = matches!(letter, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{ff00}'..='\u{ffef}');
        if (ends || wide) && at > start {
            out.push(&text[start..at]);
            start = at;
        }
        spaced = letter.is_whitespace() || letter == '-';
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// The dots that macOS has under a word that is wrong.
const DOT: f32 = 2.5;
const STEP: f32 = 4.;

impl Flow {
    /// Lays a text out. `open` is where the caret is, if it is in there: an equation is shown as it is
    /// written then.
    pub fn new(
        rich: &RichText,
        marks: &[Mark],
        badges: &[Badge],
        face: Face,
        width: f32,
        open: Option<usize>,
        cx: &mut Cx,
    ) -> Self {
        let mut flow = Self { lines: Vec::new(), face, height: 0., width, length: rich.len() };
        let mut line = Line { height: face.line, ..Line::default() };
        let mut marks = marks.iter().peekable();
        for (range, style) in rich.ranges() {
            let source = &rich.as_str()[range.clone()];
            if let Some(badge) = badges.iter().find(|badge| badge.at == range.start) {
                while let Some(mark) = marks.next_if(|mark| mark.at <= range.start) {
                    flow.put(sign(mark, &face), &mut line, width);
                }
                let piece = Piece {
                    range: badge.at..badge.at,
                    shown: String::new(),
                    style: style.clone(),
                    mark: false,
                    equation: None,
                    badge: Some(badge.clone()),
                    x: 0.,
                    // With some room between it and the title.
                    width: face.size * (BADGE + 0.16),
                };
                // It goes with the title, never to the end of the line before that.
                let first = words(source).into_iter().next().map_or(0., |word| advance(word.trim_end(), &face, style));
                if line.width + piece.width + first > width && !line.pieces.is_empty() {
                    flow.close(&mut line, range.start);
                }
                flow.put(piece, &mut line, width);
            }
            let shut = open.is_none_or(|at| at < range.start || at > range.end);
            if style.math && shut && let Some(drawn) = tex::drawn(source, false, cx) {
                let drawn = drawn.beside(face.size);
                // One that is wider than the page is drawn smaller.
                let most = (width - 8.).max(1.);
                let drawn = if drawn.width > most { drawn.scaled(most / drawn.width) } else { drawn };
                let piece = Piece {
                    range,
                    shown: String::new(),
                    style: style.clone(),
                    mark: false,
                    width: drawn.width + 1.,
                    equation: Some(drawn),
                    badge: None,
                    x: 0.,
                };
                flow.put(piece, &mut line, width);
                continue;
            }
            let mut start = range.start;
            while start < range.end {
                while let Some(mark) = marks.next_if(|mark| mark.at <= start) {
                    flow.put(sign(mark, &face), &mut line, width);
                }
                let end = marks.peek().map_or(range.end, |mark| mark.at.min(range.end));
                flow.write(rich.as_str(), start..end, style, &mut line, width);
                start = end;
            }
        }
        for mark in marks {
            flow.put(sign(mark, &face), &mut line, width);
        }
        flow.close(&mut line, rich.len());
        flow
    }

    fn write(&mut self, text: &str, range: Range<usize>, style: &Style, line: &mut Line, width: f32) {
        let mut at = range.start;
        for (index, part) in text[range].split('\n').enumerate() {
            if index > 0 {
                self.close(line, at);
                at += 1;
                line.range = at..at;
            }
            for word in words(part) {
                let piece = |start: usize, shown: &str, width: f32| Piece {
                    range: start..start + shown.len(),
                    shown: shown.to_owned(),
                    style: style.clone(),
                    mark: false,
                    equation: None,
                    badge: None,
                    x: 0.,
                    width,
                };
                let own = advance(word.trim_end(), &self.face, style);
                if own > width {
                    // One that no line has room for is broken wherever it has to be.
                    let mut start = at;
                    for letter in word.graphemes(true) {
                        let own = advance(letter, &self.face, style);
                        self.put(piece(start, letter, own), line, width);
                        start += letter.len();
                    }
                } else {
                    let whole = advance(word, &self.face, style);
                    if line.width + own > width && !line.pieces.is_empty() {
                        self.close(line, at);
                    }
                    self.put(piece(at, word, whole), line, f32::INFINITY);
                }
                at += word.len();
            }
        }
    }

    /// Adds a piece to a line, or to the last piece there if it looks the same.
    fn put(&mut self, mut piece: Piece, line: &mut Line, width: f32) {
        if line.width + piece.width > width + 0.5 && !line.pieces.is_empty() {
            let at = piece.range.start;
            self.close(line, at);
        }
        line.range.end = piece.range.end.max(line.range.end);
        if let Some(last) = line.pieces.last_mut()
            && last.style == piece.style
            && !last.mark
            && !piece.mark
            && !last.is_picture()
            && !piece.is_picture()
        {
            last.shown.push_str(&piece.shown);
            last.range.end = piece.range.end;
            let before = last.width;
            last.width = advance(&last.shown, &self.face, &last.style);
            line.width += last.width - before;
            return;
        }
        piece.x = line.width;
        line.width += piece.width;
        line.pieces.push(piece);
    }

    fn close(&mut self, line: &mut Line, end: usize) {
        let next = Line { range: end..end, height: self.face.line, ..Line::default() };
        let mut done = std::mem::replace(line, next);
        done.range.end = end.max(done.range.start);
        done.top = self.height;
        self.height += done.height;
        self.lines.push(done);
    }

    fn line_of(&self, at: usize) -> &Line {
        let found = self.lines.iter().rev().find(|line| line.range.start <= at);
        found.unwrap_or(&self.lines[0])
    }

    fn x_in(&self, line: &Line, at: usize) -> f32 {
        let here = |piece: &&Piece| piece.range.contains(&at) || (piece.badge.is_some() && piece.range.start == at);
        let piece = line.pieces.iter().find(|piece| !piece.mark && here(piece));
        let Some(piece) = piece else {
            // Behind all of it, but before the marks that close there.
            let before = line.pieces.iter().rev().find(|piece| !piece.mark && piece.range.end <= at);
            return before.map_or(0., |piece| piece.x + piece.width);
        };
        if piece.is_picture() || at == piece.range.start {
            return piece.x;
        }
        let part = piece.shown.get(..at - piece.range.start).unwrap_or(&piece.shown);
        piece.x + advance(part, &self.face, &piece.style)
    }

    /// Where a caret is: its left edge, its top, and how tall its line is. `passed` is how many of the marks
    /// there it is after.
    pub fn caret(&self, at: usize, passed: usize) -> Rect {
        let line = self.line_of(at);
        let marks: Vec<&Piece> = line.pieces.iter().filter(|piece| piece.mark && piece.range.start == at).collect();
        let x = match marks.first() {
            Some(first) => first.x + marks.iter().take(passed).map(|mark| mark.width).sum::<f32>(),
            None => self.x_in(line, at),
        };
        Rect::new(x, line.top, 0., line.height)
    }

    /// The offset nearest to a point.
    pub fn hit(&self, point: Point) -> usize {
        let line = self.lines.iter().find(|line| point.y < line.top + line.height);
        let Some(line) = line.or(self.lines.last()) else {
            return 0;
        };
        let mut last = line.range.start;
        for piece in line.pieces.iter().filter(|piece| !piece.mark) {
            last = piece.range.end;
            if point.x >= piece.x + piece.width {
                continue;
            }
            if piece.is_picture() {
                let half = point.x < piece.x + piece.width / 2.;
                return if half { piece.range.start } else { piece.range.end };
            }
            let mut left = piece.x;
            for (at, letter) in piece.shown.grapheme_indices(true) {
                let right = piece.x + advance(&piece.shown[..at + letter.len()], &self.face, &piece.style);
                if point.x < (left + right) / 2. {
                    return piece.range.start + at;
                }
                left = right;
            }
        }
        // The space that a line was broken at is still on it.
        let ends_early = line.range.end < self.length && last == line.range.end;
        let space = line.pieces.last().is_some_and(|piece| piece.shown.ends_with(' '));
        if ends_early && space { last - 1 } else { last }
    }

    /// The offset one line up or down from another, or `None` past the first or the last.
    pub fn beside(&self, at: usize, x: f32, down: bool) -> Option<usize> {
        let line = self.line_of(at);
        let y = if down { line.top + line.height + 1. } else { line.top - 1. };
        (0. ..self.height).contains(&y).then(|| self.hit(pt(x, y)))
    }

    /// Where the line with an offset starts and ends.
    pub fn line_ends(&self, at: usize) -> Range<usize> {
        let line = self.line_of(at);
        let last = line.range.end == self.length;
        let broken = !last && line.pieces.last().is_some_and(|piece| piece.shown.ends_with(' '));
        line.range.start..line.range.end - usize::from(broken)
    }

    /// The offset at an edge, for a caret that comes from another block.
    pub fn edge(&self, x: f32, top: bool) -> usize {
        self.hit(pt(x, if top { 1. } else { self.height - 1. }))
    }

    pub fn boxes(&self, range: &Range<usize>) -> Vec<Rect> {
        let mut out = Vec::new();
        for line in &self.lines {
            let (start, end) = (range.start.max(line.range.start), range.end.min(line.range.end));
            let goes_on = range.end > line.range.end;
            if start > end || (start == end && !(goes_on && line.range.contains(&start)) && !line.range.is_empty()) {
                continue;
            }
            let left = self.x_in(line, start);
            let right = match goes_on {
                // As far as the text has room, where it goes on in the next line.
                true if line.range.end < self.length => self.width.max(left),
                true => line.width.max(left) + 5.,
                false => self.x_in(line, end),
            };
            out.push(Rect::new(left, line.top, (right - left).max(0.), line.height));
        }
        out
    }

    /// The link at a point, if there is one.
    pub fn link(&self, point: Point) -> Option<String> {
        let line = self.lines.iter().find(|line| (line.top..line.top + line.height).contains(&point.y))?;
        let piece = line.pieces.iter().find(|piece| (piece.x..piece.x + piece.width).contains(&point.x))?;
        piece.style.link.clone()
    }

    /// Draws it, with a part selected and words marked that are not spelt right.
    pub fn draw(&self, look: Look, selected: Option<Range<usize>>, wrong: &[Range<usize>], ink: Color) -> Node {
        let mut all = stack().w_full().h(self.height);
        let place = |rect: Rect| col().absolute().left(rect.x).top(rect.y).w(rect.w).h(rect.h);
        for line in &self.lines {
            for piece in &line.pieces {
                let fill = match (piece.style.background, piece.style.code) {
                    (Some(color), _) => Some(look.wash(color)),
                    (None, true) => look.code_fill(),
                    _ => None,
                };
                if let Some(fill) = fill.filter(|_| !piece.mark) {
                    let around = Rect::new(piece.x, line.top, piece.width, line.height);
                    all = all.child(place(around).bg(fill));
                }
            }
        }
        for rect in selected.iter().flat_map(|range| self.boxes(range)) {
            all = all.child(place(rect).bg(look.selection()));
        }
        for line in &self.lines {
            for piece in &line.pieces {
                all = all.children(self.draw_piece(piece, line, look, ink));
            }
        }
        for range in wrong {
            for rect in self.boxes(range) {
                let y = rect.y + rect.h / 2. + self.face.size * RISE + 2.;
                let count = (rect.w / STEP).round().max(1.);
                // All of them in the middle of the word, and none beside it.
                let left = (rect.w - (count * STEP - (STEP - DOT))) / 2.;
                let color = look.alarm();
                let paint = move |c: &mut Canvas, bounds: Rect| {
                    for dot in 0..count as usize {
                        let x = bounds.x + left + dot as f32 * STEP + DOT / 2.;
                        c.circle(pt(x, bounds.y + DOT / 2.), DOT / 2., color);
                    }
                };
                all = all.child(canvas(paint).absolute().left(rect.x).top(y).w(rect.w).h(3));
            }
        }
        all
    }

    fn draw_piece(&self, piece: &Piece, line: &Line, look: Look, ink: Color) -> Vec<Node> {
        let style = &piece.style;
        let link = style.link.as_deref();
        let begins = |kinds: &[&str]| link.is_some_and(|link| kinds.iter().any(|kind| link.starts_with(kind)));
        let color = match style.color {
            _ if piece.mark => look.tertiary(),
            Some(color) => look.ink(color),
            // There is no such page yet.
            None if begins(&["wiki:"]) => look.secondary(),
            None if link.is_some() && !begins(&["page:", "date:"]) => look.accent,
            None if style.code => look.code().unwrap_or(ink),
            None => ink,
        };
        if let Some(badge) = &piece.badge {
            let side = self.face.size * BADGE;
            let shape = look::small_icon(badge.icon.as_deref(), badge.database, &badge.root, side, look);
            return vec![shape.absolute().left(piece.x).top(line.top + (line.height - side) / 2.)];
        }
        if let Some(drawn) = &piece.equation {
            let baseline = line.top + line.height / 2. + self.face.size * RISE;
            let (w, h) = drawn.frame();
            let shape = image(drawn.file.as_path()).tint(color).contain().absolute().w(w).h(h);
            return vec![shape.left(piece.x - drawn.margin).top(baseline - drawn.height - drawn.margin)];
        }
        let (font, size, weight) = self.face.of(style);
        let mut shape = text(&piece.shown).size(size).weight(weight).font(font).color(color);
        if style.italic || style.math {
            shape = shape.italic();
        }
        // Text is in the middle of its line, whatever its size, so that all of it stands level.
        let shape = shape.lines(1).w(piece.width + 2.);
        let own = row().absolute().left(piece.x).top(line.top).h(line.height).items_center().child(shape);
        let mut out = vec![own];
        let middle = line.top + line.height / 2.;
        let mut rule = |y: f32, color: Color| {
            let end = if piece.shown.ends_with(' ') { advance(piece.shown.trim_end(), &self.face, style) } else { piece.width };
            out.push(col().absolute().left(piece.x).top(y).w(end).h(1).bg(color));
        };
        if style.underline {
            rule(middle + size * 0.5, color);
        } else if link.is_some() && !piece.mark {
            rule(middle + size * 0.5, look::faint(color, 0.35));
        }
        if style.strike || self.face.struck {
            rule(middle + size * 0.04, color);
        }
        if style.math && tex::problem(&piece.shown, false).is_some() {
            out.push(wave(piece, middle + size * 0.5, look.alarm()));
        }
        out
    }
}

/// The line under an equation that LaTeX does not understand.
fn wave(piece: &Piece, top: f32, color: Color) -> Node {
    let width = piece.width;
    let paint = move |c: &mut Canvas, bounds: Rect| {
        let steps = (width / 0.5) as usize;
        let height = |x: f32| bounds.y + 1.5 + (x * std::f32::consts::TAU / 6.).sin();
        let points: Vec<Point> = (0..=steps).map(|step| step as f32 * 0.5).map(|x| pt(bounds.x + x, height(x))).collect();
        c.polyline(&points, 1., color);
    };
    canvas(paint).absolute().left(piece.x).top(top - 1.).w(width).h(4)
}

fn sign(mark: &Mark, face: &Face) -> Piece {
    let shown = mark.text().to_owned();
    let width = advance(&shown, face, &Style::default());
    Piece { range: mark.at..mark.at, shown, style: Style::default(), mark: true, equation: None, badge: None, x: 0., width }
}

#[cfg(test)]
mod tests {
    use super::words;

    #[test]
    fn lines_end_after_spaces() {
        assert_eq!(words("one two  three"), ["one ", "two  ", "three"]);
        assert_eq!(words("well-known"), ["well-", "known"]);
        assert_eq!(words("日本語"), ["日", "本", "語"]);
        assert_eq!(words(""), [""; 0]);
    }
}
