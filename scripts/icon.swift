// Draws the icon for Windows and Linux: the book from the Mac icon, apps/mac/assets/Quire.icon, without
// what is behind it. Run it after changing that one, as `swift scripts/icon.swift`. The results are kept in
// git, so building Quire doesn't need this.

import AppKit

let apps = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../apps").standardized
let side: CGFloat = 1024
/// The book is as wide as the canvas here, but for some room for its shadow.
let zoom: CGFloat = 1.24
/// The middle of the book in the Mac icon, from the top.
let middle = CGPoint(x: 512, y: 508)

func canvas(_ pixels: Int, _ draw: (CGContext) -> Void) -> CGImage {
    let context = CGContext(
        data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.interpolationQuality = .high
    draw(context)
    return context.makeImage()!
}

/// A layer of the Mac icon, where it belongs in this one.
func layer(_ name: String) -> CGImage {
    let file = apps.appending(path: "mac/assets/Quire.icon/Assets/\(name).svg")
    guard let image = NSImage(contentsOf: file) else { fatalError("cannot read \(file.path)") }
    return canvas(Int(side)) { context in
        context.translateBy(x: side / 2 - middle.x * zoom, y: side / 2 - (side - middle.y) * zoom)
        context.scaleBy(x: zoom, y: zoom)
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
        image.draw(in: CGRect(x: 0, y: 0, width: side, height: side))
    }
}

let whole = CGRect(x: 0, y: 0, width: side, height: side)

/// The light that catches on the edge of a sheet of glass, `down` or up from which there is more of it.
func rim(_ sheet: CGImage, _ down: CGFloat) -> CGImage {
    canvas(Int(side)) { context in
        context.draw(sheet, in: whole)
        context.setBlendMode(.destinationOut)
        context.draw(sheet, in: whole.offsetBy(dx: 0, dy: down))
        context.setBlendMode(.sourceIn)
        context.setFillColor(.white)
        context.fill(whole)
    }
}

let book = canvas(Int(side)) { context in
    let sheets: [(String, CGColor)] = [
        ("back", CGColor(srgbRed: 0.35, green: 0.12, blue: 0, alpha: 0.35)),
        ("middle", CGColor(srgbRed: 0.45, green: 0.15, blue: 0, alpha: 0.5)),
        ("front", CGColor(srgbRed: 0.4, green: 0.25, blue: 0, alpha: 0.5)),
        ("stitches", CGColor(srgbRed: 0, green: 0.15, blue: 0.1, alpha: 0.45)),
    ]
    for (name, shadow) in sheets {
        let sheet = layer(name)
        context.saveGState()
        context.setShadow(offset: CGSize(width: 0, height: -10), blur: 24, color: shadow)
        context.draw(sheet, in: whole)
        context.restoreGState()
        context.setAlpha(0.45)
        context.draw(rim(sheet, -5), in: whole)
        context.setAlpha(0.3)
        context.draw(rim(sheet, 5), in: whole)
        context.setAlpha(1)
    }
}

func png(_ pixels: Int) -> Data {
    let small = canvas(pixels) { $0.draw(book, in: CGRect(x: 0, y: 0, width: pixels, height: pixels)) }
    return NSBitmapImageRep(cgImage: small).representation(using: .png, properties: [:])!
}

/// An .ico, which is a list of where in it each picture is, and then the pictures.
func ico(_ sizes: [Int]) -> Data {
    func little<T: FixedWidthInteger>(_ number: T) -> Data { withUnsafeBytes(of: number.littleEndian) { Data($0) } }
    var list = little(UInt16(0)) + little(UInt16(1)) + little(UInt16(sizes.count))
    var pictures = Data()
    for size in sizes {
        let picture = png(size)
        // 256 does not fit, and is written as 0.
        list += Data([UInt8(size % 256), UInt8(size % 256), 0, 0]) + little(UInt16(1)) + little(UInt16(32))
        list += little(UInt32(picture.count)) + little(UInt32(6 + 16 * sizes.count + pictures.count))
        pictures += picture
    }
    return list + pictures
}

try png(256).write(to: apps.appending(path: "linux/assets/quire.png"))
try png(256).write(to: apps.appending(path: "windows/assets/quire.png"))
try ico([16, 20, 24, 32, 40, 48, 64, 128, 256]).write(to: apps.appending(path: "windows/assets/quire.ico"))
print("made quire.png for Windows and Linux, and quire.ico")
