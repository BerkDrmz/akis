import Foundation
import Testing
@testable import AkisCore

struct DownloadListImportTests {
    @Test func importsOrderedDistinctDirectMediaWithoutReadingOtherFiles() throws {
        let text = "\u{feff}#EXTM3U\r\n#EXTINF:123,Song\r\nhttps://example.com/song.mp3#ignore\r\n" +
            "https://example.com/clip.mp4?k=a%2Bb\r\nhttps://example.com/song.mp3\r\n"
        let result = try DownloadListImport.parse(Data(text.utf8))
        #expect(result.map(\.absoluteString) == ["https://example.com/song.mp3", "https://example.com/clip.mp4?k=a%2Bb"])
    }

    @Test func refusesHLSInsecurePathsAndOversizedLists() {
        #expect(throws: DownloadListImport.Issue.hls) {
            try DownloadListImport.parse(Data("#EXTM3U\n#EXT-X-TARGETDURATION:5\nhttps://example.com/part.ts".utf8))
        }
        for input in ["file:///tmp/private.txt", "http://example.com/file", "https://user:pass@example.com/file", "../track.mp3"] {
            #expect(throws: DownloadListImport.Issue.invalidLine(2)) {
                try DownloadListImport.parse(Data(("#EXTM3U\n" + input).utf8))
            }
        }
        #expect(throws: DownloadListImport.Issue.tooLarge) {
            try DownloadListImport.parse(Data(repeating: 65, count: 262_145))
        }
    }
}
