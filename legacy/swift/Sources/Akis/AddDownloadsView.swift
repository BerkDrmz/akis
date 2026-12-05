import AkisCore
import AppKit
import SwiftUI
import UniformTypeIdentifiers

struct AddDownloadsView: View {
    private enum ImportTarget {
        case folder, list

        var fileTypes: [UTType] {
            switch self {
            case .folder: [.folder]
            case .list: DownloadListImport.extensions.compactMap { UTType(filenameExtension: $0) }
            }
        }
    }

    let queue: DownloadQueue
    let initialAddresses: String
    let externalReview: Bool
    @Environment(\.dismiss) private var dismiss
    @FocusState private var addressesFocused: Bool
    @State private var addresses = ""
    @State private var expectedDigest = ""
    @State private var usesMirrors = false
    @State private var folder: DownloadFolder?
    @State private var showingImporter = false
    @State private var importTarget = ImportTarget.folder
    @State private var scheduled = false
    @State private var startAt = ScheduleDateField.suggestedDate()
    @State private var categoryFolders = false
    @State private var error: String?

    private var lines: [String] {
        addresses.split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(externalReview ? "Bağlantıyı incele" : "Yeni indirme").font(.title2.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            VStack(alignment: .leading, spacing: 7) {
                HStack {
                    Text("HTTPS bağlantıları").font(.headline)
                    if !externalReview {
                        Spacer()
                        Button("Liste Dosyası Aç…") { presentImporter(.list) }
                            .disabled(usesMirrors)
                    }
                }
                TextEditor(text: $addresses)
                    .font(.system(.body, design: .monospaced))
                    .frame(height: 91)
                    .padding(5)
                    .background(Color(nsColor: .textBackgroundColor), in: RoundedRectangle(cornerRadius: 6))
                    .overlay { RoundedRectangle(cornerRadius: 6).strokeBorder(.quaternary) }
                    .focused($addressesFocused)
                    .accessibilityLabel("HTTPS bağlantıları")
                Text(addressInstructions)
                    .font(.caption).foregroundStyle(.secondary)
                if !externalReview {
                    Toggle("Aynı dosya için ayna bağlantıları", isOn: $usesMirrors)
                }
            }
            VStack(alignment: .leading, spacing: 6) {
                Text("Beklenen SHA-256").font(.headline)
                TextField(usesMirrors ? "Ayna bağlantıları için gerekli" : "İsteğe bağlı · tek bağlantı için",
                          text: $expectedDigest)
                    .font(.system(.body, design: .monospaced))
                    .accessibilityLabel("Beklenen SHA-256")
            }
            HStack {
                Label(folder?.name ?? "Hedef klasör seçilmedi", systemImage: "folder")
                    .lineLimit(1)
                Spacer()
                Button("Klasör Seç…") { presentImporter(.folder) }
            }
            Toggle("Dosya türüne göre alt klasör oluştur", isOn: $categoryFolders)
            VStack(alignment: .leading, spacing: 8) {
                Toggle("Daha sonra başlat", isOn: $scheduled)
                if scheduled { ScheduleDateField(date: $startAt) }
            }
            if let error {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.callout).foregroundStyle(.secondary)
                    .accessibilityAddTraits(.updatesFrequently)
            }
            Divider()
            HStack {
                Spacer()
                Button("Vazgeç") { dismiss() }.keyboardShortcut(.cancelAction)
                Button(submitTitle, action: submit)
                    .keyboardShortcut(externalReview ? nil : .defaultAction)
                    .disabled(lines.isEmpty || folder == nil || (usesMirrors && lines.count < 2))
            }
        }
        .padding(24)
        .frame(width: 475)
        .fileImporter(isPresented: $showingImporter, allowedContentTypes: importTarget.fileTypes) { result in
            do {
                let url = try result.get()
                switch importTarget {
                case .folder:
                    folder = try DownloadFolder(url: url)
                case .list:
                    let links = try DownloadListImport.read(url).map(\.absoluteString)
                    var seen = Set(lines)
                    addresses = (lines + links.filter { seen.insert($0).inserted }).joined(separator: "\n")
                }
                error = nil
            } catch {
                self.error = importTarget == .folder ? DownloadIssue.folder.localizedDescription : error.localizedDescription
            }
        }
        .onAppear {
            folder = queue.lastFolder
            addresses = initialAddresses
            addressesFocused = !externalReview
        }
    }

    private func presentImporter(_ target: ImportTarget) {
        importTarget = target
        showingImporter = true
    }

    private var submitTitle: String {
        if !usesMirrors, lines.count > 1 { return scheduled ? "\(lines.count) İndirmeyi Planla" : "\(lines.count) Bağlantı Ekle" }
        return scheduled ? "İndirmeyi Planla" : "İndirmeyi Başlat"
    }

    private var addressInstructions: String {
        if externalReview { return "Adresi, hedef klasörü ve başlangıç zamanını kontrol edin." }
        if usesMirrors { return "İlk satır ana bağlantı. Alt satırlara aynı dosya için en fazla 8 ayna ekleyin." }
        return "Birden fazla bağlantı için her satıra bir adres yapıştırın."
    }

    private func submit() {
        guard let folder else { return }
        do {
            let digest = try DownloadRules.digest(expectedDigest)
            let urls = try lines.map(DownloadRules.url)
            try folder.withAccess { _ in }
            let scheduledAt = scheduled ? startAt : nil
            if usesMirrors, let source = urls.first {
                try queue.addMirrored(source, mirrors: Array(urls.dropFirst()), digest: digest, folder: folder,
                                      scheduledAt: scheduledAt, categoryFolders: categoryFolders)
            } else {
                try queue.add(urls, digest: digest, folder: folder,
                              scheduledAt: scheduledAt, categoryFolders: categoryFolders)
            }
            dismiss()
        } catch {
            self.error = error.localizedDescription
        }
    }
}
