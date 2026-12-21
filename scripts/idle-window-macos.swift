import AppKit
import Foundation

let args = CommandLine.arguments
let pid = pid_t(Int32(args.count > 2 ? args[2] : "0") ?? 0)
let app = pid > 0
    ? NSRunningApplication(processIdentifier: pid)
    : NSWorkspace.shared.frontmostApplication
guard let app = app else { exit(1) }

if args.count > 1 {
    switch args[1] {
    case "activate": app.activate(options: [])
    case "hide": app.hide()
    case "unhide": app.unhide()
    default: break
    }
}
let result: [String: Any] = [
    "pid": app.processIdentifier,
    "active": app.isActive,
    "hidden": app.isHidden,
    "name": app.localizedName ?? "",
]
let data = try! JSONSerialization.data(withJSONObject: result, options: [.sortedKeys])
print(String(data: data, encoding: .utf8)!)
