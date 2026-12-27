// Added for Quire: draws the glyphs of COLR version 1. See README.md beside this crate's Cargo.toml.

//! Color glyphs that are made up of shapes with gradients, as in the emoji font of Fedora. Swash only knows
//! version 0 of these, which has plain colors, and draws nothing for the others.

use skrifa::{
    FontRef, GlyphId, MetadataProvider as _,
    color::{Brush, Color as PaletteColor, ColorGlyphFormat, ColorPainter, ColorStop, CompositeMode, Extend},
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlineGlyphCollection, OutlinePen},
    raw::{TableProvider as _, types::{BoundingBox, F2Dot14}},
};
use swash::{
    scale::{
        Source,
        image::{Content, Image},
    },
    zeno::Placement,
};
use tiny_skia::{
    BlendMode, Color, FillRule, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap,
    PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, SweepGradient, Transform,
};

/// The palette entry that stands for the color of the text. Glyphs in color are not drawn anew for each color
/// of text, so it is the gray that swash has for it, which can be seen on light and on dark.
const FOREGROUND: u16 = 0xffff;
const GRAY: u8 = 128;

/// More pixels than this to a side are no glyph, but a font with a mistake in it.
const LARGEST: f32 = 4096.;

/// The picture of a glyph with `size` pixels to the em, where the font has it in version 1 of COLR.
pub(crate) fn render(data: &[u8], face: u32, coords: &[i16], glyph: u16, size: f32) -> Option<Image> {
    let font = FontRef::from_index(data, face).ok()?;
    let glyph = font.color_glyphs().get_with_format(GlyphId::from(glyph), ColorGlyphFormat::ColrV1)?;
    let coords: Vec<_> = coords.iter().map(|coord| F2Dot14::from_bits(*coord)).collect();
    let location = LocationRef::new(&coords);

    // Most glyphs say what they take up. The others get the space that the largest one has.
    let head = font.head().ok()?;
    let scale = size / f32::from(head.units_per_em());
    let bounds = glyph.bounding_box(location, Size::unscaled()).unwrap_or(BoundingBox {
        x_min: head.x_min().into(),
        y_min: head.y_min().into(),
        x_max: head.x_max().into(),
        y_max: head.y_max().into(),
    });
    let left = (bounds.x_min * scale).floor();
    let top = (bounds.y_max * scale).ceil();
    let width = (bounds.x_max * scale).ceil() - left;
    let height = top - (bounds.y_min * scale).floor();
    if !(1. ..=LARGEST).contains(&width) || !(1. ..=LARGEST).contains(&height) {
        return None;
    }

    let palettes = font.color_palettes();
    let palette = palettes.get(0);
    let mut painter = Painter {
        outlines: font.outline_glyphs(),
        location,
        palette: palette.as_ref().map_or(&[], |palette| palette.colors()),
        // Upwards is up in a font, and down in a picture.
        transforms: vec![Transform::from_row(scale, 0., 0., -scale, -left, top)],
        clips: Vec::new(),
        layers: vec![(Pixmap::new(width as u32, height as u32)?, BlendMode::SourceOver)],
    };
    glyph.paint(location, &mut painter).ok()?;

    let (picture, _) = painter.layers.swap_remove(0);
    Some(Image {
        source: Source::ColorOutline(0),
        content: Content::Color,
        placement: Placement {
            left: left as i32,
            top: top as i32,
            width: picture.width(),
            height: picture.height(),
        },
        data: picture.take_demultiplied(),
    })
}

struct Painter<'a> {
    outlines: OutlineGlyphCollection<'a>,
    location: LocationRef<'a>,
    palette: &'a [PaletteColor],
    /// From the units of the font to pixels, the current one last.
    transforms: Vec<Transform>,
    /// What can be drawn on, the current one last. `None` is everything.
    clips: Vec<Option<Mask>>,
    /// The picture, and above it what is drawn apart and then blended with what is below.
    layers: Vec<(Pixmap, BlendMode)>,
}

