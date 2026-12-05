import Foundation
import Testing
@testable import AkisCore

struct GitHubReleaseTests {
    @Test func onlyBuildsPublicGitHubReleaseEndpoints() throws {
        let latest = try GitHubRelease.endpoint("https://github.com/owner/repo")
        #expect(latest.url.absoluteString == "https://api.github.com/repos/owner/repo/releases/latest")
        let tag = try GitHubRelease.endpoint("https://github.com/owner/repo/releases/tag/stable/v1?from=web")
        #expect(tag.url.absoluteString == "https://api.github.com/repos/owner/repo/releases/tags/stable%2Fv1")
        for address in ["https://github.com.evil.test/owner/repo", "https://github.com/owner/a%2Fb",
                        "https://github.com/owner/repo/issues", "https://github.com:444/owner/repo"] {
            #expect(throws: GitHubRelease.Issue.address) { try GitHubRelease.endpoint(address) }
        }
    }

    @Test @MainActor func enqueuesIndividualReleaseDigestsOnlyAfterExplicitSelection() throws {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }

        let validDigest = String(repeating: "a", count: 64)
        let payload = """
        {
          "tag_name": "v1",
          "assets": [
            {"id":1,"name":"ready.zip","size":64,"state":"uploaded","browser_download_url":"https://github.com/owner/repo/releases/download/v1/ready.zip","digest":"sha256:\(validDigest)"},
            {"id":2,"name":"plain.txt","size":8,"state":"uploaded","browser_download_url":"https://github.com/owner/repo/releases/download/v1/plain.txt","digest":"sha256:wrong"},
            {"id":3,"name":"wrong","size":3,"state":"uploaded","browser_download_url":"https://github.com/other/repo/releases/download/v1/wrong"}
          ]
        }
        """
        let release = try GitHubRelease.decode(Data(payload.utf8), repository: "owner/repo")
        #expect(release.assets.map(\.id) == [1, 2])
        #expect(release.assets.map(\.digest) == [validDigest, nil])
        let queue = DownloadQueue(directory: root.appending(path: "state"))
        queue.setQueueHold(true)
        #expect(queue.transfers.isEmpty)
        let picked = try #require(release.assets.first)
        try queue.addReleaseAssets([picked], folder: DownloadFolder(url: root))
        #expect(queue.transfers.map(\.expectedDigest) == [validDigest])
        #expect(queue.transfers.map(\.name) == ["ready.zip"])
    }

    @Test(.enabled(if: ProcessInfo.processInfo.environment["AKIS_LIVE_TEST"] == "1"))
    func fetchesPublicReleaseMetadataWithUsableDigests() async throws {
        let release = try await GitHubRelease.fetch("https://github.com/cli/cli/releases/tag/v2.83.1")
        #expect(release.tag == "v2.83.1")
        #expect(release.assets.contains { $0.name.contains("macOS") && $0.digest != nil })
    }
}
