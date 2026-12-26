import SwiftUI

@main
struct KanjiPhoneApp: App {
    @StateObject private var model = PhoneModel()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            Group {
                if let page = model.page {
                    WebScreen(page: page).ignoresSafeArea()
                } else {
                    ContentUnavailableView("Can't open your data", systemImage: "exclamationmark.triangle", description: Text(model.problem))
                }
            }
            .background(Color(red: 0x1c / 255, green: 0x1a / 255, blue: 0x47 / 255).ignoresSafeArea())
            .preferredColorScheme(.dark)
            .sheet(isPresented: $model.pairing) {
                if let sync = model.sync { PairSheet(sync: sync, scanned: model.scanned) }
            }
            .onOpenURL { url in
                guard let key = PairKey(url: url) else { return }
                model.scanned = key
                model.pairing = true
            }
        }
        .onChange(of: phase, initial: true) { _, now in
            if now == .active { model.sync?.open() }
            if now == .background { model.sync?.close() }
        }
    }
}

@MainActor
final class PhoneModel: ObservableObject {
    @Published var pairing = false
    @Published var scanned: PairKey?
    @Published private(set) var problem = ""
    private(set) var page: Page?
    private(set) var sync: PhoneSync?
    private var watcher: NSObjectProtocol?

    init() {
        do {
            let database = URL.applicationSupportDirectory.appending(path: "kanji.db")
            let seed = Bundle.main.url(forResource: "seed", withExtension: "db")
            let core = try KanjiCore(database: database, seed: seed)
            let page = Page(core: core)
            let sync = PhoneSync(core: core)
            page.onAction = { [weak self] action in
                if action == "pair" { self?.scanned = nil; self?.pairing = true }
                if action == "sync" { sync.sync() }
            }
            sync.onStatus = { page.show(status: $0) }
            sync.onChange = { page.refresh() }
            page.show(status: sync.status)
            watcher = NotificationCenter.default.addObserver(forName: .kanjiSaved, object: nil, queue: .main) { _ in
                MainActor.assumeIsolated { sync.saved() }
            }
            self.page = page
            self.sync = sync
            pairing = !sync.paired
        } catch {
            problem = error.localizedDescription
        }
    }
}

struct PairSheet: View {
    @ObservedObject var sync: PhoneSync
    let scanned: PairKey?
    @State private var code = ""
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                if let scanned {
                    Section {
                        Button("Pair with This Mac") { pair(scanned) }
                    } footer: {
                        Text("Only continue if you just scanned the code in Kanji Sky on your own Mac. Your progress on both devices will be merged.")
                    }
                } else {
                    Section {
                        Text("1. Open Kanji Sky on your Mac.")
                        Text("2. In its menu bar choose Kanji Sky, then Pair iPhone…")
                        Text("3. Scan the code with the iPhone's Camera app and tap the link.")
                    } footer: {
                        Text("Pair before you study here, so your progress comes over from the Mac first.")
                    }
                    Section("Or type the code") {
                        TextField("ABCD 1234 …", text: $code)
                            .font(.body.monospaced())
                            .textInputAutocapitalization(.characters)
                            .autocorrectionDisabled()
                        Button("Pair") {
                            if let key = PairKey(code: code) { pair(key) }
                        }
                        .disabled(PairKey(code: code) == nil)
                    }
                }
            }
            .navigationTitle("Sync with your Mac")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(sync.paired ? "Cancel" : "Not Now") { dismiss() }
                }
            }
        }
    }

    private func pair(_ key: PairKey) {
        sync.pair(key)
        dismiss()
    }
}
