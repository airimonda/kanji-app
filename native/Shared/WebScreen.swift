import SwiftUI
import WebKit

extension Notification.Name {
    /// Something was saved in the app: a review, a lesson, an edit.
    static let kanjiSaved = Notification.Name("kanjiSaved")
}

/// Answers the page's requests from the Rust core. Nothing goes over a network.
final class CoreScheme: NSObject, WKURLSchemeHandler {
    static let name = "kanji"
    private let core: KanjiCore
    private var running = Set<ObjectIdentifier>()

    init(core: KanjiCore) {
        self.core = core
    }

    func webView(_ webView: WKWebView, start task: WKURLSchemeTask) {
        let request = task.request
        guard let url = request.url, let parts = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            task.didFailWithError(URLError(.badURL))
            return
        }
        let id = ObjectIdentifier(task)
        running.insert(id)
        let method = request.httpMethod ?? "GET"
        let query = parts.percentEncodedQuery.map { "?\($0)" } ?? ""
        let path = (parts.percentEncodedPath.isEmpty ? "/" : parts.percentEncodedPath) + query
        let body = request.httpBody ?? request.httpBodyStream.map(Self.read) ?? Data()
        DispatchQueue.global(qos: .userInitiated).async { [core] in
            let answer = core.request(method, path, body: body)
            DispatchQueue.main.async {
                guard self.running.remove(id) != nil else { return }
                let headers = [
                    "Content-Type": answer.mime,
                    "Cache-Control": "no-store",
                    "Content-Security-Policy": "default-src 'self' kanji:; frame-ancestors 'none'",
                ]
                let response = HTTPURLResponse(url: url, statusCode: answer.status, httpVersion: "HTTP/1.1", headerFields: headers)
                task.didReceive(response!)
                task.didReceive(answer.body)
                task.didFinish()
                if method != "GET", (200..<300).contains(answer.status), path != "/api/answer" {
                    NotificationCenter.default.post(name: .kanjiSaved, object: nil)
                }
            }
        }
    }

    func webView(_ webView: WKWebView, stop task: WKURLSchemeTask) {
        running.remove(ObjectIdentifier(task))
    }

    private static func read(_ stream: InputStream) -> Data {
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 65536)
        while case let n = stream.read(&buffer, maxLength: buffer.count), n > 0 {
            data.append(buffer, count: n)
        }
        return data
    }
}

/// The one web view of the app, kept alive while windows come and go.
@MainActor
final class Page: NSObject, ObservableObject, WKNavigationDelegate, WKScriptMessageHandler {
    let view: WKWebView
    /// The page's Settings asked to pair or to sync now.
    var onAction: (String) -> Void = { _ in }
    private var status = ""

    init(core: KanjiCore) {
        let config = WKWebViewConfiguration()
        config.setURLSchemeHandler(CoreScheme(core: core), forURLScheme: CoreScheme.name)
        view = WKWebView(frame: .zero, configuration: config)
        super.init()
        config.userContentController.add(self, name: "native")
        view.navigationDelegate = self
        let night = CGColor(red: 0x1c / 255, green: 0x1a / 255, blue: 0x47 / 255, alpha: 1)
        #if os(macOS)
        view.underPageBackgroundColor = NSColor(cgColor: night)!
        #else
        view.isOpaque = false
        view.backgroundColor = UIColor(cgColor: night)
        view.scrollView.backgroundColor = UIColor(cgColor: night)
        view.scrollView.contentInsetAdjustmentBehavior = .never
        view.allowsLinkPreview = false
        #endif
        #if DEBUG
        view.isInspectable = true
        #endif
        load()
    }

    func load() {
        view.load(URLRequest(url: URL(string: "\(CoreScheme.name)://app/")!))
    }

    func open(_ screen: String) {
        view.evaluateJavaScript("location.hash = '#/\(screen)'")
    }

    /// New data came in from the other device.
    func refresh() {
        view.evaluateJavaScript("window.dispatchEvent(new Event('kanji-synced'))")
    }

    /// Shown in the page's Settings.
    func show(status: String) {
        self.status = status
        guard let json = try? JSONEncoder().encode(status) else { return }
        let text = String(decoding: json, as: UTF8.self)
        view.evaluateJavaScript("window.kanjiSync = \(text); window.dispatchEvent(new Event('kanji-sync-status'))")
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        show(status: status)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        load()
    }

    /// Links to other sites open in the browser.
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        guard let url = action.request.url, url.scheme != CoreScheme.name, url.scheme != "about" else { return .allow }
        if url.scheme == "https" {
            #if os(macOS)
            NSWorkspace.shared.open(url)
            #else
            await UIApplication.shared.open(url)
            #endif
        }
        return .cancel
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        if let action = message.body as? String { onAction(action) }
    }
}

#if os(macOS)
struct WebScreen: NSViewRepresentable {
    let page: Page
    func makeNSView(context: Context) -> WKWebView { page.view }
    func updateNSView(_ view: WKWebView, context: Context) {}
}
#else
struct WebScreen: UIViewRepresentable {
    let page: Page
    func makeUIView(context: Context) -> WKWebView { page.view }
    func updateUIView(_ view: WKWebView, context: Context) {}
}
#endif
