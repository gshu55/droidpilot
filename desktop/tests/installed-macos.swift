import AppKit
import CoreGraphics

// Launch the extracted app through the same service Finder uses.
let bundle = URL(fileURLWithPath: CommandLine.arguments[1])
let app = try NSWorkspace.shared.launchApplication(at: bundle, options: [.newInstance], configuration: [:])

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
let opened = hasWindow(for: app.processIdentifier)
app.terminate()
if !opened { fatalError("The packaged app did not open its device manager window") }
