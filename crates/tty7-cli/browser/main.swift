// nvkv-browser: вкладки WebKit для агента. Окна за экраном, фокус и курсор пользователя не трогаются,
// страница получает настоящие события. Команды приходят по сокету, по одной на соединение.
import AppKit
import JavaScriptCore
import Vision
import WebKit

@discardableResult func onMain<T>(_ f: @escaping () -> T) -> T { Thread.isMainThread ? f() : DispatchQueue.main.sync(execute: f) }
struct Fail: Error { let s: String; init(_ s: String) { self.s = s } }
func json(_ v: Any) -> String {
  guard let d = try? JSONSerialization.data(withJSONObject: v, options: [.fragmentsAllowed]) else { return "null" }
  return String(decoding: d, as: UTF8.self)
}
func parse(_ s: String) -> Any? { try? JSONSerialization.jsonObject(with: Data(s.utf8), options: [.fragmentsAllowed]) }

// Секреты живут только в памяти, печатаются только на своём домене, из вывода вырезаются.
struct Secret { let value: String; let domain: String }
var secrets: [String: Secret] = [:]
var screenDir: String?
let safariVersion = (Bundle(path: "/Applications/Safari.app")?.infoDictionary?["CFBundleShortVersionString"] as? String ?? "26.0").split(separator: ".").prefix(2).joined(separator: ".")
let lock = NSLock()
func redact(_ s: String) -> String {
  lock.lock(); defer { lock.unlock() }
  return secrets.reduce(s) { $1.value.value.count < 4 ? $0 : $0.replacingOccurrences(of: $1.value.value, with: "<secret:\($1.key)>") }
}
func hostMatches(_ host: String, _ domain: String) -> Bool { host == domain || host.hasSuffix("." + domain) }

/// Страница должна считать окно активным, хотя фокус остаётся у пользователя.
final class Window: NSWindow {
  var quiet = true
  override var isKeyWindow: Bool { quiet || super.isKeyWindow }
  override var isMainWindow: Bool { quiet || super.isMainWindow }
  override var canBecomeKey: Bool { !quiet }
  override func constrainFrameRect(_ r: NSRect, to s: NSScreen?) -> NSRect { quiet ? r : super.constrainFrameRect(r, to: s) }
}

/// Курсор агента: у каждой вкладки своего цвета.
final class Cursor: NSView {
  let shape = CAShapeLayer(), ring = CAShapeLayer()
  init(hue: CGFloat) {
    super.init(frame: .zero)
    wantsLayer = true
    let c = NSColor(hue: hue, saturation: 0.75, brightness: 0.95, alpha: 1)
    let p = CGMutablePath()
    p.addLines(between: [.init(x: 0, y: 0), .init(x: 4.5, y: -16), .init(x: 8, y: -9.5), .init(x: 15, y: -8)]); p.closeSubpath()
    shape.path = p; shape.fillColor = c.cgColor; shape.strokeColor = .white; shape.lineWidth = 1.5; shape.lineJoin = .round
    shape.shadowOpacity = 0.3; shape.shadowRadius = 3; shape.shadowOffset = .init(width: 0, height: -1)
    ring.path = CGPath(ellipseIn: .init(x: -12, y: -12, width: 24, height: 24), transform: nil)
    ring.fillColor = nil; ring.strokeColor = c.cgColor; ring.lineWidth = 2; ring.opacity = 0
    shape.isHidden = true
    layer?.addSublayer(ring); layer?.addSublayer(shape)
  }
  required init?(coder: NSCoder) { nil }
  override func hitTest(_ p: NSPoint) -> NSView? { nil }
  func go(_ p: NSPoint, click: Bool) {
    CATransaction.begin()
    if shape.isHidden {
      CATransaction.setDisableActions(true); shape.position = .init(x: bounds.midX, y: bounds.midY); shape.isHidden = false
      CATransaction.commit(); CATransaction.flush(); CATransaction.begin()
    }
    CATransaction.setAnimationDuration(NSWorkspace.shared.accessibilityDisplayShouldReduceMotion ? 0 : 0.45)
    CATransaction.setAnimationTimingFunction(.init(controlPoints: 0.2, 0.8, 0.2, 1))
    shape.position = p; ring.position = p
    CATransaction.commit()
    guard click else { return }
    let s = CABasicAnimation(keyPath: "transform.scale"); s.fromValue = 0.4; s.toValue = 1.5
    let o = CABasicAnimation(keyPath: "opacity"); o.fromValue = 0.8; o.toValue = 0
    let g = CAAnimationGroup(); g.animations = [s, o]; g.duration = 0.45; ring.add(g, forKey: "click")
  }
}

let world: WKContentWorld = {
  // Закрытые shadow root видны только нашему миру.
  if let c = NSClassFromString("_WKContentWorldConfiguration") as? NSObject.Type {
    let conf = c.init()
    conf.setValue("nvkv", forKey: "name")
    for k in ["allowAccessToClosedShadowRoots", "openClosedShadowRootsEnabled"] where conf.responds(to: NSSelectorFromString("set" + k.prefix(1).uppercased() + k.dropFirst() + ":")) { conf.setValue(true, forKey: k) }
    let sel = NSSelectorFromString("_worldWithConfiguration:")
    if WKContentWorld.responds(to: sel), let w = WKContentWorld.perform(sel, with: conf)?.takeUnretainedValue() as? WKContentWorld { return w }
  }
  return WKContentWorld.world(name: "nvkv")
}()

// В каждом фрейме: сообщает о себе и переводит точку фрейма в точку окна через postMessage родителю.
let FRAME = """
(function(){ var H = webkit.messageHandlers.nvkv; H.postMessage({k:'hello'});
  window.__nvkvUp = function(id,x,y){ if (window === window.top) H.postMessage({k:'at',id:id,x:x,y:y}); else window.parent.postMessage({__nvkvAt:id,x:x,y:y},'*'); };
  window.addEventListener('message', function(e){ var d = e.data; if (!d || !d.__nvkvAt) return; e.stopImmediatePropagation();
    var l = document.querySelectorAll('iframe,frame'); for (var i=0;i<l.length;i++) if (l[i].contentWindow === e.source) { var r = l[i].getBoundingClientRect(); window.__nvkvUp(d.__nvkvAt, d.x + r.left + l[i].clientLeft, d.y + r.top + l[i].clientTop); return; } }, true);
})();
"""
let CONSOLE = """
(function(){ var H = webkit.messageHandlers.nvkvlog; ['log','info','warn','error'].forEach(function(k){ var o = console[k]; console[k] = function(){ try { H.postMessage(k + ': ' + Array.prototype.map.call(arguments, function(a){ try { return typeof a === 'string' ? a : JSON.stringify(a) } catch(e) { return String(a) } }).join(' ').slice(0,300)) } catch(e) {} return o.apply(console, arguments); }; });
  addEventListener('error', function(e){ H.postMessage('error: ' + e.message) }); addEventListener('unhandledrejection', function(e){ H.postMessage('error: promise ' + e.reason) }); })();
"""

