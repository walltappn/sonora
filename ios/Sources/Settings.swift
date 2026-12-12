import SwiftUI

struct SettingsView: View {
    @Environment(Session.self) private var session
    @State private var choosing = false
    @State private var clearing = false

    var body: some View {
        Form {
            Section("Music service") {
                if let account = session.account {
                    LabeledContent(account.name, value: account.authenticated ? account.account : "Guest")
                    Button("Sign Out", role: .destructive) {
                        Task { await session.signOut(account.slug) }
                    }
                }
                Button(session.account == nil ? "Choose a Service" : "Switch Service") {
                    choosing = true
                }
            }
            Section("Playback") {
                Picker("Quality", selection: bind(\.quality, "quality")) {
                    Text("Hi-Res").tag("hi-res")
                    Text("Lossless").tag("lossless")
                    Text("High").tag("high")
                    Text("Normal").tag("normal")
                    Text("Low").tag("low")
                }
                Toggle("Gapless playback", isOn: bind(\.gapless, "gapless"))
                Toggle("Even out volume", isOn: bind(\.normalisation, "normalisation"))
                Toggle("Autoplay similar songs", isOn: bind(\.autoplay, "autoplay"))
                if session.account?.skips == true {
                    Toggle("Skip non-music parts", isOn: bind(\.sponsorblock, "sponsorblock"))
                }
                NavigationLink("Equalizer") { EqualizerView().modifier(MiniPlayerRoom()) }
            }
            LooksSettings()
            Section("Listening") {
                NavigationLink("Scrobbling") { ScrobblingView().modifier(MiniPlayerRoom()) }
                Button("Clear Listening History", role: .destructive) { clearing = true }
            }
            Section {
                Link("Source code", destination: URL(string: "https://github.com/sonorahq/sonora")!)
            } header: {
                Text("About")
            } footer: {
                Text("Driftwave is built on Sonora, free software under the GNU GPL v3 or later.")
            }
        }
        .navigationTitle("Settings")
        .sheet(isPresented: $choosing) { ServicesView() }
        .confirmationDialog(
            "Clear the history on this iPhone?", isPresented: $clearing, titleVisibility: .visible
        ) {
            Button("Clear History", role: .destructive) {
                Task { try? await Core.shared.run("clear_history") }
            }
        }
    }

    private func bind<T>(_ path: WritableKeyPath<Preferences, T>, _ key: String) -> Binding<T> {
        Binding {
            (session.state?.settings ?? Preferences())[keyPath: path]
        } set: { value in
            session.change { $0[keyPath: path] = value }
            session.set(key, value)
        }
    }
}

struct EqualizerView: View {
    @Environment(Session.self) private var session
    private let bands = ["31", "62", "125", "250", "500", "1k", "2k", "4k", "8k", "16k"]

    private var settings: Preferences { session.state?.settings ?? Preferences() }

    var body: some View {
        Form {
            Toggle(
                "Equalizer",
                isOn: Binding { settings.equalizer } set: { on in
                    session.change { $0.equalizer = on }
                    send()
                })
            Section {
                ForEach(bands.indices, id: \.self) { band in
                    HStack {
                        Text(bands[band]).frame(width: 44, alignment: .leading)
                        Slider(value: gain(band), in: -12...12, step: 0.5) { Text("\(bands[band]) Hz") }
                        Text("\(gain(band).wrappedValue, specifier: "%+.1f")")
                            .frame(width: 48, alignment: .trailing)
                    }
                    .font(.callout.monospacedDigit())
                }
            }
            .disabled(!settings.equalizer)
            Button("Reset") {
                session.change { $0.gains = [Double](repeating: 0, count: bands.count) }
                send()
            }
        }
        .navigationTitle("Equalizer")
    }

    private func gain(_ band: Int) -> Binding<Double> {
        Binding {
            settings.gains.indices.contains(band) ? settings.gains[band] : 0
        } set: { value in
            session.change { if $0.gains.indices.contains(band) { $0.gains[band] = value } }
            send()
        }
    }

    private func send() {
        let args: [String: Any] = ["enabled": settings.equalizer, "gains": settings.gains]
        Task { try? await Core.shared.run("equalizer", args) }
    }
}
