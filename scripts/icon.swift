// Draws the app's icon: a quire, which is a few sheets folded into each other and stitched.
// Usage: swift icon.swift <folder.iconset>

import AppKit

let folder = URL(fileURLWithPath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)

func color(_ hex: Int, _ alpha: CGFloat = 1) -> NSColor {
    NSColor(
        srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255,
        blue: CGFloat(hex & 255) / 255, alpha: alpha)
}

/// Half of an open sheet, `width` wide, that reaches from `bottom` to `top` at the fold.
func half(right: Bool, width: CGFloat, bottom: CGFloat, top: CGFloat) -> NSBezierPath {
    func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: 512 + (right ? x : -x), y: y) }
    let round: CGFloat = 22
    let path = CGMutablePath()
    path.move(to: at(0, top))
    path.addCurve(
        to: at(width - round, top + 34), control1: at(width * 0.2, top + 66),
        control2: at(width * 0.6, top + 72))
    path.addQuadCurve(to: at(width, top + 34 - round), control: at(width, top + 30))
    path.addLine(to: at(width, bottom + 34 + round * 0.6))
    path.addQuadCurve(to: at(width - round, bottom + 36), control: at(width, bottom + 32))
    path.addCurve(
        to: at(0, bottom), control1: at(width * 0.6, bottom + 72),
        control2: at(width * 0.2, bottom + 66))
    path.closeSubpath()
    return NSBezierPath(cgPath: path)
}

func draw(_ side: CGFloat) {
    let unit = side / 1024
    let context = NSGraphicsContext.current!.cgContext
    context.scaleBy(x: unit, y: unit)

    let plate = NSBezierPath(
        roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)
    context.saveGState()
    context.setShadow(
        offset: CGSize(width: 0, height: -12 * unit), blur: 28 * unit,
        color: color(0x000000, 0.3).cgColor)
    color(0x2f6b5a).setFill()
    plate.fill()
    context.restoreGState()
    NSGradient(starting: color(0x4c9a80), ending: color(0x1f5446))!.draw(in: plate, angle: -90)

    // From the outermost sheet to the innermost: the color of its left, its right, and each in the fold.
    let sheets: [(CGFloat, CGFloat, CGFloat, [Int])] = [
        (312, 286, 664, [0xe58a4b, 0xf4a261, 0xc9692f, 0xd9793c]),
        (300, 324, 674, [0xe9c46a, 0xf0d083, 0xc9a044, 0xd3ab4f]),
        (288, 362, 686, [0xfffdf6, 0xfffdf6, 0xe6dcc4, 0xe6dcc4]),
    ]
    for (width, bottom, top, paper) in sheets {
        let left = half(right: false, width: width, bottom: bottom, top: top)
        let right = half(right: true, width: width, bottom: bottom, top: top)
        let whole = NSBezierPath()
        whole.append(left)
        whole.append(right)
        context.saveGState()
        context.setShadow(
            offset: CGSize(width: 0, height: -10 * unit), blur: 26 * unit,
            color: color(0x000000, 0.22).cgColor)
        color(paper[0]).setFill()
        whole.fill()
        context.restoreGState()
        NSGradient(starting: color(paper[0]), ending: color(paper[2]))!.draw(in: left, angle: 0)
        NSGradient(starting: color(paper[3]), ending: color(paper[1]))!.draw(in: right, angle: 0)
    }

    color(0xd1495b).setFill()
    for y in [440, 584] {
        NSBezierPath(
            roundedRect: NSRect(x: 498, y: y, width: 28, height: 82), xRadius: 14, yRadius: 14
        ).fill()
    }
}

for points in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let side = points * scale
        let image = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: side, pixelsHigh: side, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: image)
        draw(CGFloat(side))
        NSGraphicsContext.restoreGraphicsState()
        let name = scale == 1 ? "icon_\(points)x\(points).png" : "icon_\(points)x\(points)@2x.png"
        try image.representation(using: .png, properties: [:])!
            .write(to: folder.appendingPathComponent(name))
    }
}
