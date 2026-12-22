// The on-screen windows (layer 0, larger than an icon) that the given process ids own, one line
// each; exits 1 when there is none. Owner and bounds need no screen-recording permission.
// scripts/macos-window-smoke.sh compiles and runs it.
import CoreGraphics
import Foundation

let pids = Set(CommandLine.arguments.dropFirst().compactMap { Int32($0) })
let windows = (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? []
var found = false
for window in windows {
    guard let owner = window[kCGWindowOwnerPID as String] as? Int32, pids.contains(owner),
          (window[kCGWindowLayer as String] as? Int) == 0,
          let bounds = window[kCGWindowBounds as String] as? [String: Any],
          let width = bounds["Width"] as? Double, let height = bounds["Height"] as? Double,
          width > 64, height > 64 else { continue }
    print("pid \(owner): \(Int(width))x\(Int(height)) at \(bounds["X"] ?? 0),\(bounds["Y"] ?? 0)")
    found = true
}
exit(found ? 0 : 1)
