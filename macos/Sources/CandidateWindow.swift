import Cocoa

/// 候補の一覧を描く view。
///
/// 変換の本体が返した候補と、選ばれている候補の位置を描く。key と mouse の操作は受け取らない。
final class CandidateListView: NSView {
    private static let font = NSFont.systemFont(ofSize: 16)
    private static let horizontalPadding: CGFloat = 12
    private static let verticalPadding: CGFloat = 4
    private static let rowPadding: CGFloat = 3
    private static let cornerRadius: CGFloat = 7

    private var candidates: [String] = []
    private var selected = 0

    override var isFlipped: Bool { true }

    private var rowHeight: CGFloat {
        ceil(Self.font.ascender - Self.font.descender + Self.font.leading) + Self.rowPadding * 2
    }

    /// 候補を設定して、view の大きさを返す。
    func update(candidates: [String], selected: Int) -> NSSize {
        self.candidates = candidates
        self.selected = selected
        let attributes: [NSAttributedString.Key: Any] = [.font: Self.font]
        let widest = candidates.map { ($0 as NSString).size(withAttributes: attributes).width }.max() ?? 0
        needsDisplay = true
        return NSSize(
            width: ceil(widest) + Self.horizontalPadding * 2,
            height: rowHeight * CGFloat(candidates.count) + Self.verticalPadding * 2)
    }

    override func draw(_ dirtyRect: NSRect) {
        let frame = bounds.insetBy(dx: 0.5, dy: 0.5)
        let outline = NSBezierPath(roundedRect: frame, xRadius: Self.cornerRadius, yRadius: Self.cornerRadius)
        NSColor.windowBackgroundColor.setFill()
        outline.fill()
        NSColor.separatorColor.setStroke()
        outline.stroke()

        for (index, candidate) in candidates.enumerated() {
            let row = NSRect(
                x: 0, y: Self.verticalPadding + rowHeight * CGFloat(index), width: bounds.width, height: rowHeight)
            var color = NSColor.labelColor
            if index == selected {
                // window が key を受け取らないので、選ばれている行の色を、system に任せずに決める。
                NSColor.controlAccentColor.setFill()
                NSBezierPath(roundedRect: row.insetBy(dx: 4, dy: 0), xRadius: 4, yRadius: 4).fill()
                color = NSColor.white
            }
            (candidate as NSString).draw(
                at: NSPoint(x: Self.horizontalPadding, y: row.minY + Self.rowPadding),
                withAttributes: [.font: Self.font, .foregroundColor: color])
        }
    }
}

/// 候補の一覧の window。yoshina の process に 1 つだけある。
final class CandidateWindow {
    static let shared = CandidateWindow()

    private let panel: NSPanel
    private let list = CandidateListView()

    private init() {
        panel = NSPanel(
            contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.level = .popUpMenu
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.hidesOnDeactivate = false
        panel.ignoresMouseEvents = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.contentView = list
    }

    /// 候補の一覧を、入力先の文字の下に表示する。下に入らないときは、文字の上に表示する。
    ///
    /// `anchor` は、入力先の文字の、画面の上での位置である。
    func show(candidates: [String], selected: Int, anchor: NSRect) {
        let size = list.update(candidates: candidates, selected: selected)
        let gap: CGFloat = 4
        var origin = NSPoint(x: anchor.minX, y: anchor.minY - gap - size.height)
        let screen = NSScreen.screens.first { $0.frame.contains(anchor.origin) } ?? NSScreen.main
        if let visible = screen?.visibleFrame {
            if origin.y < visible.minY {
                origin.y = anchor.maxY + gap
            }
            origin.x = max(visible.minX, min(origin.x, visible.maxX - size.width))
        }
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        panel.orderFront(nil)
    }

    func hide() {
        panel.orderOut(nil)
    }
}
