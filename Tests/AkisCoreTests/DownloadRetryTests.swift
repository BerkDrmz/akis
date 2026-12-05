import Foundation
import Testing
@testable import AkisCore

struct DownloadRetryTests {
    @Test func appliesBackoffAndHonorsServerDelayWithoutRetryingEarly() throws {
        let now = Date(timeIntervalSince1970: 1_767_225_600)
        let defaultRetry = try #require(DownloadRetry.forResponse(response(status: 503), now: now))
        #expect(defaultRetry.deadline(after: 0, now: now) == now.addingTimeInterval(2))
        #expect(defaultRetry.deadline(after: 1, now: now) == now.addingTimeInterval(8))
        #expect(defaultRetry.deadline(after: 2, now: now) == now.addingTimeInterval(30))
        #expect(defaultRetry.deadline(after: DownloadRetry.maximumAttempts, now: now) == nil)

        let delayed = try #require(DownloadRetry.forResponse(response(status: 429, retryAfter: "120"), now: now))
        #expect(delayed.deadline(after: 0, now: now) == now.addingTimeInterval(120))
        let date = try #require(DownloadRetry.forResponse(
            response(status: 503, retryAfter: "Thu, 01 Jan 2026 00:00:45 GMT"), now: now
        ))
        #expect(date.deadline(after: 0, now: now) == now.addingTimeInterval(45))
        for delay in ["301", "99999999999999999999999"] {
            let long = try #require(DownloadRetry.forResponse(response(status: 503, retryAfter: delay), now: now))
            #expect(long.deadline(after: 0, now: now) == nil)
        }
    }

    @Test func leavesAccessAndTLSFailuresForUserAction() {
        for status in [301, 401, 403, 404, 416, 501] {
            #expect(DownloadRetry.forResponse(response(status: status)) == nil)
        }
        #expect(DownloadRetry.forError(URLError(.serverCertificateUntrusted)) == nil)
        #expect(DownloadRetry.forError(URLError(.cancelled)) == nil)
        #expect(DownloadRetry.forError(URLError(.networkConnectionLost)) != nil)
    }

    @Test @MainActor func freesTheQueueSlotAndHonorsPauseAndQueueHold() async throws {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let state = root.appending(path: "data")
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [RetryFixture.self]
        let queue = DownloadQueue(directory: state, configuration: configuration)
        let folder = try DownloadFolder(url: root)
        queue.setParallelLimit(1)
        try queue.add(
            [URL(string: "https://retry-fixture.invalid/one")!, URL(string: "https://retry-fixture.invalid/two")!],
            digest: nil, folder: folder
        )
        try await waitUntil { queue.transfers.allSatisfy { $0.state == .retryWaiting } }
        let first = try #require(queue.transfers.first?.id)
        let second = try #require(queue.transfers.last?.id)
        #expect(queue.transfers.allSatisfy { $0.retryCount == 1 && $0.retryAt != nil })
        let restored = try DownloadStorage(state).load()
        #expect(restored.transfers.allSatisfy { $0.state == .paused && $0.retryAt == nil })

        queue.setQueueHold(true)
        queue.pause(first)
        try await waitUntil { queue.transfers.last?.state == .queued }
        #expect(queue.transfers.first?.state == .paused)
        #expect(queue.transfers.last?.retryAt == nil)
        queue.setQueueHold(false)
        try await waitUntil { queue.transfers.last?.retryCount == 2 }
        queue.cancel(second)
        #expect(queue.transfers.last?.state == .cancelled)
        #expect(queue.transfers.last?.retryAt == nil)
    }

    @MainActor
    private func waitUntil(_ condition: () -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(6))
        while !condition(), ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        try #require(condition())
    }

    private func response(status: Int, retryAfter: String? = nil) -> HTTPURLResponse {
        HTTPURLResponse(url: URL(string: "https://retry-fixture.invalid")!, statusCode: status, httpVersion: nil,
                        headerFields: retryAfter.map { ["Retry-After": $0] })!
    }
}

private final class RetryFixture: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool {
        request.url?.host == "retry-fixture.invalid"
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let url = request.url,
              let response = HTTPURLResponse(url: url, statusCode: 503, httpVersion: "HTTP/1.1",
                                             headerFields: ["Retry-After": "2"]) else { return }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
