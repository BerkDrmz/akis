import CryptoKit
import Foundation
#if canImport(Security)
import Security
#endif

/// Akış masaüstünün uzaktan denetim sunucusuyla (`remote.rs`: `/api/pair`, `/api/downloads`,
/// `/api/add`, `/api/file`, `/api/forget-self`) konuşan Swift 6 uyumlu istemci (§13 #33, N01, N03).
/// Taşıma her zaman TLS'tir ve eşleştirmedeki sertifika parmak izine sabitlenir.
public enum AkisRemoteError: Error, Sendable, Equatable {
    case invalidURL
    case httpStatus(Int, String)
    case invalidResponse
    case hashMismatch(expected: String, actual: String)
    /// Eşleştirme bağlantısında (QR) sertifika parmak izi yok; bağlantı sabitlenemez.
    case missingFingerprint
    /// Eşleşmede saklı parmak izi yok ya da bozuk; cihazı yeniden eşleştirmek gerekir.
    case notPinned
}

extension AkisRemoteError: LocalizedError {
    public var errorDescription: String? {
        switch self {
        case .missingFingerprint:
            String(localized: "remote.error.missing_fingerprint", bundle: .module)
        case .notPinned:
            String(localized: "remote.error.not_pinned", bundle: .module)
        case .hashMismatch:
            String(localized: "remote.error.hash_mismatch", bundle: .module)
        case let .httpStatus(code, body):
            if let obj = try? JSONSerialization.jsonObject(with: Data(body.utf8)) as? [String: Any],
               let msg = obj["error"] as? String {
                "HTTP \(code): \(msg)"
            } else {
                "HTTP \(code)"
            }
        case .invalidURL, .invalidResponse:
            nil
        }
    }
}

public struct AkisRemoteRecord: Sendable, Codable, Equatable, Identifiable {
    public let id: Int64
    public let url: String
    public let name: String?
    public let status: String
    public let downloaded: Int64
    public let size: Int64?
    public let error: String?

    public init(
        id: Int64,
        url: String,
        name: String? = nil,
        status: String,
        downloaded: Int64 = 0,
        size: Int64? = nil,
        error: String? = nil
    ) {
        self.id = id
        self.url = url
        self.name = name
        self.status = status
        self.downloaded = downloaded
        self.size = size
        self.error = error
    }
}

/// `POST /api/add` yanıtı: bağlantı (`url`), magnet ya da torrent olarak eklenen kaydın kimliği.
public struct AkisAddResult: Sendable, Equatable {
    public let mode: String
    public let id: Int64
    /// Yalnızca `url` kipinde dolu; magnet/torrent için masaüstü ayrı bir torrent kaydı açar.
    public let item: AkisRemoteRecord?
}

/// Masaüstündeki bir indirmeye uzaktan uygulanabilen eylemler.
public enum AkisRemoteAction: String, Sendable {
    case pause
    case resume
    case remove
}

public struct AkisUploadReceipt: Sendable, Codable, Equatable {
    public let fileName: String
    public let totalBytes: Int
    public let chunksSent: Int
    public let sha256: String
    /// Masaüstünde yarım kalmış aktarım varsa gönderimin başladığı bayt (yoksa 0).
    public let resumedFrom: Int
    /// Masaüstünün dosyayı kaydettiği yol (sunucu bildirirse).
    public let savedPath: String?
}

/// N01: Masaüstünün kendinden imzalı TLS sertifikasını eşleştirme QR'ındaki SHA-256 parmak
/// izine sabitler. Sistem güven zinciri kullanılmaz; yalnızca bu sertifika kabul edilir.
public final class AkisPinningDelegate: NSObject, URLSessionDelegate, Sendable {
    /// Küçük harf, ayraçsız 64 onaltılık karakter.
    public let fingerprint: String

    public init?(fingerprint: String) {
        guard let fp = Self.normalize(fingerprint) else { return nil }
        self.fingerprint = fp
    }

    /// `AB:CD:…`, boşluklu ya da düz onaltılık parmak izini karşılaştırılabilir biçime getirir.
    public static func normalize(_ raw: String) -> String? {
        let allowed = Set("0123456789abcdef: ")
        let lower = raw.lowercased()
        guard lower.allSatisfy({ allowed.contains($0) }) else { return nil }
        let hex = lower.filter { $0 != ":" && $0 != " " }
        return hex.count == 64 ? hex : nil
    }

