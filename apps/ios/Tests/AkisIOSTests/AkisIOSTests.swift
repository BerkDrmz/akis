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
