import Carbon
import Cocoa
import InputMethodKit

// yoshina の process の入口。macOS が、入力ソースが使われるときに起動する。
// `--register` を付けて起動されたときは、この bundle を入力ソースとして macOS に登録して終わる。

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data("yoshina: \(message)\n".utf8))
    exit(1)
}

/// この bundle を、入力ソースとして macOS に登録する。
/// 登録すると、macOS に login し直さなくても、置いたばかりの bundle を入力ソースとして扱える。
func registerInputSource() {
    let status = TISRegisterInputSource(Bundle.main.bundleURL as CFURL)
    if status != noErr {
        fail("入力ソースを登録できない (\(status))")
    }
}

if CommandLine.arguments.contains("--register") {
    registerInputSource()
    exit(0)
}

let connectionName = Bundle.main.object(forInfoDictionaryKey: "InputMethodConnectionName") as? String
guard let server = IMKServer(name: connectionName, bundleIdentifier: Bundle.main.bundleIdentifier) else {
    NSLog("yoshina: IMKServer を作れない")
    exit(1)
}
// IMKServer は、process が動いている間、保持する。
_ = server
// model と、学習の data は、最初の key を待たずに、起動のときに読み込む。
_ = Engine.model
_ = Engine.context
FrontApp.observe()
Shutdown.observe()
NSApplication.shared.run()
