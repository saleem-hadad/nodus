import NodusKit
import SwiftUI
import UIKit
import WebKit

/// A page Claude put on the board, opened from its card (27 MOB-142).
struct OpenPage: Identifiable, Hashable {
    let viewId: String
    let title: String
    let project: Project.ID

    var id: String { viewId }
}

/// A page full screen (MOB-142, MOB-143): loaded from its machine through
/// `nodus-page://` (MOB-194), as the machine serves it, with the board's
/// theme and the page's bridge in it, and its bridge's calls answered by the
/// machine, `nodus.submit` among them.
struct PageScreen: View {
    let machine: MachineModel
    let page: OpenPage
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            PageWebView(machine: machine, page: page)
                .ignoresSafeArea(edges: .bottom)
                .background(Theme.elevated)
                .navigationTitle(page.title)
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("Done") { dismiss() }
                            .accessibilityIdentifier("page-done")
                    }
                }
        }
        .accessibilityIdentifier("page-screen")
    }
}

/// The page's scheme: `nodus-page://<viewId>/` is the page, and
/// `nodus-page://<viewId>/__shell` the shell that holds it.
enum PageURL {
    static let scheme = "nodus-page"

    static func page(_ viewId: String) -> URL {
        URL(string: "\(scheme)://\(viewId)/")!
    }

    static func shell(_ viewId: String) -> URL {
        URL(string: "\(scheme)://\(viewId)/__shell")!
    }

    /// The shell (MOB-194): the page in a sandboxed frame filling it, on the
    /// page's own ground, and a relay between the page's bridge, which talks
    /// to its parent, and the app. As the Mac's views have it
    /// (`views/shell.rs`).
    static func shell(viewId: String, title: String) -> String {
        """
        <!doctype html><html><head><meta charset="utf-8">\
        <meta name="viewport" content="width=device-width, initial-scale=1">\
        <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; \
        style-src 'unsafe-inline'; frame-src \(scheme):">\
        <style>:root{color-scheme:light dark}html,body{margin:0;width:100%;height:100%;overflow:hidden;\
        background:\(Theme.elevated.light)}@media (prefers-color-scheme: dark){html,body{background:\
        \(Theme.elevated.dark)}}iframe{position:absolute;top:0;left:0;width:100%;height:100%;border:0;\
        display:block;background:transparent}</style></head><body>\
        <iframe id="f" sandbox="allow-scripts" title="\(attribute(title))" src="\(page(viewId).absoluteString)">\
        </iframe><script>(function(){
        var f=document.getElementById('f');
        addEventListener('message',function(e){
        if(e.source!==f.contentWindow)return;
        var d=e.data;
        if(!d||typeof d!=='object'||d.nodus!==1)return;
        var text;try{text=JSON.stringify(d);}catch(err){return;}
        window.webkit.messageHandlers.nodus.postMessage(text);
        });
        window.__nodusDeliver=function(m){if(f.contentWindow)f.contentWindow.postMessage(m,'*');};
        })();</script></body></html>
        """
    }

    /// Words a page shows in its place when it can't be had, on the theme's
    /// ground.
    static func notice(_ words: String) -> String {
        """
        <!doctype html><html><head><meta charset="utf-8">\
        <meta name="viewport" content="width=device-width, initial-scale=1">\
        <style>:root{color-scheme:light dark}html,body{margin:0;height:100%;background:\(Theme.elevated.light);\
        color:rgba(0,0,0,0.56);font:15px -apple-system,sans-serif}@media (prefers-color-scheme: dark){\
        html,body{background:\(Theme.elevated.dark);color:rgba(255,255,255,0.58)}}body{display:flex;\
        align-items:center;justify-content:center;text-align:center;padding:0 32px;box-sizing:border-box}\
        </style></head><body><p>\(attribute(words))</p></body></html>
        """
    }

    /// Text made safe for an HTML attribute or text.
    static func attribute(_ text: String) -> String {
        text.replacingOccurrences(of: "&", with: "&amp;").replacingOccurrences(of: "\"", with: "&quot;")
            .replacingOccurrences(of: "<", with: "&lt;").replacingOccurrences(of: ">", with: "&gt;")
    }
}

/// The page's web view: its scheme handled by the app, its bridge relayed.
private struct PageWebView: UIViewRepresentable {
    let machine: MachineModel
    let page: OpenPage

    func makeCoordinator() -> PageBridge {
        PageBridge(machine: machine, page: page)
    }

    func makeUIView(context: Context) -> WKWebView {
        let bridge = context.coordinator
        let configuration = WKWebViewConfiguration()
        configuration.setURLSchemeHandler(bridge.scheme, forURLScheme: PageURL.scheme)
        configuration.userContentController.add(WeakHandler(bridge), name: "nodus")
        configuration.websiteDataStore = .nonPersistent()
        let web = WKWebView(frame: .zero, configuration: configuration)
        web.isOpaque = false
        web.backgroundColor = .clear
        web.scrollView.backgroundColor = .clear
        web.navigationDelegate = bridge
        bridge.web = web
        web.load(URLRequest(url: PageURL.shell(page.viewId)))
        return web
    }

    func updateUIView(_ web: WKWebView, context: Context) {}

    static func dismantleUIView(_ web: WKWebView, coordinator: PageBridge) {
        web.configuration.userContentController.removeScriptMessageHandler(forName: "nodus")
        web.stopLoading()
    }
}

