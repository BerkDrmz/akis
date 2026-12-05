import Foundation

public struct Transfer: Codable, Identifiable, Sendable {
    public enum State: String, Codable, Sendable {
        case queued, scheduled, running, pausing, paused, retryWaiting, finishing, failed, completed, cancelled

        public var title: String {
            switch self {
            case .queued: "Sırada"
            case .scheduled: "Planlandı"
            case .running: "İndiriliyor"
            case .pausing: "Duraklatılıyor"
            case .paused: "Duraklatıldı"
            case .retryWaiting: "Yeniden deneme bekleniyor"
            case .finishing: "Doğrulanıyor ve kaydediliyor"
            case .failed: "Başarısız"
            case .completed: "Tamamlandı"
            case .cancelled: "İptal edildi"
            }
        }

        public var isActive: Bool {
            self == .running || self == .pausing || self == .finishing
        }

        public var isClosed: Bool { self == .completed || self == .cancelled }
    }

    public var id = UUID()
    public let source: URL
    public var name: String
    public var folder: DownloadFolder
    public let expectedDigest: String?
    public var state: State = .queued
    public var received: Int64 = 0
    public var expected: Int64?
    public var resumeData: Data?
    public var hasStagedFile = false
    public var digest: String?
    public var message: String?
    public var validatedOrigin: String?
    public var usedParallelRanges: Bool?
    public var retryCount: Int?
    public var retryAt: Date?
    public var scheduledAt: Date?
    public var categoryFolders: Bool?
    public private(set) var mirrors: [URL]?
    public private(set) var mirrorNumber: Int?
    public private(set) var refreshedSource: URL?

    public var category: DownloadCategory { DownloadCategory(filename: name) }
    public var canExtractArchive: Bool { state == .completed && digest != nil && ArchiveExtraction.supports(name) }
    public var primarySource: URL { refreshedSource ?? source }
    public var activeSource: URL {
        guard let mirrors, let mirrorNumber, mirrorNumber > 0, mirrorNumber <= mirrors.count else { return primarySource }
        return mirrors[mirrorNumber - 1]
    }

    public var canSchedule: Bool { [.queued, .scheduled, .paused, .failed].contains(state) }

    public var destinationName: String {
        categoryFolders == true ? "\(folder.name)/\(category.title)" : folder.name
    }

    func destination(in root: URL, create: Bool) throws -> URL {
        guard categoryFolders == true else { return root }
        return try category.directory(in: root, create: create)
    }

    public init(source: URL, folder: DownloadFolder, expectedDigest: String?) {
        self.source = source
        self.name = DownloadRules.filename(source.lastPathComponent)
        self.folder = folder
        self.expectedDigest = expectedDigest
    }

    mutating func setMirrors(_ mirrors: [URL]) {
        self.mirrors = mirrors
    }

    mutating func useNextMirror() -> Bool {
        let next = (mirrorNumber ?? 0) + 1
        guard let mirrors, next <= mirrors.count else { return false }
        mirrorNumber = next
        resetSourceProgress()
        return true
    }

    mutating func restartFromPrimary() {
        mirrorNumber = nil
        resetSourceProgress()
    }

    mutating func refreshSource(_ source: URL) {
        refreshedSource = source
        mirrors?.removeAll { $0 == source }
        restartFromPrimary()
        name = DownloadRules.filename(source.lastPathComponent)
        message = nil
        retryCount = nil
        retryAt = nil
        scheduledAt = nil
        state = .paused
    }

    private mutating func resetSourceProgress() {
        if mirrors != nil { name = DownloadRules.filename(primarySource.lastPathComponent) }
        usedParallelRanges = nil
        hasStagedFile = false
        resumeData = nil
        received = 0
        expected = nil
        validatedOrigin = nil
    }
}

public struct DownloadFolder: Codable, Sendable {
    public let bookmark: Data
    public let name: String

    public init(url: URL) throws {
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        bookmark = try url.bookmarkData(options: .withSecurityScope)
        name = url.lastPathComponent.isEmpty ? url.path : url.lastPathComponent
    }

    public func withAccess<T>(_ work: (URL) throws -> T) throws -> T {
        var stale = false
        let url: URL
        do {
            url = try URL(resolvingBookmarkData: bookmark, options: [.withSecurityScope, .withoutUI, .withoutMounting],
                          relativeTo: nil, bookmarkDataIsStale: &stale)
        } catch {
            throw DownloadIssue.folder
        }
        guard !stale, url.startAccessingSecurityScopedResource() else { throw DownloadIssue.folder }
        defer { url.stopAccessingSecurityScopedResource() }
        return try work(url)
    }
}

public enum DownloadIssue: LocalizedError, Equatable, Sendable {
    case invalidURL, invalidDigest, batchDigest, mirrorDigest, invalidMirrors, sourceRefresh, redirect, http(Int), invalidResponse
    case folder, checksumMismatch, quarantine, nameCollision, publication, storage, cannotResume, invalidSchedule, verificationUnavailable

