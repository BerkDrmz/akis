import Foundation
import Testing
@testable import AkisCore

struct CompletedFileIntegrityTests {
    @Test func detectsLocalChangesAndRefusesSymlinks() throws {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString, directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let original = root.appending(path: "file.txt")
        try Data("abc".utf8).write(to: original)
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        #expect(try DownloadPublication.matchesRecordedDigest(expected, for: original))
        try Data("abd".utf8).write(to: original)
        #expect(try !DownloadPublication.matchesRecordedDigest(expected, for: original))
        let link = root.appending(path: "link.txt")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: original)
        #expect(throws: DownloadIssue.verificationUnavailable) {
            try DownloadPublication.matchesRecordedDigest(expected, for: link)
        }
    }
}