final class Tab: NSObject, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler, WKDownloadDelegate, NSWindowDelegate {
  let id: Int, web: WKWebView, window: Window, cursor: Cursor
  var frames: [WKFrameInfo] = [], points: [String: NSPoint] = [:]
  var log: [String] = [], dialogs: [String] = [], downloads: [String] = [], files: [URL] = []
  var answer: (ok: Bool, text: String?) = (true, nil)
  var only: [String] = [], failed: String?, record: (dir: URL, n: Int)?, navs = 0
  var calm = -1  // переход, чей хвост (картинки, реклама) больше не ждём
  var committed = false  // показан уже новый документ, а не прежний
  var busy = false  // переход решён, но ещё не закончен: isLoading это замечает с опозданием
  let ops = NSLock()  // действия в одной вкладке идут по очереди

  init(id: Int, conf: WKWebViewConfiguration?, isolated: Bool) {
    self.id = id
    let c = conf ?? WKWebViewConfiguration()
    if conf == nil {
      c.websiteDataStore = isolated ? .nonPersistent() : .default()
      c.preferences.javaScriptCanOpenWindowsAutomatically = true
    }
    // Как у Safari: без этого хвоста сайты видят встроенный WebView и порой отдают урезанную страницу.
    c.applicationNameForUserAgent = "Version/\(safariVersion) Safari/605.1.15"
    c.userContentController = WKUserContentController()
    c.userContentController.addUserScript(.init(source: FRAME, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: world))
    c.userContentController.addUserScript(.init(source: CONSOLE, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page))
    let rect = NSRect(x: 0, y: 0, width: 1280, height: 860)
    web = WKWebView(frame: rect, configuration: c)
    web.customUserAgent = nil
    web.setValue(false, forKey: "windowOcclusionDetectionEnabled")  // рисуется и за экраном
    web.autoresizingMask = [.width, .height]
    window = Window(contentRect: rect, styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
    cursor = Cursor(hue: CGFloat((id * 137) % 360) / 360)
    super.init()
    c.userContentController.add(self, contentWorld: world, name: "nvkv")
    c.userContentController.add(self, contentWorld: .page, name: "nvkvlog")
    web.navigationDelegate = self; web.uiDelegate = self
    let box = NSView(frame: rect); box.addSubview(web)
    cursor.frame = rect; cursor.autoresizingMask = [.width, .height]; box.addSubview(cursor)
    window.acceptsMouseMovedEvents = true
    window.contentView = box; window.isReleasedWhenClosed = false; window.delegate = self
    window.animationBehavior = .none; window.tabbingIdentifier = "nvkv"; window.tabbingMode = .disallowed
    hide()
  }
  func hide() {
    window.quiet = true
    window.collectionBehavior = [.stationary, .ignoresCycle, .transient]
    window.ignoresMouseEvents = true
    window.setFrameOrigin(.init(x: -30000, y: -30000))
    window.orderBack(nil)
    window.makeFirstResponder(web)
  }
  func show() {
    window.quiet = false
    window.collectionBehavior = []
    window.ignoresMouseEvents = false
    window.center(); window.orderFrontRegardless()
  }
  func windowShouldClose(_ w: NSWindow) -> Bool { hide(); return false }
  func windowDidResize(_ n: Notification) { web.frame = window.contentView!.bounds }

  func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage) {
    if m.name == "nvkvlog" { log.append("\(m.body)"); if log.count > 200 { log.removeFirst(50) }; return }
    guard let b = m.body as? [String: Any] else { return }
    if b["k"] as? String == "hello", !m.frameInfo.isMainFrame { frames.append(m.frameInfo); if frames.count > 60 { frames.removeFirst(20) } }
    if b["k"] as? String == "at", m.frameInfo.isMainFrame, let i = b["id"] as? String, let x = b["x"] as? Double, let y = b["y"] as? Double { points[i] = .init(x: x, y: y) }
  }
  func webView(_ w: WKWebView, decidePolicyFor a: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
    if !only.isEmpty, let h = a.request.url?.host, !only.contains(where: { hostMatches(h, $0) }) { failed = "домен не разрешён: \(h)"; return decisionHandler(.cancel) }
    if a.shouldPerformDownload { return decisionHandler(.download) }
    let s = a.request.url?.scheme ?? ""
    if !["http", "https", "about", "data", "blob", "file", "javascript"].contains(s) { failed = "схема не открывается: \(s)"; return decisionHandler(.cancel) }
    let bare = { (u: URL?) in u?.absoluteString.components(separatedBy: "#")[0] }
    let jump = a.request.url?.fragment != nil && bare(a.request.url) == bare(w.url)
    if a.targetFrame?.isMainFrame == true, !jump { busy = true }
    decisionHandler(.allow)
  }
  func webView(_ w: WKWebView, decidePolicyFor r: WKNavigationResponse, decisionHandler: @escaping (WKNavigationResponsePolicy) -> Void) { if !r.canShowMIMEType, r.isForMainFrame { busy = false }; decisionHandler(r.canShowMIMEType ? .allow : .download) }
  func webView(_ w: WKWebView, navigationAction: WKNavigationAction, didBecome d: WKDownload) { d.delegate = self }
  func webView(_ w: WKWebView, navigationResponse: WKNavigationResponse, didBecome d: WKDownload) { d.delegate = self }
  func download(_ d: WKDownload, decideDestinationUsing r: URLResponse, suggestedFilename n: String, completionHandler: @escaping (URL?) -> Void) {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("nvkv-" + UUID().uuidString)
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let to = dir.appendingPathComponent((n as NSString).lastPathComponent); paths[ObjectIdentifier(d)] = to.path; completionHandler(to)
  }
  var paths: [ObjectIdentifier: String] = [:]
  func downloadDidFinish(_ d: WKDownload) { downloads.append(paths[ObjectIdentifier(d)] ?? "?") }
  func download(_ d: WKDownload, didFailWithError e: Error, resumeData: Data?) { downloads.append("ошибка: " + e.localizedDescription) }
  func webView(_ w: WKWebView, didStartProvisionalNavigation n: WKNavigation!) { failed = nil; navs += 1 }
  func webView(_ w: WKWebView, didCommit n: WKNavigation!) { committed = true; frames = []; window.title = w.url?.host ?? "nvkv" }
  func webView(_ w: WKWebView, didFinish n: WKNavigation!) { busy = false }
  func webView(_ w: WKWebView, didFail n: WKNavigation!, withError e: Error) { fail(e) }
  func webView(_ w: WKWebView, didFailProvisionalNavigation n: WKNavigation!, withError e: Error) { fail(e) }
  func fail(_ e: Error) { let n = e as NSError; if n.code != NSURLErrorCancelled { busy = false }; if n.code != NSURLErrorCancelled && n.code != 102 { failed = e.localizedDescription } }
  func webViewWebContentProcessDidTerminate(_ w: WKWebView) { failed = "страница упала"; w.reload() }
  func webView(_ w: WKWebView, createWebViewWith c: WKWebViewConfiguration, for a: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? { let t = newTab(c, false); t.only = only; if !window.quiet { t.show() }; return t.web }  // окно входа из видимой вкладки человек должен увидеть
  func webViewDidClose(_ w: WKWebView) { closeTab(self) }
  func webView(_ w: WKWebView, runJavaScriptAlertPanelWithMessage m: String, initiatedByFrame f: WKFrameInfo, completionHandler: @escaping () -> Void) { dialogs.append("alert: " + m); completionHandler() }
  func webView(_ w: WKWebView, runJavaScriptConfirmPanelWithMessage m: String, initiatedByFrame f: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) { dialogs.append("confirm: " + m); completionHandler(answer.ok) }
  func webView(_ w: WKWebView, runJavaScriptTextInputPanelWithPrompt m: String, defaultText d: String?, initiatedByFrame f: WKFrameInfo, completionHandler: @escaping (String?) -> Void) { dialogs.append("prompt: " + m); completionHandler(answer.ok ? answer.text ?? d : nil) }
  func webView(_ w: WKWebView, runOpenPanelWith p: WKOpenPanelParameters, initiatedByFrame f: WKFrameInfo, completionHandler: @escaping ([URL]?) -> Void) { completionHandler(files.isEmpty ? nil : files); files = [] }
  func webView(_ w: WKWebView, requestMediaCapturePermissionFor o: WKSecurityOrigin, initiatedByFrame f: WKFrameInfo, type: WKMediaCaptureType, decisionHandler: @escaping (WKPermissionDecision) -> Void) { decisionHandler(.deny) }

  // Вызовы ниже идут с рабочей нити.
  func eval(_ code: String, in frame: WKFrameInfo? = nil, page: Bool = false, _ s: Double = 10) throws -> Any? {
    let sem = DispatchSemaphore(value: 0)
    var out: Result<Any, Error>?
    DispatchQueue.main.async { self.web.evaluateJavaScript(code, in: frame, in: page ? .page : world) { out = $0; sem.signal() } }
    if sem.wait(timeout: .now() + s) == .timedOut { throw Fail("страница не ответила") }
    switch out! {
    case .success(let v): return v is NSNull ? nil : v
    case .failure(let e):
      let n = e as NSError
      throw Fail((n.userInfo["WKJavaScriptExceptionMessage"] as? String) ?? n.localizedDescription)
    }
  }
  /// js: обещание дожидаемся. Не выражение или не тело функции не проходит разбор и до запуска не доходит.
  func evalAwait(_ code: String) throws -> Any? {
    if code.range(of: "await|async|fetch\\(|Promise|\\.then\\(", options: .regularExpression) != nil {
      for body in ["return await (\n" + code + "\n)", code] {
        let sem = DispatchSemaphore(value: 0)
        var out: Result<Any, Error>?
        DispatchQueue.main.async { self.web.callAsyncJavaScript(body, arguments: [:], in: nil, in: .page) { out = $0; sem.signal() } }
        if sem.wait(timeout: .now() + 15) == .timedOut { throw Fail("обещание не выполнилось за 15 с") }
        switch out! {
        case .success(let v): return v is NSNull ? nil : v
        case .failure(let e):
          let m = ((e as NSError).userInfo["WKJavaScriptExceptionMessage"] as? String) ?? e.localizedDescription
          if !m.hasPrefix("SyntaxError") || m.contains("JSON") { throw Fail(m.contains("unsupported type") ? "такое значение не передать, верни строку, число или JSON.stringify(...)" : m) }
        }
      }
    }
    do { return try eval(code, page: true) } catch let e as Fail where e.s.contains("unsupported type") { throw Fail("такое значение не передать, верни строку, число или JSON.stringify(...)") }
  }
  func call(_ src: String, _ args: [Any], in frame: WKFrameInfo? = nil) throws -> String {
    let fn = "__nvkvP\(src.utf8.count)", a = "(" + args.map { json($0) }.joined(separator: ",") + ")"
    var r = try eval("window.\(fn)?\(fn)\(a):'__nvkv0'", in: frame)
    if r as? String == "__nvkv0" { r = try eval("(window.\(fn)=\(src))\(a)", in: frame) }
    guard let s = r as? String else { throw Fail("страница не ответила") }
    if s.hasPrefix("ERR: ") { throw Fail(String(s.dropFirst(5))) }
    return s
  }
  /// Фреймы, куда из главного не дотянуться: чужой сайт или песочница.
  func foreign() -> [WKFrameInfo] {
    onMain { self.frames }.filter { (try? eval("(function(){try{return window.parent.document?0:1}catch(e){return 1}})()", in: $0, 1)) as? Int == 1 }
  }
  func until(_ s: Double, _ step: Double = 0.01, _ f: () -> Bool) -> Bool {
    let end = Date().addingTimeInterval(s)
    while Date() < end { if f() { return true }; Thread.sleep(forTimeInterval: step) }
    return f()
  }
  func loaded(_ s: Double = 15, early: Bool = false) throws {
    var idle: Date?, ready: Date?, asked = Date.distantPast
    let done = { () -> Bool in
      let (load, busy, failed) = onMain { (self.web.isLoading, self.busy, self.failed != nil) }
      if failed || !load && !busy { return true }
      if load {
        idle = nil
        // Новая страница разобрана и 0,25 с жива: картинки и рекламу не ждём.
        guard early, onMain({ self.committed }) else { return false }
        if let r = ready { guard Date().timeIntervalSince(r) > 0.25 else { return false }; onMain { self.calm = self.navs }; return true }
        if Date().timeIntervalSince(asked) > 0.04 {
          asked = Date()
          if (try? self.eval("document.readyState !== 'loading' && !!document.body && document.body.innerText.length > 200", 1)) as? Bool ?? false { ready = Date() }
        }
        return false
      }
      // Решено, но не началось и не кончилось: переход отменила сама страница.
      idle = idle ?? Date()
      return Date().timeIntervalSince(idle!) > 2
    }
    defer { onMain { self.busy = false } }
    // Страница готова, а реклама ещё тянется: работать уже можно.
    if !until(s, 0.01, done), !((try? eval("document.readyState !== 'loading' && !!document.body && document.body.innerText.length > 50")) as? Bool ?? false) { throw Fail("не загрузилось за \(Int(s)) с") }
    if let f = onMain({ self.failed }) { onMain { self.failed = nil }; throw Fail(f) }
  }
  func quiet(_ src: String, _ s: Double = 3) { _ = until(s, 0.03) { (try? self.call(src, ["quiet"])) == "1" } }
  /// Команда странице. Адрес f2/5 ведёт в чужой фрейм; если в главном не нашлось, ищем в остальных.
  func ask(_ src: String, _ op: String, _ q: String, _ b: Any) throws -> (String, WKFrameInfo?) {
    let m = q.split(separator: "/", maxSplits: 1)
    if m.count == 2, m[0].hasPrefix("f"), let n = Int(m[0].dropFirst()) {
      let f = foreign(); guard n >= 1, n <= f.count else { throw Fail("фрейма \(m[0]) нет, нужен snap") }
      return (try call(src, [op, String(m[1]), b], in: f[n - 1]), f[n - 1])
    }
    do { return (try call(src, [op, q, b]), nil) } catch let e as Fail {
      guard e.s.hasPrefix("не нашёл") else { throw e }
      for f in foreign() { do { return (try call(src, [op, q, b], in: f), f) } catch let x as Fail { if !x.s.hasPrefix("не нашёл") { throw x } } }
      throw e
    }
  }
  struct Spot { let at: NSPoint; let frame: WKFrameInfo?; let kind: String }
  func spot(_ src: String, _ q: String, _ event: String) throws -> Spot {
    let (s, f) = try ask(src, "point", q, event)
    guard let o = parse(s) as? [String: Any], let x = o["x"] as? Double, let y = o["y"] as? Double else { throw Fail("нет точки: \(s)") }
    var p = NSPoint(x: x, y: y)
    if let f = f {
      let i = UUID().uuidString
      _ = try eval("window.__nvkvUp('\(i)',\(x),\(y));1", in: f)
      guard until(1, 0.005, { onMain { self.points[i] != nil } }) else { throw Fail("не нашёл место фрейма") }
      p = onMain { self.points.removeValue(forKey: i)! }
    }
    return Spot(at: p, frame: f, kind: o["kind"] as? String ?? "")
  }
  func winPoint(_ p: NSPoint) -> NSPoint { .init(x: p.x, y: web.bounds.height - p.y) }
  func mouse(_ t: NSEvent.EventType, _ p: NSPoint, _ n: Int = 1) -> NSEvent {
    NSEvent.mouseEvent(with: t, location: winPoint(p), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: n, pressure: t == .leftMouseDown ? 1 : 0)!
  }
  /// Вкладку видно: nvkv на это время уходит в угол миниатюрой.
  func claim(_ s: Double) {
    guard let dir = screenDir, s == 0 || !onMain({ self.window.quiet }) else { return }
    let f = dir + "/browser-\(id)"
    if s == 0 { unlink(f); return }
    try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
    try? String(Int((Date().timeIntervalSince1970 + s) * 1000)).write(toFile: f, atomically: true, encoding: .utf8)
  }
  func focus() { window.makeFirstResponder(web) }
  func got(_ src: String, _ f: WKFrameInfo?, _ s: Double = 1.5) -> Bool { until(s, 0.005) { do { return try self.call(src, ["got"], in: f) == "1" } catch { return true } } }
  /// Пока окно видно, курсор сначала доезжает; за экраном ждать некого.
  func glide(_ s: Spot) {
    if onMain({ self.window.quiet }) { return }
    onMain { self.cursor.go(self.winPoint(s.at), click: false) }
    Thread.sleep(forTimeInterval: 0.45)
  }
  func click(_ src: String, _ q: String, _ n: Int) throws {
    let s = try spot(src, q, "click")
    glide(s)
    if s.kind == "select" { throw Fail("это список, нужен select") }
    onMain {
      self.focus(); self.cursor.go(self.winPoint(s.at), click: true)
      self.web.mouseMoved(with: self.mouse(.mouseMoved, s.at))
      for i in 1...n { self.web.mouseDown(with: self.mouse(.leftMouseDown, s.at, i)); self.web.mouseUp(with: self.mouse(.leftMouseUp, s.at, i)) }
    }
    if !got(src, s.frame) { throw Fail("клик не дошёл до страницы: \(q)") }
    try afterAct()
  }
  func afterAct() throws {
    _ = try? eval("1", 1)  // всё, что страница решила по клику, дошло раньше этого ответа
    if onMain({ self.web.isLoading && self.navs != self.calm || self.busy }) { try loaded() }
  }
  func hover(_ src: String, _ q: String) throws {
    let s = try spot(src, q, "mousemove")
    glide(s)
    onMain { self.focus(); self.cursor.go(self.winPoint(s.at), click: false); self.web.mouseMoved(with: self.mouse(.mouseMoved, .init(x: s.at.x + 1, y: s.at.y + 1))); self.web.mouseMoved(with: self.mouse(.mouseMoved, s.at)) }
    // WebKit за экраном обычно не замечает наведения: тогда события шлёт сама страница.
    if !until(0.06, 0.01, { (try? self.ask(src, "hovered", q, "").0) == "1" }) { _ = try ask(src, "hover", q, "") }
  }
  func drag(_ src: String, _ a: String, _ b: String) throws {
    let x = try spot(src, a, "mousedown"), y = try spot(src, b, "")
    if x.kind == "draggable" { _ = try ask(src, "dnd", a, b); return }
    onMain {
      self.focus(); self.cursor.go(self.winPoint(y.at), click: false)
      self.web.mouseMoved(with: self.mouse(.mouseMoved, x.at)); self.web.mouseDown(with: self.mouse(.leftMouseDown, x.at))
      for i in 1...8 { let k = CGFloat(i) / 8; self.web.mouseDragged(with: self.mouse(.leftMouseDragged, .init(x: x.at.x + (y.at.x - x.at.x) * k, y: x.at.y + (y.at.y - x.at.y) * k))) }
      self.web.mouseUp(with: self.mouse(.leftMouseUp, y.at))
    }
    if !got(src, x.frame) { throw Fail("перетаскивание не дошло") }
    Thread.sleep(forTimeInterval: 0.05)
  }
  func fill(_ src: String, _ q: String, _ v: String) throws {
    var text = v
    let (s, f) = try ask(src, "ready", q, "")  // фокус и выделение всего
    if v.hasPrefix("\u{1}secret:") {
      let name = String(v.dropFirst(8)); lock.lock(); let sec = secrets[name]; lock.unlock()
      guard let sec else { throw Fail("секрета \(name) нет") }
      let host = onMain { f?.securityOrigin.host ?? self.web.url?.host ?? "" }
      guard hostMatches(host, sec.domain) else { throw Fail("секрет \(name) только для \(sec.domain), а здесь \(host)") }
      text = sec.value
    }
    let spot = s.split(separator: " ")
    if spot.first == "text" {
      onMain {
        self.focus()
        if f == nil, spot.count == 3, let x = Double(spot[1]), let y = Double(spot[2]) { self.cursor.go(self.winPoint(.init(x: x, y: y)), click: false) }
        if text.isEmpty { self.web.perform(#selector(NSResponder.deleteBackward(_:)), with: nil) }
        else { (self.web as AnyObject as? NSTextInputClient)?.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0)) }
      }
      if until(0.6, 0.005, { (try? self.call(src, ["value", "active", text], in: f)) == "1" }) { return }
    }
    _ = try call(src, ["fill", "active", text], in: f)  // дата, число, маска: значением
  }
  static let keys: [String: (UInt16, String)] = ["Enter": (36, "\r"), "Tab": (48, "\t"), "Space": (49, " "), "Backspace": (51, "\u{7f}"), "Escape": (53, "\u{1b}"), "ArrowLeft": (123, "\u{f702}"), "ArrowRight": (124, "\u{f703}"), "ArrowDown": (125, "\u{f701}"), "ArrowUp": (126, "\u{f700}"), "Delete": (117, "\u{f728}"), "Home": (115, "\u{f729}"), "End": (119, "\u{f72b}"), "PageUp": (116, "\u{f72c}"), "PageDown": (121, "\u{f72d}")]
  func press(_ src: String, _ k: String, _ q: String?) throws {
    var f: WKFrameInfo?
    if let q { f = try ask(src, "ready", q, "keep").1 }
    var parts = k.components(separatedBy: "+"); let key = parts.popLast() ?? ""
    var fl: NSEvent.ModifierFlags = []
    for m in parts { switch m.lowercased() { case "cmd", "meta": fl.insert(.command); case "ctrl": fl.insert(.control); case "alt": fl.insert(.option); case "shift": fl.insert(.shift); default: throw Fail("не знаю \(m)") } }
    let letters: [Character: UInt16] = ["a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12, "w": 13, "e": 14, "r": 15, "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "9": 25, "7": 26, "8": 28, "0": 29, "o": 31, "u": 32, "i": 34, "p": 35, "l": 37, "j": 38, "k": 40, "n": 45, "m": 46]
    guard let (code, ch) = Tab.keys[key] ?? (key.count == 1 ? (letters[Character(key.lowercased())] ?? 0, key) : nil) else { throw Fail("не знаю клавишу \(key)") }
    _ = try call(src, ["arm", "keydown"], in: f)
    onMain {
      self.focus()
      for t in [NSEvent.EventType.keyDown, .keyUp] {
        guard let e = NSEvent.keyEvent(with: t, location: .zero, modifierFlags: fl, timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: self.window.windowNumber, context: nil, characters: ch, charactersIgnoringModifiers: ch, isARepeat: false, keyCode: code) else { continue }
        if t == .keyDown { if !(fl.contains(.command) && self.web.performKeyEquivalent(with: e)) { self.web.keyDown(with: e) } } else { self.web.keyUp(with: e) }
      }
    }
    if !got(src, f) { _ = try call(src, ["press", k, ""], in: f) }
    Thread.sleep(forTimeInterval: 0.02); try afterAct()
  }
  func snap(_ src: String, _ n: Any, _ how: Any) throws -> String {
    var s = try call(src, ["snap", n, how])
    for (i, f) in foreign().enumerated() {
      guard let t = try? call(src, ["snap", n, how], in: f) else { continue }
      let rows = t.components(separatedBy: "\n").filter { l in l.range(of: "^([+-] )?[0-9]+ ", options: .regularExpression) != nil }
      if rows.isEmpty { continue }
      s += "\n# фрейм f\(i + 1) " + (onMain { f.request.url?.host ?? f.securityOrigin.host })
      s += "\n" + rows.map { $0.replacingOccurrences(of: "^([+-] )?([0-9]+ )", with: "$1f\(i + 1)/$2", options: .regularExpression) }.joined(separator: "\n")
    }
    return s
  }
  func shot(_ path: String, full: Bool, rect: CGRect?) throws {
    let sem = DispatchSemaphore(value: 0); var data: Data?
    let h = full ? ((try eval("document.documentElement.scrollHeight") as? Double) ?? 860) : 0
    DispatchQueue.main.async {
      let c = WKSnapshotConfiguration(); let was = self.window.frame
      if let rect { c.rect = rect }
      if full { self.window.setContentSize(.init(width: self.web.bounds.width, height: min(h, 12000))) }
      self.web.takeSnapshot(with: c) { img, _ in
        if full { self.window.setFrame(was, display: false) }
        if let t = img?.tiffRepresentation, let r = NSBitmapImageRep(data: t) { data = r.representation(using: .png, properties: [:]) }
        sem.signal()
      }
    }
    if sem.wait(timeout: .now() + 10) == .timedOut { throw Fail("снимок не готов") }
    guard let data else { throw Fail("снимок пустой") }
    try data.write(to: URL(fileURLWithPath: path))
  }
  func pdf(_ path: String) throws {
    let sem = DispatchSemaphore(value: 0); var data: Data?
    DispatchQueue.main.async { self.web.createPDF { r in data = try? r.get(); sem.signal() } }
    guard sem.wait(timeout: .now() + 20) == .success, let data else { throw Fail("pdf не готов") }
    try data.write(to: URL(fileURLWithPath: path))
  }
  func trace(_ what: String) {
    guard var r = record else { return }
    r.n += 1; record = r
    try? shot(r.dir.appendingPathComponent(String(format: "%03d.png", r.n)).path, full: false, rect: nil)
    let l = redact(json(["n": r.n, "t": Date().timeIntervalSince1970, "op": what, "url": onMain { self.web.url?.absoluteString ?? "" }])) + "\n"
    if let h = try? FileHandle(forWritingTo: r.dir.appendingPathComponent("trace.jsonl")) { h.seekToEndOfFile(); h.write(Data(l.utf8)); try? h.close() }
  }
}

var tabs: [Int: Tab] = [:], nextID = 1
func newTab(_ c: WKWebViewConfiguration?, _ isolated: Bool) -> Tab {
  let t = Tab(id: nextID, conf: c, isolated: isolated); tabs[nextID] = t; nextID += 1; return t
}
func tab(_ s: String) throws -> Tab {
  guard let n = Int(s), let t = onMain({ tabs[n] }) else { throw Fail("нет вкладки \(s), смотри nvkv browser tabs") }
  return t
}
func openURL(_ s: String) throws -> URL {
  guard let u = URL(string: s) ?? URL(string: s.addingPercentEncoding(withAllowedCharacters: .urlFragmentAllowed) ?? ""), ["http", "https", "file", "about", "data"].contains(u.scheme ?? "") else { throw Fail("нужен URL") }
  return u
}
func go(_ t: Tab, _ s: String) throws {
  let u = try openURL(s)
  onMain { t.failed = nil; t.committed = false; t.busy = true; if u.isFileURL { t.web.loadFileURL(u, allowingReadAccessTo: u.deletingLastPathComponent()) } else { t.web.load(URLRequest(url: u)) } }
  try t.loaded(early: true)
}
func closeTab(_ t: Tab) { onMain { t.web.stopLoading(); t.web.configuration.userContentController.removeAllScriptMessageHandlers(); t.window.orderOut(nil); tabs[t.id] = nil } }
func cookies(_ t: Tab) -> [HTTPCookie] {
  let sem = DispatchSemaphore(value: 0); var out: [HTTPCookie] = []
  DispatchQueue.main.async { t.web.configuration.websiteDataStore.httpCookieStore.getAllCookies { out = $0; sem.signal() } }
  _ = sem.wait(timeout: .now() + 5); return out
}

/// Одно действие. Возвращает строку.
func act(_ t: Tab, _ src: String, _ op: String, _ a: [Any]) throws -> String {
  func s(_ i: Int) -> String { i < a.count ? (a[i] as? String ?? (a[i] is NSNull ? "" : "\(a[i])")) : "" }
  func soon(_ f: () throws -> Void) throws {
    let end = Date().addingTimeInterval(5)
    while true { do { try f(); return } catch let e as Fail { if Date() > end || !(e.s.hasPrefix("не нашёл") || e.s.contains("не ответила") || e.s.hasPrefix("закрыт")) { throw e }; Thread.sleep(forTimeInterval: 0.03) } }
  }
  t.ops.lock(); defer { t.ops.unlock() }
  t.claim(30); defer { t.claim(op == "hide" || op == "close" ? 0 : 15) }  // запас на раздумья между ходами
  var out = "ok"
  switch op {
  case "go": try go(t, s(0))
  case "back": let n = onMain { t.navs }; onMain { t.web.goBack() }; _ = t.until(0.5) { onMain { t.navs != n } }; try t.loaded()
  case "reload": onMain { t.busy = true; t.web.reload() }; Thread.sleep(forTimeInterval: 0.02); try t.loaded()
  case "click": try soon { try t.click(src, s(0), 1) }
  case "dblclick": try soon { try t.click(src, s(0), 2) }
  case "hover": try soon { try t.hover(src, s(0)) }
  case "drag": try soon { try t.drag(src, s(0), s(1)) }
  case "fill": try soon { try t.fill(src, s(0), s(1)) }
  case "press": try soon { try t.press(src, s(0), s(1).isEmpty ? nil : s(1)) }
  case "select", "check", "uncheck": try soon { _ = try t.ask(src, op, s(0), s(1)) }
  case "upload":
    let p = s(1).replacingOccurrences(of: "~", with: NSHomeDirectory())
    guard FileManager.default.fileExists(atPath: p) else { throw Fail("нет файла \(p)") }
    onMain { t.files = [URL(fileURLWithPath: p)] }
    try soon { try t.click(src, s(0), 1) }
    if !t.until(2, 0.02, { onMain { t.files.isEmpty } }) { onMain { t.files = [] }; throw Fail("страница не спросила файл") }
  case "scroll": out = try t.ask(src, "scroll", s(0), "").0
  case "wait", "gone":
    let want = op == "wait"
    let hit = { () -> Bool in
      if (try? t.call(src, ["has", s(0)])) == "1" { return true }
      return t.foreign().contains { (try? t.call(src, ["has", s(0)], in: $0)) == "1" }
    }
    if !t.until(Double(s(1)) ?? 10, 0.02, { hit() == want }) { throw Fail((want ? "не дождался: " : "не исчезло: ") + s(0)) }
  case "has": out = (try? t.call(src, ["has", s(0)])) ?? "0"
  case "snap": t.quiet(src, 2); out = try t.snap(src, s(0), s(1))
  case "text", "find", "count": t.quiet(src, 2); out = try t.call(src, [op, s(0), ""])
  case "js":
    let v = try t.evalAwait(s(0)); out = v == nil ? "undefined" : (v as? String ?? json(v!))
  case "console": out = onMain { t.log.suffix(40).joined(separator: "\n") }
  case "dialogs": out = onMain { t.dialogs.joined(separator: "\n") }
  case "answer": let ok = s(0) != "no"; let x = s(1); onMain { t.answer = (ok, x.isEmpty ? nil : x) }
  case "downloads":
    if let n = Double(s(0)) { _ = t.until(n, 0.05) { onMain { !t.downloads.isEmpty } } }
    out = onMain { t.downloads.joined(separator: "\n") }
  case "net": out = (try t.eval("performance.getEntriesByType('navigation').concat(performance.getEntriesByType('resource')).slice(-60).map(function(r){return (r.responseStatus||'-')+' '+Math.round(r.duration)+'ms '+r.initiatorType+' '+r.name}).join('\\n')") as? String) ?? ""
  case "shot":
    if s(1).isEmpty || s(1) == "full" { try t.shot(s(0), full: s(1) == "full", rect: nil) } else {
      guard let o = parse(try t.ask(src, "box", s(1), "").0) as? [Double], o.count == 4 else { throw Fail("нет элемента") }
      try t.shot(s(0), full: false, rect: CGRect(x: o[0], y: o[1], width: o[2], height: o[3]))
    }
    out = s(0)
  case "pdf": try t.pdf(s(0)); out = s(0)
  case "url": out = onMain { t.web.url?.absoluteString ?? "" }
  case "title": out = (try t.eval("document.title") as? String) ?? ""  // web.title отстаёт от страницы
  case "only": let d = a.compactMap { $0 as? String }; onMain { t.only = d }
  case "viewport": guard let w = Double(s(0)), let h = Double(s(1)), w > 50, h > 50, w < 5000, h < 5000 else { throw Fail("viewport Ш В") }; onMain { t.window.setContentSize(.init(width: w, height: h)) }
  case "init": let c = s(0); onMain { t.web.configuration.userContentController.addUserScript(.init(source: c, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page)) }
  case "block":
    let sem = DispatchSemaphore(value: 0); var err: String?
    let rule = json([["trigger": ["url-filter": s(0)], "action": ["type": "block"]]])
    DispatchQueue.main.async { WKContentRuleListStore.default().compileContentRuleList(forIdentifier: "nvkv\(t.id)", encodedContentRuleList: rule) { l, e in if let l { t.web.configuration.userContentController.add(l) } else { err = e?.localizedDescription }; sem.signal() } }
    _ = sem.wait(timeout: .now() + 5); if let err { throw Fail(err) }
  case "cookies": out = cookies(t).map { "\($0.domain) \($0.name)" }.joined(separator: "\n")
  case "save":
    let l = cookies(t).map { c -> [String: Any] in ["name": c.name, "value": c.value, "domain": c.domain, "path": c.path, "secure": c.isSecure, "expires": c.expiresDate?.timeIntervalSince1970 ?? 0] }
    guard FileManager.default.createFile(atPath: s(0), contents: Data(json(l).utf8), attributes: [.posixPermissions: 0o600]) else { throw Fail("не записал \(s(0))") }
  case "load":
    guard let d = FileManager.default.contents(atPath: s(0)), let l = parse(String(decoding: d, as: UTF8.self)) as? [[String: Any]] else { throw Fail("не прочитал \(s(0))") }
    for c in l {
      var p: [HTTPCookiePropertyKey: Any] = [.name: c["name"]!, .value: c["value"]!, .domain: c["domain"]!, .path: c["path"] ?? "/"]
      if c["secure"] as? Bool == true { p[.secure] = "TRUE" }
      if let e = c["expires"] as? Double, e > 0 { p[.expires] = Date(timeIntervalSince1970: e) }
      guard let k = HTTPCookie(properties: p) else { continue }
      let sem = DispatchSemaphore(value: 0); DispatchQueue.main.async { t.web.configuration.websiteDataStore.httpCookieStore.setCookie(k) { sem.signal() } }; _ = sem.wait(timeout: .now() + 2)
    }
  case "record":
    if s(0) == "stop" { out = onMain { t.record?.dir.path ?? "" }; onMain { t.record = nil } } else {
      let d = URL(fileURLWithPath: s(0)); try FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
      FileManager.default.createFile(atPath: d.appendingPathComponent("trace.jsonl").path, contents: nil); onMain { t.record = (d, 0) }
    }
  case "show": onMain { t.show() }
  case "hide": onMain { t.hide() }
  case "close": closeTab(t)
  default: throw Fail("нет команды \(op)")
  }
  if ["go", "click", "dblclick", "fill", "press", "select", "check", "uncheck", "drag", "upload"].contains(op) { t.trace(op + " " + s(0)) }
  return out
}

let API = """
function __tab(id){ const p={id:id}; const one=k=>(...a)=>{ const r=JSON.parse(__op(id,k,JSON.stringify(a))); if('e' in r) throw new Error(r.e); return r.v; };
  for (const k of ['go','back','reload','click','dblclick','hover','drag','select','check','uncheck','upload','press','scroll','wait','gone','snap','text','find','js','console','dialogs','answer','net','shot','pdf','url','title','only','viewport','init','block','cookies','save','load','record','close']) p[k]=one(k);
  p.fill=(q,v)=>one('fill')(q,String(v)); p.secret=n=>'\\u0001secret:'+n; p.has=x=>one('has')(x)==='1'; p.count=q=>+one('count')(q); p.downloads=s=>one('downloads')(s===undefined?'':s); p.sleep=s=>__sleep(s); return p; }
"""
/// Сценарий: JavaScript в своём движке, у каждого вызова своя нить, поэтому вкладки работают параллельно.
func run(_ t: Tab, _ src: String, _ code: String) throws -> String {
  let c = JSContext()!
  var thrown: String?
  c.exceptionHandler = { _, e in thrown = e?.objectForKeyedSubscript("message")?.toString() ?? e?.toString() }
  let op: @convention(block) (Int, String, String) -> String = { id, k, a in
    do { return json(["v": try act(try tab(String(id)), src, k, parse(a) as? [Any] ?? [])]) } catch let e as Fail { return json(["e": e.s]) } catch { return json(["e": error.localizedDescription]) }
  }
  let nap: @convention(block) (Double) -> Void = { Thread.sleep(forTimeInterval: min($0, 60)) }
  let open: @convention(block) (String) -> String = { u in
    let n = onMain { newTab(nil, false) }
    do { try go(n, u); return json(["v": n.id]) } catch let e as Fail { closeTab(n); return json(["e": e.s]) } catch { closeTab(n); return json(["e": error.localizedDescription]) }
  }
  c.setObject(op, forKeyedSubscript: "__op" as NSString); c.setObject(nap, forKeyedSubscript: "__sleep" as NSString); c.setObject(open, forKeyedSubscript: "__open" as NSString)
  c.evaluateScript(API + "\nfunction open(u){const r=JSON.parse(__open(u)); if('e' in r) throw new Error(r.e); return __tab(r.v)}\nfunction tab(n){return __tab(+n)}")
  // Шаги синхронны, поэтому await в сценарии проходит сразу, как только стек пуст.
  c.evaluateScript("(async function(p){\n" + code + "\n})(__tab(\(t.id))).then(v=>{__r={v:v}},e=>{__r={e:String(e&&e.message||e)}})")
  let r = c.objectForKeyedSubscript("__r")
  if thrown == nil, let e = r?.forProperty("e"), !e.isUndefined { thrown = e.toString() }
  if thrown == nil, r == nil || r!.isUndefined { thrown = "await не дождался: таймеров в run нет, бери p.sleep(секунды)" }
  let v = r?.forProperty("v")
  if thrown?.contains("variable: document") == true || thrown?.contains("variable: window") == true { thrown! += " (в run страницы нет: p.js('...'), p.text(), p.snap())" }
  if let thrown { throw Fail(thrown + "\n" + ((try? act(t, src, "snap", ["40", ""])) ?? "страница не ответила")) }
  guard let v, !v.isUndefined, !v.isNull else { return "ok" }
  return v.isString ? v.toString() : (c.objectForKeyedSubscript("JSON").invokeMethod("stringify", withArguments: [v]).toString())
}

func handle(_ q: [String: Any]) throws -> String {
  var a = q["args"] as? [String] ?? []; let src = q["page"] as? String ?? ""
  if let d = q["screen"] as? String { screenDir = d }
  let more = a.last == "+snap"; if more { a.removeLast() }
  let op = a.first ?? ""
  switch op {
  case "tabs": return onMain { tabs.values.sorted { $0.id < $1.id }.map { "\($0.id) \($0.web.title ?? "") \($0.web.url?.absoluteString ?? "")" }.joined(separator: "\n") }
  case "open":
    let iso = a.contains("--isolated"); a.removeAll { $0 == "--isolated" }
    guard a.count > 1 else { throw Fail("нужен URL") }
    let t = onMain { newTab(nil, iso) }
    do { try go(t, a[1]) } catch { closeTab(t); throw error }
    return more ? "\(t.id)\n" + (try act(t, src, "snap", [])) : "\(t.id)"
  case "read":
    let urls = Array(a.dropFirst()); var out = [String](repeating: "", count: urls.count); let g = DispatchGroup(), l = NSLock()
    for (i, u) in urls.enumerated() { DispatchQueue.global().async(group: g) {
      let t = onMain { newTab(nil, false) }; defer { closeTab(t) }
      let s: String; do { try go(t, u); s = try act(t, src, "text", ["3000"]) } catch let e as Fail { s = "ошибка: " + e.s } catch { s = "ошибка: " + error.localizedDescription }
      l.lock(); out[i] = "## \(u)\n\(s)"; l.unlock()
    } }
    g.wait(); return out.joined(separator: "\n\n")
  case "secret":
    guard a.count == 3, let v = q["stdin"] as? String, !v.isEmpty else { throw Fail("secret ИМЯ ДОМЕН, значение в stdin") }
    lock.lock(); secrets[a[1]] = Secret(value: v.trimmingCharacters(in: .newlines), domain: a[2]); lock.unlock(); return "ok"
  case "quit": DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { exit(0) }; return "ok"
  default: break
  }
  guard a.count > 1 else { throw Fail("нужна вкладка") }
  let t = try tab(a[1])
  let out = op == "run" ? try run(t, src, a.count > 2 ? a[2] : "") : try act(t, src, op, Array(a.dropFirst(2)))
  if !more { return out }
  Thread.sleep(forTimeInterval: 0.03)
  let s = try act(t, src, "snap", ["", "diff"])
  return op == "run" && out != "ok" ? out + "\n" + s : s
}

func serve(_ path: String) {
  unlink(path)
  let fd = socket(AF_UNIX, SOCK_STREAM, 0)
  var addr = sockaddr_un(); addr.sun_family = sa_family_t(AF_UNIX)
  guard path.utf8.count < MemoryLayout.size(ofValue: addr.sun_path) else { fputs("длинный путь сокета\n", stderr); exit(1) }
  withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: Array(path.utf8)) }
  umask(0o077)
  let ok = withUnsafePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) } }
  guard ok == 0, listen(fd, 32) == 0 else { fputs("сокет не открылся\n", stderr); exit(1) }
  signal(SIGPIPE, SIG_IGN)
  Thread.detachNewThread {
    while true {
      let c = accept(fd, nil, nil); if c < 0 { continue }
      Thread.detachNewThread {
        // Запрос одной строкой: ждать закрытия с той стороны нельзя, оно иногда не доходит.
        defer { close(c) }
        var wait = timeval(tv_sec: 10, tv_usec: 0)
        setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &wait, socklen_t(MemoryLayout<timeval>.size))
        var d = Data(), buf = [UInt8](repeating: 0, count: 65536)
        while d.last != 10, d.count < 32 << 20 {
          let n = read(c, &buf, buf.count)
          if n <= 0 { break }
          d.append(contentsOf: buf[0..<n])
        }
        var r: [String: Any]
        if let q = parse(String(decoding: d, as: UTF8.self)) as? [String: Any] {
          do { r = ["ok": redact(try handle(q))] } catch let e as Fail { r = ["err": redact(e.s)] } catch { r = ["err": redact(error.localizedDescription)] }
        } else { r = ["err": "непонятный запрос"] }
        let out = [UInt8](json(r).utf8)
        var at = 0
        while at < out.count {
          let n = out[at...].withUnsafeBytes { write(c, $0.baseAddress, $0.count) }
          if n <= 0 { break }
          at += n
        }
      }
    }
  }
}

