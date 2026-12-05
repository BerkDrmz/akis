import AkisCore
import AppKit
import SwiftUI
import UniformTypeIdentifiers

@main
struct AkisApp: App {
    @State private var queue = DownloadQueue()
    @State private var draft: DownloadDraft?
    @State private var openDraft: DownloadDraft?
    @State private var pendingLinks: [String] = []

    var body: some Scene {
        Window("Akış", id: "downloads") {
            DownloadsView(queue: queue, add: { _ = presentDraft() }, addDropped: { presentDraft($0) })
                .frame(minWidth: 580, minHeight: 445)
                .sheet(item: $draft, onDismiss: didCloseDraft) { current in
                    AddDownloadsView(queue: queue, initialAddresses: current.addresses, externalReview: current.external)
                }
                .onOpenURL(perform: receive)
                .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.didWakeNotification)) { _ in
                    queue.reconsiderSchedule()
                }
                .onReceive(NotificationCenter.default.publisher(for: .NSSystemClockDidChange)) { _ in
                    queue.reconsiderSchedule()
                }
        }
        .defaultSize(width: 900, height: 590)
        .handlesExternalEvents(matching: ["capture"])
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("Yeni indirme…") { _ = presentDraft() }
                    .keyboardShortcut("n")
            }
            GitHubReleaseCommand()
            ChromeSetupCommand()
        }

        Window("GitHub Sürüm Dosyaları", id: "github-releases") {
            GitHubReleaseView(queue: queue)
        }
        .defaultSize(width: 735, height: 525)
        .commandsRemoved()

        Window("Chrome Kurulumu", id: "chrome-setup") {
            ChromeSetupView()
        }
        .windowResizability(.contentSize)
        .commandsRemoved()

        Window("Tarayıcı Kurulumu", id: "browser-setup") {
            ChromeSetupView(chooseBrowser: true)
        }
        .windowResizability(.contentSize)
        .commandsRemoved()
    }

    @discardableResult
    private func presentDraft(_ addresses: String = "", external: Bool = false) -> Bool {
        guard openDraft == nil else { return false }
        let current = DownloadDraft(addresses: addresses, external: external)
        openDraft = current
        draft = current
        return true
    }

    private func receive(_ event: URL) {
        guard let address = BrowserCapture.decodeEvent(event)?.absoluteString,
              openDraft?.addresses != address, !pendingLinks.contains(address) else { return }
        if !presentDraft(address, external: true), pendingLinks.count < 8 {
            pendingLinks.append(address)
        }
    }

    private func didCloseDraft() {
        openDraft = nil
        if !pendingLinks.isEmpty { presentDraft(pendingLinks.removeFirst(), external: true) }
    }
}

private struct DownloadDraft: Identifiable {
    let id = UUID()
    let addresses: String
    let external: Bool
}

private enum QueueFilter: String, CaseIterable, Identifiable {
    case all, active, waiting, planned, finished

    var id: Self { self }

    var title: String {
        switch self {
        case .all: "Tüm indirmeler"
        case .active: "Etkin"
        case .waiting: "Bekleyen"
        case .planned: "Planlanan"
        case .finished: "Geçmiş"
        }
    }

    var icon: String {
        switch self {
        case .all: "tray.full"
        case .active: "arrow.down.circle"
        case .waiting: "clock"
        case .planned: "calendar"
        case .finished: "checkmark.circle"
        }
    }

    func includes(_ item: Transfer) -> Bool {
        switch self {
        case .all: true
        case .active: item.state.isActive
        case .waiting: !item.state.isActive && !item.state.isClosed && item.state != .scheduled
        case .planned: item.state == .scheduled
        case .finished: item.state.isClosed
        }
    }

    var emptyMessage: String {
        switch self {
        case .all: "Bir HTTPS bağlantısı ekleyerek başlayın."
        case .active: "Şu anda süren indirme yok."
        case .waiting: "Sırada veya duraklatılmış indirme yok."
        case .planned: "Henüz zamanlanmış indirme yok."
        case .finished: "Tamamlanan ve iptal edilen indirmeler burada görünür."
        }
    }
}

struct DownloadsView: View {
    private enum FolderAction {
        case resume(UUID)
        case extract(Transfer)
    }