/// Holds the bridge weakly: a content controller keeps its handlers.
private final class WeakHandler: NSObject, WKScriptMessageHandler {
    weak var bridge: PageBridge?

    init(_ bridge: PageBridge) {
        self.bridge = bridge
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        bridge?.userContentController(controller, didReceive: message)
    }
}

/// The page's bridge, from the app's side (MOB-143): each call the page
/// makes goes to its machine as `views:call`, and its answer back to the
/// page. A link opens in the browser, only from the page's own `openUrl`
/// or a tap.
@MainActor
final class PageBridge: NSObject, WKScriptMessageHandler, WKNavigationDelegate {
    let machine: MachineModel
    let page: OpenPage
    let scheme: PageScheme
    weak var web: WKWebView?

    init(machine: MachineModel, page: OpenPage) {
        self.machine = machine
        self.page = page
        scheme = PageScheme(machine: machine, page: page)
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let text = message.body as? String,
            let call = try? JSONDecoder().decode(JSONValue.self, from: Data(text.utf8)),
            case .number(let id)? = call["id"], let method = call["method"]?.string
        else { return }
        let args = call["args"] ?? .object([:])
        Task {
            var reply: [String: JSONValue] = ["nodus": .number(1), "id": .number(id)]
            do {
                reply["result"] = try await answer(method, args)
            } catch {
                reply["error"] = .string(MachineModel.why(error))
            }
            deliver(.object(reply))
        }
    }

    /// What a bridge call answers.
    private func answer(_ method: String, _ args: JSONValue) async throws -> JSONValue {
        switch method {
        // VIEW-070: on the phone that's opening it, not on the machine.
        case "openUrl":
            let url = args["url"]?.string.flatMap(URL.init(string:))
            guard let url, ["http", "https"].contains(url.scheme?.lowercased() ?? "") else {
                throw PageError("Only http and https links open")
            }
            await UIApplication.shared.open(url)
            return .null
        // The board's own, which the phone's chat doesn't have.
        case "openSession", "startSession", "dragTicket":
            throw PageError("This works on the board on your Mac")
        default:
            return try await machine.viewCall(method, args: args, view: page.viewId, in: page.project)
        }
    }

    private func deliver(_ message: JSONValue) {
        guard let json = try? JSONEncoder().encode(message) else { return }
        web?.evaluateJavaScript("__nodusDeliver(\(String(decoding: json, as: UTF8.self)))")
    }

    /// The shell and the page load; a link the user taps opens in the
    /// browser; nothing else leaves the page.
    func webView(
        _ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
        decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void
    ) {
        guard let url = action.request.url else { return decisionHandler(.cancel) }
        if url.scheme == PageURL.scheme, url.host == page.viewId {
            return decisionHandler(.allow)
        }
        if action.navigationType == .linkActivated, ["http", "https"].contains(url.scheme?.lowercased() ?? "") {
            UIApplication.shared.open(url)
        }
        decisionHandler(.cancel)
    }
}

struct PageError: LocalizedError {
    let message: String

    init(_ message: String) {
        self.message = message
    }

    var errorDescription: String? { message }
}

/// `nodus-page://` (MOB-194): the shell, and the page fetched with the
/// Rust client from its machine (`GET /api/files/<viewId>`), so the app
/// needs no `NSAllowsArbitraryLoads`. What can't be had shows as words.
@MainActor
final class PageScheme: NSObject, WKURLSchemeHandler {
    let machine: MachineModel
    let page: OpenPage
    /// The loads the web view stopped, which mustn't be answered.
    private var stopped: Set<ObjectIdentifier> = []

    init(machine: MachineModel, page: OpenPage) {
        self.machine = machine
        self.page = page
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard let url = task.request.url, url.host == page.viewId else {
            task.didFailWithError(URLError(.unsupportedURL))
            return
        }
        if url.path == "/__shell" {
            answer(task, url: url, html: PageURL.shell(viewId: page.viewId, title: page.title))
            return
        }
        let key = ObjectIdentifier(task)
        Task {
            let body: Data
            var headers = ["Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-store"]
            do {
                let file = try await machine.page(page.viewId)
                switch file.status {
                case 200:
                    body = file.body
                    if !file.contentType.isEmpty {
                        headers["Content-Type"] = file.contentType
                    }
                    if !file.contentSecurityPolicy.isEmpty {
                        headers["Content-Security-Policy"] = file.contentSecurityPolicy
                    }
                case 404:
                    body = Data(PageURL.notice("This page isn’t on the board any more.").utf8)
                default:
                    body = Data(PageURL.notice("The page couldn’t be loaded (\(file.status)).").utf8)
                }
            } catch {
                body = Data(PageURL.notice(MachineModel.why(error)).utf8)
            }
            guard !stopped.contains(key) else { return }
            respond(task, url: url, body: body, headers: headers)
        }
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        stopped.insert(ObjectIdentifier(task))
    }

    private func answer(_ task: any WKURLSchemeTask, url: URL, html: String) {
        respond(task, url: url, body: Data(html.utf8), headers: ["Content-Type": "text/html; charset=utf-8"])
    }

    private func respond(_ task: any WKURLSchemeTask, url: URL, body: Data, headers: [String: String]) {
        let response = HTTPURLResponse(url: url, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: headers)!
        task.didReceive(response)
        task.didReceive(body)
        task.didFinish()
    }
}
