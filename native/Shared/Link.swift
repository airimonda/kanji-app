import CryptoKit
import Foundation
import Network
import Security

/// The secret both devices share after pairing. It encrypts every sync and is
/// kept in the keychain.
struct PairKey: Equatable {
    let bytes: Data

    init() {
        bytes = SymmetricKey(size: .bits128).withUnsafeBytes { Data($0) }
    }

    init?(bytes: Data) {
        guard bytes.count == 16 else { return nil }
        self.bytes = bytes
    }

    /// From a scanned link or a typed code: 32 hex digits, spaces allowed.
    init?(code: String) {
        let hex = code.filter { !$0.isWhitespace && $0 != "-" }
        guard hex.count == 32, hex.allSatisfy(\.isHexDigit) else { return nil }
        var bytes = Data()
        var rest = Substring(hex)
        while !rest.isEmpty {
            bytes.append(UInt8(rest.prefix(2), radix: 16)!)
            rest = rest.dropFirst(2)
        }
        self.bytes = bytes
    }

    init?(url: URL) {
        guard url.scheme == "kanjisky", url.host() == "pair", let code = url.fragment() else { return nil }
        self.init(code: code)
    }

    private var hex: String { bytes.map { String(format: "%02X", $0) }.joined() }
    var url: URL { URL(string: "kanjisky://pair#\(hex)")! }
    /// In groups of four, for typing.
    var code: String {
        stride(from: 0, to: 32, by: 4).map { String(hex.dropFirst($0).prefix(4)) }.joined(separator: " ")
    }

    /// What the Mac calls itself on the network. Says nothing about its owner.
    var serviceName: String {
        SHA256.hash(data: Data("name".utf8) + bytes).prefix(6).map { String(format: "%02x", $0) }.joined()
    }

    // Keychain

    private static let query: [CFString: Any] = [
        kSecClass: kSecClassGenericPassword,
        kSecAttrService: "io.github.airimonda.kanjisky.pair",
        kSecAttrAccount: "pair",
    ]

    static func load() -> PairKey? {
        #if DEBUG
        // Tests bring their own code and leave the keychain alone.
        if let code = ProcessInfo.processInfo.environment["KANJI_TEST_CODE"] { return PairKey(code: code) }
        #endif
        var found: CFTypeRef?
        let query = query.merging([kSecReturnData: true]) { $1 }
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess else { return nil }
        return (found as? Data).flatMap(PairKey.init(bytes:))
    }

    func save() {
        SecItemDelete(Self.query as CFDictionary)
        let item = Self.query.merging([
            kSecValueData: bytes, kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlock,
        ]) { $1 }
        SecItemAdd(item as CFDictionary, nil)
    }
}

/// One connection that carries whole messages: four bytes of length, then text.
final class Link {
    static let service = "_kanjisky._tcp"
    private static let largest = 200_000_000
    let connection: NWConnection

    init(_ connection: NWConnection) {
        self.connection = connection
    }

    /// TLS with the shared secret on both sides: no pairing, no connection.
    static func parameters(_ key: PairKey) -> NWParameters {
        let tls = NWProtocolTLS.Options()
        let options = tls.securityProtocolOptions
        let secret = HMAC<SHA256>.authenticationCode(for: Data("kanjisky sync".utf8), using: SymmetricKey(data: key.bytes))
        let psk = Data(secret).withUnsafeBytes { DispatchData(bytes: $0) }
        let identity = Data("kanjisky".utf8).withUnsafeBytes { DispatchData(bytes: $0) }
        sec_protocol_options_add_pre_shared_key(options, psk as __DispatchData, identity as __DispatchData)
        sec_protocol_options_append_tls_ciphersuite(options, tls_ciphersuite_t(rawValue: UInt16(TLS_PSK_WITH_AES_128_GCM_SHA256))!)
        sec_protocol_options_set_max_tls_protocol_version(options, .TLSv12)
        let tcp = NWProtocolTCP.Options()
        tcp.enableKeepalive = true
        tcp.connectionTimeout = 8
        let parameters = NWParameters(tls: tls, tcp: tcp)
        // Also works without a router, device to device.
        parameters.includePeerToPeer = true
        return parameters
    }

    func start(on queue: DispatchQueue) async throws {
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
            // Only touched on `queue`, one state at a time.
            nonisolated(unsafe) var waiting: CheckedContinuation<Void, Error>? = done
            connection.stateUpdateHandler = { state in
                switch state {
                case .ready: waiting?.resume(); waiting = nil
                case .failed(let error), .waiting(let error): waiting?.resume(throwing: error); waiting = nil
                case .cancelled: waiting?.resume(throwing: CancellationError()); waiting = nil
                default: break
                }
            }
            connection.start(queue: queue)
        }
    }

    func send(_ message: Data) async throws {
        var length = UInt32(message.count).bigEndian
        let framed = Data(bytes: &length, count: 4) + message
        try await withCheckedThrowingContinuation { (done: CheckedContinuation<Void, Error>) in
            connection.send(content: framed, completion: .contentProcessed { error in
                if let error { done.resume(throwing: error) } else { done.resume() }
            })
        }
    }

    /// nil when the other side has hung up.
    func receive() async throws -> Data? {
        guard let head = try await read(4) else { return nil }
        let length = head.reduce(0) { $0 << 8 | Int($1) }
        guard length <= Self.largest else { throw URLError(.dataLengthExceedsMaximum) }
        guard let body = try await read(length) else { throw URLError(.networkConnectionLost) }
        return body
    }

    private func read(_ count: Int) async throws -> Data? {
        if count == 0 { return Data() }
        return try await withCheckedThrowingContinuation { done in
            connection.receive(minimumIncompleteLength: count, maximumLength: count) { data, _, _, error in
                if let error {
                    done.resume(throwing: error)
                } else {
                    done.resume(returning: data?.count == count ? data : nil)
                }
            }
        }
    }

    func close() {
        connection.cancel()
    }
}
