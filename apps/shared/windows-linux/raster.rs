//! Pictures of what is not one yet: a page of a PDF, and a picture that was copied.

use std::path::Path;

use image::RgbaImage;

use crate::system;

/// An equation at `zoom` pixels to the point of TeX, and `height` points tall. Blue comes first, and the colours
/// are multiplied with how opaque they are.
pub fn equation(pdf: &[u8], wide: u32, high: u32, _: f32, _: f32) -> Option<RgbaImage> {
    let png = system::pdf_page(pdf, wide, high)?;
    let mut drawn = image::load_from_memory(&png).ok()?.into_rgba8();
    for pixel in drawn.pixels_mut() {
        // A PNG has red first and its colours as they are.
        let [red, green, blue, alpha] = pixel.0;
        let over = |part: u8| (u32::from(part) * u32::from(alpha) / 255) as u8;
        pixel.0 = [over(blue), over(green), over(red), alpha];
    }
    Some(drawn)
}

/// An equation for a page of HTML, and what kind of file that is.
pub fn embedded(pdf: Vec<u8>, wide: u32, high: u32) -> Option<(&'static str, Vec<u8>)> {
    Some(("image/png", system::pdf_page(&pdf, wide, high)?))
}

/// Whether a PDF can be drawn here.
#[cfg(test)]
pub fn draws() -> bool {
    cfg!(windows) || quire_core::system::program("pdftocairo").is_some()
}

/// The width and the height of a picture as it is shown, which for photographs can be on its side.
pub fn size_of(path: &Path) -> Option<(f32, f32)> {
    use image::metadata::Orientation::{Rotate270, Rotate270FlipH, Rotate90, Rotate90FlipH};
    use image::{ImageDecoder, ImageReader};
    let mut picture = ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    let (width, height) = picture.dimensions();
    let (width, height) = match picture.orientation() {
        Ok(Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH) => (height, width),
        _ => (width, height),
    };
    let name = path.file_stem()?.to_string_lossy();
    // As those of phones and design programs are named, which are for sharper screens.
    let scale = [("@2x", 2.), ("@3x", 3.)]
        .into_iter()
        .find(|(end, _)| name.ends_with(end));
    let scale = scale.map_or(1., |(_, scale)| scale);
    Some((width as f32 / scale, height as f32 / scale))
}

/// A copied picture as PNG, if it came as bare dots. Some apps hand over screenshots like that, and
/// one of a large screen is over 30 MB.
pub fn packed(extension: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    if extension != "bmp" {
        return None;
    }
    let mut dots = image::load_from_memory(bytes).ok()?.into_rgba8();
    // Many apps leave the fourth part of every dot empty, which does not mean that nothing is to be seen.
    if dots.pixels().all(|dot| dot[3] == 0) {
        dots.pixels_mut().for_each(|dot| dot[3] = 255);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    dots.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_dots_are_kept_as_png() {
        let write = |alpha: u8, format| {
            let mut file = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(40, 30, image::Rgba([200, 30, 60, alpha]))
                .write_to(&mut file, format)
                .unwrap();
            file.into_inner()
        };
        for alpha in [0, 255] {
            let png = packed("bmp", &write(alpha, image::ImageFormat::Bmp)).unwrap();
            assert_eq!(image::guess_format(&png).unwrap(), image::ImageFormat::Png);
            let read = image::load_from_memory(&png).unwrap().into_rgba8();
            assert_eq!(
                (read.dimensions(), read.get_pixel(5, 5).0),
                ((40, 30), [200, 30, 60, 255])
            );
        }
        assert!(packed("png", &write(255, image::ImageFormat::Png)).is_none());
        assert!(packed("bmp", b"no picture").is_none());
    }
}
