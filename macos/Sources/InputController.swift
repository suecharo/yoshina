import Carbon.HIToolbox
import Cocoa
import InputMethodKit

/// 入力先 1 つぶんの、key の受け取りと表示。
///
/// macOS は、入力先ごとに 1 つ作る。key の動きは変換の本体が決める。
/// ここでは、key の値を変換の本体に渡し、返された文字を入力先に設定する。
@objc(YoshinaInputController)
final class YoshinaInputController: IMKInputController {
    private let session = yoshina_session_new()

    deinit {
        yoshina_session_free(session)
    }

    override func recognizedEvents(_ sender: Any!) -> Int {
        Int(NSEvent.EventTypeMask.keyDown.rawValue)
    }

    override func handle(_ event: NSEvent!, client sender: Any!) -> Bool {
        guard let event, event.type == .keyDown, let client = sender as? (any IMKTextInput) else {
            return false
        }
        let modifiers = event.modifierFlags.intersection(.deviceIndependentFlagsMask).rawValue
        let response = (event.characters ?? "").withCString { text in
            yoshina_session_handle_key(session, event.keyCode, text, UInt32(truncatingIfNeeded: modifiers))
        }
        apply(response, to: client)
        return response.handled
    }

    /// 入力先が変わるときと、入力ソースが切り替わるときに、macOS が呼ぶ。
    override func commitComposition(_ sender: Any!) {
        guard let client = sender as? (any IMKTextInput) else { return }
        apply(yoshina_session_commit(session), to: client)
    }

    override func deactivateServer(_ sender: Any!) {
        if let client = sender as? (any IMKTextInput) {
            apply(yoshina_session_commit(session), to: client)
        }
        super.deactivateServer(sender)
    }

    private func apply(_ response: YoshinaResponse, to client: any IMKTextInput) {
        let unspecified = NSRange(location: NSNotFound, length: NSNotFound)
        let commit = String(cString: response.commit)
        if !commit.isEmpty {
            client.insertText(commit, replacementRange: unspecified)
        }
        guard response.update_preedit else { return }
        let preedit = String(cString: response.preedit)
        // 下線の見た目は、macOS が入力中の文字に使う見た目にする。
        let attributes = mark(forStyle: kTSMHiliteConvertedText, at: NSRange(location: NSNotFound, length: 0))
            as? [NSAttributedString.Key: Any]
        client.setMarkedText(
            NSAttributedString(string: preedit, attributes: attributes),
            selectionRange: NSRange(location: Int(response.cursor), length: 0),
            replacementRange: unspecified)
    }
}
