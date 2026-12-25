import SwiftUI
import WebKit

/// Facebook's own page. The password is typed there and never read here; only the resulting session
/// cookies are kept, in the keychain. The page's own storage is thrown away with it.
struct LoginSheet: View {
    @EnvironmentObject private var model: Model
    @Environment(\.dismiss) private var dismiss
    @State private var busy = true
    @State private var failed = false

    var body: some View {
        NavigationStack {
            LoginPage(busy: $busy) { cookies in
                busy = true
                Task {
                    if await model.signIn(cookies) { dismiss() } else { busy = false; failed = true }
                }
            }
            .ignoresSafeArea(edges: .bottom)
            .overlay(alignment: .top) { if busy { ProgressView().padding() } }
            .navigationTitle("Log in with Facebook").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
            .alert("Couldn’t save your login", isPresented: $failed) { Button("OK") { dismiss() } } message: {
                Text("This device didn’t let Pigeon keep the login. Try again.")
            }
        }
        .interactiveDismissDisabled()
    }
}

private struct LoginPage: UIViewRepresentable {
    @Binding var busy: Bool
    let signedIn: (String) -> Void

    func makeCoordinator() -> Watcher { Watcher(self) }

    func makeUIView(context: Context) -> WKWebView {
        let settings = WKWebViewConfiguration()
        settings.websiteDataStore = .nonPersistent()
        let web = WKWebView(frame: .zero, configuration: settings)
        web.navigationDelegate = context.coordinator
        web.allowsBackForwardNavigationGestures = true
        context.coordinator.address = web.observe(\.url) { [weak coordinator = context.coordinator] web, _ in
            Task { @MainActor in coordinator?.check(web) }
        }
        web.load(URLRequest(url: URL(string: "https://m.facebook.com/login/")!))
        return web
    }

    func updateUIView(_ web: WKWebView, context: Context) { context.coordinator.page = self }

    @MainActor final class Watcher: NSObject, WKNavigationDelegate {
        var page: LoginPage
        var address: NSKeyValueObservation?
        private var done = false

        init(_ page: LoginPage) { self.page = page }

        func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
            // Frames inside the page may be anywhere; the page itself stays with Meta.
            let inside = action.targetFrame.map { !$0.isMainFrame } ?? false
            decisionHandler(!done && (inside || Self.allowed(action.request.url)) ? .allow : .cancel)
        }

        func webView(_ web: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) { page.busy = true }
        func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) { page.busy = false; check(web) }
        func webView(_ web: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { page.busy = false }
        func webView(_ web: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) { page.busy = false }

        /// Cookies can appear before a two-factor step ends, so wait until those pages are left.
        func check(_ web: WKWebView) {
            guard !done, let url = web.url, Self.allowed(url), !Self.signingIn(url.path) else { return }
            web.configuration.websiteDataStore.httpCookieStore.getAllCookies { [weak self, weak web] cookies in
                guard let self, let web, !self.done else { return }
                let own = cookies.filter { cookie in
                    let domain = cookie.domain.lowercased()
                    return [".facebook.com", "facebook.com", "www.facebook.com"].contains(domain) && cookie.path == "/"
                }
                guard Set(["c_user", "xs", "datr"]).isSubset(of: Set(own.map(\.name))) else { return }
                self.done = true
                web.stopLoading()
                web.isHidden = true
                self.page.signedIn(own.map { "\($0.name)=\($0.value)" }.joined(separator: "; "))
            }
        }

        static func allowed(_ url: URL?) -> Bool {
            guard let url, url.scheme == "https", let host = url.host?.lowercased() else { return false }
            return ["facebook.com", "messenger.com"].contains { host == $0 || host.hasSuffix("." + $0) }
        }

        static func signingIn(_ path: String) -> Bool {
            let path = path.lowercased()
            return ["/login", "/checkpoint", "/two_step_verification", "/two_factor", "/recover", "/auth_platform", "/confirmemail", "/device-based"]
                .contains { path == $0 || path.hasPrefix($0 + "/") || path.hasPrefix($0 + ".") }
        }
    }
}
