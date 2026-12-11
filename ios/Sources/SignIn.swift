import SafariServices
import SwiftUI
import WebKit

struct ServicesView: View {
    @Environment(Session.self) private var session
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        @Bindable var session = session
        NavigationStack {
            List(session.state?.providers ?? []) { provider in
                if session.account?.slug == provider.slug {
                    Label(provider.name, systemImage: "checkmark.circle.fill")
                } else if provider.stored {
                    Button(provider.name) {
                        Task {
                            await session.choose(provider)
                            if session.problem == nil { dismiss() }
                        }
                    }
                    .swipeActions {
                        Button("Sign Out", role: .destructive) {
                            Task { await session.signOut(provider.slug) }
                        }
                    }
                } else {
                    NavigationLink(provider.name) {
                        SignInView(provider: provider) { dismiss() }
                    }
                }
            }
            .navigationTitle("Choose a Service")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { Button("Done") { dismiss() } }
            .alert(
                "Couldn't sign in",
                isPresented: Binding { session.problem != nil } set: { _ in session.problem = nil }
            ) {
                Button("OK") {}
            } message: {
                Text(session.problem ?? "")
            }
        }
    }
}

struct SignInView: View {
    @Environment(Session.self) private var session
    let provider: Provider
    let done: () -> Void

    @State private var server = ""
    @State private var username = ""
    @State private var password = ""
    @State private var safari: Page?
    @State private var web = false

    struct Page: Identifiable {
        let url: URL
        var id: URL { url }
    }

