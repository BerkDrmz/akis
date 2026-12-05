// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Akis",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "Akis", targets: ["Akis"]),
        .executable(name: "AkisBrowserBridge", targets: ["AkisBrowserBridge"])
    ],
    targets: [
        .systemLibrary(name: "CLibArchive"),
        .target(name: "CAkisCurl", linkerSettings: [.linkedLibrary("curl")]),
        .target(name: "AkisCore", dependencies: ["CLibArchive", "CAkisCurl"]),
        .executableTarget(name: "Akis", dependencies: ["AkisCore"]),
        .executableTarget(name: "AkisBrowserBridge", dependencies: ["AkisCore"]),
        .testTarget(name: "AkisCoreTests", dependencies: ["AkisCore"])
    ]
)
