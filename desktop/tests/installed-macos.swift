import AppKit
import CoreGraphics

// Launch the extracted app through the same service Finder uses.
let bundle = URL(fileURLWithPath: CommandLine.arguments[1])
let app = try NSWorkspace.shared.launchApplication(at: bundle, options: [.newInstance], configuration: [:])
defer { app.terminate() }

func hasWindow(for pid: pid_t) -> Bool {
    let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
    guard let windows = list as? [[String: Any]] else { return false }
    return windows.contains { window in
        guard window[kCGWindowOwnerPID as String] as? pid_t == pid,
              window[kCGWindowLayer as String] as? Int == 0,
              let bounds = window[kCGWindowBounds as String] as? [String: Double],
              let width = bounds["Width"], let height = bounds["Height"] else { return false }
        return width > 200 && height > 200
    }
}

let deadline = Date().addingTimeInterval(30)
while !app.isTerminated && Date() < deadline && !hasWindow(for: app.processIdentifier) {
    RunLoop.current.run(until: Date().addingTimeInterval(0.2))
}
if !hasWindow(for: app.processIdentifier) {
    fatalError("The packaged app did not open its device manager window")
}
app.hide()
let hiddenDeadline = Date().addingTimeInterval(10)
while hasWindow(for: app.processIdentifier) && Date() < hiddenDeadline {
    RunLoop.current.run(until: Date().addingTimeInterval(0.1))
}
if hasWindow(for: app.processIdentifier) { fatalError("The application did not hide") }

// Start the actual executable again, so Launch Services cannot mask a second process.
let second = Process()
second.executableURL = bundle.appendingPathComponent("Contents/MacOS/droidpilot-desktop")
try second.run()
let reopenDeadline = Date().addingTimeInterval(15)
while Date() < reopenDeadline &&
      (second.isRunning || !hasWindow(for: app.processIdentifier)) {
    RunLoop.current.run(until: Date().addingTimeInterval(0.1))
}
if second.isRunning {
    second.terminate()
    fatalError("The repeated launch created another long-lived application process")
}
if second.terminationStatus != 0 || app.isTerminated || !hasWindow(for: app.processIdentifier) {
    fatalError("The repeated launch did not reveal the original device manager")
}
print("Repeated launch exited and restored the original macOS manager window")
