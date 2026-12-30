import Foundation
import InputMethodKit

/// 入力先の app が、cursor の左の文字を返すかを測る。調査のときだけ使う。
///
/// `YOSHINA_TRACE` を付けて build したときだけ、入力中の文字が無いときの key で、入力先に cursor の位置と左の文字を聞いて、
/// 返った値を `Trace` の記録に書く。書くのは、app の bundle ID、返った位置と文字の数、
/// yoshina が直前に確定した文字と末尾が一致した文字の数、呼び出しの時間である。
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
        private static let askLimit = 30
        private static var asked: [String: Int] = [:]
        /// yoshina が確定した文字の、末尾の `leftLength` 文字。入力先が返した文字と比べる。
        private static var committed = ""
    #endif

    /// yoshina が確定した文字を覚える。
    static func didCommit(_ text: String) {
        #if YOSHINA_TRACE
            committed = String((committed + text).suffix(leftLength))
        #endif
    }

    /// 覚えた文字を忘れる。前面の app が変わったときに呼ぶ。
    static func forget() {
        #if YOSHINA_TRACE
            committed = ""
        #endif
    }

    /// 入力先に、cursor の位置と左の文字を聞いて、返った値を記録に書く。入力中の文字が無いときに呼ぶ。
    static func ask(_ client: any IMKTextInput) {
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

            // 入力先が返した文字の末尾と、yoshina が確定した文字の末尾が、何文字一致するか。
            func matched(_ left: String?) -> String {
                guard let left else { return "nil" }
                let same = zip(left.reversed(), committed.reversed()).prefix { $0 == $1 }.count
                return "\(same)/\(committed.count)"
            }
            func count(_ left: String?) -> String { left.map { "\($0.count)" } ?? "nil" }
            let newline = (attributed ?? string ?? "").contains { $0.isNewline } ? 1 : 0
            let ms = times.map { String(format: "%.2f", $0 * 1000) }.joined(separator: ",")
            Trace.log(
                "probe app=\(app) length=\(length == NSNotFound ? "NSNotFound" : "\(length)")"
                    + " selected=\(text(selected)) marked=\(text(marked))"
                    + " attributed=\(count(attributed)) string=\(count(string)) actual=\(text(actual))"
                    + " newline=\(newline) match=\(matched(attributed)),\(matched(string)) ms=\(ms)")
            if let slowest = times.max(), slowest > slowSeconds {
                slow.insert(app)
                Trace.log("probe app=\(app) slow")
            }
        #endif
    }
}
