import AppKit
import Foundation

// Coordinates use AppKit's bottom-left origin. Finder places icons from the top.
let bounds = NSRect(x: 0, y: 0, width: 660, height: 430)
let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 660, pixelsHigh: 430,
    bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)!
let mint = NSColor(srgbRed: 0.41, green: 0.96, blue: 0.81, alpha: 1)
let steel = NSColor(srgbRed: 0.67, green: 0.74, blue: 0.81, alpha: 1)
let gold = NSColor(srgbRed: 0.99, green: 0.63, blue: 0.36, alpha: 1)
let top = NSColor(srgbRed: 0.06, green: 0.16, blue: 0.16, alpha: 1)
let base = NSColor(srgbRed: 0.025, green: 0.033, blue: 0.05, alpha: 1)
NSGradient(starting: top, ending: base)!.draw(in: bounds, angle: -72)
func caption(_ text: String, _ y: CGFloat, _ size: CGFloat, _ weight: NSFont.Weight, _ color: NSColor) {
    let attributes: [NSAttributedString.Key: Any] = [
        .font: NSFont.systemFont(ofSize: size, weight: weight), .foregroundColor: color]
    let string = text as NSString
    string.draw(at: NSPoint(x: (660-string.size(withAttributes: attributes).width)/2, y: y),
                withAttributes: attributes)
}
for i in 0..<3 {
    let arc = NSBezierPath()
    arc.appendArc(withCenter: NSPoint(x: 330, y: 221), radius: 270 + CGFloat(i)*16, startAngle: 0, endAngle: 360)
    mint.withAlphaComponent(0.038).setStroke()
    arc.stroke()
}
for cx: CGFloat in [158,502] {
    for sector in 0..<12 {
        let arc = NSBezierPath()
        let angle = CGFloat(sector)*30
        arc.appendArc(withCenter: NSPoint(x: cx, y: 221), radius: 68, startAngle: angle+3, endAngle: angle+27)
        (sector % 3 == 0 ? gold : mint).withAlphaComponent(0.45).setStroke()
        arc.lineWidth = 1.6
        arc.stroke()
    }
}
caption("J  A  R  V  I  S", 352, 26, .bold, .white)
caption("УСТАНОВКА   /   macOS", 328, 11, .medium, mint)
let arrow = NSBezierPath()
arrow.move(to: NSPoint(x: 269,y: 221))
arrow.line(to: NSPoint(x: 391,y: 221))
arrow.move(to: NSPoint(x: 378,y: 233))
arrow.line(to: NSPoint(x: 391,y: 221))
arrow.line(to: NSPoint(x: 378,y: 209))
mint.setStroke()
arrow.lineWidth = 2.5
arrow.lineCapStyle = .round
arrow.stroke()
caption("Перетащите Jarvis в папку «Программы»", 59, 17, .medium, .white)
caption("После копирования откройте Jarvis из этой папки", 32, 13, .regular, steel)
NSGraphicsContext.restoreGraphicsState()
try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
