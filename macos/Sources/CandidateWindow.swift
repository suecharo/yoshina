import Cocoa

/// 候補の一覧の 1 つの候補。
struct Candidate {
    /// 表記。
    let surface: String
    /// 表記の右に描く説明。説明が無いときは空である。
    let description: String
}

/// 候補の一覧を描く view。
///
/// 変換の本体が返した候補と説明と、選ばれている候補の位置を描く。key と mouse の操作は受け取らない。
/// 入力中の予測の候補は、どれも選ばれていないので、どの行も塗らない。
final class CandidateListView: NSView {
    private static let font = NSFont.systemFont(ofSize: 16)
    private static let descriptionFont = NSFont.systemFont(ofSize: 12)
    /// 表記と説明の間の幅。
    private static let descriptionGap: CGFloat = 16
    private static let horizontalPadding: CGFloat = 12
    /// view の幅の下限。短い候補の一覧で、変換のたびに幅が変わらないようにする。
    private static let minimumWidth: CGFloat = 200
    private static let verticalPadding: CGFloat = 4
    private static let rowPadding: CGFloat = 3
    private static let cornerRadius: CGFloat = 7

    private var candidates: [Candidate] = []
    /// 選ばれている候補の位置。選ばれている候補が無いときは nil である。
    private var selected: Int?

    override var isFlipped: Bool { true }

    private var rowHeight: CGFloat {
        ceil(Self.font.ascender - Self.font.descender + Self.font.leading) + Self.rowPadding * 2
    }

    /// 候補を設定して、view の大きさを返す。
    func update(candidates: [Candidate], selected: Int?) -> NSSize {
        self.candidates = candidates
        self.selected = selected
        let widest = candidates.map { candidate -> CGFloat in
            let surface = Self.width(of: candidate.surface, font: Self.font)
            guard !candidate.description.isEmpty else { return surface }
            return surface + Self.descriptionGap + Self.width(of: candidate.description, font: Self.descriptionFont)
        }.max() ?? 0
        needsDisplay = true
        return NSSize(
            width: max(ceil(widest) + Self.horizontalPadding * 2, Self.minimumWidth),
            height: rowHeight * CGFloat(candidates.count) + Self.verticalPadding * 2)
    }

    private static func width(of text: String, font: NSFont) -> CGFloat {
        ceil((text as NSString).size(withAttributes: [.font: font]).width)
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
            var descriptionColor = NSColor.secondaryLabelColor
            if index == selected {
                // window が key を受け取らないので、選ばれている行の色を、system に任せずに決める。
                NSColor.controlAccentColor.setFill()
                NSBezierPath(roundedRect: row.insetBy(dx: 4, dy: 0), xRadius: 4, yRadius: 4).fill()
                color = NSColor.white
                descriptionColor = NSColor.white.withAlphaComponent(0.8)
            }
            (candidate.surface as NSString).draw(
                at: NSPoint(x: Self.horizontalPadding, y: row.minY + Self.rowPadding),
                withAttributes: [.font: Self.font, .foregroundColor: color])
            guard !candidate.description.isEmpty else { continue }
            // 説明は、行の右端にそろえて、表記と同じ baseline に描く。
            let width = Self.width(of: candidate.description, font: Self.descriptionFont)
            (candidate.description as NSString).draw(
                at: NSPoint(
                    x: bounds.width - Self.horizontalPadding - width,
                    y: row.minY + Self.rowPadding + Self.font.ascender - Self.descriptionFont.ascender),
                withAttributes: [.font: Self.descriptionFont, .foregroundColor: descriptionColor])
        }
    }
}

/// 候補の一覧の window。yoshina の process に 1 つだけある。
final class CandidateWindow {
    static let shared = CandidateWindow()

    /// 一覧を表示した、入力先の文字の位置。一覧を表示していないときは nil である。
    private(set) var anchor: NSRect?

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
        // 候補は、ユーザーが前に確定した表記を含むので、画面の共有と録画から外す。
        // window を作るときに 1 回だけ設定する。window を表示した後に設定を変えても、macOS の window に伝わらないことがある。
        panel.sharingType = .none
        panel.contentView = list
    }

    /// window の番号。調査用の記録で、macOS が持つ window の設定を読むときに使う。
    var windowNumber: Int { panel.windowNumber }

    /// 候補の一覧を、入力先の文字の下に表示する。下に入らないときは、文字の上に表示する。画面の外には出さない。
    ///
    /// `anchor` は、入力先の文字の、画面の上での位置である。
    func show(candidates: [Candidate], selected: Int?, anchor: NSRect) {
        self.anchor = anchor
        let size = list.update(candidates: candidates, selected: selected)
        let gap: CGFloat = 4
        var origin = NSPoint(x: anchor.minX, y: anchor.minY - gap - size.height)
        let screen = NSScreen.screens.first { $0.frame.contains(anchor.origin) } ?? NSScreen.main
        if let visible = screen?.visibleFrame {
            if origin.y < visible.minY {
                origin.y = anchor.maxY + gap
            }
            origin.x = max(visible.minX, min(origin.x, visible.maxX - size.width))
            // 画面より高い一覧は、先頭の候補が見えるように、上端をそろえる。
            origin.y = min(max(origin.y, visible.minY), visible.maxY - size.height)
        }
        panel.setFrame(NSRect(origin: origin, size: size), display: true)
        panel.orderFront(nil)
    }

    func hide() {
        anchor = nil
        panel.orderOut(nil)
    }
}
