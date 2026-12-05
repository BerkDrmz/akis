import CLibArchive
import Darwin
import Foundation

enum ArchiveIssue: LocalizedError, Equatable {
    case unavailable, invalid, unsafeEntry, limit

    var errorDescription: String? {
        switch self {
        case .unavailable: "Geçmişteki arşive erişilemiyor veya arşiv biçimi desteklenmiyor."
        case .invalid: "Arşiv bozuk veya bu sıkıştırma biçimi desteklenmiyor."
        case .unsafeEntry: "Arşiv şifreli, yinelenen veya güvenli olmayan bir öğe içeriyor."
        case .limit: "Arşiv çıkarma sınırını aşıyor (8 GiB, 20.000 öğe veya 32 yol bileşeni)."
        }
    }
}

enum ArchiveExtraction {
    private enum Format: CaseIterable {
        case zip, sevenZip, rar, tar, gzipTar, bzip2Tar, xzTar

        var suffixes: [String] {
            switch self {
            case .zip: [".zip"]
            case .sevenZip: [".7z"]
            case .rar: [".rar"]
            case .tar: [".tar"]
            case .gzipTar: [".tar.gz", ".tgz"]
            case .bzip2Tar: [".tar.bz2", ".tbz", ".tbz2"]
            case .xzTar: [".tar.xz", ".txz"]
            }
        }

        var isCompressedTar: Bool {
            self == .gzipTar || self == .bzip2Tar || self == .xzTar
        }

        var isTar: Bool { self == .tar || isCompressedTar }

        func configure(_ reader: OpaquePointer) throws {
            let filter: Int32
            switch self {
            case .gzipTar: filter = archive_read_support_filter_gzip(reader)
            case .bzip2Tar: filter = archive_read_support_filter_bzip2(reader)
            case .xzTar: filter = archive_read_support_filter_xz(reader)
            default: filter = archive_read_support_filter_none(reader)
            }
            // ARCHIVE_WARN may indicate that an external decompressor would be used.
            guard filter == AKIS_ARCHIVE_OK else { throw ArchiveIssue.invalid }
            let format: Int32
            switch self {
            case .zip:
                guard archive_read_support_format_zip_seekable(reader) == AKIS_ARCHIVE_OK else { throw ArchiveIssue.invalid }
                format = archive_read_set_format_option(reader, "zip", "mac-ext", nil)
            case .sevenZip:
                format = archive_read_support_format_7zip(reader)
            case .rar:
                guard archive_read_support_format_rar(reader) == AKIS_ARCHIVE_OK else { throw ArchiveIssue.invalid }
                format = archive_read_support_format_rar5(reader)
            default:
                guard archive_read_support_format_tar(reader) == AKIS_ARCHIVE_OK else { throw ArchiveIssue.invalid }
                format = archive_read_set_format_option(reader, "tar", "mac-ext", nil)
            }
            guard format == AKIS_ARCHIVE_OK else { throw ArchiveIssue.invalid }
        }
    }

    private static let byteLimit: Int64 = 8 * 1_024 * 1_024 * 1_024
    private static let entryLimit = 20_000
    private static let bufferSize = 65_536
    private static let directoryFlags = O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC

    static func supports(_ filename: String) -> Bool { identify(filename) != nil }

    private static func identify(_ filename: String) -> (format: Format, stem: String)? {
        let lower = filename.lowercased()
        for format in Format.allCases {
            if let suffix = format.suffixes.first(where: { lower.hasSuffix($0) }) {
                return (format, String(filename.dropLast(suffix.count)))
            }
        }
        return nil
    }

