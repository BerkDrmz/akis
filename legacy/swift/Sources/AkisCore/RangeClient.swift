import Foundation

// Delegate callbacks run on a serial operation queue. The lock protects registration and lookup
// from concurrent callers, while response and file state are owned by the delegate queue.
final class RangeClient: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private enum RequestKind: Sendable {
        case probe
        case part(ByteRange, RangeRepresentation, URL, @Sendable (Int64) -> Void)
    }

    private final class Context: Sendable {
        let kind: RequestKind
        let result: CheckedContinuation<RangeRepresentation?, any Error>

        // Mutable fields are accessed exclusively by the serial delegate queue.
        nonisolated(unsafe) var redirects = 0
        nonisolated(unsafe) var received: Int64 = 0
        nonisolated(unsafe) var lastReport: ContinuousClock.Instant?
        nonisolated(unsafe) var output: FileHandle?
        nonisolated(unsafe) var temporary: URL?

        init(_ kind: RequestKind, _ result: CheckedContinuation<RangeRepresentation?, any Error>) {
            self.kind = kind
            self.result = result
        }
    }

    private let lock = NSLock()
    private var contexts: [Int: Context] = [:]
    private var session: URLSession!

    init(configuration: URLSessionConfiguration) {
        super.init()
        let delegateQueue = OperationQueue()
        delegateQueue.maxConcurrentOperationCount = 1
        delegateQueue.qualityOfService = .utility
        session = URLSession(configuration: configuration, delegate: self, delegateQueue: delegateQueue)
    }

    func invalidate() { session.invalidateAndCancel() }

    func probe(_ url: URL) async throws -> RangeRepresentation? {
        try await perform(.probe, request: Self.request(url))
    }

    func part(_ range: ByteRange, from representation: RangeRepresentation, into file: URL,
              progress: @escaping @Sendable (Int64) -> Void) async throws {
        var request = Self.request(representation.url, range: range)
        request.setValue(representation.etag, forHTTPHeaderField: "If-Match")
        _ = try await perform(.part(range, representation, file, progress), request: request)
    }

    private static func request(_ url: URL, range: ByteRange? = nil) -> URLRequest {
        var request = URLRequest(url: url)
        request.httpShouldHandleCookies = false
        if let range {
            request.setValue("bytes=\(range.start)-\(range.end)", forHTTPHeaderField: "Range")
        } else {
            request.httpMethod = "HEAD"
            request.timeoutInterval = 8
        }
        request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
        return request
    }

    private func perform(_ kind: RequestKind, request: URLRequest) async throws -> RangeRepresentation? {
        let task = session.dataTask(with: request)
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                lock.withLock { contexts[task.taskIdentifier] = Context(kind, continuation) }
                // Register before starting. If cancellation arrived earlier, let the delegate
                // deliver the cancellation after registration instead of losing the callback.
                task.resume()
                if Task.isCancelled { task.cancel() }
            }
        } onCancel: {
            self.cancelIfRegistered(task)
        }
    }

    private func cancelIfRegistered(_ task: URLSessionDataTask) {
        if lock.withLock({ contexts[task.taskIdentifier] != nil }) { task.cancel() }
    }

    private func context(_ task: URLSessionTask) -> Context? {
        lock.withLock { contexts[task.taskIdentifier] }
    }

    private func settle(_ task: URLSessionTask, with result: Result<RangeRepresentation?, any Error>) {
        guard let context = lock.withLock({ contexts.removeValue(forKey: task.taskIdentifier) }) else { return }
        try? context.output?.close()
        if let temporary = context.temporary { try? FileManager.default.removeItem(at: temporary) }
        context.result.resume(with: result)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        guard let context = context(task), case .probe = context.kind,
              context.redirects < 10, let url = request.url, DownloadRules.permits(url) else {
            settle(task, with: .failure(RangeFailure.unsupported))
            completionHandler(nil)
            task.cancel()
            return
        }
        context.redirects += 1
        completionHandler(Self.request(url))
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping @Sendable (URLSession.ResponseDisposition) -> Void) {
        guard let context = context(dataTask), let response = response as? HTTPURLResponse else {
            settle(dataTask, with: .failure(RangeFailure.unsupported))
            completionHandler(.cancel)
            return
        }
        if let retry = DownloadRetry.forResponse(response) {
            let message = DownloadIssue.http(response.statusCode).localizedDescription
            settle(dataTask, with: .failure(RangeFailure.retryable(message, retry)))
            completionHandler(.cancel)
            return
        }
        switch context.kind {
        case .probe:
            settle(dataTask, with: .success(RangeRepresentation(probe: response)))
            completionHandler(.cancel)
        case .part(let range, let representation, let destination, _):
            guard representation.matches(response, range: range) else {
                let status = response.statusCode
                if [200, 206, 405, 412, 416, 501].contains(status) {
                    settle(dataTask, with: .failure(RangeFailure.unsupported))
                } else {
                    settle(dataTask, with: .failure(DownloadIssue.http(status)))
                }
                completionHandler(.cancel)
                return
            }
            let temporary = destination.appendingPathExtension("incomplete")
            do {
                guard FileManager.default.createFile(atPath: temporary.path, contents: nil,
                                                     attributes: [.posixPermissions: 0o600]) else { throw RangeFailure.storage }
                context.temporary = temporary
                context.output = try FileHandle(forWritingTo: temporary)
                completionHandler(.allow)
            } catch {
                settle(dataTask, with: .failure(RangeFailure.storage))
                completionHandler(.cancel)
            }
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard let context = context(dataTask), let output = context.output,
              case .part(let range, _, _, let report) = context.kind else { return }
        guard Int64(data.count) <= range.count - context.received else {
            settle(dataTask, with: .failure(RangeFailure.unsupported))
            dataTask.cancel()
            return
        }
        do {
            try output.write(contentsOf: data)
            context.received += Int64(data.count)
            let now = ContinuousClock.now
            if context.lastReport.map({ $0.duration(to: now) >= .milliseconds(150) }) ?? true {
                context.lastReport = now
                report(context.received)
            }
        } catch {
            settle(dataTask, with: .failure(RangeFailure.storage))
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
        guard let context = context(task) else { return }
        if let error {
            if let retry = DownloadRetry.forError(error), case .part = context.kind {
                settle(task, with: .failure(RangeFailure.retryable("Ağ bağlantısı kesildi.", retry)))
            } else {
                settle(task, with: .failure(error))
            }
            return
        }
        guard case .part(let range, _, let destination, _) = context.kind,
              let temporary = context.temporary, context.received == range.count else {
            settle(task, with: .failure(RangeFailure.retryable("Bir dosya parçası eksik ulaştı.", DownloadRetry())))
            return
        }
        do {
            try context.output?.close()
            context.output = nil
            // A previous part with an unexpected size is never reused.
            if FileManager.default.fileExists(atPath: destination.path) {
                try FileManager.default.removeItem(at: destination)
            }
            try FileManager.default.moveItem(at: temporary, to: destination)
            settle(task, with: .success(nil))
        } catch {
            settle(task, with: .failure(RangeFailure.storage))
        }
    }
}
