import Darwin
import Foundation
import Testing
@testable import AkisCore

struct DownloadCoreTests {
    @Test func allowsHTTPSWithSignedQueryAndRejectsCredentials() throws {
        let url = try DownloadRules.url("https://example.com/archive?a=%2F&signature=keep#drop")
        #expect(url.absoluteString == "https://example.com/archive?a=%2F&signature=keep")
        for input in ["file:///etc/hosts", "http://example.com/file", "https://id:password@example.com",
                      "https://@example.com", "https:///no-host", "https://example.com:70000"] {
            #expect(throws: DownloadIssue.invalidURL) { try DownloadRules.url(input) }
        }
        #expect(!DownloadRules.permits(URL(string: "http://example.com/redirect")))
    }

    @Test func digestAndNamesAreValidated() throws {
        #expect(try DownloadRules.digest(" " + String(repeating: "A", count: 64)) == String(repeating: "a", count: 64))
        #expect(try DownloadRules.digest(" ") == nil)
        #expect(throws: DownloadIssue.invalidDigest) { try DownloadRules.digest(String(repeating: "g", count: 64)) }
        #expect(DownloadRules.filename("..") == "İndirme")
        #expect(DownloadRules.filename("../../.config") == "_.._.config")
        #expect(DownloadRules.filename("a:b/file\\n") == "a_b_file_n")
        let longName = DownloadRules.filename(String(repeating: "ğ", count: 200) + ".zip")
        #expect(longName.utf8.count <= 200)
        #expect(longName.hasSuffix(".zip"))
    }

    @Test func resumedResponseMustCompleteTheEntireFile() {
        #expect(DownloadRules.matchesCompleteRange("bytes 2048-4095/4096", fileSize: 4096))
        #expect(!DownloadRules.matchesCompleteRange("bytes 2048-3000/4096", fileSize: 4096))
        #expect(!DownloadRules.matchesCompleteRange("bytes 2048-4095/4096", fileSize: 2048))
        #expect(!DownloadRules.matchesCompleteRange("bytes 4096-4095/4096", fileSize: 4096))
        #expect(!DownloadRules.matchesCompleteRange("bytes 0-0/*", fileSize: 1))
    }

    @Test func commitsWithoutOverwritingAndAppliesQuarantine() throws {
        try withTemporaryFolder { root in
            let file = root.appending(path: "stage")
            let target = root.appending(path: "target")
            try FileManager.default.createDirectory(at: target, withIntermediateDirectories: true)
            let original = target.appending(path: "note.txt")
            try Data("existing".utf8).write(to: original)
            try Data("abc".utf8).write(to: file)

            let (digest, bytes) = try DownloadPublication.hash(file)
            #expect(digest == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
            #expect(bytes == 3)
            let name = try DownloadPublication.write(file, to: target, named: "note.txt")
            #expect(name == "note (2).txt")
            let published = target.appending(path: name)
            #expect(try Data(contentsOf: original) == Data("existing".utf8))
            #expect(try Data(contentsOf: published) == Data("abc".utf8))
            #expect(getxattr(published.path, "com.apple.quarantine", nil, 0, 0, 0) > 0)
            let names = try FileManager.default.contentsOfDirectory(atPath: target.path)
            #expect(Set(names) == ["note.txt", "note (2).txt"])
        }
    }

    @Test func preservesTheExistingSystemQuarantineMark() throws {
        try withTemporaryFolder { root in
            let stage = root.appending(path: "stage")
            try Data("abc".utf8).write(to: stage)
            let mark = Array("0087;00000000;Test;".utf8)
            let written = mark.withUnsafeBytes {
                setxattr(stage.path, "com.apple.quarantine", $0.baseAddress, $0.count, 0, 0)
            }
            #expect(written == 0)
            let filename = try DownloadPublication.write(stage, to: root, named: "data.txt")
            let destination = root.appending(path: filename)
            var actual = [UInt8](repeating: 0, count: mark.count)
            let length = actual.withUnsafeMutableBytes {
                getxattr(destination.path, "com.apple.quarantine", $0.baseAddress, $0.count, 0, 0)
            }
            #expect(length == mark.count)
            #expect(actual == mark)
        }
    }

    @Test func queueRecoversInterruptedWorkAndLeavesCompletedHistory() throws {
        try withTemporaryFolder { root in
            let store = try DownloadStorage(root.appending(path: "data"))
            let folder = try DownloadFolder(url: root)
            var initial = QueueSnapshot()
            var staged = Transfer(source: try DownloadRules.url("https://example.com/test"), folder: folder, expectedDigest: nil)
            staged.state = .finishing
            staged.hasStagedFile = true
            try Data("ready".utf8).write(to: store.staged(staged.id))
            var completed = staged
            completed.id = UUID()
            completed.state = .completed
            completed.hasStagedFile = false
            initial.transfers = [staged, completed]
            try store.save(initial)
            let restored = try store.load()
            #expect(restored.transfers.map(\.state) == [.paused, .completed])
            #expect(restored.transfers[0].hasStagedFile)
            store.removeStage(staged.id)
            #expect(try store.load().transfers[0].hasStagedFile == false)
        }
    }

    @Test func wrongDigestNeverPublishes() throws {
        try withTemporaryFolder { root in
            let file = root.appending(path: "stage")
            try Data("abc".utf8).write(to: file)
            let folder = try DownloadFolder(url: root)
            let transfer = Transfer(source: try DownloadRules.url("https://example.com/file.txt"), folder: folder,
                                    expectedDigest: String(repeating: "0", count: 64))
            #expect(throws: DownloadIssue.checksumMismatch) {
                try DownloadPublication.publish(file, for: transfer)
            }
            #expect(!FileManager.default.fileExists(atPath: root.appending(path: "file.txt").path))
        }
    }

    private func withTemporaryFolder(_ work: (URL) throws -> Void) throws {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try work(root)
    }
}
