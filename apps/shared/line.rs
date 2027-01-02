//! Draws styled, wrapped text with a caret and a selection, and remembers where each glyph went.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    fill, point, px, size, AnyElement, App, AvailableSpace, Bounds, CursorStyle, Element,
    ElementId, FontStyle, FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla,
    InspectorElementId, LayoutId, Pixels, Point, SharedString, StrikethroughStyle,
    Style as LayoutStyle, TextAlign, TextRun, UnderlineStyle, Window, WrappedLine,
};
use quire_core::marks::Mark;
use quire_core::system::MAC;
use quire_core::{RichText, Style};

use crate::prefs;
use crate::tex::Drawn;
use crate::theme;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Face {
    #[default]
    System,
    Serif,
    Mono,
}

impl Face {
    /// The family it is written in, unless another was chosen in the settings.
    pub fn usual(self) -> SharedString {
        match self {
            Face::System => theme::font(),
            Face::Serif => theme::serif(),
            Face::Mono => theme::mono(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Look {
    pub size: Pixels,
    pub line_height: Pixels,
    pub weight: FontWeight,
    pub color: Hsla,
    pub face: Face,
    pub struck: bool,
}

impl Look {
    pub fn new(size: Pixels) -> Self {
        Self {
            size,
            line_height: px((f32::from(size) * 1.5).round()),
            weight: FontWeight::NORMAL,
            color: theme::label(),
            face: Face::System,
            struck: false,
        }
    }

    pub fn weight(mut self, weight: FontWeight) -> Self {
        self.weight = weight;
        self
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }

    pub fn face(mut self, face: Face) -> Self {
        self.face = face;
        self
    }
}

struct Line {
    start: usize,
    shaped: WrappedLine,
    top: Pixels,
}

/// An equation in a text: what to draw in place of its source, or nothing if that is faulty.
pub struct Math {
    pub range: Range<usize>,
    pub drawn: Option<Drawn>,
}

/// The icon of a page, before the link to it that starts at `at`.
pub struct Badge {
    at: usize,
    icon: AnyElement,
    /// How wide it turns out, which emoji are in their own ways.
    width: Pixels,
}

impl Badge {
    pub fn new(at: usize, icon: AnyElement) -> Self {
        Self {
            at,
            icon,
            width: px(0.),
        }
    }

    /// How large an icon is beside text of a size.
    pub fn side(size: Pixels) -> Pixels {
        size * 1.15
    }
}

/// What is laid out in place of a part of the text: blanks as wide as an equation, or a mark or the
/// blanks for an icon in place of nothing at all.
struct Swap {
    /// Where its source is in the text.
    own: Range<usize>,
    /// Where it is in what is laid out.
    blank: Range<usize>,
    put: Put,
}

enum Put {
    Mark,
    /// The equation to draw there, and how wide its blanks are.
    Equation(Drawn, Pixels),
    /// Which of the icons.
    Badge(usize),
}

impl Swap {
    fn is_mark(&self) -> bool {
        matches!(self.put, Put::Mark)
    }
}

/// Lines of text as they were laid out, and what is not the text's own among them.
#[derive(Default)]
struct Lines {
    lines: Vec<Line>,
    swaps: Vec<Swap>,
    /// Where the caret is, and how many of the marks there it is past.
    passed: Option<(usize, usize)>,
}

impl Lines {
    /// The end of the marks at an offset, or of the first few of them.
    fn past_marks(&self, at: usize, count: usize) -> Option<usize> {
        let marks = self
            .swaps
            .iter()
            .filter(|swap| swap.is_mark() && swap.own.start == at);
        marks.take(count).last().map(|swap| swap.blank.end)
    }

    /// From an offset in the text to one in what is laid out, before any marks there but those
    /// that the caret is past.
    fn to_blank(&self, at: usize) -> usize {
        let passed = self.passed.filter(|(caret, _)| *caret == at);
        if let Some(past) = passed.and_then(|(_, count)| self.past_marks(at, count)) {
            return past;
        }
        let before = self.swaps.iter().rev().find(|swap| swap.own.start < at);
        match before {
            Some(swap) if at < swap.own.end => swap.blank.start,
            Some(swap) => swap.blank.end + (at - swap.own.end),
            None => at,
        }
    }

    /// And back, to the nearer end of an equation. Both ends of a mark are the same.
    fn to_own(&self, at: usize) -> usize {
        let before = self.swaps.iter().rev().find(|swap| swap.blank.start < at);
        match before {
            Some(swap) if at < swap.blank.end => {
                if at - swap.blank.start < swap.blank.end - at {
                    swap.own.start
                } else {
                    swap.own.end
                }
            }
            Some(swap) => swap.own.end + (at - swap.blank.end),
            None => at,
        }
    }
}

/// Text as it was last painted, for turning points into offsets and back.
#[derive(Clone)]
pub struct Laid {
    pub bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    lines: Rc<Lines>,
    /// How long the text is, which a placeholder is not part of.
    length: usize,
}

impl Laid {
    fn line_of(&self, at: usize) -> Option<&Line> {
        self.lines.lines.iter().rev().find(|line| line.start <= at)
    }

    /// The top left of the caret before the byte at `at`. Where a row wraps, that is at the start of
    /// the next one and not at the end of this.
    pub fn point_of(&self, at: usize) -> Point<Pixels> {
        self.start_point(self.lines.to_blank(at))
    }

    fn start_point(&self, at: usize) -> Point<Pixels> {
        let wrapped = self.line_of(at).and_then(|line| {
            let mut starts = line.shaped.wrap_boundaries().iter().map(|boundary| {
                line.shaped.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].index
            });
            let above = starts.position(|start| line.start + start == at)?;
            Some(point(
                px(0.),
                line.top + self.line_height * (above + 1) as f32,
            ))
        });
        wrapped.map_or_else(|| self.blank_point(at), |inner| self.bounds.origin + inner)
    }

    fn blank_point(&self, at: usize) -> Point<Pixels> {
        let inner = self.line_of(at).and_then(|line| {
            let place = line
                .shaped
                .position_for_index(at - line.start, self.line_height)?;
            Some(point(place.x, place.y + line.top))
        });
        self.bounds.origin + inner.unwrap_or_default()
    }

    /// The offset whose caret is nearest to a point, which may be anywhere.
    pub fn offset_at(&self, place: Point<Pixels>) -> usize {
        self.lines.to_own(self.blank_at(place)).min(self.length)
    }

    /// Whether an equation is drawn there, the source of which is not to be seen.
    pub fn over_equation(&self, place: Point<Pixels>) -> bool {
        self.bounds.contains(&place) && {
            let at = self.blank_at(place);
            self.lines
                .swaps
                .iter()
                .filter(|swap| matches!(swap.put, Put::Equation(..)))
                .any(|swap| {
                    let (left, right) = (
                        self.blank_point(swap.blank.start),
                        self.blank_point(swap.blank.end),
                    );
                    (swap.blank.start..=swap.blank.end).contains(&at)
                        && (left.y != right.y || (left.x..right.x).contains(&place.x))
                })
        }
    }

    fn blank_at(&self, place: Point<Pixels>) -> usize {
        let inner = place - self.bounds.origin;
        let lines = &self.lines.lines;
        let line = lines
            .iter()
            .rev()
            .find(|line| line.top <= inner.y)
            .or(lines.first());
        let Some(line) = line else {
            return 0;
        };
        let rows = line.shaped.wrap_boundaries().len() + 1;
        let lowest = self.line_height * rows as f32 - px(1.);
        let inside = point(
            inner.x.max(px(0.)),
            (inner.y - line.top).clamp(px(0.), lowest),
        );
        let (Ok(at) | Err(at)) = line
            .shaped
            .closest_index_for_position(inside, self.line_height);
        line.start + at.min(line.shaped.len())
    }

    /// One box for each row of text the range covers.
    pub fn boxes(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let mut out = Vec::new();
        // What opens at its start is as little part of it as what closes at its end.
        let start = self
            .lines
            .past_marks(range.start, usize::MAX)
            .filter(|_| !range.is_empty());
        let start = start.unwrap_or_else(|| self.lines.to_blank(range.start));
        let range = start..self.lines.to_blank(range.end);
        for line in &self.lines.lines {
            let end = line.start + line.shaped.len();
            // An empty line in the middle of a selection still shows as selected.
            let empty = line.shaped.len() == 0 && range.start <= end && range.end > end;
            if (range.start >= end || range.end <= line.start) && !empty {
                continue;
            }
            let start = self.start_point(range.start.max(line.start));
            let stop = self.blank_point(range.end.min(end));
            let mut top = start.y;
            while top <= stop.y {
                let left = if top == start.y {
                    start.x
                } else {
                    self.bounds.left()
                };
                let right = if top == stop.y {
                    stop.x.max(left + if empty { px(4.) } else { px(0.) })
                } else {
                    self.bounds.right()
                };
                let corner = point(right, top + self.line_height);
                out.push(Bounds::from_corners(point(left, top), corner));
                top += self.line_height;
            }
        }
        out
    }
}

/// Called as text is painted, with where it went.
pub type Report = Box<dyn FnOnce(Laid)>;

pub struct TextLine {
    text: RichText,
    look: Look,
    placeholder: SharedString,
    selected: Option<Range<usize>>,
    caret: Option<usize>,
    marked: Option<Range<usize>>,
    math: Vec<Math>,
    badges: Vec<Badge>,
    marks: Vec<Mark>,
    passed: Option<(usize, usize)>,
    /// Words that are spelt wrong.
    wrong: Vec<Range<usize>>,
    /// Whether a click on a link follows it.
    leads: bool,
    single: bool,
    /// How far a text that never wraps is scrolled, and what of it has to be in sight.
    scroll: Option<(Rc<Cell<Pixels>>, usize)>,
    report: Option<Report>,
}

pub fn text_line(text: RichText, look: Look) -> TextLine {
    TextLine {
        text,
        look,
        placeholder: SharedString::default(),
        selected: None,
        caret: None,
        marked: None,
        math: Vec::new(),
        badges: Vec::new(),
        marks: Vec::new(),
        passed: None,
        wrong: Vec::new(),
        leads: false,
        single: false,
        scroll: None,
        report: None,
    }
}

impl TextLine {
    pub fn placeholder(mut self, text: impl Into<SharedString>) -> Self {
        self.placeholder = text.into();
        self
    }

    pub fn selected(mut self, range: Option<Range<usize>>) -> Self {
        self.selected = range;
        self
    }

    pub fn caret(mut self, at: Option<usize>) -> Self {
        self.caret = at;
        self
    }

    pub fn marked(mut self, range: Option<Range<usize>>) -> Self {
        self.marked = range;
        self
    }

    /// The equations in it, in order. Any that is left out shows its source.
    pub fn math(mut self, math: Vec<Math>) -> Self {
        self.math = math;
        self
    }

    /// The icons before links to pages, in order.
    pub fn badges(mut self, badges: Vec<Badge>) -> Self {
        self.badges = badges;
        self
    }

    /// The Markdown marks to show in it, in order, each at the edge of a run; and how many of them
    /// the caret is past where it is.
    pub fn marks(mut self, marks: Vec<Mark>, passed: Option<(usize, usize)>) -> Self {
        self.marks = marks;
        self.passed = passed;
        self
    }

    /// Has red dots under these words, or a wave.
    pub fn wrong(mut self, words: Vec<Range<usize>>) -> Self {
        self.wrong = words;
        self
    }

    /// Has the pointer be a hand over links, for a text in which a click follows them.
    pub fn leading(mut self) -> Self {
        self.leads = true;
        self
    }

    /// Never wraps.
    pub fn single(mut self, single: bool) -> Self {
        self.single = single;
        self
    }

    /// Keeps to the width that there is, and shows the part of the text around an offset.
    pub fn scrolled(mut self, by: Rc<Cell<Pixels>>, to: usize) -> Self {
        self.scroll = Some((by, to));
        self
    }

    pub fn report(mut self, report: impl FnOnce(Laid) + 'static) -> Self {
        self.report = Some(Box::new(report));
        self
    }

    fn run(&self, len: usize, style: &Style, marked: bool) -> TextRun {
        let mono = style.code || style.math || self.look.face == Face::Mono;
        let mut font = gpui::font(prefs::font(if mono { Face::Mono } else { self.look.face }));
        font.weight = if style.bold {
            FontWeight(self.look.weight.0.max(FontWeight::BOLD.0))
        } else {
            self.look.weight
        };
        if style.italic || style.math {
            font.style = FontStyle::Italic;
        }
        let is_mention = style
            .link
            .as_ref()
            .is_some_and(|link| link.starts_with("page:") || link.starts_with("date:"));
        let is_wanted = style
            .link
            .as_ref()
            .is_some_and(|link| link.starts_with("wiki:"));
        let color = match (style.color, &style.link) {
            (Some(color), _) => theme::ink(color),
            // There is no such page yet.
            (None, Some(_)) if is_wanted => theme::secondary(),
            (None, Some(_)) if !is_mention => theme::accent(),
            _ if style.code => prefs::get().code.map_or(self.look.color, theme::ink),
            _ => self.look.color,
        };
        let line = |color: Hsla| UnderlineStyle {
            thickness: px(1.),
            color: Some(color),
            wavy: false,
        };
        let underline = if marked || style.underline {
            Some(line(color))
        } else if style.link.is_some() {
            Some(line(color.opacity(0.35)))
        } else {
            None
        };
        TextRun {
            len,
            font,
            color,
            background_color: style
                .background
                .map(theme::wash)
                .or_else(|| theme::code_fill().filter(|_| style.code)),
            underline,
            strikethrough: (style.strike || self.look.struck).then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            }),
        }
    }

    /// The marks at an offset, fainter than the text that they are about.
    fn marks_at(&self, at: usize) -> impl Iterator<Item = Part> + '_ {
        self.marks
            .iter()
            .filter(move |mark| mark.at == at)
            .map(|mark| Part {
                run: TextRun {
                    color: theme::tertiary(),
                    strikethrough: None,
                    ..self.run(0, &Style::default(), false)
                },
                shown: Shown::Mark(mark.text()),
            })
    }