impl Painter<'_> {
    fn transform(&self) -> Transform {
        self.transforms.last().copied().unwrap_or_default()
    }

    /// The shape of a glyph, in pixels.
    fn outline(&self, glyph: GlyphId) -> Option<Path> {
        let mut pen = Pen(PathBuilder::new());
        let settings = DrawSettings::unhinted(Size::unscaled(), self.location);
        self.outlines.get(glyph)?.draw(settings, &mut pen).ok()?;
        pen.0.finish()?.transform(self.transform())
    }

    fn whole(&self) -> Rect {
        let (picture, _) = &self.layers[0];
        Rect::from_xywh(0., 0., picture.width() as f32, picture.height() as f32).expect("a picture has a size")
    }

    /// Leaves only what is within the shape too, and nothing where there is no shape.
    fn clip(&mut self, path: Option<Path>) {
        let (picture, _) = &self.layers[0];
        let (width, height) = (picture.width(), picture.height());
        let mask = match (self.clips.last().cloned().flatten(), path) {
            (Some(mut mask), Some(path)) => {
                mask.intersect_path(&path, FillRule::Winding, true, Transform::identity());
                Some(mask)
            }
            (None, path) => Mask::new(width, height).map(|mut mask| {
                if let Some(path) = path {
                    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
                }
                mask
            }),
            (Some(_), None) => Mask::new(width, height),
        };
        self.clips.push(mask);
    }

    fn paint(&mut self, path: &Path, shader: Shader<'_>) {
        let paint = Paint { shader, anti_alias: true, ..Paint::default() };
        let mask = self.clips.last().and_then(Option::as_ref);
        if let Some((picture, _)) = self.layers.last_mut() {
            picture.fill_path(path, &paint, FillRule::Winding, Transform::identity(), mask);
        }
    }

    fn color(&self, index: u16, alpha: f32) -> Color {
        let [red, green, blue, own] = match self.palette.get(usize::from(index)) {
            _ if index == FOREGROUND => [GRAY, GRAY, GRAY, 255],
            Some(color) => [color.red, color.green, color.blue, color.alpha],
            None => [0; 4],
        };
        let mut color = Color::from_rgba8(red, green, blue, own);
        color.apply_opacity(alpha);
        color
    }

    /// What to fill with, where `transform` is from its units to pixels. Nothing where a gradient has no
    /// extent, which then is not drawn.
    fn shader(&self, brush: &Brush<'_>, transform: Transform) -> Option<Shader<'static>> {
        let stops = |stops: &[ColorStop]| -> Vec<_> {
            stops.iter().map(|stop| (stop.offset, self.color(stop.palette_index, stop.alpha))).collect()
        };
        match brush {
            Brush::Solid { palette_index, alpha } => {
                Some(Shader::SolidColor(self.color(*palette_index, *alpha)))
            }
            Brush::LinearGradient { p0, p1, color_stops, extend } => LinearGradient::new(
                Point::from_xy(p0.x, p0.y),
                Point::from_xy(p1.x, p1.y),
                gradient(&stops(color_stops)),
                spread(*extend),
                transform,
            ),
            Brush::RadialGradient { c0, r0, c1, r1, color_stops, extend } => {
                let (mut from, mut to) = ((c0.x, c0.y, *r0), (c1.x, c1.y, *r1));
                let mut stops = stops(color_stops);
                // There are no circles smaller than a point, so the gradient begins or ends with that.
                if from.2 < 0. || to.2 < 0. {
                    if from.2 <= 0. && to.2 <= 0. {
                        return None;
                    }
                    let point = from.2 / (from.2 - to.2);
                    let at = |t: f32| (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t, 0.);
                    if from.2 < 0. {
                        stops = cut(&stops, point, 1.);
                        from = at(point);
                    } else {
                        stops = cut(&stops, 0., point);
                        to = at(point);
                    }
                }
                RadialGradient::new(
                    Point::from_xy(from.0, from.1),
                    from.2,
                    Point::from_xy(to.0, to.1),
                    to.2,
                    gradient(&stops),
                    spread(*extend),
                    transform,
                )
            }
            Brush::SweepGradient { c0, start_angle, end_angle, color_stops, extend } => {
                // These angles go clockwise, which is the other way round where upwards is up.
                let flipped = Transform::from_row(1., 0., 0., -1., 0., 2. * c0.y);
                SweepGradient::new(
                    Point::from_xy(c0.x, c0.y),
                    *start_angle,
                    *end_angle,
                    gradient(&stops(color_stops)),
                    spread(*extend),
                    transform.pre_concat(flipped),
                )
            }
        }
    }
}

impl ColorPainter for Painter<'_> {
    fn push_transform(&mut self, transform: skrifa::color::Transform) {
        self.transforms.push(self.transform().pre_concat(affine(transform)));
    }

    fn pop_transform(&mut self) {
        self.transforms.pop();
    }

    fn push_clip_glyph(&mut self, glyph: GlyphId) {
        let path = self.outline(glyph);
        self.clip(path);
    }

    fn push_clip_box(&mut self, bounds: BoundingBox<f32>) {
        let rect = Rect::from_ltrb(bounds.x_min, bounds.y_min, bounds.x_max, bounds.y_max);
        let path = rect.and_then(|rect| PathBuilder::from_rect(rect).transform(self.transform()));
        // The picture is as large as the box of its glyph, for which there is nothing to do then.
        let around = path.as_ref().is_some_and(|path| {
            let (whole, bounds) = (self.whole(), path.bounds());
            self.transform().is_scale_translate()
                && bounds.left() < 1.
                && bounds.top() < 1.
                && bounds.right() > whole.right() - 1.
                && bounds.bottom() > whole.bottom() - 1.
        });
        if around {
            self.clips.push(self.clips.last().cloned().flatten());
        } else {
            self.clip(path);
        }
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill(&mut self, brush: Brush<'_>) {
        let whole = PathBuilder::from_rect(self.whole());
        if let Some(shader) = self.shader(&brush, self.transform()) {
            self.paint(&whole, shader);
        }
    }

    fn fill_glyph(&mut self, glyph: GlyphId, own: Option<skrifa::color::Transform>, brush: Brush<'_>) {
        let transform = own.map_or(self.transform(), |own| self.transform().pre_concat(affine(own)));
        if let (Some(path), Some(shader)) = (self.outline(glyph), self.shader(&brush, transform)) {
            self.paint(&path, shader);
        }
    }

    fn push_layer(&mut self, mode: CompositeMode) {
        let (picture, _) = &self.layers[0];
        let layer = Pixmap::new(picture.width(), picture.height()).expect("as large as the picture");
        self.layers.push((layer, blend(mode)));
    }

    fn pop_layer(&mut self) {
        if self.layers.len() < 2 {
            return;
        }
        let mask = self.clips.last().and_then(Option::as_ref);
        if let Some((layer, blend_mode)) = self.layers.pop()
            && let Some((below, _)) = self.layers.last_mut()
        {
            let paint = PixmapPaint { blend_mode, ..PixmapPaint::default() };
            below.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), mask);
        }
    }
}

