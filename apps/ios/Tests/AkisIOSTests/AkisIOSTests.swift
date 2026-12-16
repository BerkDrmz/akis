import Foundation
import Testing
@testable import AkisIOS

@Test func pairUriAndChunkingAndStorePolicy() {
    let parsed = AkisPairPayload.parse(
        uri: "akis://pair?host=192.168.1.25&port=8463&code=482910&fp=abc123"
    )
    #expect(parsed == AkisPairPayload(host: "192.168.1.25", port: 8463, code: "482910", fingerprint: "abc123"))
    #expect(AkisPairPayload.parse(uri: "akis://pair?host=192.168.1.25&code=short") == nil)
    #expect(AkisPairPayload.parse(uri: "https://example.com") == nil)

    // N03 4 MiB parça bölme ve SHA-256 doğrulama.
    let chunks = AkisChunkVerifier.splitChunks(totalBytes: 9 * 1024 * 1024)
    #expect(chunks.count == 3)
    #expect(chunks[0] == 0..<(4 * 1024 * 1024))
    #expect(chunks[2] == (8 * 1024 * 1024)..<(9 * 1024 * 1024))
    let sha = AkisChunkVerifier.sha256Hex(Data("akis".utf8))
    #expect(sha.count == 64)

    // App Store kısıtlama politikası.
    #expect(AkisStorePolicy.isRestrictedInAppStore(urlString: "https://www.youtube.com/watch?v=abc"))
    #expect(!AkisStorePolicy.isRestrictedInAppStore(urlString: "https://releases.ubuntu.com/24.04.iso"))

    // Share Extension derin bağlantısı.
    let link = AkisShareBridge.makeAddDeepLink(url: "https://example.com/a.zip", queue: true)
    #expect(link?.absoluteString.contains("akis://add") == true)
    #expect(link?.absoluteString.contains("queue=1") == true)
}

@MainActor
@Test func downloadStoreAddPauseAndUndoDelete() {
    let store = AkisDownloadStore()
    let item = store.add(url: "https://cdn.example/demo.zip", queue: false)
    #expect(store.items.count == 1)
    #expect(item.name == "demo.zip")
    #expect(store.items[0].status == .running)

    store.togglePause(id: item.id)
    #expect(store.items[0].status == .paused)

    store.removeWithUndo(id: item.id)
    #expect(store.items.isEmpty)
    store.undoDelete()
    #expect(store.items.count == 1)
}

