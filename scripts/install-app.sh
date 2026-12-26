#!/bin/sh
# Build docket's Mac app and install it, with the dk and dk-web of the same build (docs/specs/app.md,
# "Building and installing"):
#
#   scripts/install-app.sh                      ~/Applications/docket.app, and dk and dk-web in $CARGO_HOME/bin
#   scripts/install-app.sh --app-dir D --bin-dir B    somewhere else, such as a scratch folder to try it
#
# The app is signed ad hoc. macOS gives no notifications to an app in a temporary folder, so the default is
# ~/Applications. A running app at the destination is quit first and not reopened; a running dk serve is left alone,
# and the app offers to restart it when it is another build.
set -eu

APP_DIR="$HOME/Applications"
BIN_DIR="${CARGO_HOME:-$HOME/.cargo}/bin"
defaults=2
while [ $# -gt 0 ]; do
  case "$1" in
    --app-dir) APP_DIR="$2"; defaults=$((defaults - 1)); shift 2 ;;
    --bin-dir) BIN_DIR="$2"; defaults=$((defaults - 1)); shift 2 ;;
    -h|--help) sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "install-app.sh: unknown argument $1" >&2; exit 2 ;;
  esac
done

[ "$(uname -s)" = Darwin ] || { echo "install-app.sh: the app is built on macOS only" >&2; exit 1; }
# In a session of docket, the defaults are the docket that hosts it.
if [ -n "${DOCKET_SESSION:-}" ] && [ "$defaults" -gt 0 ]; then
  echo "install-app.sh: refusing to install into $APP_DIR or $BIN_DIR inside a session of docket: that would replace the" \
       "docket that hosts it. Give both --app-dir and --bin-dir to install somewhere else." >&2
  exit 1
fi

REPO=$(cd "$(dirname "$0")/.." && pwd)
cd "$REPO"
TARGET=$(cargo metadata --format-version 1 --no-deps | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')
echo "Building dk and dk-web…"
cargo build --release --locked --workspace
echo "Building the app…"
(cd docket-app && cargo build --release --locked)
R="$TARGET/release"

APP="$APP_DIR/docket.app"
mkdir -p "$APP_DIR" "$BIN_DIR"
NEW=$(mktemp -d "$APP_DIR/.docket.app.XXXXXX")
trap 'rm -rf "$NEW"' EXIT
C="$NEW/docket.app/Contents"
mkdir -p "$C/MacOS" "$C/Resources"
cp "$R/docket-app" "$R/dk" "$C/MacOS/"
sips -s format icns docket-app/icons/icon.png --out "$C/Resources/docket.icns" >/dev/null
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
cat > "$C/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.docket.app</string>
<key>CFBundleName</key><string>docket</string>
<key>CFBundleDisplayName</key><string>docket</string>
<key>CFBundleExecutable</key><string>docket-app</string>
<key>CFBundleIconFile</key><string>docket</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>13.0</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAppTransportSecurity</key><dict><key>NSAllowsLocalNetworking</key><true/></dict>
</dict></plist>
PLIST
codesign --force --sign - "$NEW/docket.app/Contents/MacOS/dk"
# An ad-hoc signature is tied to one build. With a requirement that names only the identifier, macOS can take the next
# build for the same app.
codesign --force --sign - -r='designated => identifier "dev.docket.app"' "$NEW/docket.app"
codesign --verify --strict "$NEW/docket.app"

if pgrep -f "^$APP/Contents/MacOS/docket-app" >/dev/null 2>&1; then
  echo "Quitting the running docket app…"
  osascript -e "quit app \"$APP\"" >/dev/null 2>&1 || true
  i=0
  while pgrep -f "^$APP/Contents/MacOS/docket-app" >/dev/null 2>&1; do
    i=$((i + 1)); [ $i -gt 100 ] && { echo "install-app.sh: the app at $APP did not quit" >&2; exit 1; }
    sleep 0.1
  done
fi
rm -rf "$APP"
mv "$NEW/docket.app" "$APP"
# Replaced by renaming, so that a dk that runs keeps its file.
for b in dk dk-web; do
  cp "$R/$b" "$BIN_DIR/.$b.new"
  mv -f "$BIN_DIR/.$b.new" "$BIN_DIR/$b"
done

echo "Installed $APP and $BIN_DIR/dk and dk-web, build $("$BIN_DIR/dk" --version | sed 's/^dk //')."
