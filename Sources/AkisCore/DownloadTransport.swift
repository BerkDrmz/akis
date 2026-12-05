import Foundation

@MainActor
final class DownloadTransport: NSObject, URLSessionDownloadDelegate {
    enum Event: Sendable {
        case progress(Int64, Int64?)
        case staged(String, String)
        case failed(String, Data?, restart: Bool, canSwitchSource: Bool = false)
        case retryable(String, Data?, DownloadRetry)
        case paused(Data?)
    }

    private struct Operation {
        let resumed: Bool
        let staging: URL
        let event: @MainActor (Event) -> Void
        var pausing = false
        var redirects = 0
    }

    private var operations: [Int: Operation] = [:]
    nonisolated static func configuration() -> URLSessionConfiguration {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpShouldSetCookies = false
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        configuration.timeoutIntervalForRequest = 60
        configuration.timeoutIntervalForResource = 7 * 24 * 60 * 60
        return configuration
    }

    private let sessionConfiguration: URLSessionConfiguration
    private lazy var session = URLSession(configuration: sessionConfiguration, delegate: self, delegateQueue: .main)

    init(configuration: URLSessionConfiguration = DownloadTransport.configuration()) {
        sessionConfiguration = configuration
        super.init()
    }

    func start(_ transfer: Transfer, into staging: URL,
               event: @escaping @MainActor (Event) -> Void) -> URLSessionDownloadTask {
        let task: URLSessionDownloadTask
        if let resumeData = transfer.resumeData {
            task = session.downloadTask(withResumeData: resumeData)
        } else {
            var request = URLRequest(url: transfer.activeSource)
            request.httpShouldHandleCookies = false
            task = session.downloadTask(with: request)
        }
        operations[task.taskIdentifier] = Operation(
            resumed: transfer.resumeData != nil, staging: staging, event: event
        )
        return task
    }

    func pause(_ task: URLSessionDownloadTask) {
        let key = task.taskIdentifier
        operations[key]?.pausing = true
        task.cancel { data in
            Task { @MainActor in
                self.operations.removeValue(forKey: key)?.event(.paused(data))
            }
        }
    }

    func cancel(_ task: URLSessionDownloadTask) {
        operations.removeValue(forKey: task.taskIdentifier)
        task.cancel()
    }

    nonisolated func urlSession(_ session: URLSession, task: URLSessionTask,
                                 willPerformHTTPRedirection response: HTTPURLResponse,
                                 newRequest request: URLRequest,
                                 completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        MainActor.assumeIsolated {
            let key = task.taskIdentifier
            guard var operation = operations[key] else {
                completionHandler(nil)
                return
            }
            guard DownloadRules.permits(request.url), operation.redirects < 10 else {
                operations.removeValue(forKey: key)
                completionHandler(nil)
                operation.event(.failed(DownloadIssue.redirect.localizedDescription, nil, restart: false))
                return
            }
            operation.redirects += 1
            operations[key] = operation
            completionHandler(request)
        }
    }

    nonisolated func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask,
                                 didWriteData bytesWritten: Int64, totalBytesWritten: Int64,
                                 totalBytesExpectedToWrite: Int64) {
        MainActor.assumeIsolated {
            guard let operation = operations[downloadTask.taskIdentifier], !operation.pausing else { return }
            if let response = downloadTask.response as? HTTPURLResponse,
               !(200...299).contains(response.statusCode) { return }
            let expected = totalBytesExpectedToWrite > 0 ? totalBytesExpectedToWrite : nil
            operation.event(.progress(totalBytesWritten, expected))
        }
    }

    nonisolated func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask,
                                 didFinishDownloadingTo location: URL) {
        MainActor.assumeIsolated {
            guard let operation = operations.removeValue(forKey: downloadTask.taskIdentifier) else { return }
            guard let response = downloadTask.response as? HTTPURLResponse,
                  DownloadRules.permits(response.url), let host = response.url?.host else {
                operation.event(.failed(DownloadIssue.invalidResponse.localizedDescription, nil, restart: false))
                return
            }
            let status = response.statusCode
            let complete = (200...299).contains(status) && (status != 206 || operation.resumed)
            guard complete else {
                let issue: DownloadIssue = status == 206 ? .invalidResponse : .http(status)
                if let retry = DownloadRetry.forResponse(response) {
                    operation.event(.retryable(issue.localizedDescription, nil, retry))
                } else {
                    operation.event(.failed(issue.localizedDescription, nil, restart: operation.resumed && status == 416,
                                            canSwitchSource: DownloadRules.canSwitchSource(after: status)))
                }
                return
            }
            if status == 206 {
                let size = try? location.resourceValues(forKeys: [.fileSizeKey]).fileSize
                guard let size, DownloadRules.matchesCompleteRange(response.value(forHTTPHeaderField: "Content-Range"),
                                                                  fileSize: Int64(size)) else {
                    operation.event(.failed(DownloadIssue.invalidResponse.localizedDescription, nil, restart: true))
                    return
                }
            }
            do {
                try FileManager.default.moveItem(at: location, to: operation.staging)
                operation.event(.staged(response.suggestedFilename ?? "", host))
            } catch {
                operation.event(.failed(DownloadIssue.storage.localizedDescription, nil, restart: false))
            }
        }
    }

    nonisolated func urlSession(_ session: URLSession, task: URLSessionTask,
                                 didCompleteWithError error: (any Error)?) {
        MainActor.assumeIsolated {
            let key = task.taskIdentifier
            guard let operation = operations[key], !operation.pausing else { return }
            operations.removeValue(forKey: key)
            guard let error else {
                operation.event(.failed(DownloadIssue.invalidResponse.localizedDescription, nil, restart: false))
                return
            }
            let failure = error as NSError
            let resumeData = failure.userInfo[NSURLSessionDownloadTaskResumeData] as? Data
            let code = URLError.Code(rawValue: failure.code)
            let message: String
            switch code {
            case .notConnectedToInternet, .networkConnectionLost:
                message = "Ağ bağlantısı kesildi. Bağlantınız düzeldiğinde tekrar deneyin."
            case .timedOut:
                message = "Sunucu zamanında yanıt vermedi."
            case .serverCertificateUntrusted, .serverCertificateHasBadDate, .serverCertificateNotYetValid,
                    .serverCertificateHasUnknownRoot, .secureConnectionFailed:
                message = "Sunucuyla güvenli TLS bağlantısı kurulamadı."
            case .cannotFindHost, .dnsLookupFailed, .cannotConnectToHost:
                message = "Sunucuya ulaşılamadı."
            default:
                message = operation.resumed && resumeData == nil
                    ? DownloadIssue.cannotResume.localizedDescription : "İndirme sırasında bir ağ hatası oluştu."
            }
            if let retry = DownloadRetry.forError(error) {
                operation.event(.retryable(message, resumeData, retry))
            } else {
                operation.event(.failed(message, resumeData, restart: false, canSwitchSource: code == .cannotFindHost))
            }
        }
    }
}
