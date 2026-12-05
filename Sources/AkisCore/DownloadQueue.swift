import AppKit
import Foundation
import Observation

@Observable @MainActor
public final class DownloadQueue {
    private var snapshot = QueueSnapshot()
    public private(set) var storageError: String?
    public private(set) var speeds: [UUID: Double] = [:]

    @ObservationIgnored private var storage: DownloadStorage?
    @ObservationIgnored private let directory: URL
    @ObservationIgnored private let transport: DownloadTransport
    @ObservationIgnored private let rangeConfiguration: URLSessionConfiguration
    @ObservationIgnored private var retryTimers: [UUID: Task<Void, Never>] = [:]
    @ObservationIgnored private var scheduleTimer: Task<Void, Never>?
    @ObservationIgnored private lazy var accelerator = ParallelDownload(configuration: rangeConfiguration)
    @ObservationIgnored private var backgroundJobs: [UUID: Task<Void, Never>] = [:]
    @ObservationIgnored private var backgroundAttempts: [UUID: UUID] = [:]
    @ObservationIgnored private var fallback: Set<UUID> = []
    @ObservationIgnored private var connections: [UUID: URLSessionDownloadTask] = [:]
    @ObservationIgnored private var samples: [UUID: (time: ContinuousClock.Instant, bytes: Int64)] = [:]

    public var transfers: [Transfer] { snapshot.transfers }
    public var lastFolder: DownloadFolder? { snapshot.lastFolder }
    public var parallelLimit: Int { snapshot.parallelLimit }
    public var holdsQueue: Bool { snapshot.holdQueue == true }
    public var accelerationEnabled: Bool { snapshot.accelerate != false }
    public var speedLimit: DownloadSpeedLimit? { snapshot.speedLimit.flatMap(DownloadSpeedLimit.init(rawValue:)) }
    public var canChangeSpeedLimit: Bool { !transfers.contains { $0.state.isActive } }

    public convenience init(directory: URL) {
        self.init(directory: directory, configuration: DownloadTransport.configuration())
    }

    init(directory: URL, configuration: URLSessionConfiguration) {
        self.directory = directory
        self.transport = DownloadTransport(configuration: configuration)
        self.rangeConfiguration = configuration
        reconnectStorage()
    }

    public convenience init() {
        let container = URL.applicationSupportDirectory.appending(path: "Akis", directoryHint: .isDirectory)
        self.init(directory: container)
    }

    public func reconnectStorage() {
        if storage != nil {
            if persist() { pump() }
            return
        }
        do {
            let store = try DownloadStorage(directory)
            snapshot = try store.load()
            snapshot.parallelLimit = min(5, max(1, snapshot.parallelLimit))
            storage = store
            if persist() {
                let knownStages = Set(transfers.filter(\.hasStagedFile).map(\.id))
                let knownParts = Set(transfers.filter { !$0.state.isClosed && !$0.hasStagedFile }.map(\.id))
                store.removeOrphanedStages(keeping: knownStages, parts: knownParts)
                pump()
            }
        } catch {
            storageError = "İndirme geçmişi okunamadı. Dosyaları korumak için kuyruk bekletildi."
        }
    }

    public func add(_ sources: [URL], digest: String?, folder: DownloadFolder,
                    scheduledAt: Date? = nil, categoryFolders: Bool = false) throws {
        guard storage != nil else { throw DownloadIssue.storage }
        guard !sources.isEmpty, sources.allSatisfy(DownloadRules.permits) else { throw DownloadIssue.invalidURL }
        guard digest == nil || sources.count == 1 else { throw DownloadIssue.batchDigest }
        let validatedDigest = try digest.flatMap(DownloadRules.digest)
        let jobs = sources.map { Transfer(source: $0, folder: folder, expectedDigest: validatedDigest) }
        try enqueue(jobs, folder: folder, scheduledAt: scheduledAt, categoryFolders: categoryFolders)
    }

    public func addReleaseAssets(_ assets: [GitHubRelease.Asset], folder: DownloadFolder,
                                 scheduledAt: Date? = nil, categoryFolders: Bool = false) throws {
        guard !assets.isEmpty else { return }
        let jobs = assets.map { asset in
            var transfer = Transfer(source: asset.address, folder: folder, expectedDigest: asset.digest)
            transfer.name = asset.name
            return transfer
        }
        try enqueue(jobs, folder: folder, scheduledAt: scheduledAt, categoryFolders: categoryFolders)
    }