    var body: some View {
        Form {
            if let caveat = provider.caveat {
                Section { Label(caveat, systemImage: "info.circle").font(.callout) }
            }
            if session.signingIn {
                waiting
            } else {
                ForEach(provider.methods, id: \.self) { method($0) }
            }
        }
        .navigationTitle(provider.name)
        .onChange(of: session.prompt?.kind) { _, kind in
            switch kind {
            case "secret": web = provider.web != nil
            case "url": safari = session.prompt?.link.map(Page.init)
            default: break
            }
        }
        .onChange(of: session.account?.slug) { _, slug in
            if slug == provider.slug {
                safari = nil
                done()
            }
        }
        .onChange(of: session.signingIn) { _, running in
            if !running { (safari, web) = (nil, false) }
        }
        .onDisappear { if session.account?.slug != provider.slug { session.cancelSignIn() } }
        .sheet(item: $safari) { SafariView(url: $0.url).ignoresSafeArea() }
        .sheet(isPresented: $web) {
            if let target = provider.web {
                NavigationStack {
                    CookieWebView(target: target) { cookies in
                        web = false
                        session.answer(cookies)
                    }
                    .ignoresSafeArea(edges: .bottom)
                    .navigationTitle(provider.name)
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        Button("Cancel") {
                            web = false
                            session.cancelSignIn()
                        }
                    }
                }
                .interactiveDismissDisabled()
            }
        }
    }

    @ViewBuilder private func method(_ method: String) -> some View {
        switch method {
        case "anonymous":
            Section {
                Button("Continue Without an Account") { session.signIn(provider, method) }
            } footer: {
                Text("Search and play right away. Your library needs an account.")
            }
        case "credentials":
            Section {
                TextField("Server address", text: $server).keyboardType(.URL)
                TextField("Username", text: $username).textContentType(.username)
                SecureField("Password", text: $password).textContentType(.password)
            }
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            Section {
                Button("Sign In") {
                    session.signIn(
                        provider, method,
                        ["server": server, "username": username, "password": password])
                }
                .disabled(server.isEmpty)
            } footer: {
                // the core signs in with a code approved on the server when both are blank
                if provider.slug.hasPrefix("jellyfin") {
                    Text("Leave the username and password empty to use Quick Connect.")
                }
            }
        default:
            Button("Sign In to \(provider.name)") { session.signIn(provider, method) }
        }
    }

    @ViewBuilder private var waiting: some View {
        switch session.prompt?.kind {
        case "code":
            Section("Enter this code to sign in") {
                Text(session.prompt?.code ?? "")
                    .font(.largeTitle.bold().monospaced())
                    .frame(maxWidth: .infinity)
                    .textSelection(.enabled)
                if let link = session.prompt?.link {
                    Button("Open Sign-In Page") { safari = Page(url: link) }
                }
            }
        case "accounts":
            Section("Choose an account") {
                ForEach(session.prompt?.accounts ?? []) { account in
                    Button { session.answer(account.id) } label: {
                        VStack(alignment: .leading) {
                            Text(account.name)
                            if let detail = account.detail {
                                Text(detail).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            }
        default:
            HStack(spacing: 12) {
                ProgressView()
                Text("Signing in…")
            }
        }
        Button("Cancel", role: .cancel) { session.cancelSignIn() }
    }
}

struct SafariView: UIViewControllerRepresentable {
    let url: URL

    func makeUIViewController(context: Context) -> SFSafariViewController {
        SFSafariViewController(url: url)
    }

    func updateUIViewController(_ controller: SFSafariViewController, context: Context) {}
}

/// A service's own sign-in page in a session that is thrown away with it. Once the cookies that
/// prove a sign-in appear, they are handed over.
struct CookieWebView: UIViewRepresentable {
    let target: Provider.Web
    let found: (String) -> Void

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeUIView(context: Context) -> WKWebView {
        let configuration = WKWebViewConfiguration()
        configuration.websiteDataStore = .nonPersistent()
        if let script = styling {
            configuration.userContentController.addUserScript(
                WKUserScript(source: script, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        }
        let view = WKWebView(frame: .zero, configuration: configuration)
        view.customUserAgent = target.agent
        view.uiDelegate = context.coordinator
        context.coordinator.watch(view)
        if let url = URL(string: target.url) { view.load(URLRequest(url: url)) }
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {}

    static func dismantleUIView(_ view: WKWebView, coordinator: Coordinator) {
        coordinator.task?.cancel()
    }

    /// Lays the service's style over its own pages.
    private var styling: String? {
        guard let style = target.style,
            let data = try? JSONEncoder().encode([target.domain, style]),
            let values = String(data: data, encoding: .utf8)
        else { return nil }
        return """
            (() => {
              const [domain, css] = \(values);
              if (location.hostname !== domain) return;
              const style = document.createElement('style');
              style.textContent = css;
              (document.head ?? document.documentElement).append(style);
            })();
            """
    }

    @MainActor
    final class Coordinator: NSObject, WKUIDelegate {
        private let parent: CookieWebView
        private var retried = false
        fileprivate var task: Task<Void, Never>?

        init(_ parent: CookieWebView) { self.parent = parent }

        func watch(_ view: WKWebView) {
            task = Task { [weak self, weak view] in
                while !Task.isCancelled {
                    try? await Task.sleep(for: .milliseconds(700))
                    guard !Task.isCancelled, let self, let view else { return }
                    if await self.check(view) { return }
                }
            }
        }

        /// Whether the sign-in is through.
        private func check(_ view: WKWebView) async -> Bool {
            let target = parent.target
            let all = await view.configuration.websiteDataStore.httpCookieStore.allCookies()
            let cookies = all.filter { Self.belongs($0.domain, to: target.domain) }
            let proven = cookies.contains { cookie in
                target.proof.contains(cookie.name)
                    && !cookie.value.trimmingCharacters(in: .whitespaces).isEmpty
            }
            if proven {
                parent.found(cookies.map { "\($0.name)=\($0.value)" }.joined(separator: "; "))
                return true
            }
            // A sign-in can end on the service's page without the hop that hands the account
            // over, and loading the sign-in again runs that hop.
            if !retried, !view.isLoading, let host = view.url?.host(),
                let start = URL(string: target.url), start.host() != host,
                Self.belongs(host, to: target.domain)
            {
                retried = true
                view.load(URLRequest(url: start))
            }
            return false
        }

        private static func belongs(_ stored: String, to domain: String) -> Bool {
            let stored = stored.hasPrefix(".") ? String(stored.dropFirst()) : stored
            return stored == domain || stored.hasSuffix(".\(domain)")
        }

        /// A page that wants a new window opens in this one.
        func webView(
            _ view: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
            for action: WKNavigationAction, windowFeatures: WKWindowFeatures
        ) -> WKWebView? {
            view.load(action.request)
            return nil
        }
    }
}
