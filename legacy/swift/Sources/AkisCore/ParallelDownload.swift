import Foundation

struct ByteRange: Equatable, Sendable {
    let start: Int64
    let end: Int64
    var count: Int64 { end - start + 1 }
}

struct RangeRepresentation: Codable, Equatable, Sendable {
    static let minimumSize: Int64 = 16 * 1_024 * 1_024

    let url: URL
    let etag: String
    let size: Int64
    let filename: String

    init?(probe: HTTPURLResponse) {
        guard probe.statusCode == 200, let url = probe.url, DownloadRules.permits(url),
              Self.hasIdentityEncoding(probe),
              probe.value(forHTTPHeaderField: "Accept-Ranges")?
                .split(separator: ",").contains(where: { $0.trimmingCharacters(in: .whitespaces).lowercased() == "bytes" }) == true,
              let etag = probe.value(forHTTPHeaderField: "ETag"), Self.isStrong(etag),
              let length = probe.value(forHTTPHeaderField: "Content-Length"),
              let total = Int64(length), total >= Self.minimumSize else { return nil }
        self.url = url
        self.etag = etag
        size = total
        filename = probe.suggestedFilename ?? ""
    }

    var ranges: [ByteRange] {
        // Cap both the number of on-disk parts and the amount lost when pausing typical files.
        let partSize = max(8 * 1_024 * 1_024, (size - 1) / 512 + 1)
        return stride(from: Int64(0), to: size, by: Int(partSize)).map {
            ByteRange(start: $0, end: $0 + min(size - $0, partSize) - 1)
        }
    }

    func matches(_ response: HTTPURLResponse, range: ByteRange) -> Bool {
        guard response.statusCode == 206, response.url == url,
              Self.hasIdentityEncoding(response), response.value(forHTTPHeaderField: "ETag") == etag,
              let header = Self.contentRange(response) else { return false }
        return header.range == range && header.total == size
    }

    func refersToSameFile(as other: Self) -> Bool {
        url == other.url && etag == other.etag && size == other.size
    }

    private static func isStrong(_ etag: String) -> Bool {
        guard etag.utf8.count >= 2, etag.first == "\"", etag.last == "\"" else { return false }
        return etag.utf8.dropFirst().dropLast().allSatisfy { $0 == 0x21 || (0x23...0x7e).contains($0) || $0 >= 0x80 }
    }

    private static func hasIdentityEncoding(_ response: HTTPURLResponse) -> Bool {
        response.value(forHTTPHeaderField: "Content-Encoding")?.lowercased() ?? "identity" == "identity"
    }

    private static func contentRange(_ response: HTTPURLResponse) -> (range: ByteRange, total: Int64)? {
        guard let header = response.value(forHTTPHeaderField: "Content-Range"),
              header.prefix(6).lowercased() == "bytes " else { return nil }
        let fields = header.dropFirst(6).split(separator: "/", omittingEmptySubsequences: false)
        guard fields.count == 2, let total = Int64(fields[1]), total > 0 else { return nil }
        let bounds = fields[0].split(separator: "-", omittingEmptySubsequences: false)
        guard bounds.count == 2, let start = Int64(bounds[0]), let end = Int64(bounds[1]),
              start >= 0, start <= end, end < total else { return nil }
        return (ByteRange(start: start, end: end), total)
    }
}

enum RangeFailure: Error {
    case unsupported, storage
    case retryable(String, DownloadRetry)
}

final class ParallelDownload: Sendable {
    private let client: RangeClient

    init(configuration: URLSessionConfiguration = DownloadTransport.configuration()) {
        client = RangeClient(configuration: configuration)
    }

    deinit { client.invalidate() }

