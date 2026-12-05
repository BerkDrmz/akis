import CryptoKit
import Darwin
import Foundation

public struct QueueSnapshot: Codable, Sendable {
    public var transfers: [Transfer] = []
    public var lastFolder: DownloadFolder?
    public var parallelLimit = 3
    public var holdQueue: Bool?
    public var accelerate: Bool?
    public var speedLimit: Int?
    public init() {}
}

public struct DownloadStorage: Sendable {
    let folder: URL
    let staging: URL
    private var history: URL { folder.appending(path: "queue.json") }

    public init(_ folder: URL) throws {
        self.folder = folder
        staging = folder.appending(path: "Staged", directoryHint: .isDirectory)
        try FileManager.default.createDirectory(at: staging, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
    }

    public func load() throws -> QueueSnapshot {
        guard FileManager.default.fileExists(atPath: history.path) else { return QueueSnapshot() }
        var snapshot = try JSONDecoder().decode(QueueSnapshot.self, from: Data(contentsOf: history))
        for index in snapshot.transfers.indices {
            let transfer = snapshot.transfers[index]
            if transfer.state.isActive || (transfer.state == .queued && snapshot.holdQueue != true) {
                snapshot.transfers[index].state = .paused
            }
            if transfer.state == .scheduled && transfer.scheduledAt == nil {
                snapshot.transfers[index].state = .paused
            }
            if transfer.state == .retryWaiting {
                snapshot.transfers[index].state = .paused
                snapshot.transfers[index].retryAt = nil
            }
            if transfer.hasStagedFile && !FileManager.default.fileExists(atPath: staged(transfer.id).path) {
                snapshot.transfers[index].hasStagedFile = false
                snapshot.transfers[index].received = 0
            }
        }
        return snapshot
    }

    public func save(_ snapshot: QueueSnapshot) throws {
        try JSONEncoder().encode(snapshot).write(to: history, options: .atomic)
    }

    public func staged(_ id: UUID) -> URL { staging.appending(path: id.uuidString) }

    func parts(_ id: UUID) -> URL { staging.appending(path: id.uuidString + ".parts", directoryHint: .isDirectory) }

    func removeParts(_ id: UUID) {
        try? FileManager.default.removeItem(at: parts(id))
    }

    public func removeStage(_ id: UUID) {
        try? FileManager.default.removeItem(at: staged(id))
    }

    func removeOrphanedStages(keeping stages: Set<UUID>, parts: Set<UUID>) {
        guard let files = try? FileManager.default.contentsOfDirectory(at: staging, includingPropertiesForKeys: nil) else { return }
        for file in files {
            if file.pathExtension == "capped", UUID(uuidString: file.deletingPathExtension().lastPathComponent) != nil {
                try? FileManager.default.removeItem(at: file)
            } else if file.pathExtension == "parts",
               let id = UUID(uuidString: file.deletingPathExtension().lastPathComponent), !parts.contains(id) {
                removeParts(id)
            } else if let id = UUID(uuidString: file.lastPathComponent), !stages.contains(id) {
                removeStage(id)
            }
        }
    }
}

public enum DownloadPublication {
    public struct Receipt: Sendable {
        public let name: String
        public let digest: String
        public let bytes: Int64
    }

    public static func publish(_ staged: URL, for transfer: Transfer) throws -> Receipt {
        let (digest, bytes) = try hash(staged)
        if let expected = transfer.expectedDigest, expected != digest {
            throw DownloadIssue.checksumMismatch
        }
        return try transfer.folder.withAccess { folder in
            let destination = try transfer.destination(in: folder, create: true)
            let name = try write(staged, to: destination, named: transfer.name)
            return Receipt(name: name, digest: digest, bytes: bytes)
        }
    }

    static func matchesRecordedDigest(_ expected: String, for file: URL) throws -> Bool {
        let descriptor = open(file.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard descriptor >= 0 else { throw DownloadIssue.verificationUnavailable }
        let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        defer { try? handle.close() }
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG else {
            throw DownloadIssue.verificationUnavailable
        }
        return try hash(handle).0 == expected
    }

    static func hash(_ file: URL) throws -> (String, Int64) {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        return try hash(handle)
    }

    static func hash(_ handle: FileHandle) throws -> (String, Int64) {
        var digest = SHA256()
        var bytes: Int64 = 0
        while let chunk = try handle.read(upToCount: 1_048_576), !chunk.isEmpty {
            digest.update(data: chunk)
            bytes += Int64(chunk.count)
        }
        return (digest.finalize().map { String(format: "%02x", $0) }.joined(), bytes)
    }

    static func write(_ staged: URL, to folder: URL, named name: String) throws -> String {
        let manager = FileManager.default
        let scratch = folder.appending(path: ".Akis-\(UUID().uuidString)", directoryHint: .isDirectory)
        do {
            try manager.createDirectory(at: scratch, withIntermediateDirectories: false,
                                        attributes: [.posixPermissions: 0o700])
        } catch {
            throw DownloadIssue.publication
        }
        defer { try? manager.removeItem(at: scratch) }
        let partial = scratch.appending(path: "download")
        do {
            try manager.copyItem(at: staged, to: partial)
        } catch {
            throw DownloadIssue.publication
        }
        let descriptor = open(partial.path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
        guard descriptor >= 0 else { throw DownloadIssue.publication }
        defer { close(descriptor) }
        try ensureQuarantine(descriptor)

        let safeName = DownloadRules.filename(name)
        let extensionPart = (safeName as NSString).pathExtension
        let stem = (safeName as NSString).deletingPathExtension
        for number in 1...1_000 {
            let suffix = extensionPart.isEmpty ? "" : ".\(extensionPart)"
            let candidate = number == 1 ? safeName : "\(stem) (\(number))\(suffix)"
            let destination = folder.appending(path: candidate)
            if renamex_np(partial.path, destination.path, UInt32(RENAME_EXCL)) == 0 { return candidate }
            guard errno == EEXIST else { throw DownloadIssue.publication }
        }
        throw DownloadIssue.nameCollision
    }
    static func ensureQuarantine(_ descriptor: Int32) throws {
        let attribute = "com.apple.quarantine"
        if fgetxattr(descriptor, attribute, nil, 0, 0, 0) > 0 { return }
        let timestamp = String(Int(Date().timeIntervalSince1970), radix: 16)
        let value = Array("0081;\(timestamp);Akis;".utf8)
        _ = value.withUnsafeBytes {
            fsetxattr(descriptor, attribute, $0.baseAddress, $0.count, 0, XATTR_CREATE)
        }
        guard fgetxattr(descriptor, attribute, nil, 0, 0, 0) > 0 else { throw DownloadIssue.quarantine }
    }

}
