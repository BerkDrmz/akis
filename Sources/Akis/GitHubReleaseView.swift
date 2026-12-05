import AkisCore
import SwiftUI
import UniformTypeIdentifiers

struct GitHubReleaseView: View {
    let queue: DownloadQueue
    @State private var address = ""
    @State private var release: GitHubRelease?
    @State private var selected: Set<Int64> = []
    @State private var lookup: Task<Void, Never>?
    @State private var folder: DownloadFolder?
    @State private var choosingFolder = false
    @State private var categoryFolders = false
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("GitHub sürüm dosyaları").font(.title2.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            HStack {
                TextField("https://github.com/sahip/depo", text: $address)
                    .accessibilityLabel("GitHub depo veya sürüm adresi")
                    .onSubmit(load)
                Button("Dosyaları Listele", action: load)
                    .disabled(address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || lookup != nil)
            }

            if let error {
                Label(error, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(.secondary)
            }
            if lookup != nil {
                ProgressView("GitHub sürümü alınıyor…")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let release {
                HStack {
                    Text(release.tag).font(.headline)
                    Spacer()
                    Button("Tümünü Seç") { selected = Set(release.assets.map(\.id)) }
                        .disabled(release.assets.isEmpty)
                }
                List(release.assets, selection: $selected) { asset in
                    HStack {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(asset.name).lineLimit(1).truncationMode(.middle)
                            Text(asset.digest == nil ? "GitHub’da SHA-256 yok" : "GitHub SHA-256 ile doğrulanacak")
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Text(ByteCountFormatter.string(fromByteCount: asset.size, countStyle: .file))
                            .foregroundStyle(.secondary).monospacedDigit()
                    }
                    .tag(asset.id)
                    .padding(.vertical, 3)
                }
                .overlay {
                    if release.assets.isEmpty {
                        ContentUnavailableView("Sürümde dosya yok", systemImage: "tray")
                    }
                }
            } else {
                ContentUnavailableView("Bir GitHub adresi girin", systemImage: "shippingbox")
            }
            Divider()
            HStack {
                Label(folder?.name ?? "Hedef klasör seçilmedi", systemImage: "folder")
                    .lineLimit(1)
                Button("Klasör Seç…") { choosingFolder = true }
                Spacer()
                Button("\(selected.count) Dosyayı Kuyruğa Ekle", action: confirm)
                    .buttonStyle(.borderedProminent)
                    .disabled(selected.isEmpty || folder == nil || lookup != nil)
            }
            Toggle("Dosya türüne göre alt klasör oluştur", isOn: $categoryFolders)
        }
        .padding(22)
        .frame(minWidth: 555, minHeight: 350)
        .onAppear { folder = queue.lastFolder }
        .onDisappear { lookup?.cancel(); lookup = nil }
        .onChange(of: address) { _, _ in
            lookup?.cancel()
            lookup = nil
            release = nil
            selected = []
            error = nil
        }
        .fileImporter(isPresented: $choosingFolder, allowedContentTypes: [.folder]) { result in
            do {
                folder = try DownloadFolder(url: result.get())
                error = nil
            } catch {
                self.error = DownloadIssue.folder.localizedDescription
            }
        }
    }

    private func load() {
        guard lookup == nil, !address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        release = nil
        selected = []
        error = nil
        let input = address
        lookup = Task {
            do {
                let found = try await GitHubRelease.fetch(input)
                guard !Task.isCancelled else { return }
                release = found
            } catch {
                guard !Task.isCancelled else { return }
                self.error = (error as? LocalizedError)?.errorDescription ?? "GitHub sürüm bilgisi alınamadı."
            }
            lookup = nil
        }
    }

    private func confirm() {
        guard let release, let folder else { return }
        let assets = release.assets.filter { selected.contains($0.id) }
        do {
            try folder.withAccess { _ in }
            try queue.addReleaseAssets(assets, folder: folder, categoryFolders: categoryFolders)
            selected = []
            error = nil
        } catch {
            self.error = error.localizedDescription
        }
    }
}

struct GitHubReleaseCommand: Commands {
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(after: .newItem) {
            Button("GitHub Sürüm Dosyaları…") { openWindow(id: "github-releases") }
                .keyboardShortcut("g", modifiers: [.command, .shift])
        }
    }
}
