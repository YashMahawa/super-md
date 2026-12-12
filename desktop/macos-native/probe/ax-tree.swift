// The accessibility tree of a running app, as VoiceOver's API (AXUIElement)
// sees it from outside the process: `swift ax-tree.swift <pid>`. Each line
// is an element's role, subrole, title, description and value, indented by
// depth. Needs the Accessibility permission (the probe's runner has it).
import ApplicationServices
import Foundation

guard CommandLine.arguments.count > 1, let pid = Int32(CommandLine.arguments[1]) else {
    print("usage: ax-tree <pid>"); exit(2)
}
print("trusted=\(AXIsProcessTrusted())")
let app = AXUIElementCreateApplication(pid)
var count = 0

func attribute(_ element: AXUIElement, _ name: String) -> AnyObject? {
    var value: AnyObject?
    return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
}

func text(_ value: AnyObject?) -> String? {
    guard let value = value else { return nil }
    if let string = value as? String { return string.isEmpty ? nil : String(string.prefix(100)).replacingOccurrences(of: "\n", with: " ") }
    if let number = value as? NSNumber { return number.stringValue }
    return nil
}

func walk(_ element: AXUIElement, _ depth: Int) {
    count += 1
    if count > 6000 || depth > 40 { return }
    var line = String(repeating: "  ", count: depth) + (text(attribute(element, kAXRoleAttribute)) ?? "?")
    for (label, name) in [("subrole", kAXSubroleAttribute), ("title", kAXTitleAttribute), ("description", kAXDescriptionAttribute), ("value", kAXValueAttribute), ("help", kAXHelpAttribute)] {
        if let value = text(attribute(element, name)) { line += " \(label)=\"\(value)\"" }
    }
    if let expanded = attribute(element, "AXExpanded") as? Bool { line += " expanded=\(expanded)" }
    if let focused = attribute(element, kAXFocusedAttribute) as? Bool, focused { line += " FOCUSED" }
    print(line)
    if let children = attribute(element, kAXChildrenAttribute) as? [AXUIElement] {
        for child in children { walk(child, depth + 1) }
    }
}

walk(app, 0)
