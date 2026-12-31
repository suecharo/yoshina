import Foundation
import InputMethodKit

/// 入力先の app が返した値を、調査用の記録に書く形にする。調査のときだけ使う。
///
/// `YOSHINA_TRACE` を付けて build したときだけ、`LeftText` が読んだ値と、key ごとの入力先の範囲と、
/// 候補の一覧の window の共有の設定を、`Trace` の記録に書く。cursor の左の文字は、`LeftText` が読んだ値を使い、ここでは入力先に聞かない。
/// 入力先が返した文字と、yoshina が確定した文字は書かない。
enum Probe {
    #if YOSHINA_TRACE
        /// app ごとの、yoshina が確定した文字の、末尾の `LeftText.length` 文字。入力先が返した文字と比べる。
        /// 測る途中で別の app に移っても比べられるように、app ごとに持つ。
        private static var committed: [String: String] = [:]
        /// 記録に、種類と数を書く文字。改行と、画面に見えない文字である。
        private static let marks: [(String, Unicode.Scalar)] = [
            ("LF", "\n"), ("CR", "\r"), ("LS", "\u{2028}"), ("PS", "\u{2029}"), ("NEL", "\u{85}"),
            ("VT", "\u{0B}"), ("FF", "\u{0C}"), ("TAB", "\t"), ("NBSP", "\u{A0}"), ("ZWSP", "\u{200B}"),
            ("BOM", "\u{FEFF}"), ("OBJ", "\u{FFFC}"), ("REPL", "\u{FFFD}"),
        ]

        private static func isBreak(_ scalar: Unicode.Scalar) -> Bool {
            ["\n", "\r", "\u{2028}", "\u{2029}", "\u{85}", "\u{0B}", "\u{0C}"].contains(scalar)
        }

        private static func isBlank(_ scalar: Unicode.Scalar) -> Bool {
            [" ", "\t", "\u{3000}", "\u{A0}"].contains(scalar)
        }

        /// 改行と、改行の隣の空白を消し、末尾の空白を除いた文字。
        private static func joined(_ text: String) -> [Unicode.Scalar] {
            var joined: [Unicode.Scalar] = []
            var afterBreak = false
            for scalar in text.unicodeScalars {
                if isBreak(scalar) {
                    while let last = joined.last, isBlank(last) { joined.removeLast() }
                    afterBreak = true
                } else if !(afterBreak && isBlank(scalar)) {
                    afterBreak = false
                    joined.append(scalar)
                }
            }
            while let last = joined.last, isBlank(last) { joined.removeLast() }
            return joined
        }

        /// 2 つの文字の並びの、末尾が同じ文字の数。
        private static func sameTail(_ one: ArraySlice<Unicode.Scalar>, _ other: ArraySlice<Unicode.Scalar>) -> Int {
            zip(one.reversed(), other.reversed()).prefix { $0 == $1 }.count
        }

        private static func text(_ range: NSRange) -> String {
            range.location == NSNotFound ? "none" : "\(range.location),\(range.length)"
        }
    #endif

    /// 入力先が返す、選択の範囲と、入力中の文字の範囲。記録に書く形で返す。cursor の位置を聞かない app には聞かない。
    static func ranges(_ client: any IMKTextInput) -> String {
        #if YOSHINA_TRACE
            guard LeftText.asks(client.bundleIdentifier() ?? "") else { return "skipped" }
            return "selected=\(text(client.selectedRange())) marked=\(text(client.markedRange()))"
        #else
            return ""
        #endif
    }

    /// macOS が持つ、window の共有の設定。記録に書く形で返す。0 は、画面の共有と録画から外す設定である。
    /// 画面に出ていない window は、`-` である。1 回も出していない window の番号は、-1 である。
    static func sharing(of windowNumber: Int) -> String {
        #if YOSHINA_TRACE
            guard let id = CGWindowID(exactly: windowNumber) else { return "sharing=-" }
            let windows =
                CGWindowListCopyWindowInfo([.optionOnScreenOnly, .optionIncludingWindow], id)
                as? [[String: Any]] ?? []
            let state = windows.first { ($0[kCGWindowNumber as String] as? Int) == windowNumber }
                .flatMap { $0[kCGWindowSharingState as String] as? Int }
            return "sharing=\(state.map { "\($0)" } ?? "-")"
        #else
            return ""
        #endif
    }

    /// yoshina が確定した文字を覚える。
    static func didCommit(_ text: String, to client: any IMKTextInput) {
        #if YOSHINA_TRACE
            let app = client.bundleIdentifier() ?? "?"
            committed[app] = String((committed[app, default: ""] + text).suffix(LeftText.length))
        #endif
    }

    /// `LeftText` が入力先から読んだ値を、記録に書く。
    ///
    /// `when` は、読んだ時（入力を始める key か、入力先が有効になった時か）である。
    /// `used` は、読んだ文字を直前の文に使ったかで、直前の文に渡していないときは nil である。
    static func record(_ reading: LeftText.Reading, when: String, used: Bool?) {
        #if YOSHINA_TRACE
            let app = reading.app.isEmpty ? "?" : reading.app
            let head = "left-text when=\(when) app=\(app)"
            guard let selected = reading.selected else {
                Trace.log("\(head) skipped")
                return
            }
            let left = reading.left ?? ""
            let scalars = Array(left.unicodeScalars)
            let found = marks.compactMap { name, mark -> String? in
                let count = scalars.filter { $0 == mark }.count
                return count > 0 ? "\(name):\(count)" : nil
            }
            // 最後の改行より後ろの文字の数と、末尾に続く空白と改行の数。
            let tail = scalars.lastIndex(where: isBreak).map { "\(scalars.count - 1 - $0)" } ?? "-"
            let blank = scalars.reversed().prefix { isBreak($0) || isBlank($0) }.count
            // 入力先が返した文字の末尾と、yoshina が確定した文字の末尾が、何文字一致するか。
            let own = Array(committed[app, default: ""].unicodeScalars)
            let same = sameTail(scalars[...], own[...])
            // 改行を消してつないだ文字で比べる。yoshina は、入力先に渡した改行を、確定した文字に入れない。
            let leftJoined = joined(left)
            let joinedSame = sameTail(leftJoined[...], own[...])
            // yoshina が確定した文字の途中までと比べる。mouse で cursor を左に動かした後に、動かした先の文字を返すかが分かる。
            var inner = (same: 0, fromEnd: 0)
            for end in stride(from: own.count, through: 1, by: -1) {
                let same = sameTail(leftJoined[...], own[..<end])
                if same > inner.same { inner = (same, own.count - end) }
            }
            let ms = reading.seconds.map { String(format: "%.2f", $0 * 1000) }.joined(separator: ",")
            Trace.log(
                "\(head) selected=\(text(selected)) read=\(reading.left.map { "\($0.count)" } ?? "nil")"
                    + " used=\(used.map { $0 ? "1" : "0" } ?? "-")"
                    + " marks=\(found.isEmpty ? "-" : found.joined(separator: ",")) tail=\(tail) blank=\(blank)"
                    + " match=\(same)/\(own.count) joined=\(joinedSame)/\(own.count)"
                    + " inner=\(inner.same)@\(inner.fromEnd) ms=\(ms)")
        #endif
    }
}
