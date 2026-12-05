import Foundation
import UniformTypeIdentifiers

public enum DownloadCategory: String, CaseIterable, Identifiable, Sendable {
    case documents, images, audio, videos, archives, applications, other

    public var id: Self { self }

    public var title: String {
        switch self {
        case .documents: "Belgeler"
        case .images: "Görseller"
        case .audio: "Ses"
        case .videos: "Videolar"
        case .archives: "Arşivler"
        case .applications: "Uygulamalar"
        case .other: "Diğer"
        }
    }

    public init(filename: String) {
        let ext = (filename as NSString).pathExtension.lowercased()
        switch ext {
        case "app", "dmg", "pkg", "mpkg", "ipa", "exe", "msi", "deb", "rpm": self = .applications
        case "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "tgz", "tbz2", "txz": self = .archives
        default:
            guard !ext.isEmpty, let type = UTType(filenameExtension: ext) else { self = .other; return }
            if type.conforms(to: .image) { self = .images }
            else if type.conforms(to: .movie) { self = .videos }
            else if type.conforms(to: .audio) { self = .audio }
            else if type.conforms(to: .archive) { self = .archives }
            else if type.conforms(to: .text) || type.conforms(to: .pdf) ||
                ["doc", "docx", "xls", "xlsx", "ppt", "pptx", "pages", "key", "numbers", "epub", "odt", "ods"].contains(ext) {
                self = .documents
            } else { self = .other }
        }
    }

    func directory(in root: URL, create: Bool) throws -> URL {
        let category = root.appending(path: title, directoryHint: .isDirectory)
        if create {
            do {
                try FileManager.default.createDirectory(at: category, withIntermediateDirectories: false)
            } catch let error as NSError where error.domain == NSCocoaErrorDomain &&
                error.code == CocoaError.fileWriteFileExists.rawValue {
                // A simultaneous transfer may have created the same directory.
            } catch {
                throw DownloadIssue.publication
            }
        }
        let properties = try? category.resourceValues(forKeys: [.isDirectoryKey, .isSymbolicLinkKey])
        guard properties?.isDirectory == true, properties?.isSymbolicLink == false else {
            throw DownloadIssue.folder
        }
        return category
    }
}
