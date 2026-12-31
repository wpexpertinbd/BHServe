#!/bin/bash
# macOS: ports 80/443 handed to an nginx that runs as the user. For a throw-away CI machine with password-less
# sudo only: it installs packages, changes the firewall and replaces /etc/sudoers.d/bhserve.
# Before it: cargo build -p bhserve-core -p bhserve-admin
set -euo pipefail
[ "${BHSERVE_E2E:-}" = 1 ] || { echo "CI only (BHSERVE_E2E=1)"; exit 2; }
cd "$(dirname "$0")/../.."
# As in the app: the three programs in one folder. `e` is the user, who is asked by sudo (no password here); `r` is
# `sudo bhserve …`, which goes back to the user and does the tasks itself.
D="$(mktemp -d)"; cp engine/bhserve engine/platform-linux.sh engine/adminer-login.php engine/mongo-admin.php target.noindex/debug/bhserve-engine target.noindex/debug/bhserve-admin "$D/"
E="$D/bhserve"; e(){ /bin/bash "$E" "$@" </dev/null; }; r(){ sudo /bin/bash "$E" "$@" </dev/null; }
H="$HOME/.bhserve"; RULES=/etc/pf.anchors/com.biswashost.bhserve; DAEMON=/Library/LaunchDaemons/com.biswashost.bhserve.ports.plist
fail(){ echo "FAIL: $*"; tail -5 "$H/logs/nginx-error.log" 2>/dev/null; sudo pfctl -a com.apple/250.BHServe -s nat 2>/dev/null; exit 1; }
owner(){ ps -axo user,command | awk '/nginx: maste[r]/{print $1}' | sort -u | tr '\n' ' '; }
get(){ curl -sk -m 5 --resolve demo.test:80:127.0.0.1 --resolve demo.test:443:127.0.0.1 "$@"; }
serves(){ # the page answers on both ports and PHP sees the port the browser used
  [ "$(get http://demo.test/)" = "php 80" ] || fail "$1: http → $(get -i http://demo.test/ | head -20)"
  [ "$(get https://demo.test/)" = "php 443" ] || fail "$1: https → $(get -i https://demo.test/ | head -20)"
  echo "ok: $1"
}
clean(){ [ ! -e "$RULES" ] && [ ! -e "$DAEMON" ] && ! sudo pfctl -a com.apple/250.BHServe -s nat 2>/dev/null | grep rdr || fail "$1: something was left behind"; }

e init
brew install nginx php@8.5 </dev/null
sudo pkill -x httpd || true
e site add demo --php 8.5 || true
root="$(sed -n 's/^ *root "\(.*\)";.*/\1/p' "$H/nginx/sites/demo.conf")"
mkdir -p "$root/sub"; echo '<?php echo "php ".$_SERVER["SERVER_PORT"];' > "$root/index.php"; echo hi > "$root/sub/index.html"
rm -f "$root/index.html"
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=demo.test -keyout "$H/certs/demo.test-key.pem" -out "$H/certs/demo.test.pem" 2>/dev/null
e site php demo 8.5; e start php@8.5

