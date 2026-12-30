#!/bin/bash
# Build the Tauri BHServe for Linux as a .deb that UPGRADES the GTK app in place:
# same package name (bhserve), same engine path (/usr/lib/bhserve/engine/bhserve — the boot unit
# /etc/systemd/system/bhserve.service and the `bhserve` CLI point there), same launcher names
# (bhserve-gui: the login autostart runs `bhserve-gui --background`; bhserve-tray: older entries),
# same desktop id and icons. Run on Debian/Ubuntu (CI runner or VM) for the machine's own CPU:
#   app/scripts/build-linux.sh            → app/dist-linux/bhserve_<ver>_<arch>.deb
set -euo pipefail
cd "$(dirname "$0")/.."            # app/
ROOT="$(cd .. && pwd)"
VERSION=$(sed -n 's/^version = "\([0-9.]*\)"$/\1/p' "$ROOT/Cargo.toml" | head -1)
[ -n "$VERSION" ] || { echo "✗ no version in Cargo.toml" >&2; exit 1; }
ARCH=$(dpkg --print-architecture)
OUTDIR="$ROOT/app/dist-linux"
APPID="com.biswashost.bhserve"

# No build-machine paths in the binary (same rule as the macOS release).
export RUSTFLAGS="--remap-path-prefix=$HOME=/build --remap-path-prefix=$ROOT=/src"
export CARGO_TARGET_DIR="$ROOT/target.noindex/release-dist"

echo "▶ BHServe $VERSION for Linux ($ARCH)"
npm ci --silent </dev/null
npx tauri build --no-bundle </dev/null
(cd "$ROOT" && cargo build --release -p bhserve-core -p bhserve-admin </dev/null)
BIN="$CARGO_TARGET_DIR/release/BHServe"
[ -x "$BIN" ] || { echo "✗ binary not found: $BIN" >&2; exit 1; }

STAGE="$(mktemp -d)"; trap 'rm -rf "$STAGE"' EXIT
PKG="$STAGE/bhserve"
mkdir -p "$PKG/DEBIAN" "$PKG/usr/lib/bhserve/engine" "$PKG/usr/bin" "$PKG/usr/share/applications"

install -m 0755 "$BIN" "$PKG/usr/lib/bhserve/BHServe"
install -m 0755 "$CARGO_TARGET_DIR/release/bhserve-engine" "$PKG/usr/lib/bhserve/engine/bhserve-engine"
# The only program that is ever started as administrator. It is not in the engine's folder, and root owns it.
install -m 0755 "$CARGO_TARGET_DIR/release/bhserve-admin" "$PKG/usr/lib/bhserve/bhserve-admin"
strip "$PKG/usr/lib/bhserve/BHServe" "$PKG/usr/lib/bhserve/engine/bhserve-engine" "$PKG/usr/lib/bhserve/bhserve-admin" || true
for f in bhserve platform-linux.sh adminer-login.php mongo-admin.php; do tr -d '\r' < "$ROOT/engine/$f" > "$PKG/usr/lib/bhserve/engine/$f"; done
chmod 0755 "$PKG/usr/lib/bhserve/engine/bhserve"
ln -s /usr/lib/bhserve/engine/bhserve "$PKG/usr/bin/bhserve"
ln -s /usr/lib/bhserve/BHServe "$PKG/usr/bin/bhserve-gui"
ln -s /usr/lib/bhserve/BHServe "$PKG/usr/bin/bhserve-tray"

for s in 16 32 48 64 128 256; do
  d="$PKG/usr/share/icons/hicolor/${s}x${s}/apps"; mkdir -p "$d"
  cp "$ROOT/linux/packaging/icons/$s.png" "$d/$APPID.png"
done

cat > "$PKG/usr/share/applications/$APPID.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=BHServe
GenericName=Local Web Server
Comment=Free local web server: nginx/PHP/MariaDB, multi-PHP, *.test HTTPS, WordPress
Exec=bhserve-gui
Icon=com.biswashost.bhserve
Terminal=false
StartupWMClass=com.biswashost.bhserve
Categories=Development;WebDevelopment;
Keywords=php;nginx;apache;mariadb;mysql;postgresql;wordpress;localhost;server;laravel;
StartupNotify=true
DESKTOP

# One admin prompt per few minutes for the app (auth_admin_keep is tied to the asking process).
mkdir -p "$PKG/usr/share/polkit-1/actions"
cat > "$PKG/usr/share/polkit-1/actions/$APPID.policy" <<'POLICY'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE policyconfig PUBLIC "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/PolicyKit/1/policyconfig.dtd">
<policyconfig>
  <vendor>BiswasHost</vendor>
  <vendor_url>https://www.biswashost.com</vendor_url>
  <action id="com.biswashost.bhserve">
    <description>Set up and control the local web server</description>
    <message>BHServe needs your password to change web services on this computer</message>
    <icon_name>com.biswashost.bhserve</icon_name>
    <defaults>
      <allow_any>auth_admin</allow_any>
      <allow_inactive>auth_admin</allow_inactive>
      <allow_active>auth_admin_keep</allow_active>
    </defaults>
    <annotate key="org.freedesktop.policykit.exec.path">/usr/lib/bhserve/bhserve-admin</annotate>
  </action>
</policyconfig>
POLICY

cat > "$PKG/DEBIAN/control" <<CONTROL
Package: bhserve
Version: $VERSION
Section: web
Priority: optional
Architecture: $ARCH
Depends: bash, sudo, curl, openssl, unzip, libnss3-tools, pkexec | policykit-1, libglib2.0-bin, libwebkit2gtk-4.1-0, libgtk-3-0, libayatana-appindicator3-1
Recommends: software-properties-common
Maintainer: BiswasHost <support@biswashost.com>
Homepage: https://www.biswashost.com
Description: Free local web server (nginx/PHP/MariaDB) with a desktop control panel
 BHServe is a self-controlled local development server for Ubuntu/Debian — a clean
 alternative to XAMPP. It runs nginx/Apache, multiple PHP versions side by side,
 MariaDB / MySQL / PostgreSQL, Redis, and managed Node + Python apps, with trusted
 *.test HTTPS (mkcert) and one-click WordPress / PHP sites.
CONTROL

# postinst: the GTK package's clean-ups, kept verbatim (they still matter for users upgrading
# straight from an old version), plus refreshing the desktop/icon caches.
sed -n '/^cat > "\$PKG\/DEBIAN\/postinst" <<.POST.$/,/^POST$/p' "$ROOT/linux/build.sh" | sed '1d;$d' > "$PKG/DEBIAN/postinst"
grep -q 'update-desktop-database' "$PKG/DEBIAN/postinst" || { echo "✗ could not copy postinst from linux/build.sh" >&2; exit 1; }
chmod 0755 "$PKG/DEBIAN/postinst"
tr -d '\r' < "$ROOT/linux/packaging/prerm" > "$PKG/DEBIAN/prerm"; chmod 0755 "$PKG/DEBIAN/prerm"

# Release gate: no build-machine home or checkout path anywhere in the package.
LEAKS=$(grep -rlaF -e "$HOME/" -e "$ROOT" "$PKG" || true)
[ -z "$LEAKS" ] || { echo "refusing to package, these contain $HOME or $ROOT:" >&2; echo "$LEAKS" >&2; exit 1; }

mkdir -p "$OUTDIR"
OUT="$OUTDIR/bhserve_${VERSION}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "$PKG" "$OUT" >/dev/null
dpkg-deb -I "$OUT" | sed -n 's/^ \(Package\|Version\|Architecture\):/  \1:/p'
echo "✓ $OUT ($(du -h "$OUT" | cut -f1))"
