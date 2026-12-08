// Spike: can a WKWebView (what Tauri uses on macOS) receive *trusted* typing + Enter from the app,
// in window states the live helper will be in? Local test page only — no TikTok, no network.
//
//   swiftc -swift-version 5 -O main.swift -o typing-spike && ./typing-spike
//   env: SPIKE_STATES=hidden,offscreen  SPIKE_IDLE=120 (seconds in the state before typing)  SPIKE_DEBUG=1
//
// Methods
//   A  page JS: document.execCommand('insertText') + KeyboardEvent('keydown', Enter)
//   B  native:  WKWebView insertText:replacementRange: (NSTextInputClient) + NSEvent keyDown/keyUp (keyCode 36)
// States
//   offscreen    window ordered in, far off any screen, app not active
//   transparent  window ordered in, alpha 0, ignores mouse, app not active
//   behind       window ordered in on screen but not key (app not active)
//   hidden       orderOut (not on screen at all)
//   minimized    miniaturized to the Dock
//   key          on screen, app active, window key (what a person typing would have)

import AppKit
import WebKit

let page = """
<!doctype html><meta charset="utf-8">
<div id="box" contenteditable="true" style="width:420px;height:60px;border:1px solid #888"></div>
<script>
window.__log = []; window.__sent = [];
const box = document.getElementById('box');
for (const t of ['keydown', 'keypress', 'beforeinput', 'input', 'keyup']) {
  box.addEventListener(t, (e) => {
    __log.push({ t, trusted: e.isTrusted, it: e.inputType || '', key: e.key || '' });
    if (t === 'keydown' && e.key === 'Enter') {
      e.preventDefault();
      __sent.push({ text: box.innerText, trusted: e.isTrusted });
      box.innerText = '';
    }
  });
}
</script>
"""

let text = "ราคาเท่าไหร่คะ 🔥 ส่งฟรี ok"

typealias InsertFn = @convention(c) (AnyObject, Selector, Any, NSRange) -> Void

final class Spike: NSObject, WKNavigationDelegate {
    let window: NSWindow
    let web: WKWebView
    var loaded: CheckedContinuation<Void, Never>?

    override init() {
        window = NSWindow(contentRect: NSRect(x: 200, y: 200, width: 480, height: 160),
                          styleMask: [.titled, .closable, .miniaturizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        web = WKWebView(frame: window.contentView!.bounds, configuration: WKWebViewConfiguration())
        web.autoresizingMask = [.width, .height]
        super.init()
        window.contentView!.addSubview(web)
        web.navigationDelegate = self
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        loaded?.resume(); loaded = nil
    }

    func load() async {
        await withCheckedContinuation { c in
            loaded = c
            web.loadHTMLString(page, baseURL: URL(string: "https://spike.invalid/"))
        }
    }

    func js(_ s: String) async -> Any? {
        do { return try await web.evaluateJavaScript(s) } catch { return "JS error: \(error)" }
    }

    func pause(_ sec: Double) async { try? await Task.sleep(nanoseconds: UInt64(sec * 1e9)) }

    func reset() async {
        window.alphaValue = 1
        window.ignoresMouseEvents = false
        if window.isMiniaturized { window.deminiaturize(nil); await pause(0.8) }
        window.setFrameOrigin(NSPoint(x: 200, y: 200))
        window.orderOut(nil)
        _ = await js("__log=[];__sent=[];box.innerText='';")
    }

    func apply(_ state: String) async {
        switch state {
        case "offscreen":
            window.setFrameOrigin(NSPoint(x: -20000, y: -20000)); window.orderFrontRegardless()
        case "transparent":
            window.alphaValue = 0; window.ignoresMouseEvents = true; window.orderFrontRegardless()
        case "behind":
            window.orderFrontRegardless()
        case "hidden":
            window.orderOut(nil)
        case "minimized":
            window.orderFrontRegardless(); await pause(0.3); window.miniaturize(nil); await pause(1.0)
        case "key":
            NSApp.setActivationPolicy(.regular)
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
        default: break
        }
        await pause(0.4)
    }

    func typeA() async {
        let quoted = String(data: try! JSONSerialization.data(withJSONObject: [text], options: []), encoding: .utf8)!
        _ = await js("""
          box.focus();
          document.execCommand('insertText', false, \(quoted)[0]);
          box.dispatchEvent(new KeyboardEvent('keydown', {key: 'Enter', code: 'Enter', keyCode: 13, bubbles: true, cancelable: true}));
        """)
    }

    func typeB() async -> String {
        dbg("B: firstResponder"); window.makeFirstResponder(web)
        dbg("B: focus"); _ = await js("box.focus(); true")
        let sel = NSSelectorFromString("insertText:replacementRange:")
        guard web.responds(to: sel), let m = class_getInstanceMethod(type(of: web), sel) else {
            return "WKWebView has no insertText:replacementRange:"
        }
        let f = unsafeBitCast(method_getImplementation(m), to: InsertFn.self)
        dbg("B: insertText"); f(web, sel, text as NSString, NSRange(location: NSNotFound, length: 0)); dbg("B: inserted")
        await pause(0.15)
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            guard let ev = NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [],
                                            timestamp: ProcessInfo.processInfo.systemUptime,
                                            windowNumber: window.windowNumber, context: nil,
                                            characters: "\r", charactersIgnoringModifiers: "\r",
                                            isARepeat: false, keyCode: 36) else { return "NSEvent failed" }
            dbg("B: \(type == .keyDown ? "keyDown" : "keyUp")"); if type == .keyDown { web.keyDown(with: ev) } else { web.keyUp(with: ev) }
            await pause(0.05)
        }
        return ""
    }

