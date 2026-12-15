import CoreGraphics
import Foundation

let args = CommandLine.arguments
let windows = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String:Any]]
for window in windows where window["kCGWindowOwnerPID"] as? Int == Int(args[1])
    && window["kCGWindowLayer"] as? Int == 0 {
    guard let rect = window["kCGWindowBounds"] as? [String:Any],
          let width = rect["Width"] as? Int, let height = rect["Height"] as? Int,
          width == Int(args[2]), height == Int(args[3]) else { continue }
    print(window["kCGWindowNumber"]!)
    break
}
