import AppKit
import SafariServices

/// Safari uzantısının Akış'a açılan kapısı. Safari, `sendNativeMessage` ile gelen her isteği burada
/// verir; istek Akış'ın yerel soketine aynen iletilir (4 bayt little-endian uzunluk + JSON, bkz.
/// `ipc.rs`). Kendi başına ağa çıkmaz, sayfa verisi saklamaz.
@objc(SafariWebExtensionHandler)
final class SafariWebExtensionHandler: NSObject, NSExtensionRequestHandling {
  func beginRequest(with context: NSExtensionContext) {
    let item = context.inputItems.first as? NSExtensionItem
    let message = item?.userInfo?[SFExtensionMessageKey]
    DispatchQueue.global(qos: .userInitiated).async {
      let reply = NSExtensionItem()
      reply.userInfo = [SFExtensionMessageKey: Akis.ask(message)]
      context.completeRequest(returningItems: [reply], completionHandler: nil)
    }
  }
}

enum Akis {
  private static let maxFrame = 1_572_864
  /// Akış kapalıyken açılması için en çok beklenen süre (`nmhost.rs` ile aynı).
  private static let launchWait: TimeInterval = 20

  static func ask(_ message: Any?) -> [String: Any] {
    guard let message = message as? [String: Any], JSONSerialization.isValidJSONObject(message),
      let body = try? JSONSerialization.data(withJSONObject: message), body.count <= maxFrame
    else { return failure("geçersiz istek", fallback: false) }

    if let reply = exchange(body) { return reply }
    guard wakes(message) else { return failure("Akış çalışmıyor", fallback: false) }
    wake()
    let deadline = Date().addingTimeInterval(launchWait)
    while Date() < deadline {
      Thread.sleep(forTimeInterval: 0.25)
      if let reply = exchange(body) { return reply }
    }
    return failure("Akış 20 saniye içinde yanıt vermedi; indirme tarayıcıda bırakıldı.", fallback: true)
  }

  private static func failure(_ text: String, fallback: Bool) -> [String: Any] {
    ["ok": false, "error": text, "fallback": fallback]
  }

  /// Yalnızca kullanıcının başlattığı işler Akış'ı açar; arka plan sorguları açmaz.
  private static func wakes(_ message: [String: Any]) -> Bool {
    let op = message["op"] as? String ?? ""
    return ["add_download", "add_batch", "add_video", "open_video", "launch"].contains(op)
      || (op == "action" && message["kind"] as? String == "open_main")
  }

  /// Sandbox'ta `NSHomeDirectory()` uzantının kendi kabıdır; Akış'ın verisi gerçek ev klasöründe.
  private static var dataDir: String {
    let home = getpwuid(getuid()).flatMap { String(validatingUTF8: $0.pointee.pw_dir) } ?? NSHomeDirectory()
    return home + "/Library/Application Support/local.akis.downloads"
  }

  /// Akış.app/Contents/PlugIns/<uzantı>.appex. Sandbox komut satırı seçeneği iletmediğinden
  /// "penceresiz aç" isteği kısa ömürlü bir işaret dosyasıyla bildirilir (`main.rs` okur).
  private static func wake() {
    let app = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    guard app.pathExtension == "app" else { return }
    try? FileManager.default.createDirectory(atPath: dataDir, withIntermediateDirectories: true)
    FileManager.default.createFile(atPath: dataDir + "/sessiz-acilis", contents: Data())
    let how = NSWorkspace.OpenConfiguration()
    how.activates = false
    how.addsToRecentItems = false
    NSWorkspace.shared.openApplication(at: app, configuration: how, completionHandler: nil)
  }

  private static func exchange(_ body: Data) -> [String: Any]? {
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    guard fd >= 0 else { return nil }
    defer { close(fd) }
    var on: Int32 = 1
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
    // Video kalitelerini sormak uzun sürebilir.
    var wait = timeval(tv_sec: 90, tv_usec: 0)
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &wait, socklen_t(MemoryLayout<timeval>.size))

    var addr = sockaddr_un()
    addr.sun_family = sa_family_t(AF_UNIX)
    let path = Array((dataDir + "/ipc.sock").utf8)
    guard path.count < MemoryLayout.size(ofValue: addr.sun_path) else { return nil }
    withUnsafeMutableBytes(of: &addr.sun_path) { $0.copyBytes(from: path) }
    let size = socklen_t(MemoryLayout<sockaddr_un>.size)
    let connected = withUnsafePointer(to: &addr) {
      $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, size) }
    }
    guard connected == 0 else { return nil }

    var length = UInt32(body.count).littleEndian
    var frame = Data(bytes: &length, count: 4)
    frame.append(body)
    guard send(fd, frame), let head = receive(fd, 4) else { return nil }
    let count = head.enumerated().reduce(0) { $0 | Int($1.element) << (8 * $1.offset) }
    guard count > 0, count <= maxFrame, let data = receive(fd, count) else { return nil }
    return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
  }

  private static func send(_ fd: Int32, _ data: Data) -> Bool {
    data.withUnsafeBytes { raw in
      var done = 0
      while done < raw.count {
        let n = write(fd, raw.baseAddress! + done, raw.count - done)
        if n <= 0 { return false }
        done += n
      }
      return true
    }
  }

  private static func receive(_ fd: Int32, _ count: Int) -> Data? {
    var data = Data(count: count)
    let ok = data.withUnsafeMutableBytes { raw in
      var done = 0
      while done < count {
        let n = read(fd, raw.baseAddress! + done, count - done)
        if n <= 0 { return false }
        done += n
      }
      return true
    }
    return ok ? data : nil
  }
}
