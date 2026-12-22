// Quit a disposable instance the way the Dock and logout do. Requires Accessibility.
// Usage: swift scripts/check-termination-macos.swift [path to texodus-native]
import AppKit
import CryptoKit

enum Failure: Error {
    case message(String)
}

func expect(_ condition: Bool, _ why: String) throws {
    if !condition { throw Failure.message(why) }
}

func waitFor(_ what: String, _ condition: () -> Bool) throws {
    for _ in 0..<100 {
        if condition() { return }
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
    }
    throw Failure.message("Timed out waiting for \(what)")
}

func attr(_ node: AXUIElement, _ key: String) -> AnyObject? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(node, key as CFString, &value)
    return value
}

func button(_ node: AXUIElement, _ title: String, depth: Int = 0) -> AXUIElement? {
    if attr(node, "AXRole") as? String == "AXButton", attr(node, "AXTitle") as? String == title {
        return node
    }
    guard depth < 9 else { return nil }
    for child in attr(node, "AXChildren") as? [AXUIElement] ?? [] {
        if let found = button(child, title, depth: depth + 1) { return found }
    }
    return nil
}

let binary = CommandLine.arguments.dropFirst().first
    ?? "target/release/Texodus.app/Contents/MacOS/texodus-native"

/// Run the editor with an optional unsaved draft in its session.
func with(draft: String?, _ body: (Process, URL) throws -> Void) throws {
    let fm = FileManager.default
    let profile = fm.temporaryDirectory.appendingPathComponent("texodus-quit-" + UUID().uuidString)
    let recovery = profile.appendingPathComponent("recovery")
    try fm.createDirectory(at: recovery, withIntermediateDirectories: true)
    defer { try? fm.removeItem(at: profile) }
    let session = profile.appendingPathComponent("session.json")
    if let draft {
        let hash = Array(SHA256.hash(data: Data(draft.utf8)))
        let name = hash.map { String(format: "%02x", $0) }.joined()
        try draft.write(to: recovery.appendingPathComponent(name), atomically: true, encoding: .utf8)
        let position: [String: Any] = ["selection": ["start": 0, "end": 0], "x": 0, "y": 0,
                                       "block": 0, "offset": 0]
        let tab: [String: Any] = ["disk": NSNull(), "draft": hash.map(Int.init),
                                  "saved": Array(SHA256.hash(data: Data())).map(Int.init),
                                  "active": true, "pinned": false, "position": position]
        try JSONSerialization.data(withJSONObject: ["paths": [], "tabs": [tab]]).write(to: session)
    }
    let app = Process()
    app.executableURL = URL(fileURLWithPath: binary)
    var env = ProcessInfo.processInfo.environment
    env["TEXODUS_NATIVE_CONFIG_DIR"] = profile.path
    app.environment = env
    try app.run()
    defer {
        if app.isRunning { app.terminate(); app.waitUntilExit() }
    }
    try waitFor("window") {
        !(attr(AXUIElementCreateApplication(app.processIdentifier), "AXWindows")
            as? [AXUIElement] ?? []).isEmpty
    }
    RunLoop.current.run(until: Date(timeIntervalSinceNow: 2))
    try body(app, session)
}

func quit(_ app: Process) throws {
    guard let running = NSRunningApplication(processIdentifier: app.processIdentifier) else {
        throw Failure.message("Test app exited")
    }
    try expect(running.terminate(), "Quit event was not sent")
}

func press(_ app: Process, _ title: String) throws {
    let node = AXUIElementCreateApplication(app.processIdentifier)
    var found: AXUIElement?
    try waitFor("button \(title)") {
        for window in attr(node, "AXWindows") as? [AXUIElement] ?? [] where found == nil {
            found = button(window, title)
        }
        return found != nil || !app.isRunning
    }
    guard let found else { throw Failure.message("App quit without asking about unsaved text") }
    try expect(AXUIElementPerformAction(found, kAXPressAction as CFString) == .success, title)
}

func run() throws {
    try expect(AXIsProcessTrusted(), "Accessibility required")
    try with(draft: nil) { app, session in
        try quit(app)
        try waitFor("clean quit") { !app.isRunning }
        try expect(app.terminationStatus == 0, "Quit failed")
        print("System quit without unsaved text OK")
    }
    try with(draft: "unsaved") { app, session in
        func hasDraft() -> Bool {
            (try? String(contentsOf: session, encoding: .utf8))?.contains("\"draft\": [") == true
        }
        try waitFor("restored draft") { hasDraft() }
        try quit(app)
        try press(app, "Cancel")
        RunLoop.current.run(until: Date(timeIntervalSinceNow: 1.5))
        try expect(app.isRunning && hasDraft(), "Cancel did not keep the editor and draft")
        print("Cancelled system quit keeps the draft OK")
        try quit(app)
        try press(app, "Don't Save")
        try waitFor("quit after the prompt") { !app.isRunning }
        try expect(app.terminationStatus == 0 && !hasDraft(), "Session not committed")
        print("System quit after Don't Save OK")
    }
}

do { try run() } catch { print(error); exit(1) }
