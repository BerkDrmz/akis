import CryptoKit
import Foundation

/// iOS App Store politikası ve derin bağlantı (`akis://`) ayrıştırıcısı (§13 #33, Q03).
public enum AkisStorePolicy {
    /// App Store sürümünde kısıtlı video kaynakları sunucu tarafında dosya olarak aktarılır.
    private static let restrictedHosts: Set<String> = [
        "youtube.com",
        "www.youtube.com",
        "m.youtube.com",
        "youtu.be",
        "music.youtube.com",
    ]

    public static func isRestrictedInAppStore(urlString: String) -> Bool {
        guard let host = URL(string: urlString)?.host?.lowercased() else {
            return false
        }
        return restrictedHosts.contains(host) || host.hasSuffix(".youtube.com")
    }
}

/// Akış masaüstü `remote.rs` açık protokolüyle uyumlu eşleştirme QR URI ayrıştırıcı (N01/N03).
public struct AkisPairPayload: Sendable, Equatable {
    public let host: String
    public let port: Int
    public let code: String
    public let fingerprint: String?

    public init(host: String, port: Int, code: String, fingerprint: String? = nil) {
        self.host = host
        self.port = port
        self.code = code
        self.fingerprint = fingerprint
    }

    /// `akis://pair?host=192.168.1.10&port=8463&code=123456&fp=...` ayrıştırır.
    public static func parse(uri: String) -> AkisPairPayload? {
        guard let comps = URLComponents(string: uri),
              comps.scheme?.lowercased() == "akis",
              comps.host?.lowercased() == "pair",
              let items = comps.queryItems
        else {
            return nil
        }
        var dict: [String: String] = [:]
        for item in items {
            if let v = item.value {
                dict[item.name.lowercased()] = v
            }
        }
        guard let host = dict["host"], !host.isEmpty,
              let code = dict["code"], code.count == 6,
              code.allSatisfy(\.isNumber)
        else {
            return nil
        }
        let port = Int(dict["port"] ?? "") ?? 8463
        guard (1...65535).contains(port) else { return nil }
        return AkisPairPayload(host: host, port: port, code: code, fingerprint: dict["fp"])
    }
}

/// Masaüstü `remote.rs` (`/api/pair`, `/api/add`, `/api/file`, `/api/forget-self`) istemcisi.
public struct AkisRemotePeer: Sendable, Codable, Equatable, Identifiable {
    public let id: String
    public let name: String
    public let baseURL: String
    public let token: String
    public let fingerprint: String

    public init(id: String, name: String, baseURL: String, token: String, fingerprint: String) {
        self.id = id
        self.name = name
        self.baseURL = baseURL
        self.token = token
        self.fingerprint = fingerprint
    }
}

public enum AkisChunkVerifier {
    /// N03 4 MiB parça boyutu.
    public static let chunkSizeBytes = 4 * 1024 * 1024

    public static func sha256Hex(_ data: Data) -> String {
        let digest = SHA256.hash(data: data)
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    public static func splitChunks(totalBytes: Int) -> [Range<Int>] {
        guard totalBytes > 0 else { return [] }
        var ranges: [Range<Int>] = []
        var offset = 0
        while offset < totalBytes {
            let end = min(offset + chunkSizeBytes, totalBytes)
            ranges.append(offset..<end)
            offset = end
        }
        return ranges
    }
}

/// `akis://add?url=...` Paylaş Uzantısı (Share Extension) derin bağlantı üreticisi.
public enum AkisShareBridge {
    public static func makeAddDeepLink(url: String, queue: Bool = false) -> URL? {
        var comps = URLComponents()
        comps.scheme = "akis"
        comps.host = "add"
        comps.queryItems = [
            URLQueryItem(name: "url", value: url),
            URLQueryItem(name: "queue", value: queue ? "1" : "0"),
        ]
        return comps.url
    }
}
