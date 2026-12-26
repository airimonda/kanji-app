import Foundation
import Network

/// The Mac waits; the iPhone finds it and starts every sync.
@MainActor
final class MacSync: ObservableObject {
    @Published private(set) var key: PairKey
    @Published private(set) var status = "Waiting for your iPhone"
    private let core: KanjiCore
    private let queue = DispatchQueue(label: "sync")
    private var listener: NWListener?
    var onChange: () -> Void = {}
    var onStatus: (String) -> Void = { _ in }

    init(core: KanjiCore) {
        self.core = core
        if let saved = PairKey.load() {
            key = saved
        } else {
            key = PairKey()
            key.save()
        }
    }

    func start() {
        listener?.cancel()
        do {
            let listener = try NWListener(using: Link.parameters(key))
            listener.service = NWListener.Service(name: key.serviceName, type: Link.service)
            listener.newConnectionHandler = { [weak self] connection in
                Task { await self?.talk(Link(connection)) }
            }
            listener.stateUpdateHandler = { [weak self] state in
                guard case .failed(let error) = state else { return }
                Task { @MainActor in
                    self?.report("Can't listen on the network: \(error.localizedDescription)")
                    try? await Task.sleep(for: .seconds(5))
                    self?.start()
                }
            }
            listener.start(queue: queue)
            self.listener = listener
        } catch {
            report("Can't listen on the network: \(error.localizedDescription)")
        }
    }

    /// Forget the paired iPhone.
    func renew() {
        key = PairKey()
        key.save()
        report("New code. Pair your iPhone again.")
        start()
    }

    private func talk(_ link: Link) async {
        defer { link.close() }
        do {
            try await link.start(on: queue)
            while let message = try await link.receive() {
                let core = core
                let answer = await Task.detached { () -> (Data, Bool) in
                    do {
                        let done = try core.sync(.answer, message)
                        return (done.message, done.changed)
                    } catch {
                        let text = try? JSONEncoder().encode(["error": error.localizedDescription])
                        return (text ?? Data(), false)
                    }
                }.value
                try await link.send(answer.0)
                report("Synced at \(Date.now.formatted(date: .omitted, time: .shortened))")
                if answer.1 { onChange() }
            }
        } catch {
            // The iPhone left or tries again by itself.
        }
    }

    private func report(_ text: String) {
        status = text
        onStatus(text)
    }
}