    public func addMirrored(_ source: URL, mirrors: [URL], digest: String?, folder: DownloadFolder,
                            scheduledAt: Date? = nil, categoryFolders: Bool = false) throws {
        let addresses = try ([source] + mirrors).map { try DownloadRules.url($0.absoluteString) }
        guard (2...9).contains(addresses.count), Set(addresses).count == addresses.count else {
            throw DownloadIssue.invalidMirrors
        }
        guard let validated = try digest.flatMap(DownloadRules.digest) else { throw DownloadIssue.mirrorDigest }
        var transfer = Transfer(source: addresses[0], folder: folder, expectedDigest: validated)
        transfer.setMirrors(Array(addresses.dropFirst()))
        try enqueue([transfer], folder: folder, scheduledAt: scheduledAt, categoryFolders: categoryFolders)
    }

    private func enqueue(_ jobs: [Transfer], folder: DownloadFolder, scheduledAt: Date?, categoryFolders: Bool) throws {
        guard storage != nil else { throw DownloadIssue.storage }
        if let scheduledAt, scheduledAt <= .now { throw DownloadIssue.invalidSchedule }
        let previous = snapshot
        snapshot.lastFolder = folder
        snapshot.transfers.append(contentsOf: jobs.map { job in
            var transfer = job
            transfer.categoryFolders = categoryFolders ? true : nil
            if let scheduledAt {
                transfer.state = .scheduled
                transfer.scheduledAt = scheduledAt
            }
            return transfer
        })
        guard persist() else {
            snapshot = previous
            throw DownloadIssue.storage
        }
        pump()
    }

    public func schedule(_ id: UUID, at date: Date) throws {
        guard let index = index(id), snapshot.transfers[index].canSchedule else { return }
        guard date > .now else { throw DownloadIssue.invalidSchedule }
        let previous = snapshot.transfers[index]
        snapshot.transfers[index].state = .scheduled
        snapshot.transfers[index].scheduledAt = date
        snapshot.transfers[index].retryCount = nil
        snapshot.transfers[index].message = nil
        guard persist() else {
            snapshot.transfers[index] = previous
            throw DownloadIssue.storage
        }
        pump()
    }

    public func reconsiderSchedule() {
        pump()
    }

    public func setParallelLimit(_ limit: Int) {
        guard storage != nil else { return }
        snapshot.parallelLimit = min(5, max(1, limit))
        if persist() { pump() }
    }

    public func setQueueHold(_ hold: Bool) {
        guard storage != nil else { return }
        snapshot.holdQueue = hold
        if persist() { pump() }
    }

    public func setAcceleration(_ enabled: Bool) {
        guard storage != nil else { return }
        snapshot.accelerate = enabled
        if persist() { pump() }
    }

    public func setSpeedLimit(_ limit: DownloadSpeedLimit?) {
        guard storage != nil, canChangeSpeedLimit else { return }
        let previous = snapshot.speedLimit
        snapshot.speedLimit = limit?.rawValue
        if persist() { pump() } else { snapshot.speedLimit = previous }
    }

    public func prioritize(_ id: UUID) {
        guard let index = index(id), snapshot.transfers[index].state == .queued,
              let first = snapshot.transfers.firstIndex(where: { $0.state == .queued }),
              index != first else { return }
        let positions = snapshot.transfers.indices.filter { snapshot.transfers[$0].state == .queued && $0 <= index }
        let prior = positions.dropLast().map { snapshot.transfers[$0] }
        let transfer = snapshot.transfers[index]
        for (position, queued) in zip(positions, [transfer] + prior) {
            snapshot.transfers[position] = queued
        }
        if persist() { pump() }
    }

    public func pause(_ id: UUID) {
        guard let index = index(id) else { return }
        switch snapshot.transfers[index].state {
        case .running:
            if let task = backgroundJobs[id] {
                snapshot.transfers[index].state = .pausing
                _ = persist()
                task.cancel()
            } else if let task = connections[id] {
                snapshot.transfers[index].state = .pausing
                _ = persist()
                transport.pause(task)
            }
        case .queued, .retryWaiting, .scheduled:
            cancelRetryTimer(id, at: index)
            snapshot.transfers[index].scheduledAt = nil
            snapshot.transfers[index].state = .paused
            if persist() { pump() }
        default:
            break
        }
    }

