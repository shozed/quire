// Draws the icon for Windows and Linux: the book from the Mac icon, apps/mac/assets/Quire.icon, without
// what is behind it. Run it after changing that one, as `swift scripts/icon.swift`. The results are kept in
// git, so building Quire doesn't need this.

import AppKit

let apps = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appending(path: "../apps").standardized
let side: CGFloat = 1024
/// The book is as wide as the canvas here, but for some room for its shadow.
let zoom: CGFloat = 1.24
/// The middle of the book in the Mac icon, from the top.
let middle = CGPoint(x: 512, y: 506)

func canvas(_ pixels: Int, _ draw: (CGContext) -> Void) -> CGImage {
    let context = CGContext(
        data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.interpolationQuality = .high
    draw(context)
    return context.makeImage()!
}

/// Where Icon Composer has moved a layer or its group to, and what it was resized by.
struct Position: Decodable {
    var scale: CGFloat?
    var by: [CGFloat]?
    enum CodingKeys: String, CodingKey { case scale, by = "translation-in-points" }
}

struct Icon: Decodable {
    struct Group: Decodable { var layers: [Layer]; var position: Position? }
    struct Layer: Decodable {
        var image: String
        var position: Position?
        enum CodingKeys: String, CodingKey { case image = "image-name", position }
    }
    var groups: [Group]
}

let icon = try JSONDecoder().decode(
    Icon.self, from: Data(contentsOf: apps.appending(path: "mac/assets/Quire.icon/icon.json")))

/// A layer of the Mac icon, where it belongs in this one.
func layer(_ name: String) -> CGImage {
    let file = apps.appending(path: "mac/assets/Quire.icon/Assets/\(name).svg")
    guard let image = NSImage(contentsOf: file) else { fatalError("cannot read \(file.path)") }
    return canvas(Int(side)) { context in
        context.translateBy(x: side / 2 - middle.x * zoom, y: side / 2 - (side - middle.y) * zoom)
        context.scaleBy(x: zoom, y: zoom)
        for group in icon.groups {
            guard let layer = group.layers.first(where: { $0.image == "\(name).svg" }) else { continue }
            for position in [group.position, layer.position].compactMap({ $0 }) {
                // Down is up here, and it is resized from its middle.
                let (scale, by) = (position.scale ?? 1, position.by ?? [0, 0])
                context.translateBy(x: side / 2 + by[0], y: side / 2 - by[1])
                context.scaleBy(x: scale, y: scale)
                context.translateBy(x: -side / 2, y: -side / 2)
            }
        }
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
        ("back", CGColor(srgbRed: 0, green: 0.08, blue: 0.25, alpha: 0.35)),
        ("middle", CGColor(srgbRed: 0, green: 0.12, blue: 0.4, alpha: 0.5)),
        ("front", CGColor(srgbRed: 0.05, green: 0.15, blue: 0.35, alpha: 0.4)),
        ("stitches", CGColor(srgbRed: 0, green: 0.15, blue: 0.45, alpha: 0.3)),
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
/// At the left of the installer for Windows, which only takes a bitmap without transparency.
func side(_ width: Int, _ height: Int) -> Data {
    let context = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
    context.setFillColor(CGColor(srgbRed: 0.953, green: 0.961, blue: 0.957, alpha: 1))
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    let large = CGFloat(width) * 0.68
    context.interpolationQuality = .high
    context.draw(book, in: CGRect(
        x: (CGFloat(width) - large) / 2, y: (CGFloat(height) - large) / 2, width: large, height: large))
    let pixels = context.data!.assumingMemoryBound(to: UInt8.self)
    let row = (width * 3 + 3) / 4 * 4
    func little<T: FixedWidthInteger>(_ number: T) -> Data { withUnsafeBytes(of: number.littleEndian) { Data($0) } }
    var file = Data("BM".utf8) + little(UInt32(54 + row * height)) + little(UInt32(0)) + little(UInt32(54))
    file += little(UInt32(40)) + little(Int32(width)) + little(Int32(height)) + little(UInt16(1)) + little(UInt16(24))
    file += little(UInt32(0)) + little(UInt32(row * height)) + Data(count: 16)
    // From the lowest row up, and blue before green and red.
    for y in (0..<height).reversed() {
        var line = Data(capacity: row)
        for x in 0..<width {
            let pixel = pixels + y * context.bytesPerRow + x * 4
            line += [pixel[2], pixel[1], pixel[0]]
        }
        file += line + Data(count: row - line.count)
    }
    return file
}

try side(328, 628).write(to: apps.appending(path: "windows/packaging/setup/side.bmp"))
print("made quire.png for Windows and Linux, quire.ico, and the picture of the installer")
