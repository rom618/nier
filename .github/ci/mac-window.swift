// swift mac-window.swift CAPTURE.png: the windows of Nier as the window server lists them, then the text read on the capture.
import AppKit
import Vision

let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
for window in windows {
    guard let owner = window[kCGWindowOwnerName as String] as? String, owner.lowercased().hasPrefix("nier") else { continue }
    let bounds = window[kCGWindowBounds as String] as? [String: Any] ?? [:]
    let title = window[kCGWindowName as String] as? String ?? "(not given)"
    print("window: \(owner), title \(title), \(bounds["Width"] ?? "?")x\(bounds["Height"] ?? "?") at \(bounds["X"] ?? "?"),\(bounds["Y"] ?? "?")")
}

guard let image = NSImage(contentsOfFile: CommandLine.arguments[1])?.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    print("capture: unreadable")
    exit(1)
}
let request = VNRecognizeTextRequest()
try VNImageRequestHandler(cgImage: image).perform([request])
let lines = (request.results ?? []).compactMap { $0.topCandidates(1).first?.string }
print("capture: \(image.width)x\(image.height), text read: \(lines.prefix(40).joined(separator: " | "))")
