import CryptoKit
import Foundation
#if canImport(Security)
import Security
#endif

/// Akış masaüstü HTTP/WebSocket API (`/api/v1/*`, `/api/pair`, `/api/file`, `/api/forget-self`)
/// ile konuşan Swift 6 uyumlu uzaktan istemci (§13 #33, N01, N03).
public enum AkisRemoteError: Error, Sendable, Equatable {
    case invalidURL
    case httpStatus(Int, String)
    case invalidResponse
    case hashMismatch(expected: String, actual: String)
}

public struct AkisRemoteRecord: Sendable, Codable, Equatable, Identifiable {
    public let id: Int64
    public let url: String
    public let name: String?
    public let status: String
    public let downloaded: Int64
    public let size: Int64?

    public init(
        id: Int64,
        url: String,
        name: String? = nil,
        status: String,
        downloaded: Int64 = 0,
        size: Int64? = nil
    ) {
        self.id = id
        self.url = url
        self.name = name
        self.status = status
        self.downloaded = downloaded
        self.size = size
    }
}

public struct AkisUploadReceipt: Sendable, Codable, Equatable {
    public let fileName: String
    public let totalBytes: Int
    public let chunksSent: Int
    public let sha256: String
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

/// Akış masaüstü düğümüyle iletişim kuran istemci; testlerde özel `URLSession` enjekte edilebilir.
public final class AkisRemoteClient: Sendable {
    private let session: URLSession

    public init(session: URLSession = .shared) {
        self.session = session
    }

