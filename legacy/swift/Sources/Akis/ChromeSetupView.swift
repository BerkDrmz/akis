import AppKit
import SwiftUI

struct ChromeSetupCommand: Commands {
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(after: .help) {
            Button("Chrome Kurulumu…") { openWindow(id: "chrome-setup") }
            Button("Tarayıcı Kurulumu…") { openWindow(id: "browser-setup") }
        }
    }
}

struct ChromeSetupView: View {
    private enum Browser: String, CaseIterable, Identifiable {
        case chrome, edge, brave, firefox

        var id: Self { self }
        var title: String {
            switch self {
            case .chrome: "Chrome"
            case .edge: "Microsoft Edge"
            case .brave: "Brave"
            case .firefox: "Firefox"
            }
        }
        var setupScript: String { "register-\(rawValue).command" }
        var extensionFolder: String { self == .firefox ? "AkisFirefox" : "AkisChrome" }
        var installation: String {
            switch self {
            case .chrome, .edge, .brave:
                "2. \(title) tarayıcısında `\(rawValue)://extensions` sayfasını açın. Geliştirici modunda **Paketlenmemiş öğe yükle** seçeneğini kullanıp AkisChrome klasörünü seçin."
            case .firefox:
                "2. Firefox’ta `about:debugging#/runtime/this-firefox` sayfasını açın. **Geçici Eklenti Yükle** düğmesine basıp AkisFirefox klasöründeki `manifest.json` dosyasını seçin."
            }
        }
    }

    var chooseBrowser = false
    @State private var browser = Browser.chrome
    private var resources: URL? { Bundle.main.resourceURL }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            Text(chooseBrowser ? "Tarayıcıdan Akış’a gönder" : "Chrome’dan Akış’a gönder").font(.title2.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            VStack(alignment: .leading, spacing: 12) {
                if chooseBrowser {
                    Picker("Tarayıcı", selection: $browser) {
                        ForEach(Browser.allCases) { item in Text(item.title).tag(item) }
                    }
                }
                Text("1. Finder’da kurulum dosyasını gösterin ve `\(browser.setupScript)` dosyasını açın.")
                Button("Kurulum Dosyasını Göster") { reveal(browser.setupScript) }
                Text(LocalizedStringKey(browser.installation))
                Button("\(browser.extensionFolder) Klasörünü Göster") { reveal(browser.extensionFolder) }
                if browser == .firefox {
                    Text("Firefox kapanınca geçici uzantı kaldırılır.").font(.callout).foregroundStyle(.secondary)
                }
                Text("3. Bir HTTPS bağlantısına sağ tıklayın. **Akış’a gönder** seçeneğiyle açılan formda hedefi onaylayın.")
            }
            Divider()
            Label("Uzantı yalnızca seçtiğiniz bağlantıyı iletir.", systemImage: "lock.shield")
                .foregroundStyle(.secondary)
        }
        .fixedSize(horizontal: false, vertical: true)
        .padding(24)
        .frame(width: 475)
    }

    private func reveal(_ name: String) {
        guard let resources else { return }
        NSWorkspace.shared.activateFileViewerSelecting([resources.appending(path: name)])
    }
}
