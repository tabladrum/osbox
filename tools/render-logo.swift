// Render the repo's simple vector mark with native AppKit, with no extra dependencies.
import AppKit
let output = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "assets/logo.png"
let size = 1024
let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size,
    bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
let transform = AffineTransform(translationByX: 0, byY: 1024)
(transform as NSAffineTransform).concat()
let flip = AffineTransform(scaleByX: 1, byY: -1)
(flip as NSAffineTransform).concat()
let navy = NSColor(srgbRed: 16/255, green: 28/255, blue: 48/255, alpha: 1)
let white = NSColor(srgbRed: 244/255, green: 248/255, blue: 1, alpha: 1)
let mint = NSColor(srgbRed: 104/255, green: 239/255, blue: 208/255, alpha: 1)
navy.setFill()
NSBezierPath(roundedRect: NSRect(x: 64, y: 64, width: 896, height: 896), xRadius: 208, yRadius: 208).fill()
white.setStroke()
let box = NSBezierPath(roundedRect: NSRect(x: 240, y: 240, width: 544, height: 544), xRadius: 136, yRadius: 136)
box.lineWidth = 48
box.stroke()
mint.setStroke()
let prompt = NSBezierPath()
prompt.move(to: NSPoint(x: 368, y: 408))
prompt.line(to: NSPoint(x: 472, y: 512))
prompt.line(to: NSPoint(x: 368, y: 616))
prompt.move(to: NSPoint(x: 552, y: 616))
prompt.line(to: NSPoint(x: 656, y: 616))
prompt.lineWidth = 48
prompt.lineCapStyle = .round
prompt.lineJoinStyle = .round
prompt.stroke()
let dot = NSBezierPath(ovalIn: NSRect(x: 736, y: 192, width: 96, height: 96))
mint.setFill()
dot.fill()
navy.setStroke()
dot.lineWidth = 20
dot.stroke()
NSGraphicsContext.restoreGraphicsState()
try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: output))