    /// Bağlantıyı eşleşmiş cihazın sertifikasına sabitleyen istemci (taşıma her zaman TLS).
    public static func pinned(to fingerprint: String) -> AkisRemoteClient? {
        guard let delegate = AkisPinningDelegate(fingerprint: fingerprint) else { return nil }
        let session = URLSession(configuration: .ephemeral, delegate: delegate, delegateQueue: nil)
        return AkisRemoteClient(session: session)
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

    /// 6 haneli kodla masaüstü eşleştirmesi yapar (`POST /api/pair`). QR'da parmak izi varsa
    /// bağlantı o sertifikaya sabitlenir ve eşleşmede saklanır; sonraki istekler için
    /// `AkisRemoteClient.pinned(to: peer.fingerprint)` kullanılır.
    public func pair(
        payload: AkisPairPayload,
        deviceName: String,
        scheme: String = "https"
    ) async throws -> AkisRemotePeer {
        let baseURL = "\(scheme)://\(payload.host):\(payload.port)"
        guard let url = URL(string: "\(baseURL)/api/pair") else {
            throw AkisRemoteError.invalidURL
        }
        let pinnedFp = payload.fingerprint.flatMap(AkisPinningDelegate.normalize)
        let session = pinnedFp.flatMap { Self.pinned(to: $0)?.session } ?? self.session
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        let body: [String: String] = ["code": payload.code, "name": deviceName]
        req.httpBody = try JSONSerialization.data(withJSONObject: body)

        let (data, resp) = try await session.data(for: req)
        guard let http = resp as? HTTPURLResponse else {
            throw AkisRemoteError.invalidResponse
        }
        guard (200...299).contains(http.statusCode) else {
            throw AkisRemoteError.httpStatus(http.statusCode, String(decoding: data, as: UTF8.self))
        }
        struct PairResp: Decodable {
            let token: String
            let device_name: String?
            let server_name: String?
        }
        let decoded = try JSONDecoder().decode(PairResp.self, from: data)
        return AkisRemotePeer(
            id: "\(payload.host):\(payload.port)",
            name: decoded.device_name ?? decoded.server_name ?? payload.host,
            baseURL: baseURL,
            token: decoded.token,
            // Sunucunun beyanı değil, bağlantının sabitlendiği parmak izi.
            fingerprint: pinnedFp ?? ""
        )
    }

    /// Masaüstündeki indirme listesini çeker (`GET /api/v1/downloads`).
    public func listDownloads(peer: AkisRemotePeer) async throws -> [AkisRemoteRecord] {
        let req = try authorizedRequest(peer: peer, path: "/api/v1/downloads", method: "GET")
        let (data, resp) = try await session.data(for: req)
        guard let http = resp as? HTTPURLResponse else {
            throw AkisRemoteError.invalidResponse
        }
        guard (200...299).contains(http.statusCode) else {
            throw AkisRemoteError.httpStatus(http.statusCode, String(decoding: data, as: UTF8.self))
        }
        struct ListWrap: Decodable {
            let items: [AkisRemoteRecord]
        }
        if let wrapped = try? JSONDecoder().decode(ListWrap.self, from: data) {
            return wrapped.items
        }
        return try JSONDecoder().decode([AkisRemoteRecord].self, from: data)
    }

    /// Masaüstüne yeni indirme ekler (`POST /api/v1/downloads`).
    public func addDownload(
        peer: AkisRemotePeer,
        url: String,
        name: String? = nil,
        queue: Bool = false
    ) async throws -> AkisRemoteRecord {
        var req = try authorizedRequest(peer: peer, path: "/api/v1/downloads", method: "POST")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        var payload: [String: Any] = ["url": url]
        if let name, !name.isEmpty { payload["name"] = name }
        if queue { payload["queue_id"] = 1 }
        req.httpBody = try JSONSerialization.data(withJSONObject: payload)

        let (data, resp) = try await session.data(for: req)
        guard let http = resp as? HTTPURLResponse else {
            throw AkisRemoteError.invalidResponse
        }
        guard (200...299).contains(http.statusCode) else {
            throw AkisRemoteError.httpStatus(http.statusCode, String(decoding: data, as: UTF8.self))
        }
        struct ItemWrap: Decodable {
            let item: AkisRemoteRecord
        }
        if let wrapped = try? JSONDecoder().decode(ItemWrap.self, from: data) {
            return wrapped.item
        }
        return try JSONDecoder().decode(AkisRemoteRecord.self, from: data)
    }

    /// Eşleşmeyi telefon tarafından iptal eder (`POST /api/forget-self`).
    public func forgetSelf(peer: AkisRemotePeer) async throws {
        let req = try authorizedRequest(peer: peer, path: "/api/forget-self", method: "POST")
        let (data, resp) = try await session.data(for: req)
        guard let http = resp as? HTTPURLResponse else {
            throw AkisRemoteError.invalidResponse
        }
        guard (200...299).contains(http.statusCode) else {
            throw AkisRemoteError.httpStatus(http.statusCode, String(decoding: data, as: UTF8.self))
        }
    }

    /// N03: 4 MiB kaldığı yerden devam edebilen + parça/dosya SHA-256 doğrulamalı dosya gönderimi (`POST /api/file`).
    public func uploadFileChunked(
        peer: AkisRemotePeer,
        fileName: String,
        data: Data,
        chunkSize: Int = AkisChunkVerifier.chunkSizeBytes
    ) async throws -> AkisUploadReceipt {
        let fullSha = AkisChunkVerifier.sha256Hex(data)
        let effectiveChunk = max(1, chunkSize)
        var offset = 0
        var chunksSent = 0
        while offset < data.count || (data.isEmpty && chunksSent == 0) {
            let end = min(offset + effectiveChunk, data.count)
            let slice = data.subdata(in: offset..<end)
            let chunkSha = AkisChunkVerifier.sha256Hex(slice)
            var req = try authorizedRequest(peer: peer, path: "/api/file", method: "POST")
            req.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
            req.setValue(fileName, forHTTPHeaderField: "X-Akis-Filename")
            req.setValue(String(offset), forHTTPHeaderField: "X-Akis-Offset")
            req.setValue(String(data.count), forHTTPHeaderField: "X-Akis-Total")
            req.setValue(chunkSha, forHTTPHeaderField: "X-Akis-Chunk-Sha256")
            req.setValue(fullSha, forHTTPHeaderField: "X-Akis-Sha256")
            req.httpBody = slice

            let (respData, resp) = try await session.data(for: req)
            guard let http = resp as? HTTPURLResponse else {
                throw AkisRemoteError.invalidResponse
            }
            guard (200...299).contains(http.statusCode) else {
                throw AkisRemoteError.httpStatus(
                    http.statusCode,
                    String(decoding: respData, as: UTF8.self)
                )
            }
            chunksSent += 1
            offset = end
            if data.isEmpty { break }
        }
        return AkisUploadReceipt(
            fileName: fileName,
            totalBytes: data.count,
            chunksSent: chunksSent,
            sha256: fullSha
        )
    }

    /// Masaüstü `/api/v1/ws` WebSocket canlı olay akışına yetkili istek üretir.
    public func webSocketRequest(peer: AkisRemotePeer) throws -> URLRequest {
        let base = peer.baseURL
            .replacingOccurrences(of: "https://", with: "wss://")
            .replacingOccurrences(of: "http://", with: "ws://")
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        guard let url = URL(string: "\(base)/api/v1/ws") else {
            throw AkisRemoteError.invalidURL
        }
        var req = URLRequest(url: url)
        req.setValue("Bearer \(peer.token)", forHTTPHeaderField: "Authorization")
        return req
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
