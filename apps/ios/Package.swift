// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "AkisIOS",
    defaultLocalization: "tr",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        .library(name: "AkisIOS", targets: ["AkisIOS"]),
    ],
    targets: [
        .target(
            name: "AkisIOS",
            path: "Sources/AkisIOS",
            resources: [
                .process("Resources"),
            ]
        ),
        .testTarget(
            name: "AkisIOSTests",
            dependencies: ["AkisIOS"],
            path: "Tests/AkisIOSTests"
        ),
    ]
)
