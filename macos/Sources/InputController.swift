import Carbon.HIToolbox
import Cocoa
import InputMethodKit

/// yoshina の process に 1 つだけある、model と直前の文。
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

    /// 直前の文。macOS は、入力ソースが切り替わるたびに `YoshinaInputController` を作り直すので、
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

/// 入力先 1 つぶんの、key の受け取りと表示。
///
/// macOS は、入力先ごとに 1 つ作り、入力ソースが切り替わるたびに作り直す。key の動きは変換の本体が決める。
/// ここでは、key の値を変換の本体に渡し、返された文字を入力先に設定する。
@objc(YoshinaInputController)
final class YoshinaInputController: IMKInputController {
    private let session = yoshina_session_new()
    #if YOSHINA_TRACE
        /// 入力先に、下線付きの文字があるか。調査のときに、入力中の文字が無いときだけ、入力先に聞くために持つ。
        private var composing = false
    #endif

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
        super.activateServer(sender)
        #if YOSHINA_TRACE
            // 入力先が有効になったときにも聞く。key を打たなくても、入力先が返す値を記録できる。
            if let client = sender as? (any IMKTextInput) { Probe.ask(client, when: "activate") }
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
        #if YOSHINA_TRACE
            // 入力を始める key（空白のほかの、表示できる ASCII の文字）のときだけ聞く。
            // 矢印や backspace を押し続けたときに、key ごとに入力先に聞かないためである。
            let starts = event.characters?.unicodeScalars.first.map { (0x21...0x7e).contains($0.value) } ?? false
            if !composing, starts, event.modifierFlags.intersection([.command, .control]).isEmpty {
                Probe.ask(client, when: "key")
            }
        #endif
        let modifiers = UInt32(
            truncatingIfNeeded: event.modifierFlags.intersection(.deviceIndependentFlagsMask).rawValue)
        let characters = event.characters ?? ""
        // 入力を始める key のときは、入力先の app から cursor の左の文字を読んで、変換の本体に渡す。
        // 入力を始める key かどうかと、読んだ文字を直前の文に使うかは、変換の本体が決める。
        if characters.withCString({ yoshina_session_starts_input(session, event.keyCode, $0, modifiers) }) {
            let (app, left) = LeftText.read(client)
            let used = yoshina_context_set_left_text(Engine.context, app, left)
            Trace.log("left-text app=\(app) read=\(left == nil ? 0 : 1) used=\(used ? 1 : 0)")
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
        Trace.log("commit-composition \(name)")
        guard let client = sender as? (any IMKTextInput) else { return }
        apply(yoshina_session_commit(session, Engine.context), to: client)
    }

    /// 入力先が変わるときと、入力ソースが切り替わるときに、macOS が呼ぶ。
    /// 表示されている文字を確定する。確定した文字は、直前の文に入る。
    override func deactivateServer(_ sender: Any!) {
        Trace.log("deactivate \(name)")
        if let client = sender as? (any IMKTextInput) {
            apply(yoshina_session_commit(session, Engine.context), to: client)
        }
        CandidateWindow.shared.hide()
        super.deactivateServer(sender)
    }

    private func apply(_ response: YoshinaResponse, to client: any IMKTextInput) {
        let unspecified = NSRange(location: NSNotFound, length: NSNotFound)
        let commit = String(cString: response.commit)
        if !commit.isEmpty {
            client.insertText(commit, replacementRange: unspecified)
            Probe.didCommit(commit, to: client)
        }
        #if YOSHINA_TRACE
            composing = response.preedit.pointee != 0
        #endif
        updatePreedit(response, in: client)
        showCandidates(response, in: client)
        Trace.log(
            "applied commit=\(commit.utf16.count)"
                + " preedit=\(response.update_preedit ? "\(String(cString: response.preedit).utf16.count)" : "same")"
                + " cursor=\(response.cursor) segment=\(response.selected_start),\(response.selected_length)"
                + " candidates=\(response.candidates.pointee == 0 ? 0 : 1) after \(Probe.ranges(client))")
    }

    private func updatePreedit(_ response: YoshinaResponse, in client: any IMKTextInput) {
        let unspecified = NSRange(location: NSNotFound, length: NSNotFound)
        guard response.update_preedit else { return }
        let preedit = NSMutableAttributedString(string: String(cString: response.preedit))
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
            replacementRange: unspecified)
    }

    /// 候補の一覧を、選ばれている文節の下に表示する。入力中の予測の候補は、読みの下に表示する。候補が無いときは、一覧を消す。
    private func showCandidates(_ response: YoshinaResponse, in client: any IMKTextInput) {
        // 1 行が 1 つの候補で、説明がある候補は、表記と説明を tab で区切ってある。
        let candidates = String(cString: response.candidates).split(separator: "\n").map { line in
            let parts = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false)
            return Candidate(surface: String(parts[0]), description: parts.count > 1 ? String(parts[1]) : "")
        }
        guard !candidates.isEmpty else {
            CandidateWindow.shared.hide()
            return
        }
        var anchor = NSRect.zero
        client.attributes(forCharacterIndex: Int(response.selected_start), lineHeightRectangle: &anchor)
        if anchor == .zero {
            // 文字の位置を返さない app では、mouse の位置に表示する。
            anchor = NSRect(origin: NSEvent.mouseLocation, size: .zero)
        }
        // 入力中の予測の候補は、どれも選ばれていない。
        let selected = response.candidate < 0 ? nil : Int(response.candidate)
        CandidateWindow.shared.show(candidates: candidates, selected: selected, anchor: anchor)
    }

    private func setMark(_ style: Int, on text: NSMutableAttributedString, range: NSRange) {
        guard range.length > 0,
            let attributes = mark(forStyle: style, at: range) as? [NSAttributedString.Key: Any]
        else { return }
        text.setAttributes(attributes, range: range)
    }
}
