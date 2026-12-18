// swift-tools-version: 5.9
import PackageDescription

let package = Package(
  name: "MacAuthProbe",
  platforms: [.macOS(.v14)],
  products: [.executable(name: "MacAuthProbe", targets: ["MacAuthProbe"])],
  dependencies: [
    .package(
      url: "https://github.com/AzureAD/microsoft-authentication-library-for-objc.git",
      exact: "2.18.1"
    )
  ],
  targets: [
    .executableTarget(
      name: "MacAuthProbe",
      dependencies: [
        .product(name: "MSAL", package: "microsoft-authentication-library-for-objc")
      ],
      path: "Sources"
    ),
    .testTarget(name: "MacAuthProbeTests", dependencies: ["MacAuthProbe"], path: "Tests"),
  ]
)
