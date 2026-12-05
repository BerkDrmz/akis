import CAkisCurl
import Darwin
import Foundation
import os

public enum DownloadSpeedLimit: Int, CaseIterable, Identifiable, Sendable {
    case kiB256 = 262_144
    case kiB512 = 524_288
    case miB1 = 1_048_576
    case miB2 = 2_097_152
    case miB5 = 5_242_880
    case miB10 = 10_485_760
    case miB25 = 26_214_400

    public var id: Self { self }

    public var title: String {
        rawValue < 1_048_576 ? "\(rawValue / 1_024) KiB/sn" : "\(rawValue / 1_048_576) MiB/sn"
    }
}

enum CappedDownload {
    private final class Progress: Sendable {
        let stopped = OSAllocatedUnfairLock(initialState: false)
        let report: @Sendable (Int64, Int64?) -> Void
        // A single curl thread invokes the callback, and it owns these fields.
        nonisolated(unsafe) private var last = ContinuousClock.now
        nonisolated(unsafe) private var previous: Int64 = 0

        init(report: @escaping @Sendable (Int64, Int64?) -> Void) { self.report = report }

        func update(received: Int64, total: Int64) -> Bool {
            guard !stopped.withLock({ $0 }) else { return false }
            let now = ContinuousClock.now
            if received != previous, last.duration(to: now) >= .milliseconds(150) {
                previous = received
                last = now
                report(received, total > 0 ? total : nil)
            }
            return true
        }
    }

    static func download(_ source: URL, limit: DownloadSpeedLimit, into staging: URL,
                         progress: @escaping @Sendable (Int64, Int64?) -> Void) async -> DownloadTransport.Event {
        let state = Progress(report: progress)
        let operation = Task.detached(priority: .utility) {
            perform(source, limit: limit, into: staging, using: state)
        }
        return await withTaskCancellationHandler {
            await operation.value
        } onCancel: {
            state.stopped.withLock { $0 = true }
        }
    }

    private static func perform(_ source: URL, limit: DownloadSpeedLimit, into staging: URL,
                                using progress: Progress) -> DownloadTransport.Event {
        let temporary = staging.appendingPathExtension("capped")
        let fd = open(temporary.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { return .failed(DownloadIssue.storage.localizedDescription, nil, restart: false) }
        defer {
            close(fd)
            try? FileManager.default.removeItem(at: temporary)
        }
        let reference = Unmanaged.passUnretained(progress).toOpaque()
        let result = akis_capped_get(source.absoluteString, fd, Int64(limit.rawValue), { pointer, received, total in
            guard let pointer else { return false }
            return Unmanaged<Progress>.fromOpaque(pointer).takeUnretainedValue().update(received: received, total: total)
        }, reference)
        defer { akis_http_result_free(result) }
        if progress.stopped.withLock({ $0 }) { return .paused(nil) }
        switch result.outcome {
        case AkisHTTPSuccess:
            break
        case AkisHTTPCancelled:
            return .paused(nil)
        case AkisHTTPTimeout, AkisHTTPConnection, AkisHTTPPartial:
            return .retryable("Sınırlı aktarım kesildi. Akış yeniden deneyecek.", nil, DownloadRetry())
        case AkisHTTPMissingHost:
            return .failed("Sunucuya ulaşılamadı.", nil, restart: false, canSwitchSource: true)
        case AkisHTTPUnsafeConnection:
            return .failed("Güvenli HTTPS bağlantısı kurulamadı veya yönlendirme reddedildi.", nil, restart: false)
        case AkisHTTPLocalError:
            return .failed(DownloadIssue.storage.localizedDescription, nil, restart: false)
        default:
            return .failed(DownloadIssue.invalidResponse.localizedDescription, nil, restart: false)
        }
        guard let rawURL = result.url, let address = String(validatingCString: rawURL),
              let url = try? DownloadRules.url(address), let host = url.host else {
            return .failed(DownloadIssue.redirect.localizedDescription, nil, restart: false)
        }
        let status = Int(result.status)
        var headers: [String: String] = [:]
        if let value = result.retry_after.flatMap({ String(validatingCString: $0) }) {
            headers["Retry-After"] = value
        }
        if let value = result.disposition.flatMap({ String(validatingCString: $0) }) {
            headers["Content-Disposition"] = value
        }
        guard let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: nil,
                                             headerFields: headers) else {
            return .failed(DownloadIssue.invalidResponse.localizedDescription, nil, restart: false)
        }
        guard status == 200 else {
            let issue: DownloadIssue = status == 206 || status == 304 ? .invalidResponse : .http(status)
            if let retry = DownloadRetry.forResponse(response) {
                return .retryable(issue.localizedDescription, nil, retry)
            }
            return .failed(issue.localizedDescription, nil, restart: false,
                           canSwitchSource: DownloadRules.canSwitchSource(after: status))
        }
        guard renamex_np(temporary.path, staging.path, UInt32(RENAME_EXCL)) == 0 else {
            return .failed(DownloadIssue.storage.localizedDescription, nil, restart: false)
        }
        return .staged(response.suggestedFilename ?? "", host)
    }
}
