import Foundation

/// iOS arka plan indirme oturumu (`URLSessionConfiguration.background`) ve liste durumu (§13 #33).
public struct AkisDownloadItem: Sendable, Codable, Identifiable, Equatable {
    public enum Status: String, Sendable, Codable {
        case queued
        case running
        case paused
        case done
        case failed
    }

    public let id: UUID
    public var url: String
    public var name: String
    public var status: Status
    public var downloadedBytes: Int64
    public var totalBytes: Int64?
    public var sha256: String?
    public var createdAt: Date

    public init(
        id: UUID = UUID(),
        url: String,
        name: String,
        status: Status = .queued,
        downloadedBytes: Int64 = 0,
        totalBytes: Int64? = nil,
        sha256: String? = nil,
        createdAt: Date = Date()
    ) {
        self.id = id
        self.url = url
        self.name = name
        self.status = status
        self.downloadedBytes = downloadedBytes
        self.totalBytes = totalBytes
        self.sha256 = sha256
        self.createdAt = createdAt
    }

    public var progressFraction: Double {
        guard let total = totalBytes, total > 0 else { return 0 }
        return min(1.0, max(0.0, Double(downloadedBytes) / Double(total)))
    }
}

@MainActor
public final class AkisDownloadStore: ObservableObject {
    @Published public private(set) var items: [AkisDownloadItem] = []
    @Published public private(set) var peers: [AkisRemotePeer] = []
    @Published public var lastDeleted: AkisDownloadItem?

    public init() {}

    @discardableResult
    public func add(url: String, name: String? = nil, queue: Bool = false) -> AkisDownloadItem {
        let inferred = name ?? URL(string: url)?.lastPathComponent ?? "dosya"
        let item = AkisDownloadItem(
            url: url,
            name: inferred.isEmpty ? "dosya" : inferred,
            status: queue ? .queued : .running
        )
        items.insert(item, at: 0)
        return item
    }

    public func togglePause(id: UUID) {
        guard let idx = items.firstIndex(where: { $0.id == id }) else { return }
        if items[idx].status == .running {
            items[idx].status = .paused
        } else if items[idx].status == .paused || items[idx].status == .queued {
            items[idx].status = .running
        }
    }

    public func removeWithUndo(id: UUID) {
        guard let idx = items.firstIndex(where: { $0.id == id }) else { return }
        lastDeleted = items.remove(at: idx)
    }

    public func undoDelete() {
        guard let restored = lastDeleted else { return }
        items.insert(restored, at: 0)
        lastDeleted = nil
    }

    public func addPeer(_ peer: AkisRemotePeer) {
        peers.removeAll { $0.id == peer.id }
        peers.append(peer)
    }

    public func removePeer(id: String) {
        peers.removeAll { $0.id == id }
    }
}