/// Текст с картинки: x, y середины строки и слова, в точках картинки.
func ocr(_ path: String) {
  guard let im = NSImage(contentsOfFile: path)?.cgImage(forProposedRect: nil, context: nil, hints: nil) else { fputs("нет картинки\n", stderr); exit(1) }
  let r = VNRecognizeTextRequest(); r.recognitionLanguages = ["ru-RU", "en-US"]
  do { try VNImageRequestHandler(cgImage: im).perform([r]) } catch { fputs("\(error.localizedDescription)\n", stderr); exit(1) }
  for o in r.results ?? [] {
    guard let t = o.topCandidates(1).first else { continue }
    let b = o.boundingBox
    print(Int(b.midX * Double(im.width)), Int((1 - b.midY) * Double(im.height)), t.string)
  }
  exit(0)
}
/// Файлы в буфер по строке пути; в конце ввода прежнее содержимое назад, если буфер никто не занял.
func clip() {
  let p = NSPasteboard.general
  let old = (p.pasteboardItems ?? []).map { i in i.types.compactMap { t in i.data(forType: t).map { (t, $0) } } }
  var mine = p.changeCount
  while let path = readLine() {
    p.clearContents()
    let ok = p.writeObjects([NSURL(fileURLWithPath: path)]); mine = p.changeCount
    print(ok ? "ok" : "no"); fflush(stdout)
  }
  if p.changeCount == mine {
    p.clearContents()
    p.writeObjects(old.map { m in let i = NSPasteboardItem(); for (t, d) in m { i.setData(d, forType: t) }; return i })
  }
  exit(0)
}
if CommandLine.arguments.count == 3, CommandLine.arguments[1] == "ocr" { ocr(CommandLine.arguments[2]) }
if CommandLine.arguments.count == 2, CommandLine.arguments[1] == "clip" { clip() }
guard CommandLine.arguments.count == 2 else { fputs("nvkv-browser СОКЕТ\n", stderr); exit(2) }
let app = NSApplication.shared
app.setActivationPolicy(.accessory)
serve(CommandLine.arguments[1])
app.run()