    let queue: DownloadQueue
    let add: () -> Void
    let addDropped: (String) -> Bool
    @State private var search = ""
    @State private var filter: QueueFilter? = .all
    @State private var error: String?
    @State private var pendingCancel: Transfer?
    @State private var choosingFolder = false
    @State private var folderAction: FolderAction?
    @State private var pendingSchedule: Transfer?
    @State private var pendingRefresh: Transfer?
    @State private var verifying: UUID?
    @State private var extracting: UUID?
    @State private var fileResult: String?
    @State private var category: DownloadCategory?

    private var current: QueueFilter { filter ?? .all }
    private var term: String { search.trimmingCharacters(in: .whitespacesAndNewlines) }

    private var visible: [Transfer] {
        let matching = queue.transfers.filter { item in
            current.includes(item) && (category == nil || item.category == category) &&
                (term.isEmpty || [item.name, item.primarySource.host ?? "", item.activeSource.host ?? "", item.destinationName]
                    .contains { $0.localizedStandardContains(term) })
        }
        if current == .planned {
            return matching.sorted { ($0.scheduledAt ?? .distantFuture) < ($1.scheduledAt ?? .distantFuture) }
        }
        return current == .waiting ? matching : Array(matching.reversed())
    }

    var body: some View {
        NavigationSplitView {
            List(selection: $filter) {
                ForEach(QueueFilter.allCases) { item in
                    Label(item.title, systemImage: item.icon)
                        .tag(item)
                }
            }
            .listStyle(.sidebar)
            .navigationSplitViewColumnWidth(min: 158, ideal: 188, max: 216)
            .safeAreaInset(edge: .bottom) {
                HStack(spacing: 8) {
                    Image(systemName: "lock.shield")
                        .foregroundStyle(.secondary)
                    Text("Yalnızca HTTPS").font(.footnote).foregroundStyle(.secondary)
                    Spacer()
                }
                .padding(14)
            }
        } detail: {
            VStack(alignment: .leading, spacing: 0) {
                heading
                if let error = queue.storageError {
                    HStack {
                        Label(error, systemImage: "exclamationmark.triangle")
                        Spacer()
                        Button("Tekrar Dene") { queue.reconnectStorage() }
                    }
                    .font(.callout)
                    .padding(12)
                    .background(.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 8))
                    .padding(.horizontal, 22)
                    .padding(.bottom, 12)
                }
                if visible.isEmpty, !term.isEmpty {
                    ContentUnavailableView.search(text: term)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if visible.isEmpty, let category {
                    ContentUnavailableView(category.title, systemImage: "line.3.horizontal.decrease",
                                           description: Text("Bu dosya türünde kayıt yok."))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if visible.isEmpty {
                    ContentUnavailableView {
                        Label(current == .all ? "Henüz indirme yok" : current.title, systemImage: current.icon)
                    } description: {
                        Text(current.emptyMessage)
                    } actions: {
                        if current == .all {
                            Button("Bağlantı Ekle", action: add)
                                .buttonStyle(.borderedProminent)
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    Divider()
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(visible) { transfer in
                                TransferRow(transfer: transfer, speed: queue.speeds[transfer.id],
                                            primary: { primary(transfer) }, actionMenu: { menu(transfer) })
                                if verifying == transfer.id {
                                    ProgressView("SHA-256 hesaplanıyor…")
                                        .controlSize(.small)
                                        .padding(.leading, 66)
                                        .padding(.bottom, 10)
                                }
                                if extracting == transfer.id {
                                    ProgressView("Arşiv doğrulanıyor ve açılıyor…")
                                        .controlSize(.small)
                                        .padding(.leading, 66)
                                        .padding(.bottom, 10)
                                }
                                Divider().padding(.leading, 66)
                            }
                        }
                    }
                }
                Divider()
                statusBar
            }
            .background(Color(nsColor: .windowBackgroundColor))
            .searchable(text: $search, placement: .toolbar, prompt: "Ad, sunucu veya klasör ara")
            .dropDestination(for: URL.self) { urls, _ in
                guard !urls.isEmpty, urls.allSatisfy(DownloadRules.permits) else { return false }
                return addDropped(urls.map(\.absoluteString).joined(separator: "\n"))
            }
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    Button(action: add) { Label("Bağlantı Ekle", systemImage: "plus") }
                        .help("Yeni indirme (⌘N)")
                }
            }
        }
        .sheet(item: $pendingSchedule) { item in
            ScheduleEditor(filename: item.name, date: item.scheduledAt) { date in
                try queue.schedule(item.id, at: date)
            }
        }
        .sheet(item: $pendingRefresh) { item in
            RefreshSourceView(transfer: item) { address in
                try queue.refreshSource(item.id, address: address)
            }
        }
        .fileImporter(isPresented: $choosingFolder, allowedContentTypes: [.folder]) { result in
            defer { folderAction = nil }
            guard let action = folderAction else { return }
            do {
                let folder = try DownloadFolder(url: result.get())
                switch action {
                case .resume(let id): queue.resume(id, folder: folder)
                case .extract(let item): extract(item, to: folder)
                }
            } catch {
                self.error = DownloadIssue.folder.localizedDescription
            }
        }
        .alert("İşlem tamamlanamadı", isPresented: Binding(
            get: { error != nil }, set: { if !$0 { error = nil } }
        )) {
            Button("Tamam") { error = nil }
        } message: {
            Text(error ?? "")
        }
        .alert("Dosya işlemi", isPresented: Binding(
            get: { fileResult != nil }, set: { if !$0 { fileResult = nil } }
        )) {
            Button("Tamam") { fileResult = nil }
        } message: {
            Text(fileResult ?? "")
        }
        .confirmationDialog("İndirme iptal edilsin mi?", isPresented: Binding(
            get: { pendingCancel != nil }, set: { if !$0 { pendingCancel = nil } }
        ), titleVisibility: .visible, presenting: pendingCancel) { transfer in
            Button("İndirmeyi İptal Et", role: .destructive) { queue.cancel(transfer.id) }
        } message: { transfer in
            Text(transfer.name)
        }
    }

    private var heading: some View {
        HStack(alignment: .lastTextBaseline, spacing: 12) {
            Text(current.title).font(.system(size: 28, weight: .semibold))
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 6)
            Menu {
                Picker("Dosya Türü", selection: $category) {
                    Text("Tüm dosya türleri").tag(nil as DownloadCategory?)
                    ForEach(DownloadCategory.allCases) { type in
                        Text(type.title).tag(Optional(type))
                    }
                }
            } label: {
                Label(category?.title ?? "Dosya Türü", systemImage: "line.3.horizontal.decrease.circle")
                    .lineLimit(1)
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .accessibilityLabel("Dosya türüne göre filtrele")
            Text("\(visible.count) kayıt")
                .foregroundStyle(.secondary)
                .font(.callout.monospacedDigit())
        }
        .padding(.horizontal, 22)
        .padding(.top, 16)
        .padding(.bottom, 18)
    }

    private var statusBar: some View {
        let active = queue.transfers.filter { $0.state.isActive }.count
        let bytesPerSecond = queue.speeds.values.reduce(0, +)
        let held = queue.holdsQueue
        return HStack(spacing: 10) {
            Image(systemName: held ? "pause.circle.fill" : (active > 0 ? "arrow.down.circle.fill" : "circle"))
                .foregroundStyle(active > 0 || held ? Color.accentColor : Color.secondary)
                .accessibilityHidden(true)
            Text(held ? "Kuyruk bekliyor" : (active > 0 ? "\(active) etkin" : "Kuyruk hazır"))
            if held && active > 0 { Text("· \(active) etkin") }
            if bytesPerSecond >= 1 && bytesPerSecond < Double(Int64.max) {
                Text("· " + ByteCountFormatter.string(fromByteCount: Int64(bytesPerSecond), countStyle: .file) + "/sn")
                    .lineLimit(1)
            }
            if let limit = queue.speedLimit {
                Label(limit.title, systemImage: "speedometer")
                    .lineLimit(1)
                    .help("Hız sınırı açıkken aynı anda bir dosya indirilir.")
            }
            Spacer(minLength: 4)
            Button {
                queue.setQueueHold(!held)
            } label: {
                Image(systemName: held ? "play.fill" : "pause.fill").frame(width: 19, height: 19)
            }
            .accessibilityLabel(held ? "Kuyruğu Devam Ettir" : "Kuyruğu Beklet")
            .help(held ? "Bekleyen indirmeleri başlat" : "Yeni indirmeleri beklet. Aktif indirmeler sürer.")
            Menu {
                Menu("Hız Sınırı") {
                    Button {
                        queue.setSpeedLimit(nil)
                    } label: {
                        if queue.speedLimit == nil { Label("Sınırsız", systemImage: "checkmark") }
                        else { Text("Sınırsız") }
                    }
                    ForEach(DownloadSpeedLimit.allCases) { limit in
                        Button {
                            queue.setSpeedLimit(limit)
                        } label: {
                            if queue.speedLimit == limit { Label(limit.title, systemImage: "checkmark") }
                            else { Text(limit.title) }
                        }
                    }
                }
                .disabled(!queue.canChangeSpeedLimit)
                Divider()
                Toggle("Büyük dosyaları paralel indir", isOn: Binding(
                    get: { queue.accelerationEnabled }, set: { queue.setAcceleration($0) }
                ))
                .disabled(queue.speedLimit != nil)
                Divider()
                ForEach(1...5, id: \.self) { limit in
                    Button {
                        queue.setParallelLimit(limit)
                    } label: {
                        if limit == queue.parallelLimit { Label("\(limit) dosya", systemImage: "checkmark") }
                        else { Text("\(limit) dosya") }
                    }
                    .disabled(queue.speedLimit != nil)
                }
            } label: {
                Label("Aktarım Ayarları", systemImage: "slider.horizontal.3").labelStyle(.iconOnly)
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .accessibilityLabel("Aktarım Ayarları")
        }
        .font(.footnote.monospacedDigit())
        .foregroundStyle(.secondary)
        .padding(.horizontal, 22)
        .frame(height: 39)
    }

    private func primary(_ item: Transfer) -> some View {
        Group {
            switch item.state {
            case .running, .queued, .retryWaiting:
                action("Duraklat", icon: "pause.fill") { queue.pause(item.id) }
            case .paused, .failed, .scheduled:
                action(item.state == .scheduled ? "Şimdi Başlat" : (item.state == .paused ? "Devam Et" : "Tekrar Dene"),
                       icon: "play.fill") {
                    queue.resume(item.id)
                }
            case .completed:
                action("Finder’da Göster", icon: "folder") {
                    do { try queue.reveal(item.id) }
                    catch { self.error = "Dosya hedef klasörde bulunamadı veya klasöre erişilemiyor." }
                }
            default:
                Color.clear.frame(width: 28, height: 28).accessibilityHidden(true)
            }
        }
    }

    private func action(_ title: String, icon: String, perform: @escaping () -> Void) -> some View {
        Button(action: perform) {
            Image(systemName: icon).frame(width: 18, height: 20)
        }
        .accessibilityLabel(title)
        .help(title)
    }

    private func verify(_ item: Transfer) {
        verifying = item.id
        Task {
            defer { verifying = nil }
            do {
                let matches = try await queue.verifyCompletedFile(item.id)
                fileResult = matches
                    ? "\(item.name) indirme sırasında kaydedilen SHA-256 değeriyle eşleşiyor."
                    : "\(item.name) için SHA-256 değişmiş. Dosyanın içeriği geçmiş kaydıyla eşleşmiyor."
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    private func extract(_ item: Transfer, to folder: DownloadFolder) {
        extracting = item.id
        Task {
            defer { extracting = nil }
            do {
                let name = try await queue.extractCompletedArchive(item.id, to: folder)
                fileResult = "Arşiv açıldı. Çıkarılan dosyalar \(folder.name) / \(name) klasöründe."
            } catch {
                self.error = error.localizedDescription
            }
        }
    }

    @ViewBuilder private func menu(_ item: Transfer) -> some View {
        if let digest = item.digest {
            Button("Dosya Bütünlüğünü Yeniden Doğrula") { verify(item) }
                .disabled(verifying != nil)
            Button("SHA-256’yı Kopyala") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(digest, forType: .string)
            }
        }
        if item.canExtractArchive {
            Button("Arşivi Klasöre Çıkar…") {
                folderAction = .extract(item)
                choosingFolder = true
            }
            .disabled(extracting != nil)
        }
        if item.canSchedule {
            Button(item.state == .scheduled ? "Planı Düzenle…" : "Daha Sonra Başlat…") { pendingSchedule = item }
        }
        if item.state == .scheduled {
            Button("Duraklat") { queue.pause(item.id) }
        }
        if item.state == .queued {
            Button("Sıranın Başına Al") { queue.prioritize(item.id) }
        }
        if item.state == .failed || item.state == .paused {
            Button("Bağlantıyı Yenile…") { pendingRefresh = item }
            Button("Başka Klasöre Kaydet…") {
                folderAction = .resume(item.id)
                choosingFolder = true
            }
            if item.resumeData != nil || item.hasStagedFile || item.usedParallelRanges == true || item.mirrorNumber != nil {
                Button("Baştan İndir") { queue.resume(item.id, restart: true) }
            }
        }
        if item.state.isClosed {
            Button("Geçmiş Kaydını Kaldır") { queue.remove(item.id) }
        } else if item.state != .finishing {
            Button("İndirmeyi İptal Et", role: .destructive) { pendingCancel = item }
        }
    }
}

private struct TransferRow<Primary: View, Actions: View>: View {
    let transfer: Transfer
    let speed: Double?
    @ViewBuilder let primary: () -> Primary
    @ViewBuilder let actionMenu: () -> Actions

    private var progress: Double? {
        guard let expected = transfer.expected, expected > 0 else { return nil }
        return min(1, max(0, Double(transfer.received) / Double(expected)))
    }

    private var icon: String {
        switch transfer.state {
        case .completed: transfer.expectedDigest == nil ? "checkmark.circle" : "checkmark.shield"
        case .failed: "exclamationmark.circle"
        case .paused, .pausing: "pause.circle"
        case .retryWaiting: "clock.arrow.circlepath"
        case .scheduled: "calendar"
        case .cancelled: "xmark.circle"
        default: "arrow.down.document"
        }
    }

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: icon)
                .font(.system(size: 20))
                .foregroundStyle(transfer.state == .failed ? Color.orange : Color.accentColor)
                .frame(width: 34, height: 36)
                .background(Color.accentColor.opacity(0.09), in: RoundedRectangle(cornerRadius: 8))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 5) {
                Text(transfer.name)
                    .font(.system(.body, weight: .semibold))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(transfer.name)
                Text([transfer.primarySource.host, transfer.destinationName].compactMap { $0 }.joined(separator: "  ·  "))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                if let number = transfer.mirrorNumber, let host = transfer.activeSource.host {
                    Text("Ayna \(number) · \(host)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                if let final = transfer.validatedOrigin, final != transfer.activeSource.host {
                    Text("Son sunucu: \(final)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                if transfer.state == .running {
                    if let progress {
                        ProgressView(value: progress).accessibilityLabel("İndirme ilerlemesi")
                    } else {
                        ProgressView().progressViewStyle(.linear).accessibilityLabel("İndirme ilerlemesi")
                    }
                }
                Text(detail)
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if transfer.state == .scheduled, let date = transfer.scheduledAt {
                    Text(date.formatted(date: .abbreviated, time: .shortened))
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
                if transfer.state == .retryWaiting, let deadline = transfer.retryAt,
                   let attempt = transfer.retryCount {
                    (Text("Deneme \(attempt) · ") + Text(deadline, style: .relative))
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
                if let message = transfer.message {
                    Text(message).font(.caption).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            primary()
            if transfer.state != .finishing {
                Menu(content: actionMenu) { Image(systemName: "ellipsis.circle") }
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .frame(width: 25, height: 25)
                    .accessibilityLabel("İndirme işlemleri")
            }
        }
        .padding(.horizontal, 22)
        .padding(.vertical, 13)
    }

    private var detail: String {
        let state = transfer.state == .completed && transfer.expectedDigest != nil
            ? "SHA-256 doğrulandı" : transfer.state.title
        var values = [state]
        if transfer.usedParallelRanges == true { values.append("Paralel aktarım") }
        if transfer.received > 0 || transfer.state == .completed {
            let received = formatBytes(transfer.received)
            if let total = transfer.expected, transfer.state != .completed {
                values.append("\(received) / \(formatBytes(total))")
            } else {
                values.append(received)
            }
        }
        if transfer.state == .running, let speed, speed.isFinite, speed >= 1, speed < Double(Int64.max) {
            values.append("\(formatBytes(Int64(speed)))/sn")
            if let total = transfer.expected, total > transfer.received {
                let seconds = Double(total - transfer.received) / speed
                if seconds < 86_400 {
                    values.append(seconds < 60 ? "≈ \(max(1, Int(seconds))) sn" : "≈ \(Int(seconds / 60)) dk")
                }
            }
        }
        return values.joined(separator: "  ·  ")
    }

    private func formatBytes(_ bytes: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)
    }
}