    public func resume(_ id: UUID, folder: DownloadFolder? = nil, restart: Bool = false) {
        guard let index = index(id), [.paused, .failed, .scheduled].contains(snapshot.transfers[index].state) else { return }
        if let folder { snapshot.transfers[index].folder = folder }
        if restart {
            storage?.removeStage(id)
            storage?.removeParts(id)
            fallback.remove(id)
            snapshot.transfers[index].restartFromPrimary()
        }
        snapshot.transfers[index].state = .queued
        snapshot.transfers[index].scheduledAt = nil
        snapshot.transfers[index].retryCount = nil
        snapshot.transfers[index].message = nil
        if persist() { pump() }
    }

    public func refreshSource(_ id: UUID, address: String) throws {
        let source = try DownloadRules.url(address)
        guard let index = index(id), [.paused, .failed].contains(transfers[index].state),
              source != transfers[index].primarySource else { throw DownloadIssue.sourceRefresh }
        let previous = transfers[index]
        snapshot.transfers[index].refreshSource(source)
        guard persist() else {
            snapshot.transfers[index] = previous
            throw DownloadIssue.storage
        }
        storage?.removeStage(id)
        storage?.removeParts(id)
        fallback.remove(id)
    }

    public func cancel(_ id: UUID) {
        guard let index = index(id), !snapshot.transfers[index].state.isClosed,
              snapshot.transfers[index].state != .finishing else { return }
        cancelRetryTimer(id, at: index)
        snapshot.transfers[index].retryCount = nil
        if let task = connections.removeValue(forKey: id) { transport.cancel(task) }
        if let task = backgroundJobs[id] {
            task.cancel()
        } else {
            storage?.removeParts(id)
        }
        fallback.remove(id)
        storage?.removeStage(id)
        clearRate(id)
        snapshot.transfers[index].state = .cancelled
        snapshot.transfers[index].scheduledAt = nil
        snapshot.transfers[index].resumeData = nil
        snapshot.transfers[index].hasStagedFile = false
        snapshot.transfers[index].message = nil
        if persist() { pump() }
    }

    public func remove(_ id: UUID) {
        guard let index = index(id), snapshot.transfers[index].state.isClosed else { return }
        snapshot.transfers.remove(at: index)
        fallback.remove(id)
        if persist() { pump() }
    }

    public func reveal(_ id: UUID) throws {
        guard let transfer = transfers.first(where: { $0.id == id && $0.state == .completed }) else { return }
        try transfer.folder.withAccess { folder in
            let destination = try transfer.destination(in: folder, create: false)
            let file = destination.appending(path: transfer.name)
            if FileManager.default.fileExists(atPath: file.path) {
                NSWorkspace.shared.activateFileViewerSelecting([file])
            } else {
                throw DownloadIssue.publication
            }
        }
    }

    public func verifyCompletedFile(_ id: UUID) async throws -> Bool {
        guard let transfer = transfers.first(where: { $0.id == id && $0.state == .completed }),
              let digest = transfer.digest else { throw DownloadIssue.verificationUnavailable }
        return try await Task.detached(priority: .utility) {
            try transfer.folder.withAccess { folder in
                let destination = try transfer.destination(in: folder, create: false)
                return try DownloadPublication.matchesRecordedDigest(digest, for: destination.appending(path: transfer.name))
            }
        }.value
    }

    public func extractCompletedArchive(_ id: UUID, to destination: DownloadFolder) async throws -> String {
        guard let transfer = transfers.first(where: { $0.id == id && $0.canExtractArchive }),
              let digest = transfer.digest else { throw ArchiveIssue.unavailable }
        return try await Task.detached(priority: .utility) {
            try transfer.folder.withAccess { root in
                let folder = try transfer.destination(in: root, create: false)
                let archive = folder.appending(path: transfer.name)
                return try destination.withAccess { selected in
                    try ArchiveExtraction.extract(archive, to: selected, expectedDigest: digest)
                }
            }
        }.value
    }

    private func index(_ id: UUID) -> Int? { snapshot.transfers.firstIndex { $0.id == id } }

    @discardableResult
    private func persist() -> Bool {
        guard let storage else { return false }
        do {
            try storage.save(snapshot)
            storageError = nil
            return true
        } catch {
            storageError = "Kuyruk diske yazılamadı. Yeni indirmeler yazma sorunu düzelene kadar bekliyor."
            return false
        }
    }

