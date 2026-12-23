#!/bin/sh
# Build the spike as an ad-hoc signed app: bundle.sh <folder>
set -e
cd "$(dirname "$0")"
cargo build
A="$1/docket-spike.app/Contents"
mkdir -p "$A/MacOS"
cp "${CARGO_TARGET_DIR:-target}/debug/docket-app-spike" "$A/MacOS/"
cat > "$A/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>${ID:-dev.docket.spike}</string>
<key>CFBundleName</key><string>docket-spike</string>
<key>CFBundleExecutable</key><string>docket-app-spike</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.0.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>
P
codesign --force -s - "$1/docket-spike.app"