    public var errorDescription: String? {
        switch self {
        case .verificationUnavailable: "Dosya okunamadı veya geçmiş kaydında SHA-256 bulunamadı."
        case .invalidSchedule: "Gelecekte bir tarih ve saat seçin."
        case .invalidURL: "Kullanıcı bilgisi içermeyen geçerli bir HTTPS adresi girin."
        case .invalidDigest: "SHA-256 değeri 64 onaltılık karakterden oluşmalı."
        case .batchDigest: "Bir SHA-256 değeri tek bir bağlantıyla kullanılabilir."
        case .mirrorDigest: "Ayna bağlantıları için dosyanın beklenen SHA-256 değeri gerekli."
        case .invalidMirrors: "Bir ana HTTPS bağlantısı ve en fazla 8 farklı ayna bağlantısı girin."
        case .sourceRefresh: "Duraklatılmış veya başarısız bir indirme için yeni bir HTTPS adresi girin."
        case .redirect: "Sunucu güvenli bir HTTPS adresine yönlendirmedi."
        case .http(let status): "Sunucu HTTP \(status) yanıtı verdi."
        case .invalidResponse: "Sunucu eksiksiz bir dosya yanıtı vermedi."
        case .folder: "Hedef klasöre erişilemiyor. Klasörü yeniden seçin."
        case .checksumMismatch: "SHA-256 eşleşmedi. Dosya hedefe kaydedilmedi."
        case .quarantine: "Hedef, macOS karantina işaretini desteklemiyor. Başka klasör seçin."
        case .nameCollision: "Bu dosya için boş bir ad bulunamadı."
        case .publication: "Dosya hedef klasöre yazılamadı. Klasör erişimini ve boş alanı kontrol edin."
        case .storage: "Uygulamanın yerel deposuna erişilemedi."
        case .cannotResume: "Sunucu veya sistem bu indirmeyi kaldığı yerden sürdüremedi. Baştan indirmek için tekrar deneyin."
        }
    }
}

public enum DownloadRules {
    static func canSwitchSource(after status: Int) -> Bool {
        [401, 403, 404, 410].contains(status)
    }

    public static func url(_ input: String) throws -> URL {
        guard var parts = URLComponents(string: input.trimmingCharacters(in: .whitespacesAndNewlines)),
              parts.scheme?.lowercased() == "https",
              let host = parts.host, !host.isEmpty,
              parts.user == nil, parts.password == nil,
              parts.port.map({ (1...65535).contains($0) }) ?? true else {
            throw DownloadIssue.invalidURL
        }
        parts.fragment = nil
        guard let url = parts.url else { throw DownloadIssue.invalidURL }
        return url
    }

    public static func permits(_ url: URL?) -> Bool {
        guard let url else { return false }
        return (try? self.url(url.absoluteString)) != nil
    }

    public static func digest(_ input: String) throws -> String? {
        let value = input.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !value.isEmpty else { return nil }
        guard value.utf8.count == 64, value.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else {
            throw DownloadIssue.invalidDigest
        }
        return value
    }

    static func matchesCompleteRange(_ header: String?, fileSize: Int64) -> Bool {
        guard let header, header.hasPrefix("bytes ") else { return false }
        let parts = header.dropFirst(6).split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count == 2, let total = Int64(parts[1]), total > 0 else { return false }
        let bounds = parts[0].split(separator: "-", omittingEmptySubsequences: false)
        guard bounds.count == 2, let start = Int64(bounds[0]), start >= 0,
              let end = Int64(bounds[1]), start <= end else { return false }
        return end == total - 1 && fileSize == total
    }

    public static func filename(_ candidate: String) -> String {
        let forbidden = CharacterSet(charactersIn: "/\\:\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}")
            .union(.controlCharacters)
        let cleaned = candidate.components(separatedBy: forbidden).joined(separator: "_")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let visible = String(cleaned.drop(while: { $0 == "." || $0.isWhitespace }))
        guard !visible.isEmpty else { return "İndirme" }
        let extensionPart = (visible as NSString).pathExtension
        if visible.utf8.count > 200, !extensionPart.isEmpty, extensionPart.utf8.count < 32 {
            let stem = (visible as NSString).deletingPathExtension
            return truncated(stem, bytes: 199 - extensionPart.utf8.count) + "." + extensionPart
        }
        let shortened = truncated(visible, bytes: 200)
        return shortened.isEmpty ? "İndirme" : shortened
    }

    private static func truncated(_ text: String, bytes: Int) -> String {
        var remaining = bytes
        return String(text.prefix(while: { character in
            remaining -= String(character).utf8.count
            return remaining >= 0
        }))
    }
}