    private func pump() {
        scheduleTimer?.cancel()
        scheduleTimer = nil
        guard !holdsQueue, storageError == nil, let storage else { return }
        let now = Date.now
        let future = transfers.lazy.filter { $0.state == .scheduled }
            .compactMap(\.scheduledAt).filter { $0 > now }
        if let next = future.min() {
            scheduleTimer = Task { [weak self] in
                do {
                    try await Task.sleep(for: .seconds(max(0, next.timeIntervalSinceNow)))
                } catch {
                    return
                }
                self?.pump()
            }
        }
        let runningBackgroundCleanup = backgroundJobs.keys.filter { id in
            !transfers.contains { $0.id == id && $0.state.isActive }
        }.count
        let limit = speedLimit
        let runningLimit = limit == nil ? parallelLimit : 1
        let remaining = runningLimit - transfers.filter { $0.state.isActive }.count - runningBackgroundCleanup
        guard remaining > 0 else { return }
        let next = transfers.indices.filter { index in
            let transfer = transfers[index]
            return transfer.state == .queued ||
                (transfer.state == .scheduled && transfer.scheduledAt.map { $0 <= now } == true)
        }.prefix(remaining)
        for index in next {
            let transfer = transfers[index]
            snapshot.transfers[index].scheduledAt = nil
            if transfer.hasStagedFile {
                finish(index, using: storage)
                if storageError != nil { snapshot.transfers[index] = transfer }
            } else {
                storage.removeStage(transfer.id)
                snapshot.transfers[index].state = .running
                let parallel = limit == nil && accelerationEnabled && transfer.resumeData == nil && !fallback.contains(transfer.id)
                if limit != nil || (transfer.resumeData == nil && (!parallel || transfer.usedParallelRanges != true)) {
                    snapshot.transfers[index].received = 0
                    snapshot.transfers[index].expected = nil
                    snapshot.transfers[index].usedParallelRanges = nil
                }
                guard persist() else {
                    snapshot.transfers[index] = transfer
                    break
                }
                if let limit {
                    startCapped(transfer, limit: limit, using: storage)
                } else if parallel {
                    startParallel(transfer, using: storage)
                } else {
                    startDirect(transfer, using: storage)
                }
            }
            if storageError != nil { break }
        }
    }

    private func startDirect(_ transfer: Transfer, using storage: DownloadStorage) {
        storage.removeParts(transfer.id)
        let task = transport.start(transfer, into: storage.staged(transfer.id)) { [weak self] event in
            self?.receive(event, for: transfer.id, using: storage)
        }
        connections[transfer.id] = task
        task.resume()
    }

    private func startCapped(_ transfer: Transfer, limit: DownloadSpeedLimit, using storage: DownloadStorage) {
        let id = transfer.id
        let attempt = UUID()
        backgroundAttempts[id] = attempt
        let report: @Sendable (Int64, Int64?) -> Void = { [weak self] received, expected in
            Task { @MainActor in
                guard let self, self.backgroundAttempts[id] == attempt, let index = self.index(id),
                      self.transfers[index].state == .running else { return }
                self.receive(.progress(received, expected), for: id, using: storage)
            }
        }
        backgroundJobs[id] = Task { [weak self] in
            let event = await CappedDownload.download(transfer.activeSource, limit: limit,
                                                      into: storage.staged(id), progress: report)
            self?.finishCapped(id, event: event, using: storage)
        }
    }

    private func finishCapped(_ id: UUID, event: DownloadTransport.Event, using storage: DownloadStorage) {
        backgroundJobs.removeValue(forKey: id)
        backgroundAttempts.removeValue(forKey: id)
        guard let index = index(id), transfers[index].state != .cancelled else {
            storage.removeParts(id)
            storage.removeStage(id)
            pump()
            return
        }
        if transfers[index].state == .pausing {
            if case .staged(let filename, let host) = event {
                snapshot.transfers[index].name = DownloadRules.filename(filename)
                snapshot.transfers[index].hasStagedFile = true
                snapshot.transfers[index].validatedOrigin = host
            }
            clearRate(id)
            snapshot.transfers[index].state = .paused
            snapshot.transfers[index].message = "Hız sınırı açıkken tamamlanmamış aktarım baştan başlar."
            if persist() { pump() }
            return
        }
        receive(event, for: id, using: storage)
    }

