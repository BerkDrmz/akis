import Foundation

public enum BrowserCapture {
    public static let hostName = "local.akis.browser_bridge"
    public static let extensionOrigin = "chrome-extension://bpgeaniclffbpfkdhccfphalclogkkfd/"
    public static let firefoxExtensionID = "akis-links@akis.local"
    public static let bundleIdentifier = "local.akis.downloads"
    public static let scheme = "akis-download"
    private static let limit = 8_192

    public struct Request: Decodable {
        let version: Int
        let url: String

        public var link: URL? {
            guard version == 1 else { return nil }
            return BrowserCapture.link(url)
        }
    }

    public static func link(_ value: String) -> URL? {
        guard value.utf8.count <= limit,
              !value.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else { return nil }
        return try? DownloadRules.url(value)
    }

    public static func eventURL(for link: URL) -> URL? {
        guard let valid = self.link(link.absoluteString) else { return nil }
        var event = URLComponents()
        event.scheme = scheme
        event.host = "capture"
        event.queryItems = [URLQueryItem(name: "url", value: valid.absoluteString)]
        return event.url
    }

    public static func decodeEvent(_ url: URL) -> URL? {
        guard url.absoluteString.utf8.count <= limit * 3 + 64,
              let event = URLComponents(url: url, resolvingAgainstBaseURL: false),
              event.scheme == scheme, event.host == "capture", event.path.isEmpty,
              event.user == nil, event.password == nil, event.port == nil, event.fragment == nil,
              let items = event.queryItems, items.count == 1, items[0].name == "url",
              let value = items[0].value else { return nil }
        return link(value)
    }

    public static func acceptsOrigin(_ argument: String) -> Bool {
        argument == extensionOrigin || argument + "/" == extensionOrigin
    }

    public static func acceptsLaunchArguments(_ arguments: [String]) -> Bool {
        guard let first = arguments.first else { return false }
        if acceptsOrigin(first) { return true }
        guard arguments.count == 2, arguments[1] == firefoxExtensionID, first.hasPrefix("/") else { return false }
        let manifest = URL(fileURLWithPath: first)
        return manifest.lastPathComponent == "\(hostName).json" &&
            manifest.deletingLastPathComponent().lastPathComponent == "NativeMessagingHosts"
    }
}

public enum NativeMessage {
    private static let maximum = 32_768

    public static func read(from input: FileHandle) throws -> Data? {
        guard let header = try readExactly(4, from: input) else { return nil }
        let length = header.enumerated().reduce(UInt32(0)) { total, byte in
            total | UInt32(byte.element) << (byte.offset * 8)
        }
        guard length > 0, length <= maximum else { return nil }
        return try readExactly(Int(length), from: input)
    }

    public static func encode(_ data: Data) -> Data? {
        guard !data.isEmpty, data.count <= maximum else { return nil }
        let header = (0..<4).map { UInt8(truncatingIfNeeded: data.count >> ($0 * 8)) }
        return Data(header) + data
    }

    private static func readExactly(_ length: Int, from input: FileHandle) throws -> Data? {
        var data = Data()
        while data.count < length {
            guard let chunk = try input.read(upToCount: length - data.count), !chunk.isEmpty else { return nil }
            data.append(chunk)
        }
        return data
    }
}
