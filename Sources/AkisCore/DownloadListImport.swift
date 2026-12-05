import Darwin
import Foundation

public enum DownloadListImport {
    public static let extensions = ["txt", "m3u", "m3u8"]
    private static let byteLimit = 262_144
    private static let addressLimit = 500

    enum Issue: LocalizedError, Equatable {
        case unreadable, tooLarge, tooManyLinks, empty, hls, invalidLine(Int)

        var errorDescription: String? {
            switch self {
            case .unreadable: "UTF-8 biçiminde bir TXT, M3U veya M3U8 dosyası seçin."
            case .tooLarge: "Liste dosyası 256 KiB sınırını aşıyor."
            case .tooManyLinks: "Bir liste dosyası en fazla 500 bağlantı içerebilir."
            case .empty: "Listede HTTPS dosya bağlantısı yok."
            case .hls: "Liste HLS yayın bölümleri içeriyor. Buraya doğrudan dosya bağlantıları içeren bir liste ekleyin."
            case .invalidLine(let line): "Listenin \(line). satırında geçerli bir HTTPS dosya bağlantısı yok."
            }
        }
    }

    public static func read(_ file: URL) throws -> [URL] {
        guard file.isFileURL, extensions.contains(file.pathExtension.lowercased()) else { throw Issue.unreadable }
        let scoped = file.startAccessingSecurityScopedResource()
        defer { if scoped { file.stopAccessingSecurityScopedResource() } }
        let descriptor = open(file.path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK)
        guard descriptor >= 0 else { throw Issue.unreadable }
        let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        defer { try? handle.close() }
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { throw Issue.unreadable }
        guard info.st_size <= byteLimit else { throw Issue.tooLarge }
        let data = try handle.read(upToCount: byteLimit + 1) ?? Data()
        return try parse(data)
    }

    static func parse(_ data: Data) throws -> [URL] {
        guard data.count <= byteLimit else { throw Issue.tooLarge }
        guard let text = String(data: data, encoding: .utf8) else { throw Issue.unreadable }
        let content = text.hasPrefix("\u{feff}") ? text.dropFirst() : text[...]
        let lines = content.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
        guard !lines.contains(where: { $0.hasPrefix("#EXT-X-") }) else { throw Issue.hls }
        var links: [URL] = []
        var seen: Set<URL> = []
        for (index, line) in lines.enumerated() where !line.isEmpty && !line.hasPrefix("#") {
            guard let link = BrowserCapture.link(line) else { throw Issue.invalidLine(index + 1) }
            if seen.insert(link).inserted {
                links.append(link)
                guard links.count <= addressLimit else { throw Issue.tooManyLinks }
            }
        }
        guard !links.isEmpty else { throw Issue.empty }
        return links
    }
}