    func result() async -> [String: Any] {
        let raw = await js("JSON.stringify({log: __log, sent: __sent, box: box.innerText})") as? String ?? "{}"
        return (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] ?? [:]
    }

    func run() async {
        dbg("loading"); await load(); dbg("loaded")
        let env = ProcessInfo.processInfo.environment
        let states = env["SPIKE_STATES"].map { $0.split(separator: ",").map(String.init) }
            ?? ["offscreen", "transparent", "behind", "hidden", "minimized", "key"]
        let idle = Double(env["SPIKE_IDLE"] ?? "0") ?? 0 // seconds to sit in the state before typing
        print("method | state       | text ok | beforeinput/input trusted | Enter trusted | sent | note")
        print("-------|-------------|---------|---------------------------|---------------|------|-----")
        for state in states {
            for method in ["A", "B"] {
                dbg("\(method) \(state): reset"); await reset()
                dbg("apply")
                await apply(state)
                if idle > 0 { await pause(idle) }
                var note = ""
                if method == "A" { await typeA() } else { note = await typeB() }
                dbg("typed"); await pause(0.6)
                let r = await result(); dbg("result")
                let log = r["log"] as? [[String: Any]] ?? []
                let sent = r["sent"] as? [[String: Any]] ?? []
                let inputs = log.filter { ["beforeinput", "input"].contains($0["t"] as? String ?? "") }
                let inputTrusted = inputs.isEmpty ? "none" : (inputs.allSatisfy { $0["trusted"] as? Bool == true } ? "yes" : "NO")
                let enters = log.filter { $0["t"] as? String == "keydown" && $0["key"] as? String == "Enter" }
                let enterTrusted = enters.isEmpty ? "none" : (enters.allSatisfy { $0["trusted"] as? Bool == true } ? "yes" : "NO")
                let got = (sent.first?["text"] as? String) ?? (r["box"] as? String ?? "")
                let textOK = got.trimmingCharacters(in: .whitespacesAndNewlines) == text ? "yes" : "NO (\(got.prefix(30)))"
                let sentOK = sent.contains { $0["trusted"] as? Bool == true } ? "yes" : "no"
                func pad(_ s: String, _ n: Int) -> String { s + String(repeating: " ", count: max(0, n - s.count)) }
                print("\(pad(method, 6)) | \(pad(state, 11)) | \(pad(textOK, 7)) | \(pad(inputTrusted, 25)) | \(pad(enterTrusted, 13)) | \(pad(sentOK, 4)) | \(note)")
            }
        }
        window.close()
        NSApp.terminate(nil)
    }
}

setvbuf(stdout, nil, _IONBF, 0)
func dbg(_ s: String) { if ProcessInfo.processInfo.environment["SPIKE_DEBUG"] != nil { FileHandle.standardError.write(("· " + s + "\n").data(using: .utf8)!) } }
let app = NSApplication.shared
app.setActivationPolicy(.accessory) // no Dock icon, doesn't take focus until the "key" state
let spike = Spike()
Task { @MainActor in await spike.run() }
app.run()
