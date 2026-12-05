import Foundation
import Testing
@testable import AkisCore

struct BrowserCaptureTests {
    @Test func browserCapturePreservesOnlyTheSelectedHTTPSURL() throws {
        let input = "https://example.com/archive%20name?a=%2F&sig=abc%2Bdef#fragment"
        let request = try JSONDecoder().decode(BrowserCapture.Request.self,
                                               from: Data("{\"version\":1,\"url\":\"\(input)\"}".utf8))
        let source = try #require(request.link)
        let event = try #require(BrowserCapture.eventURL(for: source))
        #expect(BrowserCapture.decodeEvent(event)?.absoluteString ==
                "https://example.com/archive%20name?a=%2F&sig=abc%2Bdef")
    }

    @Test func rejectsInsecureCredentialsOversizeAndMalformedEvents() {
        for candidate in ["http://example.com/file", "blob:https://example.com/test",
                          "file:///Users/example/download", "https://user:password@example.com",
                          "https://example.com/\nspoof", "https://example.com/" + String(repeating: "x", count: 8192)] {
            #expect(BrowserCapture.link(candidate) == nil)
        }
        for value in ["akis-download://capture?url=https://example.com&url=https://example.org",
                      "akis-download://capture?url=https://example.com&cookies=x",
                      "akis-download://capture?url=http://example.com",
                      "akis-download://user@capture?url=https://example.com",
                      "akis-download://capture/something?url=https://example.com",
                      "akis-download://capture?url=https://example.com#hidden"] {
            #expect(BrowserCapture.decodeEvent(URL(string: value)!) == nil)
        }
    }

    @Test func onlyExpectedExtensionOriginIsAccepted() {
        #expect(BrowserCapture.acceptsOrigin(BrowserCapture.extensionOrigin))
        #expect(BrowserCapture.acceptsOrigin(String(BrowserCapture.extensionOrigin.dropLast())))
        #expect(!BrowserCapture.acceptsOrigin(BrowserCapture.extensionOrigin + "other"))
        #expect(!BrowserCapture.acceptsOrigin("https://example.com"))
    }

    @Test func firefoxRequiresItsOwnExtensionIDAndManifestArgument() {
        let filename = "/tmp/Mozilla/NativeMessagingHosts/local.akis.browser_bridge.json"
        #expect(BrowserCapture.acceptsLaunchArguments([filename, BrowserCapture.firefoxExtensionID]))
        #expect(BrowserCapture.acceptsLaunchArguments([BrowserCapture.extensionOrigin]))
        #expect(!BrowserCapture.acceptsLaunchArguments([filename]))
        #expect(!BrowserCapture.acceptsLaunchArguments([filename, "malicious@example.org"]))
        #expect(!BrowserCapture.acceptsLaunchArguments(["/tmp/local.akis.browser_bridge.json", BrowserCapture.firefoxExtensionID]))
    }

    @Test func nativeMessageFrameRoundTripsAndRejectsTruncation() throws {
        let payload = Data("{\"url\":\"https://example.com\",\"version\":1}".utf8)
        let frame = try #require(NativeMessage.encode(payload))
        #expect(frame.prefix(4) == Data([UInt8(payload.count), 0, 0, 0]))
        #expect(try read(frame) == payload)
        #expect(try read(Data([0, 0, 0, 0])) == nil)
        #expect(try read(Data([1, 128, 0, 0])) == nil)
        #expect(try read(Data(frame.dropLast())) == nil)
    }

    private func read(_ data: Data) throws -> Data? {
        let pipe = Pipe()
        try pipe.fileHandleForWriting.write(contentsOf: data)
        try pipe.fileHandleForWriting.close()
        return try NativeMessage.read(from: pipe.fileHandleForReading)
    }
}
