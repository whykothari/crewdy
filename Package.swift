// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "intercom",
    platforms: [.macOS(.v26)],
    targets: [
        .target(name: "IntercomCore"),
        .executableTarget(name: "Intercom", dependencies: ["IntercomCore"]),
        .executableTarget(name: "intercom-check", dependencies: ["IntercomCore"]),
        .testTarget(name: "IntercomCoreTests", dependencies: ["IntercomCore"]),
    ]
)
