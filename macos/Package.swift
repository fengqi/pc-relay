// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "PCRelayMac",
    platforms: [
        .macOS(.v13),
    ],
    products: [
        .executable(name: "PCRelayMac", targets: ["PCRelayMac"]),
    ],
    targets: [
        .executableTarget(
            name: "PCRelayMac",
            path: "Sources/PCRelayMac"
        ),
    ]
)
