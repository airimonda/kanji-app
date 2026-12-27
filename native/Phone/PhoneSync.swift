import Network
import os
import SwiftUI

/// Finds the paired Mac and syncs: when the app opens, after every change and
/// every 20 seconds while it is open.
@MainActor
final class PhoneSync: ObservableObject {
    @Published private(set) var paired: Bool
    @Published private(set) var status = ""
    private let core: KanjiCore
    private let queue = DispatchQueue(label: "sync")
    private var key: PairKey?
    private var browser: NWBrowser?
    private var mac: NWEndpoint?
    private var busy = false
    private var again = false
    private var timer: Task<Void, Never>?
    private var soon: Task<Void, Never>?
    var onChange: () -> Void = {}
    var onStatus: (String) -> Void = { _ in }

    init(core: KanjiCore) {
        self.core = core
        key = PairKey.load()
        paired = key != nil
        status = key == nil ? "Not paired with a Mac yet" : "Looking for your Mac…"
    }

    func pair(_ new: PairKey) {
        new.save()
        key = new
        paired = true
        report("Looking for your Mac…")
        open()
    }

    /// The app came to the front.
    func open() {
        guard let key else { return }
        browser?.cancel()
        mac = nil
        #if DEBUG
        // The simulator can reach the Mac app without the network.
        if let port = ProcessInfo.processInfo.environment["KANJI_TEST_PORT"].flatMap(NWEndpoint.Port.init) {
            mac = .hostPort(host: "127.0.0.1", port: port)
            sync()
            startTimer()
            return
        }
        #endif
        let parameters = NWParameters()
        parameters.includePeerToPeer = true
        let browser = NWBrowser(for: .bonjour(type: Link.service, domain: nil), using: parameters)
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            let found = results.map(\.endpoint).first {
                if case .service(let name, _, _, _) = $0 { return name == key.serviceName }
                return false
            }
            Task { @MainActor in
                guard let self, self.key == key else { return }
                let isNew = found != nil && self.mac == nil
                self.mac = found
                if isNew { self.sync() }
            }
        }
        browser.stateUpdateHandler = { [weak self] state in
            guard case .waiting = state else { return }
            Task { @MainActor in
                self?.report("Allow Local Network for Kanji Sky in iPhone Settings, then come back.")
            }
        }
        browser.start(queue: queue)
        self.browser = browser
        startTimer()
    }

    private func startTimer() {
        timer?.cancel()
        timer = Task { [weak self] in
            try? await Task.sleep(for: .seconds(6))
            while !Task.isCancelled {
                self?.sync()
                try? await Task.sleep(for: .seconds(20))
            }
        }
    }

    /// The app went to the back: finish what is running, then stop.
    func close() {
        timer?.cancel()
        soon?.cancel()
        let task = UIApplication.shared.beginBackgroundTask()
        Task {
            await run()
            browser?.cancel()
            browser = nil
            UIApplication.shared.endBackgroundTask(task)
        }
    }

    /// Something was saved: sync in a moment, once for a quick series.
    func saved() {
        soon?.cancel()
        soon = Task {
            try? await Task.sleep(for: .seconds(1.5))
            if !Task.isCancelled { sync() }
        }
    }

    func sync() {
        Task { await run() }
    }

    private func run() async {
        guard !busy else {
            again = true
            return
        }
        guard let key else { return }
        guard let mac else {
            report("Mac not found. Open Kanji Sky on your Mac, on the same Wi-Fi.")
            return
        }
        busy = true
        do {
            try await talk(to: mac, key)
            report("Synced at \(Date.now.formatted(date: .omitted, time: .shortened))")
        } catch is CancellationError {
            report("Your Mac was found but didn't answer. On the Mac, open System Settings, Network, Firewall, Options, and allow incoming connections for Kanji Sky.")
        } catch {
            report("Sync didn't finish, trying again soon. \(error.localizedDescription)")
        }
        busy = false
        if again {
            again = false
            sync()
        }
    }

    private func talk(to mac: NWEndpoint, _ key: PairKey) async throws {
        let link = Link(NWConnection(to: mac, using: Link.parameters(key)))
        defer { link.close() }
        try await limited(link) { try await link.start(on: self.queue) }
        var done = try await ask(link, .hello)
        if !done.message.isEmpty { done = try await ask(link, .state) }
        if done.changed { onChange() }
        // Speech, a piece at a time. The first time it is a lot.
        while !(try await ask(link, .clips).message.isEmpty) {
            report("Getting speech from your Mac…")
        }
    }

    /// A Mac that goes to sleep in the middle must not hold this up.
    private func limited<T>(_ link: Link, _ work: () async throws -> T) async throws -> T {
        let limit = Task {
            try await Task.sleep(for: .seconds(15))
            link.close()
        }
        defer { limit.cancel() }
        return try await work()
    }

    private func ask(_ link: Link, _ step: KanjiCore.SyncStep) async throws -> (message: Data, changed: Bool) {
        let core = core
        try await link.send(await Task.detached { try core.sync(step).message }.value)
        guard let reply = try await limited(link, { try await link.receive() }) else { throw URLError(.networkConnectionLost) }
        return try await Task.detached { try core.sync(.finish, reply) }.value
    }

    private func report(_ text: String) {
        if text != status { Logger(subsystem: "kanjisky", category: "sync").notice("\(text, privacy: .public)") }
        status = text
        onStatus(text)
    }
}
