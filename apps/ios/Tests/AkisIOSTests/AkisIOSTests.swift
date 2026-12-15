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

@Test func remoteClientPairListAddChunkedUploadAndWebSocket() async throws {
    let cfg = URLSessionConfiguration.ephemeral
    cfg.protocolClasses = [MockAkisURLProtocol.self]
    let session = URLSession(configuration: cfg)
    let client = AkisRemoteClient(session: session)

    let receivedChunks = NSLock()
    nonisolated(unsafe) var offsets: [Int] = []

    MockAkisURLProtocol.lock.withLock {
        MockAkisURLProtocol.handler = { req in
            let url = req.url!
            let path = url.path
            if path == "/api/pair" {
                let json = #"{"token":"tok_abc","server_name":"MacBook","fingerprint":"fp99"}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            #expect(req.value(forHTTPHeaderField: "Authorization") == "Bearer tok_abc")
            if path == "/api/v1/downloads" && req.httpMethod == "GET" {
                let json = #"{"items":[{"id":7,"url":"https://example.com/a.iso","name":"a.iso","status":"done","downloaded":1024,"size":1024}]}"#
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if path == "/api/v1/downloads" && req.httpMethod == "POST" {
                let json = #"{"item":{"id":8,"url":"https://example.com/b.zip","name":"b.zip","status":"running","downloaded":0,"size":null}}"#
                return (HTTPURLResponse(url: url, statusCode: 201, httpVersion: nil, headerFields: nil)!, Data(json.utf8))
            }
            if path == "/api/file" {
                let off = Int(req.value(forHTTPHeaderField: "X-Akis-Offset") ?? "-1") ?? -1
                receivedChunks.withLock { offsets.append(off) }
                #expect(req.value(forHTTPHeaderField: "X-Akis-Filename") == "photo.bin")
                #expect((req.value(forHTTPHeaderField: "X-Akis-Chunk-Sha256") ?? "").count == 64)
                #expect((req.value(forHTTPHeaderField: "X-Akis-Sha256") ?? "").count == 64)
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data("{}".utf8))
            }
            if path == "/api/forget-self" {
                return (HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil)!, Data("{}".utf8))
            }
            return (HTTPURLResponse(url: url, statusCode: 404, httpVersion: nil, headerFields: nil)!, Data())
        }
    }

    let pair = AkisPairPayload(host: "192.168.1.50", port: 8463, code: "123456")
    let peer = try await client.pair(payload: pair, deviceName: "iPhone")
    #expect(peer.token == "tok_abc")
    #expect(peer.name == "MacBook")

    let list = try await client.listDownloads(peer: peer)
    #expect(list.count == 1)
    #expect(list[0].name == "a.iso")

    let added = try await client.addDownload(peer: peer, url: "https://example.com/b.zip", name: "b.zip")
    #expect(added.id == 8)

    // 10 KiB dosyayı 4 KiB parçalarla yükle (3 parça: 0, 4096, 8192) ve SHA-256 doğrula.
    let blob = Data(repeating: 0xAB, count: 10_240)
    let receipt = try await client.uploadFileChunked(peer: peer, fileName: "photo.bin", data: blob, chunkSize: 4096)
    #expect(receipt.chunksSent == 3)
    #expect(receipt.totalBytes == 10_240)
    #expect(offsets == [0, 4096, 8192])
    try AkisBackgroundSession.verifyDownloadedData(blob, expectedSha256: receipt.sha256)

    // WebSocket URL üretimi.
    let wsReq = try client.webSocketRequest(peer: peer)
    #expect(wsReq.url?.absoluteString == "wss://192.168.1.50:8463/api/v1/ws")
    #expect(wsReq.value(forHTTPHeaderField: "Authorization") == "Bearer tok_abc")

    try await client.forgetSelf(peer: peer)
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
