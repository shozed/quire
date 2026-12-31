//! Text with several styles in it, wrapped, and where each letter of it is.
//!
//! A text node of Coffee's has one style. So a line is laid out here, out of one node for each stretch that
//! looks the same, which also is what a caret and a selection need to know.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use coffee::*;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{NSAttributedStringNSStringDrawing, NSFont, NSFontAttributeName, NSFontManager, NSFontTraitMask};
use objc2_foundation::{NSMutableAttributedString, NSRange, NSString};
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
            (look::font(quire_core::store::Typeface::Mono), self.size * 0.9, weight)
        } else {
            (self.font, self.size, weight)
        }
    }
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
    x: f32,
    width: f32,
}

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
    length: usize,
}

/// How wide a piece of text is, with the space at its end, which Coffee does not count.
fn advance(shown: &str, face: &Face, style: &Style) -> f32 {
    let (font, size, weight) = face.of(style);
    if style.italic {
        return italic(shown, size, weight);
    }
    let measure = |shown: &str| text_advance(shown, size, weight, font);
    if shown.ends_with(char::is_whitespace) {
        measure(&format!("{shown}|")) - measure("|")
    } else {
        measure(shown)
    }
}

/// The same for slanted letters, which Coffee can draw but does not measure.
fn italic(shown: &str, size: f32, weight: u16) -> f32 {
    thread_local! {
        static KNOWN: RefCell<HashMap<(String, u32, u16), f32>> = RefCell::default();
    }
    let key = (shown.to_owned(), size.to_bits(), weight);
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&key).copied()) {
        return known;
    }
    let Some(main) = MainThreadMarker::new() else {
        return 0.;
    };
    let plain = match weight {
        600.. => NSFont::boldSystemFontOfSize(size.into()),
        _ => NSFont::systemFontOfSize(size.into()),
    };
    let slanted = NSFontManager::sharedFontManager(main)
        .convertFont_toHaveTrait(&plain, NSFontTraitMask::ItalicFontMask);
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

impl Flow {
    /// Lays a text out. `open` is where the caret is, if it is in there: an equation is shown as it is
    /// written then.
    pub fn new(rich: &RichText, marks: &[Mark], face: Face, width: f32, open: Option<usize>, cx: &mut Cx) -> Self {
        let mut flow = Self { lines: Vec::new(), face, height: 0., length: rich.len() };
        let mut line = Line { height: face.line, ..Line::default() };
        let mut marks = marks.iter().peekable();
        for (range, style) in rich.ranges() {
            let source = &rich.as_str()[range.clone()];
            let shut = open.is_none_or(|at| at < range.start || at > range.end);
            if style.math && shut && let Some(drawn) = tex::drawn(source, false, cx) {
                let piece = Piece {
                    range,
                    shown: String::new(),
                    style: style.clone(),
                    mark: false,
                    width: drawn.width + 2.,
                    equation: Some(drawn),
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
        if let Some(drawn) = &piece.equation {
            line.height = line.height.max(drawn.height + drawn.depth + 6.);
        }
        line.range.end = piece.range.end.max(line.range.end);
        if let Some(last) = line.pieces.last_mut()
            && last.style == piece.style
            && !last.mark
            && !piece.mark
            && last.equation.is_none()
            && piece.equation.is_none()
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
        let piece = line.pieces.iter().find(|piece| !piece.mark && piece.range.contains(&at));
        let Some(piece) = piece else {
            // Behind all of it, but before the marks that close there.
            let before = line.pieces.iter().rev().find(|piece| !piece.mark && piece.range.end <= at);
            return before.map_or(0., |piece| piece.x + piece.width);
        };
        if piece.equation.is_some() || at == piece.range.start {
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
            if piece.equation.is_some() {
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

    fn boxes(&self, range: &Range<usize>) -> Vec<Rect> {
        let mut out = Vec::new();
        for line in &self.lines {
            let (start, end) = (range.start.max(line.range.start), range.end.min(line.range.end));
            let goes_on = range.end > line.range.end;
            if start > end || (start == end && !(goes_on && line.range.contains(&start)) && !line.range.is_empty()) {
                continue;
            }
            let left = self.x_in(line, start);
            let right = if goes_on { line.width.max(left) + 5. } else { self.x_in(line, end) };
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
                    let top = line.top + (line.height - self.face.size * 1.35) / 2.;
                    let height = self.face.size * 1.35;
                    let around = Rect::new(piece.x - 2., top, piece.width + 4., height);
                    all = all.child(place(around).rounded(4).bg(fill));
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
                let y = rect.y + rect.h / 2. + self.face.size * 0.62;
                let dots = (rect.w / 4.) as usize;
                let color = look.alarm();
                let paint = move |c: &mut Canvas, bounds: Rect| {
                    for dot in 0..dots.max(1) {
                        c.circle(pt(bounds.x + 2. + dot as f32 * 4., bounds.y + 1.5), 1.1, color);
                    }
                };
                all = all.child(canvas(paint).absolute().left(rect.x).top(y).w(rect.w).h(3));
            }
        }
        all
    }

    fn draw_piece(&self, piece: &Piece, line: &Line, look: Look, ink: Color) -> Vec<Node> {
        let style = &piece.style;
        let color = match (style.color, style.link.is_some(), style.code) {
            _ if piece.mark => look.tertiary(),
            (Some(color), ..) => look.ink(color),
            (None, true, _) => look.accent,
            (None, false, true) => look.code().unwrap_or(ink),
            _ => ink,
        };
        if let Some(drawn) = &piece.equation {
            let top = line.top + (line.height - drawn.height - drawn.depth) / 2.;
            let shape = image(drawn.file.as_path()).tint(color).contain();
            return vec![shape.absolute().left(piece.x + 1.).top(top).w(drawn.width).h(drawn.height + drawn.depth)];
        }
        let (font, size, weight) = self.face.of(style);
        let mut shape = text(&piece.shown).size(size).weight(weight).font(font).color(color);
        if style.italic {
            shape = shape.italic();
        }
        // Text is in the middle of its line, whatever its size, so that all of it stands level.
        let shape = shape.lines(1).w(piece.width + 2.);
        let own = row().absolute().left(piece.x).top(line.top).h(line.height).items_center().child(shape);
        let mut out = vec![own];
        let middle = line.top + line.height / 2.;
        let mut rule = |y: f32| {
            let end = if piece.shown.ends_with(' ') { advance(piece.shown.trim_end(), &self.face, style) } else { piece.width };
            out.push(col().absolute().left(piece.x).top(y).w(end).h(1).bg(color));
        };
        if style.underline || (style.link.is_some() && !piece.mark) {
            rule(middle + size * 0.5);
        }
        if style.strike || self.face.struck {
            rule(middle + size * 0.04);
        }
        out
    }
}

fn sign(mark: &Mark, face: &Face) -> Piece {
    let shown = mark.text().to_owned();
    let width = advance(&shown, face, &Style::default());
    Piece { range: mark.at..mark.at, shown, style: Style::default(), mark: true, equation: None, x: 0., width }
}

/// A text by itself, for where it is only to be read.
pub fn plain(rich: &RichText, face: Face, width: f32, look: Look, cx: &mut Cx) -> Node {
    Flow::new(rich, &[], face, width, None, cx).draw(look, None, &[], face.color)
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
