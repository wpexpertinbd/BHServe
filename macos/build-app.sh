#!/bin/bash
# Build BHServe.app — a self-contained, double-clickable macOS bundle with the
# engine inside. Ad-hoc signed (local use). Run: ./build-app.sh
set -euo pipefail
cd "$(dirname "$0")"

APP_NAME="BHServe"
VERSION="1.7.29"
DIST="dist"
APP="$DIST/$APP_NAME.app"

echo "▶ building release binary..."
# Never publish this Mac's folder paths: Swift records source paths (#file, assertions, debug info).
SWIFT_NOPATH=(-Xswiftc -file-prefix-map -Xswiftc "$HOME=/build" -Xswiftc -debug-prefix-map -Xswiftc "$HOME=/build")
swift build -c release "${SWIFT_NOPATH[@]}"
BIN="$(swift build -c release "${SWIFT_NOPATH[@]}" --show-bin-path)/$APP_NAME"
[ -x "$BIN" ] || { echo "✗ release binary not found"; exit 1; }

echo "▶ assembling $APP..."
# Keep Spotlight/LaunchServices from indexing the dev build as a 2nd "BHServe" app
# (the installed copy in /Applications is the one users should see).
mkdir -p "$DIST"; : > "$DIST/.metadata_never_index"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/$APP_NAME"
# Swift 6.4's build system records its intermediate-file paths in debug stabs (not covered by
# -file-prefix-map) and adds an LC_RPATH into the per-user Metal toolchain under ~/Library. Neither
# exists on a user's Mac: strip the debug/local symbols and drop rpaths inside $HOME.
/usr/bin/strip -S -x "$APP/Contents/MacOS/$APP_NAME"
/usr/bin/otool -l "$APP/Contents/MacOS/$APP_NAME" | /usr/bin/awk '/cmd LC_RPATH/{r=1} r&&/ path /{print $2; r=0}' \
  | while IFS= read -r rp; do
      case "$rp" in "$HOME"/*) /usr/bin/install_name_tool -delete_rpath "$rp" "$APP/Contents/MacOS/$APP_NAME" </dev/null ;; esac
    done
# bundle the engine so the app does not depend on the dev checkout path
cp ../engine/bhserve "$APP/Contents/Resources/bhserve"
cp ../engine/adminer-login.php "$APP/Contents/Resources/adminer-login.php"
cp ../engine/mongo-admin.php "$APP/Contents/Resources/mongo-admin.php"
chmod +x "$APP/Contents/Resources/bhserve"
# app icon (regenerate with icon/make-icon.sh if missing)
if [ -f icon/AppIcon.icns ]; then
  cp icon/AppIcon.icns "$APP/Contents/Resources/AppIcon.icns"
else
  echo "  (no icon/AppIcon.icns — run icon/make-icon.sh; building without icon)"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>com.biswashost.bhserve</string>
  <key>CFBundleExecutable</key><string>$APP_NAME</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# LaunchAgent: launches BHServe at login with --background (menu-bar-only, auto-starts
# services). Registered/unregistered from Settings via SMAppService.agent(plistName:).
mkdir -p "$APP/Contents/Library/LaunchAgents"
cat > "$APP/Contents/Library/LaunchAgents/com.biswashost.bhserve.helper.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.biswashost.bhserve.helper</string>
  <!-- Launch via LaunchServices (/usr/bin/open), NOT a direct exec of the binary.
       launchd exec'ing an ad-hoc-signed app trips a macOS code-signing Launch
       Constraint → SIGKILL. `open` honors the Gatekeeper approval and still passes
       --background through to the app. -->
  <key>ProgramArguments</key>
  <array>
    <string>/usr/bin/open</string>
    <string>-a</string>
    <string>/Applications/$APP_NAME.app</string>
    <string>--args</string>
    <string>--background</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>LimitLoadToSessionType</key><string>Aqua</string>
</dict>
</plist>
PLIST

# Release gate: nothing in the bundle may carry this Mac's home folder or user name.
LEAKS=$(/usr/bin/grep -rlaF -e "$HOME" -e "/Users/$(/usr/bin/id -un)/" "$APP" || true)
if [ -n "$LEAKS" ]; then
  echo "refusing to package: these files contain $HOME:" >&2
  echo "$LEAKS" >&2
  exit 1
fi

# Sign LAST — any edit after signing invalidates it ("damaged" on Apple Silicon).
echo "▶ ad-hoc codesign..."
codesign --force --deep --sign - "$APP"
codesign --verify --deep "$APP" && echo "✓ signature valid"

echo "✓ built $APP"
echo "  run:  open \"$PWD/$APP\""
echo "  install:  cp -R \"$APP\" /Applications/"
