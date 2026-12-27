import CoreImage.CIFilterBuiltins
import SwiftUI

@main
struct KanjiMacApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @StateObject private var model = MacModel()

    var body: some Scene {
        Window("Kanji Sky", id: "main") {
            Group {
                if let page = model.page {
                    WebScreen(page: page)
                } else {
                    ContentUnavailableView("Can't open your data", systemImage: "exclamationmark.triangle", description: Text(model.problem))
                }
            }
            .frame(minWidth: 360, minHeight: 560)
            .background(Color(red: 0x1c / 255, green: 0x1a / 255, blue: 0x47 / 255))
            .preferredColorScheme(.dark)
            .sheet(isPresented: $model.pairing) {
                if let sync = model.sync { PairSheet(sync: sync) }
            }
        }
        .defaultSize(width: 980, height: 820)
        .commands {
            CommandGroup(replacing: .newItem) {}
            CommandGroup(replacing: .appSettings) {
                Button("Settings…") { model.page?.open("settings") }.keyboardShortcut(",")
                Button("Pair iPhone…") { model.pairing = true }
            }
            CommandMenu("Go") {
                Button("Home") { model.page?.open("") }.keyboardShortcut("1")
                Button("Reviews") { model.page?.open("reviews") }.keyboardShortcut("2")
                Button("Lessons") { model.page?.open("lessons") }.keyboardShortcut("3")
                Button("Levels") { model.page?.open("levels") }.keyboardShortcut("4")
                Button("Library") { model.page?.open("items") }.keyboardShortcut("5")
                Button("Progress") { model.page?.open("progress") }.keyboardShortcut("6")
            }
        }
    }
}

/// Closing the window keeps the app running, so the iPhone can still sync.
final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { false }
}

@MainActor
final class MacModel: ObservableObject {
    @Published var pairing = false
    @Published private(set) var problem = ""
    private(set) var page: Page?
    private(set) var sync: MacSync?
    private var watcher: NSObjectProtocol?
    private var soon: Task<Void, Never>?

    init() {
        do {
            // The same file as the `kanji` command, unless a test names another.
            let usual = URL.applicationSupportDirectory.appending(path: "kanji-app/kanji.db")
            let other = ProcessInfo.processInfo.environment["KANJI_DB"].map { URL(filePath: $0) }
            let seed = Bundle.main.url(forResource: "seed", withExtension: "db")
            let core = try KanjiCore(database: other ?? usual, seed: seed)
            let page = Page(core: core)
            let sync = MacSync(core: core)
            page.onAction = { [weak self] action in
                if action == "pair" { self?.pairing = true }
            }
            sync.onStatus = { page.show(status: $0) }
            sync.onChange = { [weak self] in
                page.refresh()
                self?.write(core)
            }
            page.show(status: sync.status)
            sync.start()
            write(core)
            // New words and lessons added here get their text and speech.
            watcher = NotificationCenter.default.addObserver(forName: .kanjiSaved, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.writeSoon(core) }
            }
            self.page = page
            self.sync = sync
        } catch {
            problem = error.localizedDescription
        }
    }

    /// Once things have been quiet for a while.
    private func writeSoon(_ core: KanjiCore) {
        soon?.cancel()
        soon = Task {
            try? await Task.sleep(for: .seconds(20))
            if !Task.isCancelled { write(core) }
        }
    }

    /// Lessons unlocked on the iPhone get their mnemonics and speech here.
    private func write(_ core: KanjiCore) {
        Task.detached(priority: .utility) {
            if core.writeMissing(limit: 40) > 0 { await self.page?.refresh() }
        }
    }
}

struct PairSheet: View {
    @ObservedObject var sync: MacSync
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(spacing: 16) {
            Text("Pair your iPhone").font(.title2.bold())
            Text("Point the iPhone's Camera at this code and tap the link. Both devices need the same Wi-Fi.")
                .multilineTextAlignment(.center)
            if let image = Self.qr(sync.key.url.absoluteString) {
                Image(nsImage: image).interpolation(.none).resizable().frame(width: 220, height: 220)
                    .accessibilityLabel("Pairing code")
            }
            Text(sync.key.code).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
            Text("Keep this code to yourself. Anyone with it on your Wi-Fi can read and change your study data.")
                .font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Text(sync.status).font(.callout)
            HStack {
                Button("Make a New Code", role: .destructive) { sync.renew() }
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(24)
        .frame(width: 380)
    }

    static func qr(_ text: String) -> NSImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        guard let code = filter.outputImage else { return nil }
        // A white edge, or cameras can't find it on a dark window.
        let area = code.extent.insetBy(dx: -4, dy: -4)
        let framed = code.composited(over: CIImage(color: .white).cropped(to: area))
        guard let image = CIContext().createCGImage(framed, from: area) else { return nil }
        return NSImage(cgImage: image, size: area.size)
    }
}
