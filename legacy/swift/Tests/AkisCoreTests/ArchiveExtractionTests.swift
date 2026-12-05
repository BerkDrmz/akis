import Darwin
import Foundation
import Testing
@testable import AkisCore

struct ArchiveExtractionTests {
    @Test(arguments: supportedArchives)
    func opensAdditionalFormatsAndStripsTheFullArchiveSuffix(_ fixture: ArchiveFixture) throws {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: root) }
        let archive = root.appending(path: fixture.filename)
        let data = try #require(Data(base64Encoded: fixture.base64))
        try data.write(to: archive)
        let digest = try DownloadPublication.hash(archive).0
        let output = try ArchiveExtraction.extract(archive, to: root, expectedDigest: digest)
        #expect(output == "sample")
        let file = root.appending(path: output).appending(path: "note.txt")
        let contents = try String(contentsOf: file, encoding: .utf8)
        #expect(contents == "Akis TAR\n")
        #expect(getxattr(file.path, "com.apple.quarantine", nil, 0, 0, 0) > 0)
    }

    @Test @MainActor func extractsCompletedZIPWithoutReplacingExistingFolder() async throws {
        try await withFixture(.normal) { root, archive, digest in
            let store = try DownloadStorage(root.appending(path: "queue"))
            let folder = try DownloadFolder(url: root)
            let alreadyThere = root.appending(path: "sample")
            try FileManager.default.createDirectory(at: alreadyThere, withIntermediateDirectories: false)
            var transfer = Transfer(source: try DownloadRules.url("https://example.org/sample.zip"),
                                    folder: folder, expectedDigest: nil)
            transfer.state = .completed
            transfer.digest = digest
            var snapshot = QueueSnapshot()
            snapshot.transfers.append(transfer)
            try store.save(snapshot)
            let queue = DownloadQueue(directory: root.appending(path: "queue"))
            let name = try await queue.extractCompletedArchive(transfer.id, to: folder)
            #expect(name == "sample (2)")
            let originalFiles = try FileManager.default.contentsOfDirectory(atPath: alreadyThere.path)
            #expect(originalFiles.isEmpty)
            let output = root.appending(path: name).appending(path: "nested/örnek.txt")
            let extracted = try Data(contentsOf: output)
            #expect(extracted == Data("Akis ZIP\n".utf8))
            #expect(getxattr(output.path, "com.apple.quarantine", nil, 0, 0, 0) > 0)
            let permissions = try FileManager.default.attributesOfItem(atPath: output.path)[.posixPermissions] as? Int
            #expect(permissions == 0o600)
            #expect(FileManager.default.fileExists(atPath: archive.path))
        }
    }

    @Test(arguments: Fixture.rejected)
    @MainActor func rejectsUnsafeEntriesWithoutPublishingAnyFiles(_ fixture: Fixture) async throws {
        try await withFixture(fixture) { root, archive, digest in
            let expectedIssue = fixture == .badCRC ? ArchiveIssue.invalid : .unsafeEntry
            #expect(throws: expectedIssue) {
                try ArchiveExtraction.extract(archive, to: root, expectedDigest: digest)
            }
            let remaining = try FileManager.default.contentsOfDirectory(atPath: root.path)
            #expect(remaining == ["sample.zip"])
        }
    }

    @Test @MainActor func refusesChangedArchiveBeforeExtraction() async throws {
        try await withFixture(.normal) { root, archive, _ in
            #expect(throws: DownloadIssue.checksumMismatch) {
                try ArchiveExtraction.extract(archive, to: root, expectedDigest: String(repeating: "0", count: 64))
            }
            let remaining = try FileManager.default.contentsOfDirectory(atPath: root.path)
            #expect(remaining == ["sample.zip"])
        }
    }

    @MainActor
    private func withFixture(_ fixture: Fixture, body: (URL, URL, String) async throws -> Void) async throws {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        defer { try? FileManager.default.removeItem(at: root) }
        let archive = root.appending(path: "sample.zip")
        let data = try #require(Data(base64Encoded: fixture.rawValue))
        try data.write(to: archive)
        try await body(root, archive, DownloadPublication.hash(archive).0)
    }

    enum Fixture: String, Sendable {
        case normal = "UEsDBBQAAAgIAFp5hV2ZC61xCwAAAAkAAAARAAAAbmVzdGVkL8O2cm5lay50eHRzzM4sVojyDOACAFBLAQIUAxQAAAgIAFp5hV2ZC61xCwAAAAkAAAARAAAAAAAAAAAAAACAAQAAAABuZXN0ZWQvw7ZybmVrLnR4dFBLBQYAAAAAAQABAD8AAAA6AAAAAAA="
        case traversal = "UEsDBBQAAAgIAFp5hV2ZC61xCwAAAAkAAAARAAAAbmVzdGVkL8O2cm5lay50eHRzzM4sVojyDOACAFBLAwQUAAAACABaeYVdHyiqZwQAAAACAAAADgAAAC4uL291dHNpZGUudHh0y8sHAFBLAQIUAxQAAAgIAFp5hV2ZC61xCwAAAAkAAAARAAAAAAAAAAAAAACAAQAAAABuZXN0ZWQvw7ZybmVrLnR4dFBLAQIUAxQAAAAIAFp5hV0fKKpnBAAAAAIAAAAOAAAAAAAAAAAAAACAAToAAAAuLi9vdXRzaWRlLnR4dFBLBQYAAAAAAgACAHsAAABqAAAAAAA="
        case symlink = "UEsDBBQAAAgIAFp5hV2ZC61xCwAAAAkAAAARAAAAbmVzdGVkL8O2cm5lay50eHRzzM4sVojyDOACAFBLAwQUAAAAAAAAACEAxp2n1w4AAAAOAAAACAAAAHNob3J0Y3V0Li4vb3V0c2lkZS50eHRQSwECFAMUAAAICABaeYVdmQutcQsAAAAJAAAAEQAAAAAAAAAAAAAAgAEAAAAAbmVzdGVkL8O2cm5lay50eHRQSwECFAMUAAAAAAAAACEAxp2n1w4AAAAOAAAACAAAAAAAAAAAAAAA/6E6AAAAc2hvcnRjdXRQSwUGAAAAAAIAAgB1AAAAbgAAAAAA"
        case duplicate = "UEsDBBQAAAgIAFp5hV2ZC61xCwAAAAkAAAARAAAAbmVzdGVkL8O2cm5lay50eHRzzM4sVojyDOACAFBLAwQUAAAICABaeYVdHyiqZwQAAAACAAAAEQAAAG5lc3RlZC/DllJORUsudHh0y8sHAFBLAQIUAxQAAAgIAFp5hV2ZC61xCwAAAAkAAAARAAAAAAAAAAAAAACAAQAAAABuZXN0ZWQvw7ZybmVrLnR4dFBLAQIUAxQAAAgIAFp5hV0fKKpnBAAAAAIAAAARAAAAAAAAAAAAAACAAToAAABuZXN0ZWQvw5ZSTkVLLnR4dFBLBQYAAAAAAgACAH4AAABtAAAAAAA="
        case badCRC = "UEsDBBQAAAAAAFp5hV2ZC61xCQAAAAkAAAAKAAAAcmVhZG1lLnR4dEZha2UgWklQClBLAQIUAxQAAAAAAFp5hV2ZC61xCQAAAAkAAAAKAAAAAAAAAAAAAACAAQAAAAByZWFkbWUudHh0UEsFBgAAAAABAAEAOAAAADEAAAAAAA=="

        static let rejected: [Self] = [.traversal, .symlink, .duplicate, .badCRC]
    }

    struct ArchiveFixture: Sendable {
        let filename: String
        let base64: String
    }

    private static let supportedArchives = [
        ArchiveFixture(filename: "sample.7z", base64: "N3q8ryccAAOVjsqXFAAAAAAAAABoAAAAAAAAAAN9LUAAIJrJJ2QZXsE24XJiLn//1WgAAAEEBgABCRQABwsBAAEjAwEBBV0AAIAADAkACAoBkE9XrQAABQEREwBuAG8AdABlAC4AdAB4AHQAAAAUCgEAlXwE07OE3QESCgEAlXwE07OE3QETCgEAHXoE07OE3QEVBgEAIICkgQAA"),
        ArchiveFixture(filename: "sample.rar", base64: "UmFyIRoHAM+QcwAADQAAAAAAAADSw3QAgCgACQAAAAkAAAADkE9XrQAAIQAUMAgApIEAAG5vdGUudHh0QWtpcyBUQVIKBLB7AAAHAA=="),
        ArchiveFixture(filename: "sample.rar", base64: "UmFyIRoHAQDFGjMyAwEAAOhe1pMXAgIJBAmkgwKQT1etAAEIbm90ZS50eHRBa2lzIFRBUgoZsjo1AwUAAA=="),
        ArchiveFixture(filename: "sample.tar.gz", base64: "H4sIAOgCFGsAA8vLL0nVK6koYaAhMDAwMDMxUQDR5mamYBoIYDQQGBoqGJoaG5gCWcamBgoGhiZANoOCAS0dBQOlxSWJRUCnJKUWZaeUFuUmVmFXV56RmpqDxxxUTynQwqm0AI7ZmcUKIY5BXAPtkFEwCkbBKBgFdAUAoJB6BgAIAAA="),
        ArchiveFixture(filename: "sample.tar.bz2", base64: "QlpoOTFBWSZTWZvACZUAAET/kNIQEIBAAW+AIAAUQHZvntAEAABIIAB0ImhqaABo0aAA09QSomgNANAADQDvNsa/kEUACHXQapAKCxwWMSxT1POi4XgSkB+0QeK1gkSkvUiVqQJi4hcBMFQ4C/7KWcHdM6Vy3iBPmJJ+9r+gJ6nAzNszkI/F3JFOFCQm8AJlQA=="),
        ArchiveFixture(filename: "sample.tar.xz", base64: "/Td6WFoAAATm1rRGAgAhARYAAAB0L+Wj4Af/AGtdADcbyu7jSLGwl3Rxk6HyNiWAihgHE+DGoibnydLBfRKLVxNh5mcceGjwPgz35e/ZH3wlFuns8g/sDrK5meZbkklb8iucdhIRLh5BRhHaUsSeWzRv2EA82Y+NA/A6FddIYXPzuNhj7WGmtfHgAACSfPzzdxUUUgABhwGAEAAARsz/DLHEZ/sCAAAAAARZWg=="),
    ]
}
