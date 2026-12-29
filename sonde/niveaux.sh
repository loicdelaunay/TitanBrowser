set -u; app="$(cd "$1" && pwd)"; out="$2"; mkdir -p "$out"; p="$(mktemp -d)"
echo '{"mcp_enabled": true, "mcp_port": 8135, "mcp_notice": false, "check_updates": false, "addons_auto_update": false, "background_prompt_done": true, "restore_session": false, "edge_dock_asked": true, "edge_prompt_done": true, "edge_to_edge": true, "edge_keep_dock": true}' > "$p/settings.json"
cat > $p/f.swift <<'SWIFT'
import AppKit
let w = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
for x in w { let b = x[kCGWindowBounds as String] as! [String: Double]; let l = x[kCGWindowLayer as String] as! Int
  if l < -1000 { continue }
  print("   ", l, x[kCGWindowOwnerName as String] as? String ?? "?", x[kCGWindowName as String] as? String ?? "", "\(Int(b["X"]!)),\(Int(b["Y"]!)) \(Int(b["Width"]!))x\(Int(b["Height"]!))", "a=\(x[kCGWindowAlpha as String] as? Double ?? -1)") }
SWIFT
swiftc $p/f.swift -o $p/f
cat > $p/k.swift <<'SWIFT'
import CoreGraphics
import Foundation
// k <code> <drapeaux> [bas|haut] ; m x y ; c x y
let a = CommandLine.arguments
func key(_ c: Int, _ f: UInt64, _ d: Bool) { let e = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(c), keyDown: d)!; e.flags = CGEventFlags(rawValue: f); e.post(tap: .cghidEventTap); usleep(40000) }
func mouse(_ t: CGEventType, _ x: Double, _ y: Double) { CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: CGPoint(x: x, y: y), mouseButton: .left)!.post(tap: .cghidEventTap); usleep(40000) }
switch a[1] {
case "k": key(Int(a[2])!, UInt64(a[3])!, true); key(Int(a[2])!, UInt64(a[3])!, false)
case "bas": key(Int(a[2])!, UInt64(a[3])!, true)
case "haut": key(Int(a[2])!, UInt64(a[3])!, false)
case "m": for d in stride(from: 12.0, through: 0, by: -3) { mouse(.mouseMoved, Double(a[2])! + d, Double(a[3])!) }
default: mouse(.mouseMoved, Double(a[2])!, Double(a[3])!); usleep(300000); mouse(.leftMouseDown, Double(a[2])!, Double(a[3])!); mouse(.leftMouseUp, Double(a[2])!, Double(a[3])!)
}
SWIFT
swiftc $p/k.swift -o $p/k
defaults write com.apple.dock magnification -bool true; defaults write com.apple.dock largesize -int 110; killall Dock; sleep 3
sw_vers -productVersion
echo "== avant TitanFox"; $p/f
open -n -a "$app" --stdout "$out/l.log" --stderr "$out/l.log" --env "TITANFOX_PROFILE_DIR=$p"; sleep 12
vue() { echo "== $1"; $p/f; screencapture -x "$out/$1.png"; }
$p/k m 500 300; sleep 1; vue base
$p/k m 512 745; sleep 1; $p/k m 516 745; sleep 1; vue dock-survol
$p/k m 512 690; sleep 1; vue dock-haut
$p/k m 500 300; sleep 1
$p/k k 49 1048576; sleep 2; vue spotlight
$p/k k 53 0; sleep 1; vue spotlight-ferme
$p/k bas 55 1048576; $p/k k 48 1048576; sleep 1; vue cmd-tab; $p/k k 53 1048576; $p/k haut 55 0; sleep 1
osascript -e 'display notification "Essai" with title "Essai"'; sleep 2; vue notification
$p/k k 23 1179648; sleep 3; vue capture; $p/k k 53 0; sleep 1
$p/k k 126 8650752; sleep 2; vue mission; $p/k k 53 0; sleep 2
$p/k c 925 740; sleep 2; vue pile; $p/k k 53 0; sleep 1
$p/k k 49 262144; sleep 2; vue ctrl-espace; $p/k k 53 0
vue fin; tail -5 "$out/l.log"
