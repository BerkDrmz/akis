import Foundation

public struct GitHubRelease: Sendable {
    public struct Asset: Identifiable, Sendable {
        public let id: Int64
        public let name: String
        public let size: Int64
        public let address: URL
        public let digest: String?
    }

    public let tag: String
    public let assets: [Asset]

    enum Issue: LocalizedError {
        case address, response, tooLarge

        var errorDescription: String? {
            switch self {
            case .address: "Herkese açık bir GitHub depo veya sürüm adresi girin."
            case .response: "GitHub sürüm bilgisi alınamadı."
            case .tooLarge: "GitHub yanıtı 2 MB sınırını aştı."
            }
        }
    }

    private struct Payload: Decodable {
        struct Entry: Decodable {
            let id: Int64
            let name: String
            let size: Int64
            let state: String
            let browser_download_url: URL
            let digest: String?
        }

        let tag_name: String
        let assets: [Entry]
    }

    public static func fetch(_ input: String) async throws -> Self {
        let lookup = try endpoint(input)
        let session = URLSession(configuration: DownloadTransport.configuration(), delegate: APIOnly(), delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        var request = URLRequest(url: lookup.url, timeoutInterval: 20)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        let (bytes, response) = try await session.bytes(for: request)
        guard let http = response as? HTTPURLResponse, permittedAPI(http.url) else { throw Issue.response }
        guard http.statusCode == 200 else { throw DownloadIssue.http(http.statusCode) }
        let limit = 2 * 1_024 * 1_024
        guard http.expectedContentLength <= limit else { throw Issue.tooLarge }
        var data = Data()
        for try await byte in bytes {
            guard data.count < limit else { throw Issue.tooLarge }
            data.append(byte)
        }
        return try decode(data, repository: lookup.repository)
    }

    static func endpoint(_ input: String) throws -> (url: URL, repository: String) {
        let browser = try DownloadRules.url(input)
        guard browser.host?.lowercased() == "github.com", browser.port == nil,
              let parts = URLComponents(url: browser, resolvingAgainstBaseURL: false) else { throw Issue.address }
        let path = parts.percentEncodedPath.split(separator: "/")
        guard path.count >= 2, let owner = path[0].removingPercentEncoding,
              let repo = path[1].removingPercentEncoding, isSlug(owner), isSlug(repo) else { throw Issue.address }
        let repository = owner + "/" + repo
        var api = URLComponents()
        api.scheme = "https"
        api.host = "api.github.com"
        let root = "/repos/" + repository + "/releases/"
        if path.count == 2 || (path.count == 3 && path[2] == "releases") ||
            (path.count == 4 && path[2] == "releases" && path[3] == "latest") {
            api.percentEncodedPath = root + "latest"
        } else if path.count >= 5, path[2] == "releases", path[3] == "tag",
                  let tag = path.dropFirst(4).joined(separator: "/").removingPercentEncoding,
                  !tag.isEmpty, tag.utf8.count <= 256, !tag.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
                  let escaped = tag.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(CharacterSet(charactersIn: "-._~"))) {
            api.percentEncodedPath = root + "tags/" + escaped
        } else {
            throw Issue.address
        }
        guard let url = api.url else { throw Issue.address }
        return (url, repository)
    }

    static func decode(_ data: Data, repository: String) throws -> Self {
        let payload = try JSONDecoder().decode(Payload.self, from: data)
        let pathPrefix = "/" + repository.lowercased() + "/releases/download/"
        var seen: Set<Int64> = []
        let assets = payload.assets.compactMap { item -> Asset? in
            let address = item.browser_download_url
            guard item.state == "uploaded", item.size >= 0, DownloadRules.permits(address),
                  address.host?.lowercased() == "github.com", address.port == nil,
                  address.path.lowercased().hasPrefix(pathPrefix), seen.insert(item.id).inserted else { return nil }
            let digest = item.digest.flatMap { value -> String? in
                guard value.hasPrefix("sha256:") else { return nil }
                return try? DownloadRules.digest(String(value.dropFirst(7)))
            }
            return Asset(id: item.id, name: DownloadRules.filename(item.name), size: item.size,
                         address: address, digest: digest)
        }
        return Self(tag: payload.tag_name, assets: assets)
    }

    private static func isSlug(_ term: String) -> Bool {
        guard !term.isEmpty, term != ".", term != ".." else { return false }
        return term.utf8.allSatisfy {
            (48...57).contains($0) || (65...90).contains($0) || (97...122).contains($0) || [45, 46, 95].contains($0)
        }
    }

    private static func permittedAPI(_ url: URL?) -> Bool {
        DownloadRules.permits(url) && url?.host?.lowercased() == "api.github.com" && url?.port == nil
    }

    private final class APIOnly: NSObject, URLSessionTaskDelegate {
        func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                        newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
            // A repository rename can redirect to a numeric GitHub repository endpoint.
            completionHandler(GitHubRelease.permittedAPI(request.url) ? request : nil)
        }
    }
}
