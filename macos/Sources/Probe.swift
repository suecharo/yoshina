import Foundation
import InputMethodKit

/// 入力先の app が、cursor の左の文字を返すかを測る。調査のときだけ使う。
///
/// `YOSHINA_TRACE` を付けて build したときだけ、入力中の文字が無いときの key で、入力先に cursor の位置と左の文字を聞いて、
/// 返った値を `Trace` の記録に書く。書くのは、app の bundle ID、返った位置と文字の数、改行と見えない文字の種類と数、
/// yoshina が確定した文字と一致した文字の数と位置、呼び出しの時間である。
/// 入力先が返した文字と、yoshina が確定した文字は書かない。
enum Probe {
    #if YOSHINA_TRACE
        /// 入力先に聞く、cursor の左の文字の数。
        private static let leftLength = 40
        /// cursor の位置を聞くと止まる恐れがある app。聞かない。
        private static let skipped: Set<String> = [
            "com.microsoft.word", "com.microsoft.excel", "com.microsoft.powerpoint",
        ]
        /// 1 回の呼び出しが、この秒数より長かった app には、次から聞かない。
        private static let slowSeconds = 0.5
        private static var slow: Set<String> = []
        /// 1 つの app に聞く回数の上限と、聞いた回数。
        private static let askLimit = 100
        private static var asked: [String: Int] = [:]
        /// app ごとの、yoshina が確定した文字の、末尾の `leftLength` 文字。入力先が返した文字と比べる。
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
    #endif

    /// 入力先が返す、選択の範囲と、入力中の文字の範囲。記録に書く形で返す。
    static func ranges(_ client: any IMKTextInput) -> String {
        #if YOSHINA_TRACE
            func text(_ range: NSRange) -> String {
                range.location == NSNotFound ? "none" : "\(range.location),\(range.length)"
            }
            return "selected=\(text(client.selectedRange())) marked=\(text(client.markedRange()))"
        #else
            return ""
        #endif
    }

    /// yoshina が確定した文字を覚える。
    static func didCommit(_ text: String, to client: any IMKTextInput) {
        #if YOSHINA_TRACE
            let app = client.bundleIdentifier() ?? "?"
            committed[app] = String((committed[app, default: ""] + text).suffix(leftLength))
        #endif
    }

    /// 入力先に、cursor の位置と左の文字を聞いて、返った値を記録に書く。入力中の文字が無いときに呼ぶ。
    /// `when` は、聞いた時（入力を始める key か、入力先が有効になった時か）で、記録に書く。
    static func ask(_ client: any IMKTextInput, when: String) {
        #if YOSHINA_TRACE
            let app = client.bundleIdentifier() ?? "?"
            if skipped.contains(app.lowercased()) {
                Trace.log("probe app=\(app) skipped")
                return
            }
            if slow.contains(app) || asked[app, default: 0] >= askLimit { return }
            asked[app, default: 0] += 1

            var times: [Double] = []
            // `call` を実行して、かかった時間を覚える。
            func timed<T>(_ call: () -> T) -> T {
                let started = DispatchTime.now().uptimeNanoseconds
                let value = call()
                times.append(Double(DispatchTime.now().uptimeNanoseconds - started) / 1e9)
                return value
            }
            func text(_ range: NSRange) -> String {
                range.location == NSNotFound ? "NSNotFound,\(range.length)" : "\(range.location),\(range.length)"
            }

            let length = timed { client.length() }
            let selected = timed { client.selectedRange() }
            let marked = timed { client.markedRange() }
            var attributed: String?
            var string: String?
            var actual = NSRange(location: NSNotFound, length: 0)
            if selected.location != NSNotFound, selected.location > 0, selected.location < Int.max / 2 {
                let count = min(selected.location, leftLength)
                let left = NSRange(location: selected.location - count, length: count)
                attributed = timed { client.attributedSubstring(from: left)?.string }
                string = timed { client.string(from: left, actualRange: &actual) }
            }

            let own = committed[app, default: ""]
            // 入力先が返した文字の末尾と、yoshina が確定した文字の末尾が、何文字一致するか。
            func matched(_ left: String?) -> String {
                guard let left else { return "nil" }
                let same = zip(left.reversed(), own.reversed()).prefix { $0 == $1 }.count
                return "\(same)/\(own.count)"
            }
            func count(_ left: String?) -> String { left.map { "\($0.count)" } ?? "nil" }

            let left = attributed ?? string ?? ""
            let scalars = Array(left.unicodeScalars)
            let newline = scalars.contains(where: isBreak) ? 1 : 0
            let found = marks.compactMap { name, mark -> String? in
                let count = scalars.filter { $0 == mark }.count
                return count > 0 ? "\(name):\(count)" : nil
            }
            // 最後の改行より後ろの文字の数と、末尾に続く空白と改行の数。
            let tail = scalars.lastIndex(where: isBreak).map { "\(scalars.count - 1 - $0)" } ?? "-"
            let blank = scalars.reversed().prefix { isBreak($0) || isBlank($0) }.count
            // 改行を消してつないだ文字で比べる。yoshina は、入力先に渡した改行を、確定した文字に入れない。
            let leftJoined = joined(left)
            let ownScalars = Array(own.unicodeScalars)
            let joinedSame = sameTail(leftJoined[...], ownScalars[...])
            // yoshina が確定した文字の途中までと比べる。mouse で cursor を左に動かした後に、動かした先の文字を返すかが分かる。
            var inner = (same: 0, fromEnd: 0)
            for end in stride(from: ownScalars.count, through: 1, by: -1) {
                let same = sameTail(leftJoined[...], ownScalars[..<end])
                if same > inner.same { inner = (same, ownScalars.count - end) }
            }

            let ms = times.map { String(format: "%.2f", $0 * 1000) }.joined(separator: ",")
            Trace.log(
                "probe when=\(when) app=\(app) length=\(length == NSNotFound ? "NSNotFound" : "\(length)")"
                    + " selected=\(text(selected)) marked=\(text(marked))"
                    + " attributed=\(count(attributed)) string=\(count(string)) actual=\(text(actual))"
                    + " newline=\(newline) marks=\(found.isEmpty ? "-" : found.joined(separator: ","))"
                    + " tail=\(tail) blank=\(blank)"
                    + " match=\(matched(attributed)),\(matched(string))"
                    + " joined=\(joinedSame)/\(ownScalars.count) inner=\(inner.same)@\(inner.fromEnd) ms=\(ms)")
            if let slowest = times.max(), slowest > slowSeconds {
                slow.insert(app)
                Trace.log("probe app=\(app) slow")
            }
        #endif
    }
}
