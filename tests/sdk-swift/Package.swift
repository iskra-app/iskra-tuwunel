// swift-tools-version: 6.0
import PackageDescription

// The client is only a test dependency, pinned to Iskra's 26.08.11 release.
let package = Package(
    name: "TuwunelSDKTest",
    platforms: [.macOS(.v14)],
    dependencies: [
        .package(
            url: "https://github.com/matrix-org/matrix-rust-components-swift.git",
            revision: "462ae1a446cd3294158c8353468a6d6fe66c71d9"
        ),
    ],
    targets: [
        .executableTarget(
            name: "SDKTest",
            dependencies: [
                .product(name: "MatrixRustSDK", package: "matrix-rust-components-swift"),
            ]
        ),
    ]
)