    private func startParallel(_ transfer: Transfer, using storage: DownloadStorage) {
        let id = transfer.id
        let attempt = UUID()
        let accelerator = self.accelerator
        backgroundAttempts[id] = attempt
        let progress: @Sendable (Int64, Int64) -> Void = { [weak self] received, expected in
            guard let queue = self else { return }
            Task { @MainActor in
                guard queue.backgroundAttempts[id] == attempt, let index = queue.index(id),
                      queue.transfers[index].state == .running else { return }
                queue.snapshot.transfers[index].usedParallelRanges = true
                queue.receive(.progress(received, expected), for: id, using: storage)
            }
        }
        backgroundJobs[id] = Task { [weak self] in
            let result: Result<RangeRepresentation?, any Error>
            do {
                let representation = try await accelerator.download(from: transfer.activeSource, into: storage.staged(id),
                                                                     retainingPartsAt: storage.parts(id), progress: progress)
                result = .success(representation)
            } catch {
                result = .failure(error)
            }
            self?.finishParallel(id, result: result, using: storage)
        }
    }

    private func finishParallel(_ id: UUID, result: Result<RangeRepresentation?, any Error>,
                                using storage: DownloadStorage) {
        backgroundJobs.removeValue(forKey: id)
        backgroundAttempts.removeValue(forKey: id)
        guard let index = index(id), transfers[index].state != .cancelled else {
            storage.removeParts(id)
            storage.removeStage(id)
            pump()
            return
        }
        if case .success(let representation?) = result {
            snapshot.transfers[index].usedParallelRanges = true
            snapshot.transfers[index].received = representation.size
            snapshot.transfers[index].expected = representation.size
            receive(.staged(representation.filename, representation.url.host ?? ""), for: id, using: storage)
            if storageError == nil { storage.removeParts(id) }
            return
        }
        if transfers[index].state == .pausing {
            clearRate(id)
            snapshot.transfers[index].state = .paused
            if persist() { pump() }
            return
        }
        switch result {
        case .success(nil), .failure(RangeFailure.unsupported):
            // Unsupported servers stay on the original URLSession path for the rest of this job.
            fallback.insert(id)
            clearRate(id)
            snapshot.transfers[index].usedParallelRanges = nil
            snapshot.transfers[index].received = 0
            snapshot.transfers[index].expected = nil
            startDirect(transfers[index], using: storage)
        case .failure(RangeFailure.retryable(let message, let retry)):
            receive(.retryable(message, nil, retry), for: id, using: storage)
        case .failure(let issue as DownloadIssue):
            let canSwitch: Bool
            if case .http(let status) = issue {
                canSwitch = DownloadRules.canSwitchSource(after: status)
            } else {
                canSwitch = false
            }
            receive(.failed(issue.localizedDescription, nil, restart: false, canSwitchSource: canSwitch),
                    for: id, using: storage)
        case .failure(let error):
            let message = error is URLError
                ? "Güvenli bağlantı kesildi. Tamamlanmış parçalar saklandı."
                : DownloadIssue.storage.localizedDescription
            receive(.failed(message, nil, restart: false,
                            canSwitchSource: (error as? URLError)?.code == .cannotFindHost),
                    for: id, using: storage)
        case .success(.some):
            break
        }
    }

    private func receive(_ event: DownloadTransport.Event, for id: UUID, using storage: DownloadStorage) {
        guard let index = index(id) else { return }
        switch event {
        case .progress(let received, let expected):
            updateRate(id, received: received)
            if snapshot.transfers[index].received != received || snapshot.transfers[index].expected != expected {
                snapshot.transfers[index].received = received
                snapshot.transfers[index].expected = expected
            }
        case .paused(let data):
            connections.removeValue(forKey: id)
            clearRate(id)
            snapshot.transfers[index].resumeData = data
            snapshot.transfers[index].state = .paused
            if data == nil {
                snapshot.transfers[index].message = "Sunucu kaldığı yerden sürdürmeyi desteklemiyor veya indirme verisi hazır değil. Devam edince baştan başlar."
            }
            if persist() { pump() }
        case .retryable(let message, let data, let retry):
            connections.removeValue(forKey: id)
            clearRate(id)
            snapshot.transfers[index].resumeData = data
            snapshot.transfers[index].message = message
            let count = snapshot.transfers[index].retryCount ?? 0
            if let deadline = retry.deadline(after: count) {
                snapshot.transfers[index].retryCount = count + 1
                snapshot.transfers[index].retryAt = deadline
                snapshot.transfers[index].state = .retryWaiting
                armRetry(id, deadline: deadline)
            } else {
                if switchMirror(at: index, using: storage) { return }
                snapshot.transfers[index].state = .failed
            }
            if persist() { pump() }
        case .failed(let message, let data, let restart, let canSwitchSource):
            connections.removeValue(forKey: id)
            clearRate(id)
            if canSwitchSource, switchMirror(at: index, using: storage) { return }
            snapshot.transfers[index].resumeData = data
            snapshot.transfers[index].state = restart ? .queued : .failed
            snapshot.transfers[index].message = restart ? nil : message
            if persist() { pump() }
        case .staged(let filename, let host):
            snapshot.transfers[index].retryCount = nil
            fallback.remove(id)
            connections.removeValue(forKey: id)
            clearRate(id)
            if !filename.isEmpty { snapshot.transfers[index].name = DownloadRules.filename(filename) }
            snapshot.transfers[index].resumeData = nil
            snapshot.transfers[index].hasStagedFile = true
            snapshot.transfers[index].validatedOrigin = host
            finish(index, using: storage)
        }
    }

