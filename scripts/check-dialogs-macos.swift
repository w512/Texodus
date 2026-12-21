// Exercise native sheets in a disposable process only. Requires Accessibility.
import AppKit

enum Failure: Error {
    case message(String)
}

func expect(_ condition: Bool, _ why: String) throws {
    if !condition { throw Failure.message(why) }
}

func attr(_ node: AXUIElement, _ key: String) -> AnyObject? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(node, key as CFString, &value)
    return value
}

func buttons(_ node: AXUIElement, depth: Int = 0) -> [String: AXUIElement] {
    guard depth < 9 else { return [:] }
    var result = [String: AXUIElement]()
    if attr(node, "AXRole") as? String == "AXButton",
       let title = attr(node, "AXTitle") as? String {
        result[title] = node
    }
    for child in attr(node, "AXChildren") as? [AXUIElement] ?? [] {
        result.merge(buttons(child, depth: depth + 1)) { current, _ in current }
    }
    return result
}

func waitFor(_ what: String, _ condition: () -> Bool) throws {
    for _ in 0..<100 {
        if condition() { return }
        Thread.sleep(forTimeInterval: 0.1)
    }
    throw Failure.message("Timed out waiting for \(what)")
}

func run() throws {
    try expect(AXIsProcessTrusted(), "Accessibility required")
    let fm = FileManager.default
    let root = fm.temporaryDirectory.appendingPathComponent("texodus-sheets-" + UUID().uuidString)
    try fm.createDirectory(at: root, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: root) }
    let file = root.appendingPathComponent("Тест.md")
    let profile = root.appendingPathComponent("profile")
    let session = profile.appendingPathComponent("session.json")
    let original = "# Тест 🌍\n"
    try original.write(to: file, atomically: true, encoding: .utf8)
    let app = Process()
    app.executableURL = URL(fileURLWithPath: "target/release/Texodus.app/Contents/MacOS/texodus-native")
    app.arguments = [file.path]
    var env = ProcessInfo.processInfo.environment
    env["TEXODUS_NATIVE_CONFIG_DIR"] = profile.path
    app.environment = env
    try app.run()
    defer {
        if app.isRunning { app.terminate(); app.waitUntilExit() }
    }
    let pid = app.processIdentifier
    let process = AXUIElementCreateApplication(pid)
    func current() -> String? { try? String(contentsOf: file, encoding: .utf8) }
    func key(_ code: CGKeyCode, text: String? = nil) throws {
        try expect(app.isRunning, "Test app exited")
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down)!
            if let text {
                let units = Array(text.utf16)
                event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            } else {
                event.flags = .maskCommand
            }
            event.postToPid(pid)
        }
        Thread.sleep(forTimeInterval: 0.65)
    }
    func press(_ name: String) throws {
        var seen = [String: AXUIElement]()
        for _ in 0..<50 {
            for window in attr(process, "AXWindows") as? [AXUIElement] ?? [] {
                seen = buttons(window)
                if let button = seen[name] {
                    try expect(AXUIElementPerformAction(button, kAXPressAction as CFString) == .success, name)
                    Thread.sleep(forTimeInterval: 1.2)
                    return
                }
            }
            Thread.sleep(forTimeInterval: 0.1)
        }
        throw Failure.message("Missing \(name), available buttons \(seen.keys)")
    }
    try waitFor("session") { fm.fileExists(atPath: session.path) }
    Thread.sleep(forTimeInterval: 1)
    try key(0, text: "a")
    try waitFor("file edit") {
        (try? String(contentsOf: session, encoding: .utf8))?.contains("\"draft\": [") == true
    }
    try key(13) // Cmd-W
    try press("Cancel")
    try expect(current() == original && app.isRunning, "Cancel altered disk")
    let external = "# External revision"
    try external.write(to: file, atomically: true, encoding: .utf8)
    Thread.sleep(forTimeInterval: 0.6)
    try key(1) // Cmd-S
    try press("Cancel")
    try expect(current() == external, "Cancelled conflict overwrote external text")
    try key(1)
    try press("Overwrite")
    try waitFor("confirmed conflict") { current() == "a" + original }
    print("External edit, Cancel and explicit Overwrite OK")
    try key(0, text: "a")
    try key(13)
    try press("Save")
    try waitFor("saved text") { current() == "aa" + original }
    print("Cancel retained changes and Save committed Unicode file OK")
    try waitFor("closed file") {
        guard let data = try? Data(contentsOf: session),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let paths = json["paths"] as? [String] else { return false }
        return paths.isEmpty
    }
    Thread.sleep(forTimeInterval: 0.6)
    try key(0, text: "b")
    try waitFor("unsaved untitled tab") {
        (try? String(contentsOf: session, encoding: .utf8))?.contains("\"draft\": [") == true
    }
    try key(13)
    try press("Don't Save")
    try expect(current() == "aa" + original, "Discard modified saved file")
    print("Don't Save OK")
    try key(0, text: "c")
    try waitFor("draft") {
        (try? String(contentsOf: session, encoding: .utf8))?.contains("\"draft\": [") == true
    }
    try key(12) // Cmd-Q
    try press("Cancel")
    try expect(app.isRunning, "Cancelled quit closed editor")
    try fm.removeItem(at: session)
    try fm.createDirectory(at: session, withIntermediateDirectories: false)
    try key(12)
    try press("Don't Save")
    try waitFor("retry") {
        (attr(process, "AXWindows") as? [AXUIElement] ?? []).contains { buttons($0)["Retry"] != nil }
    }
    try fm.removeItem(at: session)
    try press("Retry")
    try waitFor("quit") { !app.isRunning }
    let restored = try String(contentsOf: session, encoding: .utf8)
    try expect(!restored.contains("\"draft\": [") && app.terminationStatus == 0, "Session not committed")
    print("Quit cancellation, profile error, retry and clean exit OK")
}

do { try run() } catch { print(error); exit(1) }