struct Pen(PathBuilder);

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx, cy, x, y);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.cubic_to(cx0, cy0, cx1, cy1, x, y);
    }

    fn close(&mut self) {
        self.0.close();
    }
}

fn affine(of: skrifa::color::Transform) -> Transform {
    Transform::from_row(of.xx, of.yx, of.xy, of.yy, of.dx, of.dy)
}

fn gradient(stops: &[(f32, Color)]) -> Vec<GradientStop> {
    stops.iter().map(|(offset, color)| GradientStop::new(*offset, *color)).collect()
}

/// The part of a gradient between two places, as one that goes from 0 to 1 itself.
fn cut(stops: &[(f32, Color)], from: f32, to: f32) -> Vec<(f32, Color)> {
    let at = |place: f32| {
        let after = stops.iter().position(|(offset, _)| *offset >= place).unwrap_or(stops.len() - 1);
        let ((start, a), (end, b)) = (stops[after.saturating_sub(1)], stops[after]);
        let part = if end > start { ((place - start) / (end - start)).clamp(0., 1.) } else { 1. };
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Color::from_rgba(
            mix(a.red(), b.red()),
            mix(a.green(), b.green()),
            mix(a.blue(), b.blue()),
            mix(a.alpha(), b.alpha()),
        )
        .unwrap_or(a)
    };
    if stops.is_empty() || to <= from {
        return Vec::new();
    }
    let between = stops.iter().filter(|(offset, _)| (from..to).contains(offset) && *offset > from);
    let between = between.map(|(offset, color)| ((offset - from) / (to - from), *color));
    std::iter::once((0., at(from))).chain(between).chain([(1., at(to))]).collect()
}

fn spread(extend: Extend) -> SpreadMode {
    match extend {
        Extend::Repeat => SpreadMode::Repeat,
        Extend::Reflect => SpreadMode::Reflect,
        _ => SpreadMode::Pad,
    }
}

fn blend(mode: CompositeMode) -> BlendMode {
    match mode {
        CompositeMode::Clear => BlendMode::Clear,
        CompositeMode::Src => BlendMode::Source,
        CompositeMode::Dest => BlendMode::Destination,
        CompositeMode::DestOver => BlendMode::DestinationOver,
        CompositeMode::SrcIn => BlendMode::SourceIn,
        CompositeMode::DestIn => BlendMode::DestinationIn,
        CompositeMode::SrcOut => BlendMode::SourceOut,
        CompositeMode::DestOut => BlendMode::DestinationOut,
        CompositeMode::SrcAtop => BlendMode::SourceAtop,
        CompositeMode::DestAtop => BlendMode::DestinationAtop,
        CompositeMode::Xor => BlendMode::Xor,
        CompositeMode::Plus => BlendMode::Plus,
        CompositeMode::Screen => BlendMode::Screen,
        CompositeMode::Overlay => BlendMode::Overlay,
        CompositeMode::Darken => BlendMode::Darken,
        CompositeMode::Lighten => BlendMode::Lighten,
        CompositeMode::ColorDodge => BlendMode::ColorDodge,
        CompositeMode::ColorBurn => BlendMode::ColorBurn,
        CompositeMode::HardLight => BlendMode::HardLight,
        CompositeMode::SoftLight => BlendMode::SoftLight,
        CompositeMode::Difference => BlendMode::Difference,
        CompositeMode::Exclusion => BlendMode::Exclusion,
        CompositeMode::Multiply => BlendMode::Multiply,
        CompositeMode::HslHue => BlendMode::Hue,
        CompositeMode::HslSaturation => BlendMode::Saturation,
        CompositeMode::HslColor => BlendMode::Color,
        CompositeMode::HslLuminosity => BlendMode::Luminosity,
        _ => BlendMode::SourceOver,
    }
}
