#if canImport(SwiftUI)
import SwiftUI

/// Akış iOS ana SwiftUI arayüzü: 4 sekmeli alt çubuk (İndirmeler / Kuyruklar / Cihazlar / Ayarlar)
/// VoiceOver erişilebilirlik etiketleri, geri alınabilir silme ve N03 masaüstü eşleştirme (§13 #33).
public struct AkisRootView: View {
    @StateObject private var store = AkisDownloadStore()
    @State private var showAddSheet = false
    @State private var urlInput = ""
    @State private var queueOnly = false
    @State private var searchText = ""

    public init() {}

    private var filteredItems: [AkisDownloadItem] {
        guard !searchText.isEmpty else { return store.items }
        return store.items.filter {
            $0.name.localizedCaseInsensitiveContains(searchText)
                || $0.url.localizedCaseInsensitiveContains(searchText)
        }
    }

    public var body: some View {
        TabView {
            NavigationStack {
                List {
                    if filteredItems.isEmpty {
                        ContentUnavailableView(
                            String(localized: "empty.title", bundle: .module),
                            systemImage: "arrow.down.circle",
                            description: Text(String(localized: "empty.subtitle", bundle: .module))
                        )
                    } else {
                        ForEach(filteredItems) { item in
                            VStack(alignment: .leading, spacing: 6) {
                                HStack {
                                    Text(item.name).font(.headline).lineLimit(1)
                                    Spacer()
                                    Text(item.status.rawValue)
                                        .font(.caption)
                                        .foregroundStyle(.secondary)
                                }
                                ProgressView(value: item.progressFraction)
                            }
                            .accessibilityElement(children: .combine)
                            .swipeActions(edge: .trailing) {
                                Button(role: .destructive) {
                                    store.removeWithUndo(id: item.id)
                                } label: {
                                    Label(String(localized: "action.delete", bundle: .module), systemImage: "trash")
                                }
                            }
                        }
                    }
                }
                .searchable(text: $searchText)
                .navigationTitle("Akış")
                .toolbar {
                    ToolbarItem(placement: .primaryAction) {
                        Button {
                            showAddSheet = true
                        } label: {
                            Image(systemName: "plus")
                        }
                        .accessibilityLabel(String(localized: "action.add", bundle: .module))
                    }
                }
                .safeAreaInset(edge: .bottom) {
                    if store.lastDeleted != nil {
                        HStack {
                            Text(String(localized: "msg.deleted", bundle: .module))
                                .font(.footnote)
                            Spacer()
                            Button(String(localized: "action.undo", bundle: .module)) {
                                store.undoDelete()
                            }
                            .buttonStyle(.borderedProminent)
                            .controlSize(.small)
                        }
                        .padding(.horizontal)
                        .padding(.vertical, 8)
                        .background(.ultraThinMaterial)
                    }
                }
            }
            .tabItem {
                Label(String(localized: "tab.downloads", bundle: .module), systemImage: "arrow.down.circle")
            }

            NavigationStack {
                List(store.peers) { peer in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(peer.name).font(.headline)
                        Text(peer.baseURL).font(.caption).foregroundStyle(.secondary)
                    }
                }
                .navigationTitle(String(localized: "tab.devices", bundle: .module))
            }
            .tabItem {
                Label(String(localized: "tab.devices", bundle: .module), systemImage: "laptopcomputer.and.iphone")
            }

            NavigationStack {
                Form {
                    Section(String(localized: "settings.privacy", bundle: .module)) {
                        Text(String(localized: "settings.local_only", bundle: .module))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
                .navigationTitle(String(localized: "tab.settings", bundle: .module))
            }
            .tabItem {
                Label(String(localized: "tab.settings", bundle: .module), systemImage: "gearshape")
            }
        }
        .sheet(isPresented: $showAddSheet) {
            NavigationStack {
                Form {
                    TextField("https://…", text: $urlInput)
                        .autocorrectionDisabled()
                    Toggle(String(localized: "add.queue_only", bundle: .module), isOn: $queueOnly)
                }
                .navigationTitle(String(localized: "action.add", bundle: .module))
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button(String(localized: "action.cancel", bundle: .module)) {
                            showAddSheet = false
                        }
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        Button(String(localized: "action.add", bundle: .module)) {
                            if !urlInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                store.add(url: urlInput.trimmingCharacters(in: .whitespacesAndNewlines), queue: queueOnly)
                                urlInput = ""
                                showAddSheet = false
                            }
                        }
                    }
                }
            }
        }
    }
}
#endif
