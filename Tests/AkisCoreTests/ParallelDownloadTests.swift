import Foundation
import Testing
@testable import AkisCore

struct ParallelDownloadTests {
    @Test func dividesTheFullFileWithoutGapsAndRejectsUnexpectedResponses() throws {
        let representation = try #require(RangeRepresentation(probe: Fixture.response()))
        let ranges = representation.ranges
        #expect(ranges.count == 2)
        #expect(ranges[0].start == 0)
        #expect(ranges[0].end + 1 == ranges[1].start)
        #expect(ranges[1].end + 1 == representation.size)
        #expect(representation.matches(Fixture.response(range: ranges[0]), range: ranges[0]))
        #expect(!representation.matches(Fixture.response(range: ranges[1]), range: ranges[0]))
        #expect(!representation.matches(Fixture.response(range: ranges[0], etag: "\"changed\""), range: ranges[0]))
        #expect(!representation.matches(Fixture.response(range: ranges[0], encoding: "gzip"), range: ranges[0]))
        #expect(RangeRepresentation(probe: Fixture.response(etag: "W/\"weak\"")) == nil)
        #expect(RangeRepresentation(probe: Fixture.response(rangesAllowed: false)) == nil)
    }

    @Test func downloadsAndAssemblesOnlyMissingVerifiedParts() async throws {
        let root = try Fixture.directory()
        defer { try? FileManager.default.removeItem(at: root) }
        let folder = root.appending(path: "parts")
        let target = root.appending(path: "staged")
        let representation = try #require(RangeRepresentation(probe: Fixture.response()))
        let store = PartStore(folder: folder, representation: representation)
        try store.prepare()
        try Data(repeating: 65, count: Int(representation.ranges[0].count)).write(to: store.file(0))

        let configuration = DownloadTransport.configuration()
        configuration.protocolClasses = [FixtureProtocol.self]
        let engine = ParallelDownload(configuration: configuration)
        let result = try await engine.download(from: Fixture.url, into: target, retainingPartsAt: folder) { _, _ in }
        #expect(result?.size == Fixture.size)
        #expect(!FileManager.default.fileExists(atPath: store.file(1).appendingPathExtension("incomplete").path))
        let data = try Data(contentsOf: target)
        #expect(data.count == Int(Fixture.size))
        #expect(data.prefix(Int(representation.ranges[0].count)).allSatisfy { $0 == 65 })
        #expect(data.suffix(Int(representation.ranges[1].count)).allSatisfy { $0 == 66 })
    }

    @Test func incompatibleRangesNeverProduceAStagedFile() async throws {
        let root = try Fixture.directory()
        defer { try? FileManager.default.removeItem(at: root) }
        let target = root.appending(path: "staged")
        let configuration = DownloadTransport.configuration()
        configuration.protocolClasses = [FixtureProtocol.self]
        let engine = ParallelDownload(configuration: configuration)
        let result = try await engine.download(from: Fixture.changedURL, into: target,
                                               retainingPartsAt: root.appending(path: "parts")) { _, _ in }
        #expect(result == nil)
        #expect(!FileManager.default.fileExists(atPath: target.path))
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["AKIS_LIVE_TEST"] == "1"))
    func downloadsRealHTTPSRangesAndMatchesPublisherDigest() async throws {
        let root = try Fixture.directory()
        defer { try? FileManager.default.removeItem(at: root) }
        let target = root.appending(path: "staged")
        let url = try DownloadRules.url("https://nodejs.org/dist/v22.17.0/node-v22.17.0.tar.xz")
        let engine = ParallelDownload()
        let representation = try await engine.download(from: url, into: target,
                                                       retainingPartsAt: root.appending(path: "parts")) { _, _ in }
        #expect(representation?.size == 48_823_936)
        let (digest, bytes) = try DownloadPublication.hash(target)
        #expect(bytes == 48_823_936)
        #expect(digest == "7a3ef2aedb905ea7926e5209157266e2376a5db619d9ac0cba3c967f6f5db4f9")
    }

    @Test func newETagInvalidatesPreviouslyCompletedParts() throws {
        let root = try Fixture.directory()
        defer { try? FileManager.default.removeItem(at: root) }
        let original = try #require(RangeRepresentation(probe: Fixture.response()))
        let updated = try #require(RangeRepresentation(probe: Fixture.response(etag: "\"updated\"")))
        let previous = PartStore(folder: root, representation: original)
        try previous.prepare()
        try Data([65]).write(to: previous.file(0))
        let current = PartStore(folder: root, representation: updated)
        try current.prepare()
        #expect(!FileManager.default.fileExists(atPath: previous.file(0).path))
    }

    @Test @MainActor func heldQueueKeepsPriorityWhenReopened() throws {
        let root = try Fixture.directory()
        defer { try? FileManager.default.removeItem(at: root) }
        let queue = DownloadQueue(directory: root.appending(path: "queue"))
        queue.setQueueHold(true)
        queue.setAcceleration(false)
        let folder = try DownloadFolder(url: root)
        let links = [Fixture.url, Fixture.changedURL]
        try queue.add(links, digest: nil, folder: folder)
        let second = try #require(queue.transfers.last)
        queue.prioritize(second.id)
        #expect(queue.transfers.first?.id == second.id)
        #expect(queue.transfers.map(\.state) == [.queued, .queued])

        let restored = DownloadQueue(directory: root.appending(path: "queue"))
        #expect(restored.holdsQueue)
        #expect(!restored.accelerationEnabled)
        #expect(restored.transfers.first?.id == second.id)
        #expect(restored.transfers.map(\.state) == [.queued, .queued])
    }
}

private enum Fixture {
    static let url = URL(string: "https://fixture.invalid/file.dat")!
    static let changedURL = URL(string: "https://fixture.invalid/changed.dat")!
    static let size = RangeRepresentation.minimumSize

    static func directory() throws -> URL {
        let temporary = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: temporary, withIntermediateDirectories: true)
        return temporary
    }

    static func response(url: URL = url, range: ByteRange? = nil, etag: String = "\"v1\"",
                         encoding: String = "identity", rangesAllowed: Bool = true) -> HTTPURLResponse {
        var headers = [
            "Content-Length": String(range?.count ?? size),
            "ETag": etag,
            "Content-Encoding": encoding
        ]
        if rangesAllowed { headers["Accept-Ranges"] = "bytes" }
        if let range { headers["Content-Range"] = "bytes \(range.start)-\(range.end)/\(size)" }
        return HTTPURLResponse(url: url, statusCode: range == nil ? 200 : 206,
                               httpVersion: "HTTP/1.1", headerFields: headers)!
    }
}

private final class FixtureProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "fixture.invalid" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url else { return }
        if request.httpMethod == "HEAD" {
            client?.urlProtocol(self, didReceive: Fixture.response(url: url), cacheStoragePolicy: .notAllowed)
            client?.urlProtocolDidFinishLoading(self)
            return
        }
        let bounds = (request.value(forHTTPHeaderField: "Range") ?? "").dropFirst(6).split(separator: "-")
        guard bounds.count == 2, let start = Int64(bounds[0]), let end = Int64(bounds[1]),
              start >= 0, end >= start, end < Fixture.size,
              request.value(forHTTPHeaderField: "If-Match") == "\"v1\"" else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        let range = ByteRange(start: start, end: end)
        let etag = url == Fixture.changedURL ? "\"v2\"" : "\"v1\""
        let response = Fixture.response(url: url, range: range, etag: etag)
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(repeating: start == 0 ? 67 : 66, count: Int(range.count)))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