    public static func sha256Hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }

    public func urlSession(
        _ session: URLSession,
        didReceive challenge: URLAuthenticationChallenge
    ) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        #if canImport(Security)
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = challenge.protectionSpace.serverTrust,
              let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate],
              let leaf = chain.first
        else {
            return (.cancelAuthenticationChallenge, nil)
        }
        let der = SecCertificateCopyData(leaf) as Data
        if Self.sha256Hex(der) == fingerprint {
            return (.useCredential, URLCredential(trust: trust))
        }
        #endif
        return (.cancelAuthenticationChallenge, nil)
    }
}

/// Akış masaüstü düğümüyle iletişim kuran istemci.
///
/// `AkisRemoteClient()` her isteği o eşleşmenin parmak izine sabitlenmiş geçici bir oturumla
/// gönderir. Testler `init(session:)` ile kendi `URLSession`'ını verir; o oturum olduğu gibi kullanılır.
public final class AkisRemoteClient: Sendable {
    private let session: URLSession
    private let pinsPeers: Bool

    /// Gerçek kullanım: her eşleşme kendi sertifikasına sabitlenir.
    public init() {
        self.session = .shared
        self.pinsPeers = true
    }

    /// Verilen oturumu olduğu gibi kullanır (test ya da özel yapılandırma).
    public init(session: URLSession) {
        self.session = session
        self.pinsPeers = false
    }

    /// Bağlantıyı tek bir sertifikaya sabitleyen istemci.
    public static func pinned(to fingerprint: String) -> AkisRemoteClient? {
        guard let delegate = AkisPinningDelegate(fingerprint: fingerprint) else { return nil }
        let session = URLSession(configuration: .ephemeral, delegate: delegate, delegateQueue: nil)
        return AkisRemoteClient(session: session)
    }

    /// İşlem boyunca tek oturum kullanır (parça parça gönderimde TLS el sıkışması bir kez olur).
    private func withSession<T: Sendable>(
        fingerprint: String?,
        _ body: (URLSession) async throws -> T
    ) async throws -> T {
        guard pinsPeers else { return try await body(session) }
        guard let fingerprint, let delegate = AkisPinningDelegate(fingerprint: fingerprint) else {
            throw AkisRemoteError.notPinned
        }
        let pinned = URLSession(configuration: .ephemeral, delegate: delegate, delegateQueue: nil)
        defer { pinned.finishTasksAndInvalidate() }
        return try await body(pinned)
    }

    private func authorizedRequest(peer: AkisRemotePeer, path: String, method: String) throws -> URLRequest {
        let base = peer.baseURL.trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard let url = URL(string: "\(base)\(path)") else {
            throw AkisRemoteError.invalidURL
        }
        var req = URLRequest(url: url)
        req.httpMethod = method
        req.setValue("Bearer \(peer.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Accept")
        return req
    }

    private static func send(_ req: URLRequest, on session: URLSession) async throws -> (Data, HTTPURLResponse) {
        let (data, resp) = try await session.data(for: req)
        guard let http = resp as? HTTPURLResponse else {
            throw AkisRemoteError.invalidResponse
        }
        return (data, http)
    }

    private static func expectSuccess(_ data: Data, _ http: HTTPURLResponse) throws {
        guard (200...299).contains(http.statusCode) else {
            throw AkisRemoteError.httpStatus(http.statusCode, String(decoding: data, as: UTF8.self))
        }
    }

