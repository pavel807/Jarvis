import AppKit
import Foundation

// Keep the canvas in Finder points. Each bitmap is drawn from paths and text,
// not resized from the other representation.
let bounds = NSRect(x: 0, y: 0, width: 660, height: 430)
let mint = NSColor(srgbRed: 0.41, green: 0.96, blue: 0.81, alpha: 1)
let steel = NSColor(srgbRed: 0.72, green: 0.79, blue: 0.85, alpha: 1)
let gold = NSColor(srgbRed: 0.99, green: 0.63, blue: 0.36, alpha: 1)
let top = NSColor(srgbRed: 0.06, green: 0.16, blue: 0.16, alpha: 1)
let base = NSColor(srgbRed: 0.025, green: 0.033, blue: 0.05, alpha: 1)

enum BackdropError: Error { case outputPath, graphics, encoding, invalidResolution }

func caption(_ text: String, _ y: CGFloat, _ size: CGFloat, _ weight: NSFont.Weight,
             _ color: NSColor, tracking: CGFloat = 0) {
    let attributes: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: size, weight: weight),
        .foregroundColor: color, .kern: tracking
    ]
    let string = text as NSString
    let width = string.size(withAttributes: attributes).width - tracking
    string.draw(at: NSPoint(x: bounds.midX - width / 2, y: y), withAttributes: attributes)
}

func render(scale: Int) throws -> NSBitmapImageRep {
    guard let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil,
        pixelsWide: Int(bounds.width) * scale, pixelsHigh: Int(bounds.height) * scale,
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
        colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0),
        let context = NSGraphicsContext(bitmapImageRep: bitmap),
        let gradient = NSGradient(starting: top, ending: base) else { throw BackdropError.graphics }
    NSGraphicsContext.saveGraphicsState()
    defer { NSGraphicsContext.restoreGraphicsState() }
    NSGraphicsContext.current = context
    context.shouldAntialias = true
    context.cgContext.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
    gradient.draw(in: bounds, angle: -72)

    // AppKit measures from the bottom, Finder from the top.
    let centerY = bounds.height - 209
    for radius: CGFloat in [270, 286, 302] {
        let arc = NSBezierPath()
        arc.appendArc(withCenter: NSPoint(x: bounds.midX, y: centerY), radius: radius,
                      startAngle: 0, endAngle: 360)
        mint.withAlphaComponent(0.045).setStroke()
        arc.stroke()
    }
    for cx: CGFloat in [158, 502] {
        for sector in 0..<12 {
            // Leave a gap for Finder's native, localized icon labels.
            if sector == 8 || sector == 9 { continue }
            let arc = NSBezierPath()
            let angle = CGFloat(sector) * 30
            arc.appendArc(withCenter: NSPoint(x: cx, y: centerY), radius: 68,
                          startAngle: angle + 3, endAngle: angle + 27)
            (sector % 3 == 0 ? gold : mint).withAlphaComponent(0.56).setStroke()
            arc.lineWidth = 1.5
            arc.lineCapStyle = .round
            arc.stroke()
        }
    }
    caption("JARVIS", 350, 28, .bold, .white, tracking: 8)
    caption("Установка для macOS", 325, 14, .medium, mint)
    let arrow = NSBezierPath()
    arrow.move(to: NSPoint(x: 269, y: centerY))
    arrow.line(to: NSPoint(x: 391, y: centerY))
    arrow.move(to: NSPoint(x: 378, y: centerY + 12))
    arrow.line(to: NSPoint(x: 391, y: centerY))
    arrow.line(to: NSPoint(x: 378, y: centerY - 12))
    mint.setStroke()
    arrow.lineWidth = 2
    arrow.lineCapStyle = .round
    arrow.lineJoinStyle = .round
    arrow.stroke()
    caption("Перетащите Jarvis в папку «Программы»", 62, 18, .semibold, .white)
    caption("После копирования откройте Jarvis из этой папки", 35, 14, .regular, steel)
    bitmap.size = bounds.size
    return bitmap
}

guard CommandLine.arguments.count == 2 else { throw BackdropError.outputPath }
let images = try [1, 2].map(render)
guard let data = NSBitmapImageRep.representationOfImageReps(in: images, using: .tiff, properties: [:])
    else { throw BackdropError.encoding }
let decoded = NSBitmapImageRep.imageReps(with: data)
guard decoded.count == images.count, zip(decoded, images).allSatisfy({ actual, expected in
    actual.size == bounds.size && actual.pixelsWide == expected.pixelsWide
        && actual.pixelsHigh == expected.pixelsHigh
}) else { throw BackdropError.invalidResolution }
try data.write(to: URL(fileURLWithPath: CommandLine.arguments[1]), options: .atomic)
