import CoreGraphics
import Foundation

let windows = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String:Any]]
for window in windows where window["kCGWindowOwnerPID"] as? Int == Int(CommandLine.arguments[1])
    && window["kCGWindowLayer"] as? Int == 0 {
    print(window["kCGWindowNumber"]!)
    break
}
