// SVG → PNG: icons.swift <svg> <çıktı.png> <piksel> [kırp]
// "kırp": macOS kenar payını (1024'te 100) atar; Windows, uzantı ve uygulama içi kullanım için.
import AppKit

let a = CommandLine.arguments
guard a.count >= 4, let size = Int(a[3]), let image = NSImage(contentsOfFile: a[1]) else {
  FileHandle.standardError.write(Data("kullanım: icons.swift <svg> <png> <piksel> [kırp]\n".utf8))
  exit(2)
}
let rep = NSBitmapImageRep(
  bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
  isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
let context = NSGraphicsContext(bitmapImageRep: rep)!
NSGraphicsContext.current = context
context.imageInterpolation = .high
let side = CGFloat(size)
let inset = a.count > 4 ? side * 96 / (1024 - 192) : 0
image.draw(in: NSRect(x: -inset, y: -inset, width: side + 2 * inset, height: side + 2 * inset))
context.flushGraphics()
try rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: a[2]))
