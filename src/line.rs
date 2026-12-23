//! Draws styled, wrapped text with a caret and a selection, and remembers where each glyph went.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, Element, ElementId, FontStyle, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, IntoElement, LayoutId, Pixels, Point, SharedString, StrikethroughStyle,
    Style as LayoutStyle, TextAlign, TextRun, UnderlineStyle, Window, WrappedLine, fill, point, px,
    size,
};
use quire_core::{RichText, Style};

use crate::theme;

const MONO: &str = "Menlo";
const SERIF: &str = "New York";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Face {
    #[default]
    System,
    Serif,
    Mono,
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

/// Text as it was last painted, for turning points into offsets and back.
pub struct Laid {
    pub bounds: Bounds<Pixels>,
    pub line_height: Pixels,
    lines: Rc<Vec<Line>>,
}

impl Laid {
    fn line_of(&self, at: usize) -> Option<&Line> {
        self.lines.iter().rev().find(|line| line.start <= at)
    }

    /// The top left of the caret before the byte at `at`.
    pub fn point_of(&self, at: usize) -> Point<Pixels> {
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
        let inner = place - self.bounds.origin;
        let line = self
            .lines
            .iter()
            .rev()
            .find(|line| line.top <= inner.y)
            .or(self.lines.first());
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
        for line in self.lines.iter() {
            let end = line.start + line.shaped.len();
            // An empty line in the middle of a selection still shows as selected.
            let empty = line.shaped.len() == 0 && range.start <= end && range.end > end;
            if (range.start >= end || range.end <= line.start) && !empty {
                continue;
            }
            let start = self.point_of(range.start.max(line.start));
            let stop = self.point_of(range.end.min(end));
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
    single: bool,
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
        single: false,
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

    /// Never wraps.
    pub fn single(mut self, single: bool) -> Self {
        self.single = single;
        self
    }

    pub fn report(mut self, report: impl FnOnce(Laid) + 'static) -> Self {
        self.report = Some(Box::new(report));
        self
    }

    fn run(&self, len: usize, style: &Style, marked: bool) -> TextRun {
        let mono = style.code || style.math || self.look.face == Face::Mono;
        let mut font = if mono {
            gpui::font(MONO)
        } else if self.look.face == Face::Serif {
            gpui::font(SERIF)
        } else {
            gpui::font(native_gpui::tokens::system_font_family())
        };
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
        let is_wanted = style.link.as_ref().is_some_and(|link| link.starts_with("wiki:"));
        let color = match (style.color, &style.link) {
            (Some(color), _) => theme::ink(color),
            // There is no such page yet.
            (None, Some(_)) if is_wanted => theme::secondary(),
            (None, Some(_)) if !is_mention => theme::accent(),
            _ if style.code => theme::ink(quire_core::Color::Red),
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
                .or(style.code.then(theme::inset)),
            underline,
            strikethrough: (style.strike || self.look.struck).then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(color),
            }),
        }
    }

    fn runs(&self) -> Vec<TextRun> {
        let marked = self.marked.clone().unwrap_or(0..0);
        let mut out = Vec::new();
        for (range, style) in self.text.ranges() {
            // Text an input method is still composing is underlined, so runs split at its edges.
            let start = marked.start.clamp(range.start, range.end);
            let end = marked.end.clamp(start, range.end);
            for (part, marked) in [
                (range.start..start, false),
                (start..end, true),
                (end..range.end, false),
            ] {
                if !part.is_empty() {
                    out.push(self.run(part.len(), style, marked));
                }
            }
        }
        out
    }
}

fn shape(
    text: &SharedString,
    runs: &[TextRun],
    look: &Look,
    width: Option<Pixels>,
    window: &mut Window,
) -> (Rc<Vec<Line>>, gpui::Size<Pixels>) {
    let shaped = window
        .text_system()
        .shape_text(text.clone(), look.size, runs, width, None)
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
    (Rc::new(lines), size(whole.width.ceil(), whole.height))
}

pub struct Shaping {
    lines: Rc<RefCell<Rc<Vec<Line>>>>,
    is_placeholder: bool,
}

impl Element for TextLine {
    type RequestLayoutState = Shaping;
    type PrepaintState = ();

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
        _: &mut App,
    ) -> (LayoutId, Shaping) {
        let is_placeholder = self.text.is_empty();
        let (text, runs) = if is_placeholder {
            let look = Look {
                color: theme::tertiary(),
                ..self.look.clone()
            };
            let ghost = text_line(RichText::from(self.placeholder.as_ref()), look);
            (self.placeholder.clone(), ghost.runs())
        } else {
            (SharedString::from(self.text.as_str().to_owned()), self.runs())
        };
        let lines: Rc<RefCell<Rc<Vec<Line>>>> = Rc::default();
        let kept = lines.clone();
        let look = self.look.clone();
        let single = self.single;
        let id = window.request_measured_layout(
            LayoutStyle::default(),
            move |known, available, window, _| {
                let width = match (known.width, available.width) {
                    (Some(width), _) | (None, AvailableSpace::Definite(width)) => Some(width),
                    _ => None,
                };
                let wrap = width.filter(|_| !single);
                let (shaped, size) = shape(&text, &runs, &look, wrap, window);
                *kept.borrow_mut() = shaped;
                size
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
        _: Bounds<Pixels>,
        _: &mut Shaping,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        shaping: &mut Shaping,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let lines = shaping.lines.borrow().clone();
        let line_height = self.look.line_height;
        let mut laid = Laid {
            bounds,
            line_height,
            lines: lines.clone(),
        };
        for line in lines.iter() {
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
        for line in lines.iter() {
            let origin = point(bounds.left(), bounds.top() + line.top);
            line.shaped
                .paint(origin, line_height, TextAlign::Left, None, window, cx)
                .ok();
        }
        if shaping.is_placeholder {
            // Offsets are into the text, which is empty, and not into the placeholder.
            laid.lines = Rc::default();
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

impl IntoElement for TextLine {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