    /// 6 haneli kodla masaüstü eşleştirmesi yapar (`POST /api/pair`). Bağlantı QR'daki parmak
    /// izine sabitlenir; eşleşmede sunucunun beyanı değil bu parmak izi saklanır.
    public func pair(
        payload: AkisPairPayload,
        deviceName: String
    ) async throws -> AkisRemotePeer {
        let host = payload.host.contains(":") && !payload.host.hasPrefix("[")
            ? "[\(payload.host)]" : payload.host
        let baseURL = "https://\(host):\(payload.port)"
        guard let url = URL(string: "\(baseURL)/api/pair") else {
            throw AkisRemoteError.invalidURL
        }
        let pinnedFp = payload.fingerprint.flatMap(AkisPinningDelegate.normalize)
        if pinsPeers && pinnedFp == nil {
            throw AkisRemoteError.missingFingerprint
        }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let body: [String: String] = ["code": payload.code, "name": deviceName]
        req.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, http) = try await withSession(fingerprint: pinnedFp) { s in
            try await Self.send(req, on: s)
        }
        try Self.expectSuccess(data, http)
        struct PairResp: Decodable {
            let token: String
            let device_name: String?
        }
        let decoded = try JSONDecoder().decode(PairResp.self, from: data)
        return AkisRemotePeer(
            id: "\(payload.host):\(payload.port)",
            name: decoded.device_name ?? payload.host,
            baseURL: baseURL,
            token: decoded.token,
            fingerprint: pinnedFp ?? ""
        )
    }

    /// Masaüstündeki indirme listesini çeker (`GET /api/downloads`).
    public func listDownloads(peer: AkisRemotePeer) async throws -> [AkisRemoteRecord] {
        let req = try authorizedRequest(peer: peer, path: "/api/downloads", method: "GET")
        let (data, http) = try await withSession(fingerprint: peer.fingerprint) { s in
            try await Self.send(req, on: s)
        }
        try Self.expectSuccess(data, http)
        struct ListWrap: Decodable {
            let items: [AkisRemoteRecord]
        }
        return try JSONDecoder().decode(ListWrap.self, from: data).items
    }

    /// Masaüstüne bağlantı ya da magnet ekler (`POST /api/add`). `queue` doğruysa indirme
    /// hemen başlamaz, kuyrukta bekler.
    public func addDownload(
        peer: AkisRemotePeer,
        url: String,
        name: String? = nil,
        queue: Bool = false
    ) async throws -> AkisAddResult {
        var req = try authorizedRequest(peer: peer, path: "/api/add", method: "POST")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        var payload: [String: Any] = ["url": url, "queue": queue]
        if let name, !name.isEmpty { payload["name"] = name }
        req.httpBody = try JSONSerialization.data(withJSONObject: payload)

        let (data, http) = try await withSession(fingerprint: peer.fingerprint) { s in
            try await Self.send(req, on: s)
        }
        try Self.expectSuccess(data, http)
        struct AddResp: Decodable {
            let mode: String
            let id: Int64
            let item: AkisRemoteRecord?
        }
        let decoded = try JSONDecoder().decode(AddResp.self, from: data)
        return AkisAddResult(mode: decoded.mode, id: decoded.id, item: decoded.item)
    }

    /// Masaüstündeki bir indirmeyi duraklatır, sürdürür ya da listeden kaldırır
    /// (`POST /api/downloads/{id}/{eylem}`; kaldırma dosyayı silmez).
    public func perform(_ action: AkisRemoteAction, id: Int64, peer: AkisRemotePeer) async throws {
        let req = try authorizedRequest(
            peer: peer,
            path: "/api/downloads/\(id)/\(action.rawValue)",
            method: "POST"
        )
        let (data, http) = try await withSession(fingerprint: peer.fingerprint) { s in
            try await Self.send(req, on: s)
        }
        try Self.expectSuccess(data, http)
    }

    /// Eşleşmeyi telefon tarafından iptal eder (`POST /api/forget-self`).
    public func forgetSelf(peer: AkisRemotePeer) async throws {
        let req = try authorizedRequest(peer: peer, path: "/api/forget-self", method: "POST")
        let (data, http) = try await withSession(fingerprint: peer.fingerprint) { s in
            try await Self.send(req, on: s)
        }
        try Self.expectSuccess(data, http)
    }

    /// Masaüstünün bu aktarım için daha önce aldığı bayt sayısı (`GET /api/file/{id}`).
    private func receivedBytes(
        transferId: String,
        peer: AkisRemotePeer,
        session: URLSession
    ) async throws -> Int {
        let req = try authorizedRequest(peer: peer, path: "/api/file/\(transferId)", method: "GET")
        let (data, http) = try await Self.send(req, on: session)
        guard (200...299).contains(http.statusCode) else { return 0 }
        return Self.receivedBytes(in: data) ?? 0
    }

    private static func receivedBytes(in data: Data) -> Int? {
        let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        return (obj?["received_bytes"] as? NSNumber)?.intValue
    }

    /// Masaüstü başlıkları ASCII bekler; Türkçe karakterli adları güvenli biçime getirir.
    static func headerSafeFileName(_ name: String) -> String {
        let folded = name.folding(options: [.diacriticInsensitive], locale: Locale(identifier: "tr_TR"))
            .replacingOccurrences(of: "ı", with: "i")
            .replacingOccurrences(of: "İ", with: "I")
        let mapped = folded.unicodeScalars.map { s -> Character in
            (0x20..<0x7f).contains(s.value) ? Character(s) : "_"
        }
        let result = String(mapped).trimmingCharacters(in: .whitespaces)
        return result.isEmpty ? "gelen-dosya.bin" : result
    }

    /// N03: 4 MiB parçalarla, kaldığı yerden devam eden ve masaüstünde SHA-256 ile doğrulanan
    /// dosya gönderimi (`POST /api/file`). Aynı dosya için aktarım kimliği sabittir; bağlantı
    /// koparsa yeniden çağrıldığında masaüstünün aldığı yerden sürer.
    public func uploadFileChunked(
        peer: AkisRemotePeer,
        fileName: String,
        data: Data,
        chunkSize: Int = AkisChunkVerifier.chunkSizeBytes
    ) async throws -> AkisUploadReceipt {
        let fullSha = AkisChunkVerifier.sha256Hex(data)
        let transferId = "tx-\(fullSha.prefix(16))"
        let headerName = Self.headerSafeFileName(fileName)
        let effectiveChunk = max(1, chunkSize)
        let total = data.count

        return try await withSession(fingerprint: peer.fingerprint) { s in
            let resumedFrom = min(
                max(0, (try? await receivedBytes(transferId: transferId, peer: peer, session: s)) ?? 0),
                total
            )
            var offset = resumedFrom
            var chunksSent = 0
            var resyncs = 0
            var savedPath: String?
            while true {
                let end = min(offset + effectiveChunk, total)
                var req = try authorizedRequest(peer: peer, path: "/api/file", method: "POST")
                req.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
                req.setValue(transferId, forHTTPHeaderField: "X-Transfer-Id")
                req.setValue(headerName, forHTTPHeaderField: "X-File-Name")
                req.setValue(String(total), forHTTPHeaderField: "X-Total-Size")
                req.setValue(String(offset), forHTTPHeaderField: "X-Chunk-Offset")
                req.setValue(fullSha, forHTTPHeaderField: "X-File-Sha256")
                req.httpBody = data.subdata(in: offset..<end)

                let (respData, http) = try await Self.send(req, on: s)
                switch http.statusCode {
                case 200:
                    chunksSent += 1
                    let obj = try? JSONSerialization.jsonObject(with: respData) as? [String: Any]
                    savedPath = obj?["path"] as? String
                case 202:
                    chunksSent += 1
                    // Masaüstünün onayladığı konumdan sür.
                    offset = min(max(Self.receivedBytes(in: respData) ?? end, 0), total)
                    continue
                case 409 where resyncs < 3:
                    // Alıcının bildiği konum farklı (yeniden başlatma, boşluk): oradan sür.
                    guard let r = Self.receivedBytes(in: respData) else {
                        throw AkisRemoteError.httpStatus(409, String(decoding: respData, as: UTF8.self))
                    }
                    resyncs += 1
                    offset = min(max(r, 0), total)
                    continue
                default:
                    throw AkisRemoteError.httpStatus(
                        http.statusCode,
                        String(decoding: respData, as: UTF8.self)
                    )
                }
                break
            }
            return AkisUploadReceipt(
                fileName: fileName,
                totalBytes: total,
                chunksSent: chunksSent,
                sha256: fullSha,
                resumedFrom: resumedFrom,
                savedPath: savedPath
            )
        }
    }
}

/// iOS arka plan indirme oturumu yapılandırması ve SHA-256 doğrulayıcı yardımcısı.
public enum AkisBackgroundSession {
    public static let identifier = "com.akis.ios.background-downloads"

    public static func makeConfiguration(allowsExpensiveNetwork: Bool = false) -> URLSessionConfiguration {
        let cfg = URLSessionConfiguration.default
        cfg.waitsForConnectivity = true
        cfg.allowsExpensiveNetworkAccess = allowsExpensiveNetwork
        cfg.allowsConstrainedNetworkAccess = true
        cfg.httpAdditionalHeaders = ["User-Agent": "Akis-iOS/0.8"]
        return cfg
    }

    public static func verifyDownloadedData(_ data: Data, expectedSha256: String) throws {
        let actual = AkisChunkVerifier.sha256Hex(data)
        guard actual.caseInsensitiveCompare(expectedSha256) == .orderedSame else {
            throw AkisRemoteError.hashMismatch(expected: expectedSha256, actual: actual)
        }
    }
}
