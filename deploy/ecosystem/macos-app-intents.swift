// Akış macOS Shortcuts / App Intents & Paylaş Uzantısı köprüsü (§13 #24)
// macOS 13+ üzerinde Shortcuts uygulaması ve Siri/Spotlight için `akis://` derin bağlantı yönlendirmesi.
import AppIntents
import AppKit
import Foundation

@available(macOS 13.0, *)
struct AddDownloadIntent: AppIntent {
    static var title: LocalizedStringResource = "Akış ile İndir"
    static var description = IntentDescription("Verilen bağlantıyı Akış indirme yöneticisine ekler.")

    @Parameter(title: "Bağlantı")
    var url: URL

    @Parameter(title: "Kuyruğa ekle", default: false)
    var queue: Bool

    func perform() async throws -> some IntentResult {
        var comps = URLComponents()
        comps.scheme = "akis"
        comps.host = "add"
        comps.queryItems = [
            URLQueryItem(name: "url", value: url.absoluteString),
            URLQueryItem(name: "queue", value: queue ? "1" : "0"),
        ]
        if let deep = comps.url {
            await MainActor.run {
                NSWorkspace.shared.open(deep)
            }
        }
        return .result()
    }
}

@available(macOS 13.0, *)
struct AkisShortcutsProvider: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(
            intent: AddDownloadIntent(),
            phrases: [
                "Download with \(.applicationName)",
                "\(.applicationName) ile indir",
            ],
            shortTitle: "Akış ile İndir",
            systemImageName: "arrow.down.circle"
        )
    }
}