    static func extract(_ archive: URL, to destination: URL, expectedDigest: String) throws -> String {
        guard let (format, filename) = identify(archive.lastPathComponent) else { throw ArchiveIssue.unavailable }
        let source = open(archive.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard source >= 0 else { throw ArchiveIssue.unavailable }
        let input = FileHandle(fileDescriptor: source, closeOnDealloc: true)
        defer { try? input.close() }
        var info = stat()
        guard fstat(source, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { throw ArchiveIssue.unavailable }
        guard info.st_size <= byteLimit else { throw ArchiveIssue.limit }
        guard try DownloadPublication.hash(input).0 == expectedDigest else { throw DownloadIssue.checksumMismatch }
        try input.seek(toOffset: 0)

        guard let reader = archive_read_new() else { throw ArchiveIssue.invalid }
        defer { archive_read_free(reader) }
        try format.configure(reader)
        guard archive_read_open_fd(reader, source, bufferSize) == AKIS_ARCHIVE_OK,
              archive_filter_count(reader) == (format.isCompressedTar ? 2 : 1) else { throw ArchiveIssue.invalid }

        let target = open(destination.path, directoryFlags)
        guard target >= 0 else { throw DownloadIssue.folder }
        defer { close(target) }
        let stagingName = ".Akis-Arsiv-\(UUID().uuidString)"
        guard mkdirat(target, stagingName, 0o700) == 0 else { throw DownloadIssue.publication }
        let stagingURL = destination.appending(path: stagingName, directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: stagingURL) }
        let staging = openat(target, stagingName, directoryFlags)
        guard staging >= 0 else { throw DownloadIssue.publication }
        defer { close(staging) }
        try unpack(reader, format: format, into: staging)
        guard archive_read_close(reader) == AKIS_ARCHIVE_OK else { throw ArchiveIssue.invalid }
        var current = stat()
        guard fstat(source, &current) == 0, current.st_size == info.st_size,
              current.st_mtimespec.tv_sec == info.st_mtimespec.tv_sec,
              current.st_mtimespec.tv_nsec == info.st_mtimespec.tv_nsec,
              current.st_ctimespec.tv_sec == info.st_ctimespec.tv_sec,
              current.st_ctimespec.tv_nsec == info.st_ctimespec.tv_nsec else { throw DownloadIssue.checksumMismatch }

        let stem = DownloadRules.filename(filename)
        for number in 1...1_000 {
            let name = number == 1 ? stem : "\(stem) (\(number))"
            if renameatx_np(target, stagingName, target, name, UInt32(RENAME_EXCL)) == 0 { return name }
            guard errno == EEXIST else { throw DownloadIssue.publication }
        }
        throw DownloadIssue.nameCollision
    }

    private static func unpack(_ reader: OpaquePointer, format: Format, into staging: Int32) throws {
        var buffer = [UInt8](repeating: 0, count: bufferSize)
        var entries = Set<String>()
        var headers = 0
        var created = 0
        var written: Int64 = 0
        while true {
            var entry: OpaquePointer?
            let status = archive_read_next_header(reader, &entry)
            if status == AKIS_ARCHIVE_EOF { return }
            guard status == AKIS_ARCHIVE_OK, let entry else { throw ArchiveIssue.invalid }
            headers += 1
            guard headers <= entryLimit else { throw ArchiveIssue.limit }
            guard let rawName = archive_entry_pathname_utf8(entry), let originalName = String(validatingCString: rawName),
                  archive_entry_is_encrypted(entry) == 0,
                  archive_entry_hardlink(entry) == nil, archive_entry_symlink(entry) == nil else {
                throw ArchiveIssue.unsafeEntry
            }
            let type = archive_entry_filetype(entry)
            guard type == S_IFDIR || type == S_IFREG else { throw ArchiveIssue.unsafeEntry }
            let name = format.isTar && originalName.hasPrefix("./") ? String(originalName.dropFirst(2)) : originalName
            let size = archive_entry_size(entry)
            if format.isTar, type == S_IFDIR, size == 0, originalName == "." || originalName == "./" { continue }
            let parts = try components(name, directory: type == S_IFDIR)
            let key = parts.joined(separator: "/").folding(options: .caseInsensitive, locale: Locale(identifier: "en_US_POSIX"))
            guard entries.insert(key).inserted else { throw ArchiveIssue.unsafeEntry }
            if type == S_IFDIR {
                guard size == 0 else { throw ArchiveIssue.invalid }
                try withDirectory(staging, path: parts[...], created: &created) { _ in }
                continue
            }
            guard size >= 0, size <= byteLimit - written else { throw ArchiveIssue.limit }
            guard let filename = parts.last else { throw ArchiveIssue.unsafeEntry }
            created += 1
            guard created <= entryLimit else { throw ArchiveIssue.limit }
            try withDirectory(staging, path: parts.dropLast(), created: &created) { directory in
                try write(reader, into: directory, named: filename, size: size, buffer: &buffer)
            }
            written += size
        }
    }

    private static func components(_ name: String, directory: Bool) throws -> [String] {
        let path = directory && name.hasSuffix("/") ? name.dropLast() : name[...]
        let parts = path.split(separator: "/", omittingEmptySubsequences: false)
        let forbidden = CharacterSet.controlCharacters.union(CharacterSet(charactersIn: "\\:"))
        guard !parts.isEmpty, parts.allSatisfy({
            !$0.isEmpty && $0 != "." && $0 != ".." && $0.utf8.count <= 255 &&
                $0.rangeOfCharacter(from: forbidden) == nil
        }) else { throw ArchiveIssue.unsafeEntry }
        guard parts.count <= 32, path.utf8.count <= 1_024 else { throw ArchiveIssue.limit }
        return parts.map(String.init)
    }

    private static func withDirectory(_ root: Int32, path: ArraySlice<String>, created: inout Int,
                                      use: (Int32) throws -> Void) throws {
        var directory = fcntl(root, F_DUPFD_CLOEXEC, 0)
        guard directory >= 0 else { throw DownloadIssue.publication }
        defer { close(directory) }
        for name in path {
            if mkdirat(directory, name, 0o700) == 0 {
                created += 1
                guard created <= entryLimit else { throw ArchiveIssue.limit }
            } else if errno != EEXIST {
                throw DownloadIssue.publication
            }
            let child = openat(directory, name, directoryFlags)
            guard child >= 0 else { throw ArchiveIssue.unsafeEntry }
            close(directory)
            directory = child
        }
        try use(directory)
    }

    private static func write(_ reader: OpaquePointer, into directory: Int32, named filename: String,
                              size: Int64, buffer: inout [UInt8]) throws {
        let descriptor = openat(directory, filename, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard descriptor >= 0 else {
            throw errno == EEXIST ? ArchiveIssue.unsafeEntry : DownloadIssue.publication
        }
        let output = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        defer { try? output.close() }
        var remaining = size
        while true {
            let count = buffer.withUnsafeMutableBytes {
                archive_read_data(reader, $0.baseAddress, $0.count)
            }
            guard count >= 0, Int64(count) <= remaining else { throw ArchiveIssue.invalid }
            if count == 0 { break }
            try output.write(contentsOf: buffer.prefix(count))
            remaining -= Int64(count)
        }
        guard remaining == 0 else { throw ArchiveIssue.invalid }
        try DownloadPublication.ensureQuarantine(descriptor)
        try output.close()
    }
}