    func download(from url: URL, into target: URL, retainingPartsAt folder: URL,
                  progress: @escaping @Sendable (Int64, Int64) -> Void) async throws -> RangeRepresentation? {
        try Task.checkCancellation()
        let probe: RangeRepresentation?
        do {
            probe = try await client.probe(url)
        } catch RangeFailure.retryable(let message, let retry) {
            try Task.checkCancellation()
            throw RangeFailure.retryable(message, retry)
        } catch {
            try Task.checkCancellation()
            return nil
        }
        try Task.checkCancellation()
        guard let representation = probe else { return nil }

        let store = PartStore(folder: folder, representation: representation)
        try store.prepare()
        let ranges = representation.ranges
        let missing = ranges.enumerated().filter { !store.hasPart($0.offset, size: $0.element.count) }
        let initial = representation.size - missing.reduce(Int64(0)) { $0 + $1.element.count }
        let meter = PartProgress(completed: initial, total: representation.size, report: progress)
        progress(initial, representation.size)
        do {
            try await withThrowingTaskGroup(of: Void.self) { group in
                // A bounded pool lets completed pieces survive pauses without opening many connections.
                for worker in 0..<min(4, missing.count) {
                    group.addTask {
                        for index in stride(from: worker, to: missing.count, by: 4) {
                            let (part, range) = missing[index]
                            try await self.downloadPart(range, number: part, store: store, meter: meter)
                        }
                    }
                }
                for try await _ in group {}
            }
            try Task.checkCancellation()
            try store.assemble(into: target)
            return representation
        } catch RangeFailure.unsupported {
            return nil
        }
    }

    private func downloadPart(_ range: ByteRange, number: Int, store: PartStore,
                              meter: PartProgress) async throws {
        try Task.checkCancellation()
        try await client.part(range, from: store.representation, into: store.file(number)) {
            meter.update(number, bytes: $0)
        }
        meter.update(number, bytes: range.count)
    }
}

struct PartStore: Sendable {
    let folder: URL
    let representation: RangeRepresentation

    func prepare() throws {
        let manager = FileManager.default
        let manifest = folder.appending(path: "representation.json")
        let previous = (try? Data(contentsOf: manifest)).flatMap { try? JSONDecoder().decode(RangeRepresentation.self, from: $0) }
        if previous?.refersToSameFile(as: representation) != true, manager.fileExists(atPath: folder.path) {
            try manager.removeItem(at: folder)
        }
        try manager.createDirectory(at: folder, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        try JSONEncoder().encode(representation).write(to: manifest, options: .atomic)
        let unfinished = try manager.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "incomplete" }
        for file in unfinished { try manager.removeItem(at: file) }
    }

    func file(_ index: Int) -> URL { folder.appending(path: "\(index).part") }

    func hasPart(_ index: Int, size: Int64) -> Bool {
        let info = try? file(index).resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
        return info?.isRegularFile == true && info?.fileSize.map(Int64.init) == size
    }

    func assemble(into target: URL) throws {
        let temporary = folder.appending(path: "assembly.incomplete")
        let manager = FileManager.default
        guard manager.createFile(atPath: temporary.path, contents: nil, attributes: [.posixPermissions: 0o600]) else {
            throw RangeFailure.storage
        }
        defer { try? manager.removeItem(at: temporary) }
        let output = try FileHandle(forWritingTo: temporary)
        do {
            for (index, range) in representation.ranges.enumerated() {
                guard hasPart(index, size: range.count) else { throw RangeFailure.storage }
                let input = try FileHandle(forReadingFrom: file(index))
                defer { try? input.close() }
                while let chunk = try input.read(upToCount: 1_048_576), !chunk.isEmpty {
                    try Task.checkCancellation()
                    try output.write(contentsOf: chunk)
                }
            }
            try output.close()
        } catch {
            try? output.close()
            throw error
        }
        try Task.checkCancellation()
        try manager.moveItem(at: temporary, to: target)
    }
}

private final class PartProgress: @unchecked Sendable {
    private let lock = NSLock()
    private let completed: Int64
    private let total: Int64
    private let report: @Sendable (Int64, Int64) -> Void
    private var parts: [Int: Int64] = [:]
    private var transferred: Int64 = 0

    init(completed: Int64, total: Int64, report: @escaping @Sendable (Int64, Int64) -> Void) {
        self.completed = completed
        self.total = total
        self.report = report
    }

    func update(_ part: Int, bytes: Int64) {
        lock.withLock {
            transferred += bytes - (parts.updateValue(bytes, forKey: part) ?? 0)
            report(completed + transferred, total)
        }
    }
}
