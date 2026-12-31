import Carbon.HIToolbox
import Cocoa
import InputMethodKit

/// yoshina の process に 1 つだけある、model と、直前の文と学習で覚えた内容。
enum Engine {
    /// 最初に読んだときに、model を読み込む。読み込めないときは nil で、変換は読みをそのまま表記にする。
    static let model: OpaquePointer? = {
        var error = [CChar](repeating: 0, count: 1024)
        let model = yoshina_model_load(&error, error.count)
        if model == nil {
            NSLog("yoshina: model を読み込めない: %@", String(cString: error))
        }
        return model
    }()

    /// 直前の文と、学習で覚えた内容。最初に読んだときに、学習の data の file を読む。
    /// macOS は、入力ソースが切り替わるたびに `YoshinaInputController` を作り直すので、
    /// 入力先ごとに持つと、入力ソースを切り替えたときに消える。
    static let context = yoshina_context_new()
}

/// 前面の app が変わったことを覚える。
///
/// 入力ソースが切り替わっている間は、key が yoshina に届かない。
/// その間に前面の app が変わったことも、次の key のときに分かるようにする。
enum FrontApp {
    /// 最後に key を受け取った後に、前面の app が変わったか。
    static var changed = false

    static func observe() {
        NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main
        ) { note in
            let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
            // yoshina が前面に来ても、ユーザーが別の app に移ったことにはならない。
            guard app?.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return }
            changed = true
            Trace.log("front-app \(app?.bundleIdentifier ?? "?")")
        }
    }
}

/// process が終わる前に、最後の確定を、学習の data の file に書き終える。
///
/// `macos/install.sh` は SIGTERM で止める。logout と再起動では、macOS が app の終了を求めるか、SIGTERM を送る。
enum Shutdown {
    private static var signalSource: DispatchSourceSignal?

    static func observe() {
        NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification, object: nil, queue: nil
        ) { _ in yoshina_context_settle(Engine.context) }
        // 既定の動き（すぐに終わる）を止めて、main thread で受け取る。key の処理の途中で書かないためである。
        signal(SIGTERM, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        source.setEventHandler {
            yoshina_context_settle(Engine.context)
            exit(0)
        }
        source.resume()
        signalSource = source
    }
}

/// 入力先 1 つぶんの、key の受け取りと表示。
///
/// macOS は、入力先ごとに 1 つ作り、入力ソースが切り替わるたびに作り直す。key の動きは変換の本体が決める。
/// ここでは、key の値を変換の本体に渡し、返された文字を入力先に設定する。
@objc(YoshinaInputController)
final class YoshinaInputController: IMKInputController {
    /// 入力先が決める範囲。確定した文字と下線付きの文字を、入力中の文字がある所に入れる。
    private static let unspecified = NSRange(location: NSNotFound, length: NSNotFound)

    /// 有効な入力先。入力先が無いときは nil である。
    ///
    /// app を移ると、macOS は、次の入力先を有効にした後に、前の入力先を無効にすることがある。
    private static weak var active: YoshinaInputController?

    /// 次の入力先が、もう有効になっているか。
    private var isLate: Bool { Self.active != nil && Self.active !== self }

    /// 文字の位置を聞く呼び出しが、この秒数より長かった入力先には、候補の一覧を出すときだけ聞く。
    /// 入力先への呼び出しは、返事が来るまで yoshina を止める。
    private static let slowSeconds = 0.5

    private let session = yoshina_session_new()
    /// 下線付きの文字を、入力先に表示しているか。
    private var isComposing = false
    /// 文字の位置を聞く呼び出しが、`slowSeconds` より長かったか。
    private var isSlow = false

    override init!(server: IMKServer!, delegate: Any!, client inputClient: Any!) {
        super.init(server: server, delegate: delegate, client: inputClient)
        Trace.log("init \(name)")
    }

    deinit {
        Trace.log("deinit \(name)")
        yoshina_session_free(session)
    }

    /// 記録に書く、この入力先の名前。
    private var name: String { "\(Unmanaged.passUnretained(self).toOpaque())" }

    override func activateServer(_ sender: Any!) {
        Trace.log("activate \(name)")
        if Self.active !== self {
            // 前の入力先を無効にする呼び出しは、この後に来ることがある。前の入力先の候補を、先に消す。
            CandidateWindow.shared.hide()
        }
        Self.active = self
        super.activateServer(sender)
        #if YOSHINA_TRACE
            // 入力先が有効になったときにも読む。key を打たなくても、入力先が返す値を記録できる。
            if let client = sender as? (any IMKTextInput) {
                Probe.record(LeftText.read(client), when: "activate", used: nil)
            }
        #endif
    }

