import AkisCore
import AppKit
import Foundation

@main
struct AkisBrowserBridge {
    private struct Reply: Encodable { let ok: Bool }

    @MainActor
    static func main() async {
        let arguments = CommandLine.arguments
        guard BrowserCapture.acceptsLaunchArguments(Array(arguments.dropFirst())),
              let payload = try? NativeMessage.read(from: .standardInput),
              let request = try? JSONDecoder().decode(BrowserCapture.Request.self, from: payload),
              let link = request.link, let event = BrowserCapture.eventURL(for: link) else {
            reply(ok: false)
            return
        }

        let helper = URL(fileURLWithPath: arguments[0]).resolvingSymlinksInPath()
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let app = helper.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        guard helper.lastPathComponent == "AkisBrowserBridge.app", app.pathExtension == "app" else {
            reply(ok: false)
            return
        }
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.addsToRecentItems = false
        configuration.promptsUserIfNeeded = false
        do {
            let opened = try await NSWorkspace.shared.open([event], withApplicationAt: app, configuration: configuration)
            reply(ok: opened.bundleIdentifier == BrowserCapture.bundleIdentifier)
        } catch {
            let failure = error as NSError
            let message = "Akış bridge: LaunchServices error \(failure.domain) \(failure.code)\n"
            try? FileHandle.standardError.write(contentsOf: Data(message.utf8))
            reply(ok: false)
        }
    }

    private static func reply(ok: Bool) {
        guard let data = try? JSONEncoder().encode(Reply(ok: ok)),
              let frame = NativeMessage.encode(data) else { return }
        try? FileHandle.standardOutput.write(contentsOf: frame)
    }
}
