import Foundation
import Testing
@testable import AkisCore

struct SpeedLimitTests {
    @Test @MainActor func remembersTheChosenLimitAndThePreviousParallelSetting() throws {
        let folder = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: folder) }
        let queue = DownloadQueue(directory: folder)
        queue.setParallelLimit(4)
        queue.setSpeedLimit(.miB2)
        let reopened = DownloadQueue(directory: folder)
        #expect(reopened.speedLimit == .miB2)
        reopened.setSpeedLimit(nil)
        #expect(reopened.speedLimit == nil)
        #expect(reopened.parallelLimit == 4)
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["AKIS_LIVE_TEST"] == "1"))
    @MainActor func throttlesRealHTTPSAndChecksThePublishersDigest() async throws {
        let root = try temporaryFolder()
        defer { try? FileManager.default.removeItem(at: root) }
        let state = root.appending(path: "queue")
        let queue = DownloadQueue(directory: state)
        let folder = try DownloadFolder(url: root)
        let address = try DownloadRules.url("https://nodejs.org/dist/v22.17.0/win-arm64/node.lib")
        let digest = "55e76551dd4efcade32b9112346cc39e9e4b9e960337457424cc544c982d1dde"
        queue.setSpeedLimit(.kiB512)
        let started = ContinuousClock.now
        try queue.add([address], digest: digest, folder: folder)
        try queue.add([address], digest: digest, folder: folder)
        #expect(queue.transfers.map(\.state) == [.running, .queued])
        queue.setSpeedLimit(nil)
        #expect(queue.speedLimit == .kiB512)
        queue.setQueueHold(true)

        let deadline = started.advanced(by: .seconds(30))
        while queue.transfers.first?.state.isActive == true, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(25))
        }
        let job = try #require(queue.transfers.first)
        try #require(job.state == .completed, Comment(rawValue: job.message ?? job.state.title))
        let elapsed = started.duration(to: .now)
        #expect(elapsed >= .seconds(4.5))
        #expect(job.received == 2_675_286)
        #expect(job.digest == digest)
        #expect(queue.transfers.last?.state == .queued)
    }

    private func temporaryFolder() throws -> URL {
        let directory = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: false)
        return directory
    }
}