    override func inputControllerWillClose() {
        Trace.log("will-close \(name)")
        super.inputControllerWillClose()
    }

    override func recognizedEvents(_ sender: Any!) -> Int {
        Int(NSEvent.EventTypeMask.keyDown.rawValue)
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event, event.type == .keyDown, let client = sender as? (any IMKTextInput) else {
            return false
        }
        if FrontApp.changed {
            // 別の app に移った後の key なので、直前の文のうち、確定した表記をつないだ文字を空にする。
            // 前面の app が変わったときではなく、次の key のときに空にする。
            // 前の入力先が確定した文字が、直前の文に残らないようにするためである。
            FrontApp.changed = false
            yoshina_context_clear(Engine.context)
            Trace.log("clear-context")
        }
        let modifiers = UInt32(
            truncatingIfNeeded: event.modifierFlags.intersection(.deviceIndependentFlagsMask).rawValue)
        let characters = event.characters ?? ""
        // 入力を始める key のときは、入力先の app から cursor の左の文字を読んで、変換の本体に渡す。
        // 入力を始める key かどうかと、読んだ文字を直前の文に使うかは、変換の本体が決める。
        if characters.withCString({ yoshina_session_starts_input(session, event.keyCode, $0, modifiers) }) {
            let reading = LeftText.read(client)
            let used = yoshina_context_set_left_text(Engine.context, reading.app, reading.left)
            Probe.record(reading, when: "key", used: used)
        }
        let response = characters.withCString { text in
            yoshina_session_handle_key(
                session, Engine.model, Engine.context, event.keyCode, text, modifiers, Self.today())
        }
        Trace.log("key handled=\(response.handled ? 1 : 0) before \(Probe.ranges(client))")
        apply(response, to: client)
        return response.handled
    }

    /// 今日の日付。変換の本体が、日付の候補に使う。
    ///
    /// 変換の本体は西暦で日付の候補を作るので、Mac の暦の設定に依らず、西暦で求める。
    private static func today() -> YoshinaDate {
        let parts = Calendar(identifier: .gregorian).dateComponents([.year, .month, .day], from: Date())
        return YoshinaDate(
            year: Int32(parts.year ?? 0), month: UInt32(parts.month ?? 0), day: UInt32(parts.day ?? 0))
    }

    /// 入力先の app が確定を求めるときに、macOS が呼ぶ。
    override func commitComposition(_ sender: Any!) {
        let ignores = isComposing && (sender as? (any IMKTextInput)).map(Self.ignoresCommit) ?? false
        Trace.log("commit-composition \(name) ignores=\(ignores ? 1 : 0)")
        // 確定しないで、入力を続ける。次に表示する文字が、入力先に残った下線付きの文字を置き換える。
        if ignores { return }
        commitShown(to: sender)
    }

    /// 入力先が、確定した文字を受け取らない状態か。
    ///
    /// 「メモ」は、長い文書で、下線付きの文字があるのに、文書が空で選択の範囲も無いと答える間に、確定を求めることがある。
    /// この間に確定した文字は、入力先に入らず、残った下線付きの文字を次に置き換えたときに消える。
    /// 入力先への呼び出しは時間がかかることがあるので、判定が決まったら、残りを聞かない。
    static func ignoresCommit(_ client: any IMKTextInput) -> Bool {
        let marked = client.markedRange()
        return marked.location != NSNotFound && marked.length > 0
            && client.selectedRange().location == NSNotFound
            && client.length() == 0
    }

    /// 入力先が変わるときと、入力ソースが切り替わるときに、macOS が呼ぶ。
    /// 表示されている文字を確定する。確定した文字は、直前の文に入る。
    override func deactivateServer(_ sender: Any!) {
        Trace.log("deactivate \(name) late=\(isLate ? 1 : 0)")
        commitShown(to: sender)
        if !isLate {
            CandidateWindow.shared.hide()
            Self.active = nil
        }
        super.deactivateServer(sender)
    }

    /// 表示されている文字を確定する。
    ///
    /// 次の入力先がもう有効になっているときは、次の入力先の直前の文と、候補の window を変えない。
    private func commitShown(to sender: Any!) {
        guard let client = sender as? (any IMKTextInput) else { return }
        if isLate {
            apply(yoshina_session_commit_late(session, Engine.model, Engine.context), to: client, showsCandidates: false)
        } else {
            apply(yoshina_session_commit(session, Engine.model, Engine.context), to: client)
        }
    }

