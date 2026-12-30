import Foundation

/// 調査のときだけ使う記録。
///
/// `YOSHINA_TRACE` を付けて build したときだけ、`~/Library/Logs/yoshina-trace.log` に書く。
/// 書くのは、macOS が入力先の object を作ったときと消したとき、入力先を有効にしたときと無効にしたとき、
/// 前面の app が変わったときと、入力先の app が cursor の左の文字を返すかを測った値（`Probe`）と、
/// 入力先の app から読んだ文字を直前の文に使ったかと、key ごとの、入力先が返す選択の範囲と、
/// yoshina が入力先に渡した文字の数である。
/// 打った key、読み、表記、入力先が返した文字は書かない。
enum Trace {
    #if YOSHINA_TRACE
        private static let handle: FileHandle? = {
            let url = FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Library/Logs/yoshina-trace.log")
            if !FileManager.default.fileExists(atPath: url.path) {
                FileManager.default.createFile(atPath: url.path, contents: nil)
            }
            return try? FileHandle(forWritingTo: url)
        }()
        private static let formatter: DateFormatter = {
            let formatter = DateFormatter()
            formatter.dateFormat = "HH:mm:ss.SSS"
            return formatter
        }()
    #endif

    static func log(_ message: @autoclosure () -> String) {
        #if YOSHINA_TRACE
            guard let handle else { return }
            handle.seekToEndOfFile()
            handle.write(Data("\(formatter.string(from: Date())) \(message())\n".utf8))
        #endif
    }
}