echo "== how it was up to 2.0.2: a sudo rule and a root nginx"
oldrule(){
  printf '# BHServe — let %s control nginx (binds :80/:443) without a password.\n%s ALL=(root) NOPASSWD: %s/bin/nginx\n' "$USER" "$USER" "$(brew --prefix)" | sudo tee /etc/sudoers.d/bhserve >/dev/null
  sudo chmod 440 /etc/sudoers.d/bhserve
}
# Up to 2.0.2 it had the public ports itself: files of a later version still name the inner ones.
rootnginx(){ sed -i '' 's/127\.0\.0\.1:20080/127.0.0.1:80/; s/127\.0\.0\.1:20443/127.0.0.1:443/' "$H/nginx/nginx.conf" "$H"/nginx/sites/*.conf
  sudo "$(brew --prefix)/bin/nginx" -c "$H/nginx/nginx.conf" -p "$H/nginx"; sleep 1; [ "$(owner)" = "root " ] || fail "expected a root nginx, got: $(owner)"; }
oldrule; rootnginx
serves "before"
e api | grep '"rootNginx":true' >/dev/null || fail "api doesn't offer the change"

echo "== another program on our port: refuse, leave all as it was"
nc -lk 127.0.0.1 20080 >/dev/null 2>&1 & np=$!; sleep 1
if r helper install; then fail "installed on a taken port"; fi
kill "$np"; clean "refused"; [ -f /etc/sudoers.d/bhserve ] || fail "the old rule is gone"
serves "after a refusal"

echo "== a site config that got broken: refuse, the running nginx keeps serving"
echo 'server { bogus on; }' > "$H/nginx/sites/broken.conf"
if r helper install; then fail "installed with a broken config"; fi
rm "$H/nginx/sites/broken.conf"; clean "refused (broken config)"; serves "after that refusal"

echo "== the change"
r helper install
[ "$(owner)" = "$USER " ] || fail "nginx runs as: $(owner)"
[ ! -e /etc/sudoers.d/bhserve ] || fail "the old sudo rule is still there"
[ "$(stat -f '%Su %Lp' "$RULES") $(stat -f '%Su %Lp' "$DAEMON")" = "root 644 root 644" ] || fail "file rights"
serves "after"
loc="$(get -i http://demo.test/sub | tr -d '\r' | sed -n 's/^Location: //p')"; [ "$loc" = /sub/ ] || fail "redirect goes to '$loc'"
e api | grep '"helper":true.*"rootNginx":false' >/dev/null || fail "api"
curl -s -m 5 -o /dev/null http://unknown.test --resolve unknown.test:80:127.0.0.1 && fail "an unknown name is answered" || true
[ -z "$(find "$H/logs" "$H/run" -user root)" ] || fail "root's files in the user's folder"

echo "== every way to start and stop"
e restart nginx; serves "restart"; e stop nginx; [ -z "$(owner)" ] || fail "still runs"
r start nginx; [ "$(owner)" = "$USER " ] || fail "admin start: $(owner)"; serves "admin start"
r stop all; [ -z "$(owner)" ] || fail "stop all"; r start all; e start php@8.5; [ "$(owner)" = "$USER " ] || fail "start all: $(owner)"; serves "admin start all"
e site add two --php 8.5 || true; e site disable two; e site enable two; serves "reload after a new site"

echo "== another account on our port gets nothing"
e stop nginx
# (macOS itself refuses the other account for a while after our nginx: closed connections still hold the port.)
( while :; do echo stolen | sudo -u nobody nc -l 127.0.0.1 20080 >/dev/null 2>&1 || true; sleep 1; done ) & np=$!
other(){ sudo lsof -nP -a -u nobody -iTCP:20080 -sTCP:LISTEN 2>/dev/null | grep LISTEN >/dev/null; }
for i in $(seq 1 90); do other && break; sleep 1; done; other || fail "(control) the other account doesn't listen"
[ -z "$(curl -s -m 4 --http0.9 http://127.0.0.1/ 2>/dev/null | head -c 20 | tr -d '\0')" ] || fail "another account answers on port 80"
[ -z "$(curl -s -m 4 --http0.9 http://127.0.0.1:20080/ 2>/dev/null | head -c 20 | tr -d '\0')" ] || fail "another account answers on port 20080"
other || fail "(control) the other account stopped listening, so it was reached"
# (control) without the block rules it would be reached
grep '^rdr' "$RULES" | sudo pfctl -q -a com.apple/250.BHServe -f - 2>/dev/null
[ "$(curl -s -m 4 --http0.9 http://127.0.0.1/ 2>/dev/null | head -c 6 | tr -d '\0')" = stolen ] || fail "(control) the other account isn't reachable without our rules either"
sudo pfctl -q -a com.apple/250.BHServe -f "$RULES" 2>/dev/null
kill "$np"; wait "$np" 2>/dev/null || true; sudo pkill -u nobody -x nc || true
for i in $(seq 1 60); do e start nginx || true; sleep 1; [ -z "$(owner)" ] || break; done; serves "ours again after ${i}s"

echo "== only one rule is lost"
grep ' port 80 ' "$RULES" | sudo pfctl -q -a com.apple/250.BHServe -f - 2>/dev/null
get https://demo.test/ >/dev/null && fail "(control) https still passed on" || true
for i in $(seq 1 80); do get https://demo.test/ >/dev/null && break; sleep 1; done; serves "it came back after ${i}s"

echo "== another program throws the rules out"
sudo pfctl -q -a com.apple/250.BHServe -F nat 2>/dev/null; get http://demo.test/ >/dev/null && fail "the rules were still there" || true
for i in $(seq 1 80); do get http://demo.test/ >/dev/null && break; sleep 1; done; serves "they came back after ${i}s"
sudo pfctl -q -f /etc/pf.conf 2>/dev/null; serves "main rules loaded again"

echo "== other ports, and back"
e config set http_port 81; r restart nginx
[ "$(curl -s -m 5 --resolve demo.test:81:127.0.0.1 http://demo.test:81/)" = "php 81" ] || fail "port 81"
e config set http_port 80; r restart nginx; serves "port 80 again"
r helper uninstall; clean "uninstall"; [ -z "$(owner)" ] || fail "nginx after uninstall"
if sudo "$D/bhserve-admin" sh -c id; then fail "something that is no task was accepted"; fi
if "$D/bhserve-admin" ports on 80 443; then fail "the user alone could pass on ports"; fi; clean "misuse"
r start nginx; [ "$(owner)" = "$USER " ] || fail "set up again: $(owner)"; serves "set up again"

echo "== an update from 2.0.2 makes the change by itself, and never runs the copy in /Applications as root"
r helper uninstall; clean "uninstall 2"; oldrule; rootnginx
APP=/Applications/BHServe.app; [ ! -e "$APP" ] || fail "$APP exists on this machine"
sudo mkdir -p "$APP/Contents/Resources/engine"
sudo /usr/libexec/PlistBuddy -c 'Add :CFBundleIdentifier string com.biswashost.bhserve' "$APP/Contents/Info.plist" >/dev/null
printf '#!/bin/bash\n[ "$(id -u)" != 0 ] || touch /var/root/bhserve-canary\nexec /bin/bash %q "$@"\n' "$E" | sudo tee "$APP/Contents/Resources/engine/bhserve" >/dev/null
P="$(mktemp -d)"; cp macos/packaging/pkg-scripts/postinstall "$P/"; cp "$D/bhserve-admin" "$P/"
sudo "$P/postinstall" x / / </dev/null || fail "postinstall"
sudo test ! -e /var/root/bhserve-canary || fail "root ran the copy in /Applications"
[ "$(owner)" = "$USER " ] || fail "after the update nginx runs as: $(owner)"
[ ! -e /etc/sudoers.d/bhserve ] || fail "the old sudo rule survived the update"
serves "after an update"

echo "== ports that need no help"
e config set http_port 8088; e config set https_port 8443; r restart nginx; clean "high ports"
[ "$(owner)" = "$USER " ] || fail "high ports: $(owner)"
[ "$(curl -s -m 5 --resolve demo.test:8088:127.0.0.1 http://demo.test:8088/)" = "php 8088" ] || fail "port 8088"
r helper uninstall; clean "end"
echo "all good"