    fn runs(&self) -> Vec<Part> {
        let marked = self.marked.clone().unwrap_or(0..0);
        let mut out = Vec::new();
        for (range, style) in self.text.ranges() {
            out.extend(self.marks_at(range.start));
            let badge = self.badges.iter().position(|badge| badge.at == range.start);
            out.extend(badge.map(|index| Part {
                run: TextRun {
                    underline: None,
                    strikethrough: None,
                    ..self.run(0, style, false)
                },
                shown: Shown::Badge(index, self.badges[index].width),
            }));
            let math = self.math.iter().find(|math| math.range == range);
            if let Some(math) = math {
                let mut run = self.run(range.len(), style, false);
                if math.drawn.is_none() {
                    run.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(theme::alarm()),
                        wavy: true,
                    });
                }
                out.push(Part {
                    run,
                    shown: math.drawn.clone().map_or(Shown::Own, Shown::Drawn),
                });
                continue;
            }
            // Text an input method is still composing is underlined, so runs split at its edges.
            let start = marked.start.clamp(range.start, range.end);
            let end = marked.end.clamp(start, range.end);
            for (part, marked) in [
                (range.start..start, false),
                (start..end, true),
                (end..range.end, false),
            ] {
                if !part.is_empty() {
                    out.push(Part {
                        run: self.run(part.len(), style, marked),
                        shown: Shown::Own,
                    });
                }
            }
        }
        out.extend(self.marks_at(self.text.len()));
        out
    }
}

