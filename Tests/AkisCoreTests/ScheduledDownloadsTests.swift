import Foundation
import Testing
@testable import AkisCore

struct ScheduledDownloadsTests {
    @Test @MainActor func timerStartsOnlyApprovedDueJobsAndKeepsFutureJobs() async throws {
        let root = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ScheduleFixture.self]
        let store = root.appending(path: "state")
        let queue = DownloadQueue(directory: store, configuration: configuration)
        let folder = try DownloadFolder(url: root)
        let due = Date.now.addingTimeInterval(0.55)
        let later = Date.now.addingTimeInterval(60)
        try queue.add([ScheduleFixture.url], digest: nil, folder: folder, scheduledAt: due)
        try queue.add([ScheduleFixture.url], digest: nil, folder: folder, scheduledAt: later, categoryFolders: true)
        #expect(queue.transfers.map(\.state) == [.scheduled, .scheduled])
        #expect(try DownloadStorage(store).load().transfers.map(\.scheduledAt) == [due, later])

        let deadline = ContinuousClock.now.advanced(by: .seconds(5))
        while queue.transfers.first?.state != .retryWaiting && ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(queue.transfers.first?.state == .retryWaiting)
        #expect(queue.transfers.first?.scheduledAt == nil)
        #expect(queue.transfers.last?.state == .scheduled)
        #expect(queue.transfers.last?.categoryFolders == true)
        for transfer in queue.transfers { queue.cancel(transfer.id) }
    }

    @Test @MainActor func holdPreventsDueJobsFromStartingAndPauseClearsSchedule() throws {
        let root = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }
        let store = try DownloadStorage(root.appending(path: "state"))
        let folder = try DownloadFolder(url: root)
        var transfer = Transfer(source: ScheduleFixture.url, folder: folder, expectedDigest: nil)
        transfer.state = .scheduled
        transfer.scheduledAt = .distantPast
        var snapshot = QueueSnapshot()
        snapshot.holdQueue = true
        snapshot.transfers = [transfer]
        try store.save(snapshot)

        let queue = DownloadQueue(directory: store.folder)
        #expect(queue.transfers.first?.state == .scheduled)
        try queue.schedule(transfer.id, at: .distantFuture)
        #expect(queue.transfers.first?.scheduledAt == .distantFuture)
        #expect(throws: DownloadIssue.invalidSchedule) { try queue.schedule(transfer.id, at: .distantPast) }
        queue.pause(transfer.id)
        #expect(try store.load().transfers.first?.state == .paused)
        #expect(try store.load().transfers.first?.scheduledAt == nil)
    }

    @Test func categoriesFollowFilenameAndCannotUseASymlinkAsDestination() throws {
        #expect(DownloadCategory(filename: "manual.PDF") == .documents)
        #expect(DownloadCategory(filename: "clip.mp4") == .videos)
        #expect(DownloadCategory(filename: "scan.heic") == .images)
        #expect(DownloadCategory(filename: "archive.tar.xz") == .archives)
        #expect(DownloadCategory(filename: "installer.dmg") == .applications)
        let root = try temporaryDirectory()
        defer { try? FileManager.default.removeItem(at: root) }

        let category = try DownloadCategory.documents.directory(in: root, create: true)
        #expect(category.lastPathComponent == "Belgeler")
        #expect(try DownloadCategory.documents.directory(in: root, create: true) == category)
        let link = root.appending(path: DownloadCategory.archives.title)
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: category)
        #expect(throws: DownloadIssue.folder) { try DownloadCategory.archives.directory(in: root, create: true) }
    }

    private func temporaryDirectory() throws -> URL {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        return root
    }
}

private final class ScheduleFixture: URLProtocol, @unchecked Sendable {
    static let url = URL(string: "https://schedule-fixture.invalid/file.txt")!

    override class func canInit(with request: URLRequest) -> Bool { request.url == url }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        guard let response = HTTPURLResponse(url: Self.url, statusCode: 503, httpVersion: "HTTP/1.1",
                                             headerFields: ["Retry-After": "30"]) else { return }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
