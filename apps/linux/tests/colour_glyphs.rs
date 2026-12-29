//! Emoji fonts whose glyphs are shapes with gradients, such as that of Fedora, are drawn in colour. This is
//! what vendor/gpui-pre-wgpu adds to GPUI.

use std::borrow::Cow;

use gpui::{font, px, Bounds, DevicePixels, FontRun, PlatformTextSystem, RenderGlyphParams};
use gpui_wgpu::CosmicTextSystem;

const SIDE: usize = 100;
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const NOTHING: [u8; 4] = [0; 4];

/// The glyph of a character in tests/colours.ttf, where each is a square that is painted in another way.
struct Drawn(Bounds<DevicePixels>, Vec<u8>);

impl Drawn {
    fn new(character: char) -> Self {
        let system = CosmicTextSystem::new_without_system_fonts("Quire Test Emoji");
        system
            .add_fonts(vec![Cow::Borrowed(include_bytes!("colours.ttf"))])
            .unwrap();
        // It has no letters, and can be asked for all the same.
        let font_id = system.font_id(&font("Quire Test Emoji")).unwrap();
        let glyph = RenderGlyphParams {
            font_id,
            glyph_id: system.glyph_for_char(font_id, character).unwrap(),
            font_size: px(SIDE as f32 / 2.),
            subpixel_variant: Default::default(),
            scale_factor: 2.,
            is_emoji: true,
            subpixel_rendering: false,
            dilation: 0,
        };
        let bounds = system.glyph_raster_bounds(&glyph).unwrap();
        let (size, pixels) = system.rasterize_glyph(&glyph, bounds).unwrap();
        assert_eq!(size, bounds.size);
        assert_eq!(pixels.len(), SIDE * SIDE * 4);
        Self(bounds, pixels)
    }

    /// The colour at a place, counted from the top left.
    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        let start = (y * SIDE + x) * 4;
        let [blue, green, red, alpha] = self.1[start..start + 4].try_into().unwrap();
        [red, green, blue, alpha]
    }

    fn is_near(&self, x: usize, y: usize, color: [u8; 4]) {
        let found = self.at(x, y);
        let near = found
            .iter()
            .zip(color)
            .all(|(found, color)| found.abs_diff(color) <= 12);
        assert!(near, "{found:?} at {x}, {y}, which should be {color:?}");
    }
}

#[test]
fn a_glyph_stands_on_the_line_in_its_colour() {
    let drawn = Drawn::new('😀');
    assert_eq!(
        (drawn.0.origin.x.0, drawn.0.origin.y.0),
        (0, -(SIDE as i32))
    );
    drawn.is_near(0, 0, RED);
    drawn.is_near(99, 99, RED);
}

#[test]
fn gradients_go_where_they_should() {
    let linear = Drawn::new('😁');
    linear.is_near(1, 50, RED);
    linear.is_near(50, 10, [127, 0, 127, 255]);
    linear.is_near(98, 50, BLUE);

    let radial = Drawn::new('😂');
    radial.is_near(50, 50, RED);
    radial.is_near(50, 25, [127, 0, 127, 255]);
    radial.is_near(2, 2, BLUE);

    // Against the clock, from the right.
    let sweep = Drawn::new('😃');
    sweep.is_near(50, 10, RED);
    sweep.is_near(5, 50, GREEN);
    sweep.is_near(50, 90, BLUE);
}

#[test]
fn a_gradient_can_begin_before_its_circle() {
    let drawn = Drawn::new('😅');
    drawn.is_near(50, 50, [127, 0, 127, 255]);
    drawn.is_near(50, 25, [64, 0, 191, 255]);
    drawn.is_near(50, 1, BLUE);
}

#[test]
fn shapes_are_blended_moved_and_clipped() {
    let within = Drawn::new('😄');
    within.is_near(25, 50, BLUE);
    assert_eq!(within.at(75, 50), NOTHING);

    let moved = Drawn::new('😆');
    assert_eq!(moved.at(25, 50), NOTHING);
    moved.is_near(75, 50, GREEN);
}

#[test]
fn emoji_in_text_come_from_the_font_with_colours() {
    let system = CosmicTextSystem::new_without_system_fonts("Quire Test Letters");
    let fonts = [
        &include_bytes!("letters.ttf")[..],
        include_bytes!("colours.ttf"),
    ];
    system.add_fonts(fonts.map(Cow::Borrowed).into()).unwrap();
    let font_id = system.font_id(&font("Quire Test Letters")).unwrap();
    let is_coloured = |text: &str| -> Vec<bool> {
        let line = system.layout_line(
            text,
            px(20.),
            &[FontRun {
                len: text.len(),
                font_id,
            }],
        );
        assert_eq!(line.len, text.len());
        line.runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.is_emoji))
            .collect()
    };
    // The font of the text has the face and the heart too.
    assert_eq!(is_coloured("m😀m"), [false, true, false]);
    assert_eq!(is_coloured("m❤\u{fe0f}")[..2], [false, true]);
    // On its own the heart is a sign, as is a face that is told to be one.
    assert_eq!(is_coloured("m❤m"), [false, false, false]);
    assert!(!is_coloured("m😀\u{fe0e}")[1]);
}