/// A run of text, or what is shown in its place.
struct Part {
    run: TextRun,
    shown: Shown,
}

enum Shown {
    Own,
    Drawn(Drawn),
    Mark(&'static str),
    /// Which of the icons, and its width.
    Badge(usize, Pixels),
}

/// Blanks at least as wide as `width` but hardly wider, which no line is broken within.
fn blanks(width: Pixels, look: &Look, window: &Window) -> (String, Pixels) {
    let system = window.text_system();
    let font = system.resolve_font(&gpui::font(theme::font()));
    let [space, digit] =
        ['\u{a0}', '0'].map(|c| system.layout_width(font, look.size, c).max(px(1.)));
    let ways = (0..4).map(|digits| {
        let taken = digit * digits as f32;
        let spaces = ((width - taken) / space).ceil().max(0.) as usize;
        (spaces, digits, taken + space * spaces as f32)
    });
    let best = ways.filter(|(spaces, digits, _)| spaces + digits > 0);
    let best = best.min_by(|a, b| f32::from(a.2).total_cmp(&f32::from(b.2)));
    let (spaces, digits, wide) = best.unwrap_or((1, 0, space));
    ("\u{a0}".repeat(spaces) + &"0".repeat(digits), wide)
}

fn shape(
    text: &str,
    parts: &[Part],
    passed: Option<(usize, usize)>,
    look: &Look,
    width: Option<Pixels>,
    window: &mut Window,
) -> (Rc<Lines>, gpui::Size<Pixels>) {
    let mut laid = String::with_capacity(text.len());
    let mut runs = Vec::with_capacity(parts.len());
    let mut swaps = Vec::new();
    let mut at = 0;
    for part in parts {
        let own = at..at + part.run.len;
        at = own.end;
        let mut run = part.run.clone();
        let start = laid.len();
        let put = match &part.shown {
            Shown::Own => {
                laid.push_str(&text[own]);
                runs.push(run);
                continue;
            }
            Shown::Drawn(drawn) => {
                // One that is wider than the page is drawn smaller.
                let most = width.unwrap_or(Pixels::MAX) - px(8.);
                let drawn = drawn.scaled((most / drawn.advance()).clamp(0.1, 1.));
                let (blank, width) = blanks(drawn.advance() + px(1.), look, window);
                run.font = gpui::font(theme::font());
                run.color = gpui::transparent_black();
                laid.push_str(&blank);
                Put::Equation(drawn, width)
            }
            Shown::Mark(mark) => {
                laid.push_str(mark);
                Put::Mark
            }
            Shown::Badge(index, width) => {
                // With some room between it and the title.
                let (blank, _) = blanks(*width + look.size * 0.16, look, window);
                run.font = gpui::font(theme::font());
                run.color = gpui::transparent_black();
                laid.push_str(&blank);
                Put::Badge(*index)
            }
        };
        run.len = laid.len() - start;
        swaps.push(Swap {
            own,
            blank: start..laid.len(),
            put,
        });
        runs.push(run);
    }
    let shaped = window
        .text_system()
        .shape_text(laid.into(), look.size, &runs, width, None)
        .unwrap_or_default();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut whole = size(px(0.), px(0.));
    for line in shaped {
        let own = line.size(look.line_height);
        let length = line.len();
        lines.push(Line {
            start,
            shaped: line,
            top: whole.height,
        });
        // Each line but the last ended with a newline.
        start += length + 1;
        whole.width = whole.width.max(own.width);
        whole.height += own.height;
    }
    whole.height = whole.height.max(look.line_height);
    (
        Rc::new(Lines {
            lines,
            swaps,
            passed,
        }),
        size(whole.width.ceil(), whole.height),
    )
}

/// The dots that macOS has under a word that is wrong.
fn dots(from: Pixels, to: Pixels, top: Pixels, window: &mut Window) {
    const DOT: f32 = 2.5;
    const STEP: f32 = 4.;
    let count = ((to - from) / px(STEP)).round().max(1.);
    // All of them in the middle of the word, and none beside it.
    let left = from + ((to - from) - px(count * STEP - (STEP - DOT))) / 2.;
    for index in 0..count as usize {
        let origin = point(left + px(index as f32 * STEP), top);
        let dot = Bounds::new(origin, size(px(DOT), px(DOT)));
        window.paint_quad(fill(dot, theme::alarm()).corner_radii(px(DOT / 2.)));
    }
}

/// The red wave that other systems have under a word that is wrong.
fn wave(from: Pixels, to: Pixels, top: Pixels, window: &mut Window) {
    let style = UnderlineStyle {
        thickness: px(1.),
        color: Some(theme::alarm()),
        wavy: true,
    };
    window.paint_underline(point(from, top), to - from, &style);
}

pub struct Shaping {
    lines: Rc<RefCell<Rc<Lines>>>,
    is_placeholder: bool,
}

impl Element for TextLine {
    type RequestLayoutState = Shaping;
    /// Where links are.
    type PrepaintState = Vec<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Shaping) {
        for badge in &mut self.badges {
            let room = size(AvailableSpace::MinContent, AvailableSpace::MinContent);
            badge.width = badge.icon.layout_as_root(room, window, cx).width;
        }
        let is_placeholder = self.text.is_empty();
        let (text, runs) = if is_placeholder {
            let look = Look {
                color: theme::tertiary(),
                ..self.look.clone()
            };
            let ghost = text_line(RichText::from(self.placeholder.as_ref()), look);
            let runs = self.marks_at(0).chain(ghost.runs()).collect();
            (self.placeholder.clone(), runs)
        } else {
            (
                SharedString::from(self.text.as_str().to_owned()),
                self.runs(),
            )
        };
        let lines: Rc<RefCell<Rc<Lines>>> = Rc::default();
        let kept = lines.clone();
        let look = self.look.clone();
        let (single, scrolls) = (self.single, self.scroll.is_some());
        let passed = self.passed;
        let id = window.request_measured_layout(
            LayoutStyle::default(),
            move |known, available, window, _| {
                let width = match (known.width, available.width) {
                    (Some(width), _) | (None, AvailableSpace::Definite(width)) => Some(width),
                    _ => None,
                };
                let wrap = width.filter(|_| !single);
                let (shaped, size) = shape(&text, &runs, passed, &look, wrap, window);
                *kept.borrow_mut() = shaped;
                let most = width.filter(|_| scrolls).unwrap_or(Pixels::MAX);
                gpui::size(size.width.min(most), size.height)
            },
        );
        (
            id,
            Shaping {
                lines,
                is_placeholder,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaping: &mut Shaping,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Hitbox> {
        if shaping.is_placeholder {
            return Vec::new();
        }
        let laid = Laid {
            bounds,
            line_height: self.look.line_height,
            lines: shaping.lines.borrow().clone(),
            length: self.text.len(),
        };
        let side = Badge::side(self.look.size);
        for swap in &laid.lines.swaps {
            if let Put::Badge(index) = swap.put {
                let corner = laid.start_point(swap.blank.start);
                let origin = corner + point(px(0.), ((self.look.line_height - side) / 2.).round());
                self.badges[index].icon.prepaint_at(origin, window, cx);
            }
        }
        if !self.leads {
            return Vec::new();
        }
        let leads = |link: &String| {
            link.starts_with("page:") || link.starts_with("wiki:") || quire_core::links::is_outside(link)
        };
        let links = self
            .text
            .ranges()
            .filter(|(_, style)| style.link.as_ref().is_some_and(leads));
        let boxes = links.flat_map(|(range, _)| laid.boxes(range));
        boxes
            .map(|place| window.insert_hitbox(place, HitboxBehavior::Normal))
            .collect()
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaping: &mut Shaping,
        links: &mut Vec<Hitbox>,
        window: &mut Window,
        cx: &mut App,
    ) {
        for link in links.iter() {
            window.set_cursor_style(CursorStyle::PointingHand, link);
        }
        let lines = shaping.lines.borrow().clone();
        let line_height = self.look.line_height;
        let mut laid = Laid {
            bounds,
            line_height,
            lines: lines.clone(),
            length: self.text.len(),
        };
        if let Some((by, to)) = &self.scroll {
            // Room for the caret past the last letter.
            let room = bounds.size.width - px(2.);
            let whole = lines
                .lines
                .iter()
                .fold(px(0.), |most, line| most.max(line.shaped.width()));
            let caret = laid.point_of(*to).x - bounds.left();
            let shift = by
                .get()
                .clamp((caret - room).max(px(0.)), caret.max(px(0.)));
            by.set(shift.min((whole - room).max(px(0.))));
            laid.bounds.origin.x -= by.get();
        }
        let bounds = laid.bounds;
        for line in &lines.lines {
            let origin = point(bounds.left(), bounds.top() + line.top);
            line.shaped
                .paint_background(origin, line_height, TextAlign::Left, None, window, cx)
                .ok();
        }
        if let Some(range) = self.selected.clone().filter(|_| !shaping.is_placeholder) {
            for row in laid.boxes(range) {
                window.paint_quad(fill(row, theme::selection()));
            }
        } else if self.selected.is_some() {
            // An empty block within a selection shows a sliver of it.
            let sliver = Bounds::new(bounds.origin, size(px(5.), line_height));
            window.paint_quad(fill(sliver, theme::selection()));
        }
        for line in &lines.lines {
            let origin = point(bounds.left(), bounds.top() + line.top);
            line.shaped
                .paint(origin, line_height, TextAlign::Left, None, window, cx)
                .ok();
        }
        for word in self.wrong.iter().filter(|_| !shaping.is_placeholder) {
            let Some(line) = laid.line_of(word.start) else {
                continue;
            };
            let (ascent, descent) = (line.shaped.ascent(), line.shaped.descent());
            let baseline = (line_height - ascent - descent) / 2. + ascent;
            for row in laid.boxes(word.clone()) {
                let (mark, below): (fn(_, _, _, &mut Window), _) =
                    if MAC { (dots, px(2.)) } else { (wave, px(1.)) };
                mark(
                    row.left(),
                    row.right(),
                    row.top() + baseline + below,
                    window,
                );
            }
        }
        for swap in &lines.swaps {
            let (Some(line), Put::Equation(drawn, width)) =
                (laid.line_of(swap.blank.start), &swap.put)
            else {
                continue;
            };
            // By its end, as its start may also be the end of the row above.
            let end = laid.blank_point(swap.blank.end);
            let (ascent, descent) = (line.shaped.ascent(), line.shaped.descent());
            let baseline = end.y + (line_height - ascent - descent) / 2. + ascent;
            let spare = (*width - drawn.advance()) / 2.;
            drawn.paint_at(point(end.x - *width + spare, baseline), window);
        }
        if !shaping.is_placeholder {
            for badge in &mut self.badges {
                badge.icon.paint(window, cx);
            }
        }
        if let Some(at) = self.caret {
            let inset = px((f32::from(line_height - self.look.size) / 2. - 2.).max(0.));
            let origin = laid.point_of(at) + point(px(-0.5), inset);
            let shape = Bounds::new(origin, size(px(2.), line_height - inset * 2.));
            window.paint_quad(fill(shape, theme::accent()).corner_radii(px(1.)));
        }
        if let Some(report) = self.report.take() {
            report(laid);
        }
    }
}

// The GPUI of the other apps does this by itself.
#[cfg(target_os = "macos")]
impl gpui::IntoElement for TextLine {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