    private func switchMirror(at index: Int, using storage: DownloadStorage) -> Bool {
        var next = transfers[index]
        guard next.expectedDigest != nil, next.useNextMirror() else { return false }
        storage.removeStage(next.id)
        storage.removeParts(next.id)
        fallback.remove(next.id)
        next.retryCount = nil
        next.retryAt = nil
        next.state = .queued
        next.message = nil
        snapshot.transfers[index] = next
        if persist() { pump() }
        return true
    }

    private func armRetry(_ id: UUID, deadline: Date) {
        retryTimers[id]?.cancel()
        retryTimers[id] = Task { [weak self] in
            do {
                try await Task.sleep(for: .seconds(max(0, deadline.timeIntervalSinceNow)))
            } catch {
                return
            }
            guard let self, let index = self.index(id), self.transfers[index].state == .retryWaiting,
                  self.transfers[index].retryAt == deadline else { return }
            self.retryTimers.removeValue(forKey: id)
            self.snapshot.transfers[index].retryAt = nil
            self.snapshot.transfers[index].state = .queued
            self.snapshot.transfers[index].message = nil
            if self.persist() { self.pump() }
        }
    }

    private func cancelRetryTimer(_ id: UUID, at index: Int) {
        retryTimers.removeValue(forKey: id)?.cancel()
        snapshot.transfers[index].retryAt = nil
    }

    private func finish(_ index: Int, using storage: DownloadStorage) {
        let transfer = transfers[index]
        snapshot.transfers[index].state = .finishing
        guard persist() else {
            snapshot.transfers[index].state = .queued
            return
        }
        Task {
            let result = await Task.detached(priority: .utility) {
                Result { try DownloadPublication.publish(storage.staged(transfer.id), for: transfer) }
            }.value
            guard let index = self.index(transfer.id) else { return }
            switch result {
            case .success(let receipt):
                self.snapshot.transfers[index].state = .completed
                self.snapshot.transfers[index].hasStagedFile = false
                self.snapshot.transfers[index].name = receipt.name
                self.snapshot.transfers[index].digest = receipt.digest
                self.snapshot.transfers[index].received = receipt.bytes
                self.snapshot.transfers[index].expected = receipt.bytes
                self.snapshot.transfers[index].message = nil
                if self.persist() {
                    storage.removeStage(transfer.id)
                    storage.removeParts(transfer.id)
                }
            case .failure(let error):
                let issue = error as? DownloadIssue
                if issue == .checksumMismatch, self.switchMirror(at: index, using: storage) { return }
                if issue == .checksumMismatch || !FileManager.default.fileExists(atPath: storage.staged(transfer.id).path) {
                    storage.removeStage(transfer.id)
                    self.snapshot.transfers[index].hasStagedFile = false
                }
                self.snapshot.transfers[index].state = .failed
                self.snapshot.transfers[index].message = issue?.localizedDescription ?? DownloadIssue.storage.localizedDescription
                _ = self.persist()
            }
            self.pump()
        }
    }

    private func updateRate(_ id: UUID, received: Int64) {
        let now = ContinuousClock.now
        guard let sample = samples[id] else {
            samples[id] = (now, received)
            return
        }
        let elapsed = sample.time.duration(to: now).components
        let seconds = Double(elapsed.seconds) + Double(elapsed.attoseconds) / 1e18
        guard seconds >= 0.75 else { return }
        let rate = Double(max(0, received - sample.bytes)) / seconds
        speeds[id] = (speeds[id] ?? rate) * 0.65 + rate * 0.35
        samples[id] = (now, received)
    }

    private func clearRate(_ id: UUID) {
        samples.removeValue(forKey: id)
        speeds.removeValue(forKey: id)
    }
}