final class MockAkisURLProtocol: URLProtocol, @unchecked Sendable {
    static let lock = NSLock()
    nonisolated(unsafe) static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let fn = Self.handler
        Self.lock.unlock()
        guard let fn else {
            client?.urlProtocol(self, didFailWithError: AkisRemoteError.invalidResponse)
            return
        }
        do {
            let (resp, data) = try fn(request)
            client?.urlProtocol(self, didReceive: resp, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

@Test func remoteClientSpeaksTheDesktopRemoteProtocol() async throws {
    let cfg = URLSessionConfiguration.ephemeral
    cfg.protocolClasses = [MockAkisURLProtocol.self]
    let session = URLSession(configuration: cfg)
    let client = AkisRemoteClient(session: session)

    let lock = NSLock()
    nonisolated(unsafe) var offsets: [Int] = []
    nonisolated(unsafe) var actions: [String] = []
    nonisolated(unsafe) var addBody: [String: Any] = [:]
    nonisolated(unsafe) var forced409 = false

    func body(_ req: URLRequest) -> Data {
        if let d = req.httpBody { return d }
        guard let stream = req.httpBodyStream else { return Data() }
        stream.open()
        defer { stream.close() }
        var out = Data()
        var buf = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let n = stream.read(&buf, maxLength: buf.count)
            if n <= 0 { break }
            out.append(buf, count: n)
        }
        return out
    }

    MockAkisURLProtocol.lock.withLock {
        MockAkisURLProtocol.handler = { req in
            let url = req.url!
            let path = url.path
            func reply(_ code: Int, _ json: String) -> (HTTPURLResponse, Data) {
                (HTTPURLResponse(url: url, statusCode: code, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            #expect(url.scheme == "https")
            if path == "/api/pair" {
                return reply(200, #"{"device_id":"d1","token":"tok_abc","device_name":"MacBook","fingerprint":"AB"}"#)
            }
            #expect(req.value(forHTTPHeaderField: "Authorization") == "Bearer tok_abc")
            switch (req.httpMethod ?? "", path) {
            case ("GET", "/api/downloads"):
                return reply(200, #"{"counts":{"all":1},"items":[{"id":7,"url":"https://example.com/a.iso","name":"a.iso","status":"done","downloaded":1024,"size":1024,"bps":0.0,"error":null}]}"#)
            case ("POST", "/api/add"):
                lock.withLock {
                    addBody = (try? JSONSerialization.jsonObject(with: body(req)) as? [String: Any]) ?? [:]
                }
                return reply(200, #"{"mode":"url","id":8,"item":{"id":8,"url":"https://example.com/b.zip","name":"b.zip","status":"queued","downloaded":0,"size":null}}"#)
            case ("POST", let p) where p.hasPrefix("/api/downloads/"):
                lock.withLock { actions.append(p) }
                return reply(200, "{}")
            case ("GET", let p) where p.hasPrefix("/api/file/"):
                // Masaüstünde ilk 4 KiB zaten var: gönderim oradan sürmeli.
                #expect(p == "/api/file/tx-" + String(AkisChunkVerifier.sha256Hex(Data(repeating: 0xAB, count: 10_240)).prefix(16)))
                return reply(200, #"{"received_bytes":4096}"#)
            case ("POST", "/api/file"):
                let off = Int(req.value(forHTTPHeaderField: "X-Chunk-Offset") ?? "-1") ?? -1
                let total = Int(req.value(forHTTPHeaderField: "X-Total-Size") ?? "-1") ?? -1
                #expect(req.value(forHTTPHeaderField: "X-File-Name") == "Fotograf_.bin")
                #expect(req.value(forHTTPHeaderField: "X-Transfer-Id")?.hasPrefix("tx-") == true)
                #expect((req.value(forHTTPHeaderField: "X-File-Sha256") ?? "").count == 64)
                let n = body(req).count
                return lock.withLock {
                    offsets.append(off)
                    // İkinci parçada alıcı yeniden başlamış gibi davran: 409 ile 4096'ya döndür.
                    if off == 8192 && !forced409 {
                        forced409 = true
                        return reply(409, #"{"error":"gap in transfer","received_bytes":4096}"#)
                    }
                    if off + n >= total {
                        return reply(200, #"{"complete":true,"path":"/dl/Fotograf_.bin","bytes":10240}"#)
                    }
                    return reply(202, #"{"complete":false,"received_bytes":\#(off + n)}"#)
                }
            case ("POST", "/api/forget-self"):
                return reply(200, "{}")
            default:
                return reply(404, #"{"error":"not found"}"#)
            }
        }
    }

    let pair = AkisPairPayload(host: "192.168.1.50", port: 8463, code: "123456")
    let peer = try await client.pair(payload: pair, deviceName: "iPhone")
    #expect(peer.token == "tok_abc")
    #expect(peer.name == "MacBook")
    #expect(peer.baseURL == "https://192.168.1.50:8463")

    let list = try await client.listDownloads(peer: peer)
    #expect(list.count == 1)
    #expect(list[0].name == "a.iso")

    let added = try await client.addDownload(peer: peer, url: "https://example.com/b.zip", name: "b.zip", queue: true)
    #expect(added.mode == "url")
    #expect(added.id == 8)
    #expect(added.item?.status == "queued")
    lock.withLock {
        #expect(addBody["url"] as? String == "https://example.com/b.zip")
        #expect(addBody["queue"] as? Bool == true)
    }

    try await client.perform(.pause, id: 8, peer: peer)
    try await client.perform(.remove, id: 8, peer: peer)
    lock.withLock { #expect(actions == ["/api/downloads/8/pause", "/api/downloads/8/remove"]) }

    // 10 KiB, 4 KiB parçalar: 4096'dan devam, 8192'de 409 ile 4096'ya geri, sonra tamam.
    let blob = Data(repeating: 0xAB, count: 10_240)
    let receipt = try await client.uploadFileChunked(peer: peer, fileName: "Fotoğraf€.bin", data: blob, chunkSize: 4096)
    #expect(receipt.resumedFrom == 4096)
    #expect(receipt.totalBytes == 10_240)
    #expect(receipt.savedPath == "/dl/Fotograf_.bin")
    lock.withLock { #expect(offsets == [4096, 8192, 4096, 8192]) }
    try AkisBackgroundSession.verifyDownloadedData(blob, expectedSha256: receipt.sha256)

    try await client.forgetSelf(peer: peer)
}

@Test func pinnedClientRefusesPeersWithoutFingerprint() async {
    let client = AkisRemoteClient()
    let peer = AkisRemotePeer(id: "x", name: "x", baseURL: "https://127.0.0.1:1", token: "t", fingerprint: "")
    await #expect(throws: AkisRemoteError.notPinned) {
        _ = try await client.listDownloads(peer: peer)
    }
    await #expect(throws: AkisRemoteError.missingFingerprint) {
        _ = try await client.pair(payload: AkisPairPayload(host: "127.0.0.1", port: 1, code: "123456"), deviceName: "t")
    }
    #expect(AkisRemoteError.notPinned.localizedDescription.isEmpty == false)
}

@Test func pinningFingerprintNormalization() {
    let colon = (0..<32).map { _ in "AB" }.joined(separator: ":")
    #expect(AkisPinningDelegate.normalize(colon) == String(repeating: "ab", count: 32))
    #expect(AkisPinningDelegate.normalize("abc123") == nil)
    #expect(AkisPinningDelegate.normalize(String(repeating: "zz", count: 32)) == nil)
    #expect(AkisRemoteClient.pinned(to: colon) != nil)
    #expect(AkisRemoteClient.pinned(to: "fp99") == nil)
    #expect(AkisPinningDelegate.sha256Hex(Data("abc".utf8)) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
}

/// Gerçek masaüstü sunucusuyla uçtan uca deneme; yalnızca `AKIS_E2E_PAIR_URI` verildiğinde çalışır
/// (`akis pair --listen 127.0.0.1 --json` çıktısındaki `qr_uri`). Geçici bir veritabanıyla kullanın.
@Test(.enabled(if: ProcessInfo.processInfo.environment["AKIS_E2E_PAIR_URI"] != nil))
func endToEndAgainstDesktopServer() async throws {
    let env = ProcessInfo.processInfo.environment
    let payload = try #require(AkisPairPayload.parse(uri: env["AKIS_E2E_PAIR_URI"] ?? ""))
    let client = AkisRemoteClient()

    // Yanlış parmak iziyle eşleştirme bağlantıyı kesmeli (kod harcanmaz).
    let wrong = AkisPairPayload(
        host: payload.host, port: payload.port, code: payload.code,
        fingerprint: String(repeating: "00", count: 32)
    )
    await #expect(throws: (any Error).self) {
        _ = try await client.pair(payload: wrong, deviceName: "iOS e2e")
    }

    let peer = try await client.pair(payload: payload, deviceName: "iOS e2e")
    #expect(peer.fingerprint == AkisPinningDelegate.normalize(payload.fingerprint ?? ""))

    let added = try await client.addDownload(
        peer: peer, url: "https://example.invalid/akis-e2e.zip", queue: true
    )
    #expect(added.mode == "url")
    let list = try await client.listDownloads(peer: peer)
    #expect(list.contains { $0.id == added.id && $0.status == "queued" })
    try await client.perform(.remove, id: added.id, peer: peer)
    #expect(try await client.listDownloads(peer: peer).contains { $0.id == added.id } == false)

    // 9 MiB: üç parça; masaüstü SHA-256 ile doğrular.
    var blob = Data(count: 9 * 1024 * 1024)
    for i in stride(from: 0, to: blob.count, by: 4096) { blob[i] = UInt8(truncatingIfNeeded: i / 4096) }
    let receipt = try await client.uploadFileChunked(peer: peer, fileName: "Fotoğraf e2e.bin", data: blob)
    #expect(receipt.chunksSent == 3)
    #expect(receipt.savedPath?.hasSuffix("Fotograf e2e.bin") == true)
    if let out = env["AKIS_E2E_RECEIPT"] {
        try JSONEncoder().encode(receipt).write(to: URL(fileURLWithPath: out))
    }

    try await client.forgetSelf(peer: peer)
    await #expect(throws: (any Error).self) {
        _ = try await client.listDownloads(peer: peer)
    }
}
