//! Pictures of what is not one yet: a page of a PDF, and a picture that was copied.

use std::path::Path;

use image::RgbaImage;
use objc2::AnyThread;
use objc2_app_kit::NSImage;
use objc2_core_foundation::CFData;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGDataProvider, CGImageAlphaInfo,
    CGImageByteOrderInfo, CGPDFDocument,
};
use objc2_foundation::NSString;

/// An equation at `zoom` pixels to the point of TeX, and `height` points tall. Blue comes first, and the colours
/// are multiplied with how opaque they are.
pub fn equation(pdf: &[u8], wide: u32, high: u32, height: f32, zoom: f32) -> Option<RgbaImage> {
    let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(pdf)))?;
    let document = CGPDFDocument::with_provider(Some(&provider))?;
    let page = CGPDFDocument::page(Some(&document), 1)?;
    let space = CGColorSpace::new_device_rgb()?;
    let mut pixels = vec![0_u8; (wide * high * 4) as usize];
    // The order GPUI wants, which is blue first.
    let layout = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
    {
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                wide as usize,
                high as usize,
                8,
                wide as usize * 4,
                Some(&space),
                layout,
            )
        }?;
        // PDF has 72 points to the inch, and TeX has 72.27. Its page begins at the bottom left.
        let zoom = f64::from(zoom) * 72.27 / 72.;
        let gap = f64::from(high) - f64::from(height) * zoom * 72. / 72.27;
        CGContext::translate_ctm(Some(&context), 0., gap);
        CGContext::scale_ctm(Some(&context), zoom, zoom);
        CGContext::draw_pdf_page(Some(&context), Some(&page));
    }
    RgbaImage::from_raw(wide, high, pixels)
}

/// An equation for a page of HTML, and what kind of file that is. WebKit takes the PDF as it is.
pub fn embedded(pdf: Vec<u8>, _: u32, _: u32) -> Option<(&'static str, Vec<u8>)> {
    Some(("application/pdf", pdf))
}

/// Whether a PDF can be drawn here.
#[cfg(test)]
pub fn draws() -> bool {
    true
}

/// The width and the height of a picture as it is shown, in points.
pub fn size_of(path: &Path) -> Option<(f32, f32)> {
    let file = NSString::from_str(&path.to_string_lossy());
    let size = NSImage::initWithContentsOfFile(NSImage::alloc(), &file)?.size();
    Some((size.width as f32, size.height as f32))
}

/// A copied picture as PNG, if it came as bare dots, which it does not here.
pub fn packed(_: &str, _: &[u8]) -> Option<Vec<u8>> {
    None
}
