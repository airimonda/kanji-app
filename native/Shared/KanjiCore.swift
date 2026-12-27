import Foundation

/// The Rust core: database, grading, pages and sync. Safe to call from any thread.
final class KanjiCore: @unchecked Sendable {
    struct Failure: LocalizedError {
        let errorDescription: String?
    }

    private let core: OpaquePointer

    init(database: URL, seed: URL?) throws {
        var error = Reply()
        guard let core = kanji_open(database.path, seed?.path ?? "", &error) else {
            throw Failure(errorDescription: String(decoding: Self.take(error), as: UTF8.self))
        }
        self.core = core
    }

    private static func take(_ reply: Reply) -> Data {
        defer { kanji_free(reply) }
        guard let data = reply.data else { return Data() }
        return Data(bytes: data, count: reply.len)
    }

    func request(_ method: String, _ path: String, body: Data) -> (status: Int, mime: String, body: Data) {
        let reply = body.withUnsafeBytes {
            kanji_request(core, method, path, $0.bindMemory(to: UInt8.self).baseAddress, body.count)
        }
        let mime = reply.mime.map { String(cString: $0) } ?? "application/octet-stream"
        return (Int(reply.status), mime, Self.take(reply))
    }

    enum SyncStep: Int32 {
        case hello, state, answer, finish, clips
    }

    func sync(_ step: SyncStep, _ message: Data = Data()) throws -> (message: Data, changed: Bool) {
        let reply = message.withUnsafeBytes {
            kanji_sync(core, step.rawValue, $0.bindMemory(to: UInt8.self).baseAddress, message.count)
        }
        let (ok, changed) = (reply.status == 200, reply.changed)
        let data = Self.take(reply)
        guard ok else { throw Failure(errorDescription: String(decoding: data, as: UTF8.self)) }
        return (data, changed)
    }

    /// Mac only: Claude writes text for new items, and Kokoro reads them aloud. Returns how many.
    func writeMissing(limit: Int) -> Int {
        Int(kanji_write_missing(core, Int64(limit)))
    }
}
