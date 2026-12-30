import Foundation
import InputMethodKit

/// 入力先の app から、cursor の左の文字を読む。
///
/// 読んだ文字を直前の文に使うかは、変換の本体が決める。ここでは、入力先の app に聞いて、返った文字を返すだけである。
enum LeftText {
    /// 入力先に聞く、cursor の左の文字の数。UTF-16 の単位で数える。
    private static let length = 40
    /// cursor の位置を聞くと止まる恐れがある app。聞かない。
    private static let skipped: Set<String> = [
        "com.microsoft.word", "com.microsoft.excel", "com.microsoft.powerpoint",
    ]
    /// 1 回の呼び出しが、この秒数より長かった app には、次から聞かない。
    /// 入力先への呼び出しは、返事が来るまで yoshina を止める。
    private static let slowSeconds = 0.5
    private static var slow: Set<String> = []

    /// 入力先の app の bundle ID と、cursor の左の文字を返す。
    ///
    /// 入力先に聞かなかったときと、入力先が返さなかったときは、文字が nil である。
    static func read(_ client: any IMKTextInput) -> (app: String, left: String?) {
        let app = client.bundleIdentifier() ?? ""
        if skipped.contains(app.lowercased()) || slow.contains(app) { return (app, nil) }
        // `call` を実行する。遅かったときは、次から聞かない app として覚える。
        func timed<T>(_ call: () -> T) -> T {
            let started = DispatchTime.now().uptimeNanoseconds
            let value = call()
            if Double(DispatchTime.now().uptimeNanoseconds - started) / 1e9 > slowSeconds {
                slow.insert(app)
            }
            return value
        }

        let selected = timed { client.selectedRange() }
        // 位置を返さない入力先は、NSNotFound か 0 を返す。
        guard selected.location != NSNotFound, selected.location > 0, selected.location < Int.max / 2,
            !slow.contains(app)
        else { return (app, nil) }
        let count = min(selected.location, length)
        let range = NSRange(location: selected.location - count, length: count)
        guard let attributed = timed({ client.attributedSubstring(from: range) }) else { return (app, nil) }
        // 範囲の先頭が、2 つの単位でできた文字（絵文字など）の後ろ半分のときは、その半分を除く。
        let text = attributed.string as NSString
        let lowSurrogates: ClosedRange<unichar> = 0xDC00...0xDFFF
        let start = text.length > 0 && lowSurrogates.contains(text.character(at: 0)) ? 1 : 0
        return (app, text.substring(from: start))
    }
}
