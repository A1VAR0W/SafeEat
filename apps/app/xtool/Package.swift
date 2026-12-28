// swift-tools-version:5.9
import PackageDescription

// build.sh puts the Rust library in lib/ and the plugins' iOS code in vendor/.
let plugins = [
  "tauri-plugin-safeeat-secure", "tauri-plugin-safeeat-share",
  "tauri-plugin-barcode-scanner", "tauri-plugin-geolocation", "tauri-plugin-haptics",
]
let frameworks = [
  "UIKit", "WebKit", "Foundation", "CoreFoundation", "CoreGraphics", "QuartzCore", "Metal",
  "Security", "SystemConfiguration", "AVFoundation", "CoreLocation", "UserNotifications",
]

let package = Package(
  name: "SafeEat",
  platforms: [.iOS(.v15)],
  products: [.library(name: "SafeEat", targets: ["SafeEat"])],
  dependencies: plugins.map { .package(name: $0, path: "vendor/\($0)") },
  targets: [
    .target(name: "CSafeEat"),
    .target(
      name: "SafeEat",
      dependencies: ["CSafeEat"] + plugins.map { .product(name: $0, package: $0) },
      linkerSettings: [.unsafeFlags(["-L/build/ios/lib", "-lsafeeat_app_lib"]), .linkedLibrary("iconv"), .linkedLibrary("resolv")]
        + frameworks.map { .linkedFramework($0) }
    ),
  ]
)
