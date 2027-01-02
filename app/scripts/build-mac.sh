#!/bin/bash
# Build BHServe.app for a macOS release into macos/dist/. macos/make-dist.sh calls it and makes the .pkg and .dmg.
# Run from anywhere: app/scripts/build-mac.sh
set -euo pipefail
cd "$(dirname "$0")/.."            # app/
ROOT="$(cd .. && pwd)"
DIST="$ROOT/macos/dist"
APP="$DIST/BHServe.app"

# Never publish this Mac's folder paths: rustc records source paths (panics, debug info) for this
# crate AND for every dependency in ~/.cargo. Remap both before anything is compiled.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$ROOT=/src"
export CARGO_TARGET_DIR="$ROOT/target.noindex/release-dist"

echo "▶ npm ci + tauri build (release)…"
npm ci --silent </dev/null
# The copyright text carries the year of the build, in UTC like the Windows build (build-windows.ps1).
COPYRIGHT="Copyright (c) $(/bin/date -u +%Y) BiswasHost"
mkdir -p "$CARGO_TARGET_DIR"
printf '{"bundle":{"copyright":"%s"}}\n' "$COPYRIGHT" > "$CARGO_TARGET_DIR/copyright.json"
npx tauri build --bundles app --config "$CARGO_TARGET_DIR/copyright.json" </dev/null >/dev/null
SRC="$CARGO_TARGET_DIR/release/bundle/macos/BHServe.app"
[ -d "$SRC" ] || { echo "✗ Tauri bundle not found at $SRC" >&2; exit 1; }

echo "▶ checking the bundle…"
ID=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$SRC/Contents/Info.plist")
EXE=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$SRC/Contents/Info.plist")
# The same identity since the first version: existing users upgrade in place (a new id = two apps).
[ "$ID" = "com.biswashost.bhserve" ] || { echo "✗ bundle id is $ID" >&2; exit 1; }
# The .pkg preinstall quits the running app by this exact path.
[ "$EXE" = "BHServe" ] && [ -x "$SRC/Contents/MacOS/BHServe" ] || { echo "✗ executable is $EXE" >&2; exit 1; }
GOT=$(/usr/libexec/PlistBuddy -c 'Print :NSHumanReadableCopyright' "$SRC/Contents/Info.plist")
[ "$GOT" = "$COPYRIGHT" ] || { echo "✗ wrong copyright text in the app: $GOT" >&2; exit 1; }
[ -x "$SRC/Contents/Resources/engine/bhserve" ] || chmod +x "$SRC/Contents/Resources/engine/bhserve"
cmp -s "$SRC/Contents/Resources/engine/bhserve" "$ROOT/engine/bhserve" || { echo "✗ bundled engine differs from engine/bhserve" >&2; exit 1; }

# The new engine lies next to the old one, which hands it the commands that have moved (crates/bhserve-core).
(cd "$ROOT" && cargo build --release -p bhserve-core -p bhserve-admin </dev/null)
NEW="$APP/Contents/Resources/engine/bhserve-engine"; ADMIN="$APP/Contents/Resources/engine/bhserve-admin"

mkdir -p "$DIST"; : > "$DIST/.metadata_never_index"
rm -rf "$APP"
/usr/bin/ditto "$SRC" "$APP"
/bin/cp "$CARGO_TARGET_DIR/release/bhserve-engine" "$NEW"
/bin/cp "$CARGO_TARGET_DIR/release/bhserve-admin" "$ADMIN"
/usr/bin/strip -S -x "$APP/Contents/MacOS/BHServe" "$NEW" "$ADMIN"
for f in "$NEW" "$ADMIN"; do
  [ "$(/usr/bin/lipo -archs "$f")" = "$(/usr/bin/lipo -archs "$APP/Contents/MacOS/BHServe")" ] || { echo "✗ app and ${f##*/} are for different CPUs" >&2; exit 1; }
done

# Release gate: nothing in the bundle may carry this Mac's home folder, user name or checkout path.
LEAKS=$(/usr/bin/grep -rlaF -e "$HOME" -e "/Users/$(/usr/bin/id -un)/" -e "$ROOT" "$APP" || true)
if [ -n "$LEAKS" ]; then
  echo "refusing to package: these files contain $HOME or $ROOT:" >&2
  echo "$LEAKS" >&2
  exit 1
fi

# Sign LAST — any edit after signing invalidates it ("damaged" on Apple Silicon).
codesign --force --sign - "$NEW" "$ADMIN"
codesign --force --deep --sign - "$APP"
codesign --verify --deep "$APP"; codesign --verify "$NEW" "$ADMIN"
"$NEW" logs --list >/dev/null || [ $? = 1 ] || { echo "✗ the new engine does not start" >&2; exit 1; }
"$ADMIN" --version | /usr/bin/grep -q '^bhserve-admin [0-9.]*$' || { echo "✗ bhserve-admin does not start" >&2; exit 1; }
echo "✓ $APP ($(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist"))"
