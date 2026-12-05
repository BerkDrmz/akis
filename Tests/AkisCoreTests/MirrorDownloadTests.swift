import CryptoKit
import Foundation
import Testing
@testable import AkisCore

struct MirrorDownloadTests {
    @Test @MainActor func requiresDistinctApprovedAddressesAndDigest() throws {
        let root = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: root) }
        let folder = try DownloadFolder(url: root)
        let queue = DownloadQueue(directory: root.appending(path: "queue"))
        queue.setQueueHold(true)
        let source = try DownloadRules.url("https://primary.invalid/book.zip")
        let mirror = try DownloadRules.url("https://mirror.invalid/book.zip")
        #expect(throws: DownloadIssue.mirrorDigest) {
            try queue.addMirrored(source, mirrors: [mirror], digest: nil, folder: folder)
        }
        #expect(throws: DownloadIssue.invalidMirrors) {
            try queue.addMirrored(source, mirrors: [source], digest: MirrorFixture.digest, folder: folder)
        }
        #expect(queue.transfers.isEmpty)
    }

    @Test(arguments: ["missing", "mismatch"])
    @MainActor func switchesSourcesAndPublishesOnlyTheVerifiedFile(_ primaryPath: String) async throws {
        let root = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: root) }
        let configuration = DownloadTransport.configuration()
        configuration.protocolClasses = [MirrorFixture.self]
        let queue = DownloadQueue(directory: root.appending(path: "queue"), configuration: configuration)
        let folder = try DownloadFolder(url: root)
        let source = try DownloadRules.url("https://primary.invalid/\(primaryPath)")
        let mirror = try DownloadRules.url("https://mirror.invalid/verified.zip")
        try queue.addMirrored(source, mirrors: [mirror], digest: MirrorFixture.digest, folder: folder)
        let deadline = ContinuousClock.now.advanced(by: .seconds(5))
        while queue.transfers.first?.state != .completed, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        let job = try #require(queue.transfers.first)
        #expect(queue.transfers.count == 1)
        try #require(job.state == .completed)
        #expect(job.source == source)
        #expect(job.activeSource == mirror)
        #expect(job.mirrorNumber == 1)
        #expect(job.digest == MirrorFixture.digest)
        #expect(try queue.transfers.map(\.name) == FileManager.default.contentsOfDirectory(atPath: root.path)
            .filter { $0 != "queue" })
        let persisted = try DownloadStorage(root.appending(path: "queue")).load()
        #expect(persisted.transfers.first?.activeSource == mirror)
    }

    @Test @MainActor func renewingALinkClearsPartialDataAndWaitsForResume() throws {
        let root = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: root) }
        let store = try DownloadStorage(root.appending(path: "queue"))
        let folder = try DownloadFolder(url: root)
        var previous = Transfer(source: try DownloadRules.url("https://primary.invalid/file.zip?expired"),
                                folder: folder, expectedDigest: MirrorFixture.digest)
        previous.state = .failed
        previous.hasStagedFile = true
        previous.received = 2
        previous.resumeData = Data([1])
        try Data([1, 2]).write(to: store.staged(previous.id))
        var snapshot = QueueSnapshot()
        snapshot.transfers = [previous]
        try store.save(snapshot)
        let queue = DownloadQueue(directory: root.appending(path: "queue"))
        #expect(throws: DownloadIssue.invalidURL) {
            try queue.refreshSource(previous.id, address: "http://primary.invalid/file.zip?new")
        }
        try queue.refreshSource(previous.id, address: "https://mirror.invalid/file.zip?new")
        let updated = try #require(queue.transfers.first)
        #expect(updated.id == previous.id)
        #expect(updated.state == .paused)
        #expect(updated.activeSource.host == "mirror.invalid")
        #expect(updated.expectedDigest == previous.expectedDigest)
        #expect(updated.resumeData == nil)
        #expect(updated.received == 0)
        #expect(!FileManager.default.fileExists(atPath: store.staged(previous.id).path))
        #expect(try store.load().transfers.first?.activeSource == updated.activeSource)
    }

    private func temporaryFolder() throws -> URL {
        let url = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }
}

private final class MirrorFixture: URLProtocol, @unchecked Sendable {
    static let size = RangeRepresentation.minimumSize
    static let digest = SHA256.hash(data: Data(repeating: 65, count: Int(size)))
        .map { String(format: "%02x", $0) }.joined()

    override class func canInit(with request: URLRequest) -> Bool {
        ["primary.invalid", "mirror.invalid"].contains(request.url?.host)
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url else { return }
        if request.httpMethod == "HEAD" {
            respond(url, status: 200, headers: ["Accept-Ranges": "bytes", "ETag": "\"v1\"",
                                               "Content-Length": String(Self.size)])
        } else if url.path == "/missing" {
            respond(url, status: 404, headers: [:])
        } else {
            let bounds = (request.value(forHTTPHeaderField: "Range") ?? "").dropFirst(6).split(separator: "-")
            guard bounds.count == 2, let low = Int64(bounds[0]), let high = Int64(bounds[1]),
                  low >= 0, high >= low, high < Self.size else {
                client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
                return
            }
            let count = Int(high - low + 1)
            let data = Data(repeating: url.host == "mirror.invalid" ? 65 : 66, count: count)
            respond(url, status: 206, headers: ["Content-Range": "bytes \(low)-\(high)/\(Self.size)",
                                               "ETag": "\"v1\"", "Content-Length": String(count)], body: data)
        }
    }

    private func respond(_ url: URL, status: Int, headers: [String: String], body: Data? = nil) {
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        if let body { client?.urlProtocol(self, didLoad: body) }
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