    private func apply(_ response: YoshinaResponse, to client: any IMKTextInput, showsCandidates: Bool = true) {
        // 返された文字は、`session` の関数を次に呼ぶまでしか読めない。
        // 入力先への呼び出しの間に、macOS が `commitComposition` を呼んでもよいように、先にすべて写す。
        let commit = String(cString: response.commit)
        let preedit = String(cString: response.preedit)
        let candidates = String(cString: response.candidates)
        isComposing = !preedit.isEmpty
        if !commit.isEmpty {
            client.insertText(commit, replacementRange: Self.unspecified)
            Probe.didCommit(commit, to: client)
        }
        if response.update_preedit {
            setPreedit(preedit, response, in: client)
        }
        if showsCandidates {
            showCandidates(candidates, response, in: client)
        }
        Trace.log(
            "applied commit=\(commit.utf16.count)"
                + " preedit=\(response.update_preedit ? "\(preedit.utf16.count)" : "same")"
                + " cursor=\(response.cursor) segment=\(response.selected_start),\(response.selected_length)"
                + " candidates=\(candidates.isEmpty ? 0 : 1)"
                + " \(Probe.sharing(of: CandidateWindow.shared.windowNumber))"
                + " after \(Probe.ranges(client))")
    }

    private func setPreedit(_ text: String, _ response: YoshinaResponse, in client: any IMKTextInput) {
        let preedit = NSMutableAttributedString(string: text)
        let whole = NSRange(location: 0, length: preedit.length)
        // 下線の見た目は、macOS が入力中の文字に使う見た目にする。
        setMark(kTSMHiliteConvertedText, on: preedit, range: whole)
        let selected = NSIntersectionRange(
            NSRange(location: Int(response.selected_start), length: Int(response.selected_length)), whole)
        if selected.length > 0 {
            // 選ばれている文節も、細い下線にする。見た目を聞き直すと、別の区切りになり、下線がほかの文節と切れる。
            // 太い下線（`kTSMHiliteSelectedConvertedText`）にすると、macOS が、その範囲を入力先の選択の範囲にする。
            // Chromium で作った app は、選択の範囲を選択の色で塗るので、暗い配色の画面で文字が読めなくなる。
            setMark(kTSMHiliteConvertedText, on: preedit, range: selected)
        }
        client.setMarkedText(
            preedit,
            selectionRange: NSRange(location: Int(response.cursor), length: 0),
            replacementRange: Self.unspecified)
    }

    /// 候補の一覧を、選ばれている文節の下に表示する。入力中の予測の候補は、読みの下に表示する。候補が無いときは、一覧を消す。
    private func showCandidates(_ lines: String, _ response: YoshinaResponse, in client: any IMKTextInput) {
        // 1 行が 1 つの候補で、説明がある候補は、表記と説明を tab で区切ってある。
        let candidates = lines.split(separator: "\n").map { line in
            let parts = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false)
            return Candidate(surface: String(parts[0]), description: parts.count > 1 ? String(parts[1]) : "")
        }
        guard !candidates.isEmpty else {
            CandidateWindow.shared.hide()
            return
        }
        let anchor: NSRect
        if isSlow, let shown = CandidateWindow.shared.anchor {
            anchor = shown
        } else {
            // 文字の位置を返さない app では、mouse の位置に表示する。
            anchor = position(of: Int(response.selected_start), in: client)
                ?? NSRect(origin: NSEvent.mouseLocation, size: .zero)
        }
        // 入力中の予測の候補は、どれも選ばれていない。
        let selected = response.candidate < 0 ? nil : Int(response.candidate)
        CandidateWindow.shared.show(candidates: candidates, selected: selected, anchor: anchor)
    }

    /// 下線付きの文字の `index` 番目の文字の、画面の上での位置。入力先が返さないときは nil である。
    ///
    /// 先頭のほかの文字の位置を返さない app では、先頭の文字の位置を返す。
    private func position(of index: Int, in client: any IMKTextInput) -> NSRect? {
        for index in index == 0 ? [0] : [index, 0] {
            var rect = NSRect.zero
            let started = DispatchTime.now().uptimeNanoseconds
            client.attributes(forCharacterIndex: index, lineHeightRectangle: &rect)
            if Double(DispatchTime.now().uptimeNanoseconds - started) / 1e9 > Self.slowSeconds { isSlow = true }
            // 無限大か NaN の位置を window に設定すると、process が落ちる。
            let values = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]
            if rect != .zero, values.allSatisfy(\.isFinite) { return rect }
        }
        return nil
    }

    private func setMark(_ style: Int, on text: NSMutableAttributedString, range: NSRange) {
        guard range.length > 0,
            let attributes = mark(forStyle: style, at: range) as? [NSAttributedString.Key: Any]
        else { return }
        text.setAttributes(attributes, range: range)
    }
}
