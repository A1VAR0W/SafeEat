#!/usr/bin/env bash
# Runs inside the image of ./Dockerfile (see scripts/build-ios.ps1). /src is the repository
# (read-only), /build a volume that keeps the compiled parts, /out gets the IPA.
set -euo pipefail
: "${SAFEEAT_API_URL:?}" "${VERSION:?}" "${BUILD:?}"
sdk=/root/.swiftpm/swift-sdks/darwin.artifactbundle/Developer/Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk
test -s /src/apps/app/ui/dist/index.html

mkdir -p /build/repo /build/ios
rm -rf /build/repo/crates /build/repo/apps/app/{src-tauri,ui,plugins} /build/ios/{Sources,vendor,xtool}
tar -C /src --exclude=target --exclude=node_modules --exclude=gen --exclude=.tauri \
  --exclude='plugins/*/android/build' -cf - \
  Cargo.toml crates apps/app/{Cargo.toml,Cargo.lock,src-tauri,ui,plugins} | tar -C /build/repo -xf -

# The Rust app, with the interface inside, as a static library.
cd /build/repo/apps/app/src-tauri
export SDKROOT="$sdk" IPHONEOS_DEPLOYMENT_TARGET=15.0 AR_aarch64_apple_ios=llvm-ar
export CARGO_HOME=/build/cargo TAURI_CONFIG="{\"version\":\"$VERSION\"}"
cargo rustc --lib --crate-type staticlib --release --locked --target aarch64-apple-ios \
  --features tauri/custom-protocol
unset SDKROOT
mkdir -p /build/ios/lib
cp /build/repo/apps/app/target/aarch64-apple-ios/release/libsafeeat_app_lib.a /build/ios/lib/

# The plugins' Swift code, all against one copy of Tauri's.
cd /build/ios
cp -r /src/apps/app/xtool/. .
crate() { ls -d /build/cargo/registry/src/*/"$1"-[0-9]* | grep -E "/$1-[0-9.]+$" | tail -1; }
mkdir -p vendor/.tauri
cp -r "$(crate tauri)/mobile/ios-api" vendor/.tauri/tauri-api
for name in barcode-scanner geolocation haptics; do
  cp -r "$(crate tauri-plugin-$name)/ios" "vendor/tauri-plugin-$name"
done
for name in secure share; do
  cp -r "/src/apps/app/plugins/$name/ios" "vendor/tauri-plugin-safeeat-$name"
done
cp /src/apps/app/src-tauri/icons/ios/AppIcon-512@2x.png AppIcon.png
texts="$(sed -n '/<dict>/,/<\/dict>/p' /src/apps/app/src-tauri/Info.ios.plist | sed '1d;$d')"
plist="$(cat Info.plist)"
plist="${plist//@VERSION@/$VERSION}"
plist="${plist//@BUILD@/$BUILD}"
printf '%s\n' "${plist//@TEXTS@/$texts}" > Info.plist

xtool dev build -c release --ipa
cp xtool/*.ipa "/out/SafeEat-$VERSION-$NAME.ipa"
