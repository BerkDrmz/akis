import Foundation

struct DownloadRetry: Sendable {
    static let maximumAttempts = 3
    static let maximumServerWait: TimeInterval = 5 * 60
    private let notBefore: Date?

    init(notBefore: Date? = nil) {
        self.notBefore = notBefore
    }

    static func forResponse(_ response: HTTPURLResponse, now: Date = .now) -> Self? {
        guard [408, 429, 500, 502, 503, 504].contains(response.statusCode) else { return nil }
        let header = response.value(forHTTPHeaderField: "Retry-After")
        return Self(notBefore: header.flatMap { serverDeadline($0, now: now) })
    }

    static func forError(_ error: any Error) -> Self? {
        guard let urlError = error as? URLError else { return nil }
        switch urlError.code {
        case .networkConnectionLost, .notConnectedToInternet, .timedOut, .cannotConnectToHost, .dnsLookupFailed:
            return Self()
        default:
            return nil
        }
    }

    func deadline(after retries: Int, now: Date = .now) -> Date? {
        let delays: [TimeInterval] = [2, 8, 30]
        guard delays.indices.contains(retries) else { return nil }
        if let notBefore, notBefore.timeIntervalSince(now) > Self.maximumServerWait { return nil }
        let backoff = now.addingTimeInterval(delays[retries])
        return max(backoff, notBefore ?? backoff)
    }

    private static func serverDeadline(_ value: String, now: Date) -> Date? {
        let header = value.trimmingCharacters(in: .whitespaces)
        if !header.isEmpty, header.utf8.allSatisfy({ (48...57).contains($0) }) {
            // Treat overflowing seconds as a long wait instead of sending another request immediately.
            let seconds = Int64(header).map(Double.init) ?? (maximumServerWait + 1)
            return now.addingTimeInterval(seconds)
        }
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        for format in ["EEE, dd MMM yyyy HH:mm:ss zzz", "EEEE, dd-MMM-yy HH:mm:ss zzz", "EEE MMM d HH:mm:ss yyyy"] {
            formatter.dateFormat = format
            if let deadline = formatter.date(from: header) { return deadline }
        }
        return nil
    }
}
