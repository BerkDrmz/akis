import AkisCore
import SwiftUI

struct RefreshSourceView: View {
    let transfer: Transfer
    let save: (String) throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var address = ""
    @State private var error: String?
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Bağlantıyı Yenile").font(.title2.weight(.semibold))
            Text(transfer.name).lineLimit(1).truncationMode(.middle)
            TextField("Yeni HTTPS bağlantısı", text: $address)
                .font(.system(.body, design: .monospaced))
                .focused($focused)
            Text("Önceki parçalar silinir. İndirme, Devam Et’i seçtiğinizde yeni adresten başlar.")
                .font(.callout).foregroundStyle(.secondary)
            if transfer.expectedDigest != nil {
                Label("Beklenen SHA-256 korunur.", systemImage: "checkmark.shield")
                    .font(.callout).foregroundStyle(.secondary)
            }
            if let error {
                Label(error, systemImage: "exclamationmark.triangle").font(.callout)
                    .accessibilityAddTraits(.updatesFrequently)
            }
            HStack {
                Spacer()
                Button("Vazgeç") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Bağlantıyı Kaydet") {
                    do {
                        try save(address)
                        dismiss()
                    } catch {
                        self.error = error.localizedDescription
                    }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(24)
        .frame(width: 440)
        .onAppear { focused = true }
    }
}
