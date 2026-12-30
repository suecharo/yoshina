import AppKit
import CoreText

// 入力メニューに出す icon の TIFF と、README に載せる icon の PNG を書き出す。
// 使い方: swiftc -O -o <出力する実行 file> make_icon.swift -framework AppKit && <実行 file> <出力する TIFF> <出力する PNG>
//
// TIFF の icon は、黒と透明だけで描く。macOS が、menu bar の文字の色に合わせて塗り直す。
// 形は 16 x 16 の座標で決めてあり、16 pt の 1 倍と 2 倍の画像を 1 つの TIFF に入れる。
// PNG の icon は、同じ形を白い角丸の上に描く。暗い配色の画面でも見えるようにするためである。

let frame = CGRect(x: 1.0, y: 1.0, width: 12.6, height: 12.6)

func glyphPath(_ text: String, fontName: String) -> CGPath {
    guard let font = NSFont(name: fontName, size: 100) else {
        fatalError("font が無い: \(fontName)")
    }
    let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [.font: font]))
    let path = CGMutablePath()
    for run in CTLineGetGlyphRuns(line) as? [CTRun] ?? [] {
        let attributes = CTRunGetAttributes(run) as NSDictionary
        guard let value = attributes[kCTFontAttributeName as String] else { continue }
        let runFont = value as! CTFont
        let count = CTRunGetGlyphCount(run)
        var glyphs = [CGGlyph](repeating: 0, count: count)
        var positions = [CGPoint](repeating: .zero, count: count)
        CTRunGetGlyphs(run, CFRange(location: 0, length: 0), &glyphs)
        CTRunGetPositions(run, CFRange(location: 0, length: 0), &positions)
        for index in 0..<count {
            guard let glyph = CTFontCreatePathForGlyph(runFont, glyphs[index], nil) else { continue }
            path.addPath(glyph, transform: CGAffineTransform(translationX: positions[index].x, y: positions[index].y))
        }
    }
    return path
}

/// 文字の形を、`box` の中央に、長い辺が `size` になる大きさで置く。
func fitted(_ path: CGPath, size: CGFloat, in box: CGRect) -> CGPath {
    let bounds = path.boundingBoxOfPath
    let scale = size / max(bounds.width, bounds.height)
    var transform = CGAffineTransform(translationX: box.midX, y: box.midY)
        .scaledBy(x: scale, y: scale)
        .translatedBy(x: -bounds.midX, y: -bounds.midY)
    return path.copy(using: &transform) ?? path
}

/// 線の角丸の中に「よ」を置き、右上から葉を出す。葉の周りは、線を抜く。
func drawIcon(in context: CGContext) {
    let ink = NSColor.black.cgColor
    let leaf = CGMutablePath()
    leaf.move(to: CGPoint(x: 11.2, y: 11.2))
    leaf.addQuadCurve(to: CGPoint(x: 15.7, y: 15.7), control: CGPoint(x: 15.6, y: 11.0))
    leaf.addQuadCurve(to: CGPoint(x: 11.2, y: 11.2), control: CGPoint(x: 11.4, y: 15.4))
    leaf.closeSubpath()

    context.setLineCap(.round)
    context.setLineJoin(.round)
    context.setFillColor(ink)
    context.setStrokeColor(ink)

    context.beginTransparencyLayer(auxiliaryInfo: nil)
    context.addPath(CGPath(roundedRect: frame, cornerWidth: 3.0, cornerHeight: 3.0, transform: nil))
    context.setLineWidth(1.2)
    context.strokePath()
    context.setBlendMode(.destinationOut)
    context.addPath(leaf)
    context.fillPath()
    context.addPath(leaf)
    context.setLineWidth(1.8)
    context.strokePath()
    context.endTransparencyLayer()

    context.addPath(leaf)
    context.fillPath()
    context.addPath(fitted(glyphPath("よ", fontName: "HiraginoSans-W6"), size: 8.4, in: frame))
    context.fillPath()
}

/// 白い角丸の上に、icon を小さくして置く。
func drawIconOnTile(in context: CGContext) {
    let tile = CGRect(x: 0, y: 0, width: 16, height: 16)
    context.setFillColor(NSColor.white.cgColor)
    context.addPath(CGPath(roundedRect: tile, cornerWidth: 3.6, cornerHeight: 3.6, transform: nil))
    context.fillPath()
    // icon の線の外側は、x と y のどちらも 0.4 から 15.7 までである。
    context.translateBy(x: 8, y: 8)
    context.scaleBy(x: 0.72, y: 0.72)
    context.translateBy(x: -8.05, y: -8.05)
    drawIcon(in: context)
}

func render(scale: CGFloat, draw: (CGContext) -> Void) -> NSBitmapImageRep {
    let pixels = Int(16 * scale)
    guard
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
    else {
        fatalError("画像を作れない")
    }
    // 大きさを先に決めると、描く座標が pt になる。
    rep.size = NSSize(width: 16, height: 16)
    guard let graphics = NSGraphicsContext(bitmapImageRep: rep) else {
        fatalError("画像を作れない")
    }
    draw(graphics.cgContext)
    graphics.flushGraphics()
    return rep
}

guard CommandLine.arguments.count > 2 else {
    fatalError("出力する TIFF と PNG の path を渡す")
}
let reps = [render(scale: 1, draw: drawIcon), render(scale: 2, draw: drawIcon)]
guard let tiff = NSBitmapImageRep.representationOfImageReps(in: reps, using: .tiff, properties: [:]) else {
    fatalError("TIFF を作れない")
}
guard let png = render(scale: 16, draw: drawIconOnTile).representation(using: .png, properties: [:]) else {
    fatalError("PNG を作れない")
}
try tiff.write(to: URL(fileURLWithPath: CommandLine.arguments[1]))
try png.write(to: URL(fileURLWithPath: CommandLine.arguments[2]))
