#!/bin/bash
# start, stop, restart, enable and disable, whole, as the new engine does them. Real nginx and PHP of this computer in a
# scratch folder (ports 18090 and 18091); databases, caches, Homebrew and systemd are stand-ins, and so is the old
# script: it only writes down what it was asked. Needs a development build: only that one looks at BHSERVE_TEST_PREFIX.
#   cargo build -p bhserve-core && engine/tests/commands.sh        (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"
T="$(mktemp -d /tmp/bhcmd.XXXXXX)" && T="$(cd "$T" && pwd -P)" || exit 1
MAC=no; [ "$(uname)" = Darwin ] && MAC=yes
P="$T/prefix"; export HOME="$T/home" BHSERVE_HOME="$T/home/.bhserve" BHSERVE_GUI=1 BHSERVE_TEST_PREFIX="$P" BH_T="$T"
H="$BHSERVE_HOME"; W="$HOME/BHServe/www"
mkdir -p "$T/engine" "$P/fake" "$P/bin" "$P/etc" "$P/usr/sbin" "$P/usr/bin" "$P/usr/local/bin" "$W/shop"; touch "$T/running" "$T/asked" "$T/old"
# A release build would work with the real Homebrew of this computer.
grep -q BHSERVE_TEST_PREFIX "$NEW" || { echo "$NEW is not a development build"; exit 1; }
cp "$NEW" "$T/engine/bhserve-engine" || exit 1; cp "$ROOT/engine/adminer-login.php" "$T/engine/"
end() { for f in "$H"/run/*.pid; do [ -f "$f" ] && kill "$(cat "$f")" 2>/dev/null; done; sleep 0.5; rm -rf "${T:?}"; }
trap end EXIT

# ── stand-ins ──
cat > "$T/engine/bhserve" <<'S'
echo "$*" >> "$BH_T/old"
case "$*" in "_next reload nginx") kill -HUP "$(cat "$BHSERVE_HOME/run/nginx.pid")" 2>/dev/null ;; esac
[ ! -e "$BH_T/old-fails" ]
S
control() { cat <<'S'
[ ! -e "$BH_T/fails-$2" ] || { echo "Error: $2 does not want to"; exit 1; }
case "$1" in start) echo "$2" >> "$BH_T/running" ;; stop) { grep -vxF "$2" "$BH_T/running" > "$BH_T/r"; mv "$BH_T/r" "$BH_T/running"; } ;; esac
S
}
{ echo '#!/bin/bash'; cat <<'S'; control; } > "$P/bin/brew"
echo "$*" >> "$BH_T/asked"; P="$BHSERVE_TEST_PREFIX"; n="${2##*/}"
keg() { mkdir -p "$P/opt" "$P/Cellar/$n/$1/bin" "$P/bin"; printf '#!/bin/bash\necho "%s v%s"\n' "$n" "$1" | tee "$P/Cellar/$n/$1/bin/$n" "$P/Cellar/$n/$1/bin/$n-server" >/dev/null; chmod +x "$P/Cellar/$n/$1/bin/"*
  ln -sfn "../Cellar/$n/$1" "$P/opt/$n"; for f in "$P/opt/$n/bin/"*; do ln -sf "../opt/$n/bin/${f##*/}" "$P/bin/"; done; }
case "$1" in
  install) [ -e "$BH_T/no-$n" ] && { echo "Error: no $n"; exit 1; }; keg 1.0; exit $([ -e "$BH_T/links" ] && echo 1 || echo 0) ;;
  upgrade) [ -e "$BH_T/no-$n" ] && { echo "Error: no $n"; exit 1; }; keg 2.0; [ ! -e "$BH_T/hurts" ] || mv "$BH_T/hurts" "$BH_T/broken"; exit 0 ;;
  reinstall) [ -e "$BH_T/stays" ] || rm -f "$BH_T/broken"; exit 0 ;;
  uninstall) rm -f "$P/bin/$n" "$P/bin/$n-server" "$P/opt/$n"; exit 0 ;;
  outdated) for f in "$BH_T"/no-*; do [ -e "$f" ] && echo "${f##*/no-}"; done; exit 0 ;;
  services) shift ;;
  *) exit 0 ;;
esac
S
printf '#!/bin/bash\n[ -s "$BH_T/broken" ] || exit 0; P="$BHSERVE_TEST_PREFIX"; printf "%%s/Cellar/%%s/1/bin/x:\\n\\t%%s/opt/moved/lib/libx.dylib (compatibility version 1.0.0)\\n" "$P" "$(cat "$BH_T/broken")" "$P"\n' > "$P/fake/otool"
printf '#!/bin/bash\nexit 0\n' > "$P/fake/xcode-select"
printf '#!/bin/bash\nn=100; while read -r s; do n=$((n+1)); printf "%%s\\t0\\tsh.brew.%%s\\n" $n "$s"; done < "$BH_T/running"\n' > "$P/fake/launchctl"
{ echo '#!/bin/bash'; echo 'if [ "$1" = is-active ]; then shift; for u in "$@"; do grep -qxF "$u" "$BH_T/running" && echo active || echo inactive; done; exit 0; fi'
  echo 'echo "$*" >> "$BH_T/asked"'; control; } > "$P/fake/systemctl"
printf '#!/bin/bash\n[ "$1" = -n ] || { echo "sudo would ask for a password" >&2; exit 1; }; shift; exec "$BHSERVE_TEST_PREFIX/fake/$@"\n' > "$P/fake/sudo"
printf '#!/bin/bash\necho "mariadb-server install ok installed"\n' > "$P/fake/dpkg-query"
export BHSERVE_SUDO="$P/fake/sudo"
put() { mkdir -p "$(dirname "$P/$1")"; printf '#!/bin/bash\nexit 0\n' > "$P/$1"; chmod +x "$P/$1"; }
if [ $MAC = yes ]; then
  B="$(dirname "$(command -v brew || echo /opt/homebrew/bin/brew)")"; B="${B%/bin}"; NGINX="$B/bin/nginx"; ln -s "$B/etc/nginx" "$P/etc/nginx"; ln -s "$NGINX" "$P/bin/nginx"
  for V in 8.5 8.4 8.3 8.2; do [ -x "$B/opt/php@$V/sbin/php-fpm" ] && { mkdir -p "$P/opt"; ln -s "$B/opt/php@$V" "$P/opt/php@$V"; break; }; done
  FPM="$P/opt/php@$V/sbin/php-fpm"; put opt/mariadb/bin/mariadb; put bin/redis-server; put bin/memcached; REDIS=redis
else
  NGINX=/usr/sbin/nginx; ln -s /etc/nginx "$P/etc/nginx"; ln -s "$NGINX" "$P/usr/sbin/nginx"
  for V in 8.5 8.4 8.3 8.2; do [ -x "/usr/sbin/php-fpm$V" ] && { ln -s "/usr/sbin/php-fpm$V" "$P/usr/sbin/php-fpm$V"; break; }; done
  FPM="$P/usr/sbin/php-fpm$V"; put usr/sbin/mariadbd; put usr/bin/redis-server; put usr/bin/memcached; REDIS=redis-server
fi
chmod +x "$P"/fake/* "$P/bin/brew"
if [ ! -x "$NGINX" ] || [ ! -x "$FPM" ]; then echo "SKIP  no nginx or PHP on this computer"; exit 0; fi

n() { "$T/engine/bhserve-engine" "$@" </dev/null 2>&1; }
FAIL=0; yes() { if O="$(eval "$2" 2>&1)"; then echo "ok    $1"; else echo "FAIL  $1"; printf '%s\n' "$O" | tail -15; FAIL=1; fi; }
runs() { grep -qxF "$1" "$T/running"; }
fresh() { : > "$T/asked"; : > "$T/old"; }
yes "without the first setup it says so" '! n start all > "$T/said" && grep -i "init" "$T/said"'
"$ROOT/target.noindex/debug/bhserve-engine" _files init >/dev/null 2>&1 || true
mkdir -p "$H"/{config,nginx/sites,php,run,logs,certs,apache/sites}
printf '{\n"tld": "test",\n"http_port": "18090",\n"https_port": "18091",\n"default_php": "%s",\n"sites_root": "%s"\n}\n' "$V" "$W" > "$H/config/bhserve.json"
echo '<?php echo "php says ", 40+2;' > "$W/shop/index.php"
printf '# bhserve-meta server=nginx php=%s\nserver {\n    listen 127.0.0.1:18090;\n    server_name shop.test;\n    root "%s";\n    location / { fastcgi_pass unix:%s/run/php-%s.sock; include %s/etc/nginx/fastcgi_params; fastcgi_param SCRIPT_FILENAME "%s/index.php"; }\n}\n' "$V" "$W/shop" "$H" "$V" "$P" "$W/shop" > "$H/nginx/sites/shop.conf"
get() { curl -s -m 5 -H "Host: shop.test" http://127.0.0.1:18090/; }

# ── what starts by itself ──
yes "the usual ones are written down with the first choice" 'n enable redis | grep "redis will auto-start" && grep -x nginx "$H/config/enabled" && grep -x mariadb "$H/config/enabled" && grep -x "php@$V" "$H/config/enabled" && grep -x redis "$H/config/enabled"'
yes "chosen twice it is there once" 'n enable redis; [ "$(grep -cx redis "$H/config/enabled")" = 1 ]'
yes "an unknown one is refused" '! n enable nothing > "$T/said" && grep "unknown service: nothing" "$T/said"'

# ── everything ──
yes "Start All starts what was chosen" 'n start all > "$T/said"; R=$?; cat "$T/said"; [ $R = 0 ] && runs mariadb && runs $REDIS && ! runs memcached'
yes "and a site opens" '[ "$(get)" = "php says 42" ]'
yes "PHP comes before nginx" '[ "$(grep -n "php-fpm.*started" "$T/said" | head -1 | cut -d: -f1)" -lt "$(grep -n "nginx started" "$T/said" | cut -d: -f1)" ]'
fresh
yes "again: nothing is started twice" 'n start; [ ! -s "$T/asked" ] && [ "$(pgrep -f "nginx: master.* $H/nginx/nginx.conf" | wc -l | tr -d " ")" = 1 ]'
if [ $MAC = yes ]; then yes "MariaDB is only for this computer" 'grep "bind-address = 127.0.0.1" "$P/etc/my.cnf.d/bhserve.cnf"'; fi
yes "Stop All stops all of it" 'n stop all | grep "all services stopped" && [ ! -s "$T/running" ] && ! get && ! pgrep -f "$H/php/php-$V.conf"'
yes "stopped twice is no error" 'n stop all | grep "all services stopped"'
touch "$T/fails-mariadb"
yes "one that fails is told and does not hold up the rest" '! n start all > "$T/said"; R=$?; cat "$T/said"; [ $R = 0 ] && grep "not started: mariadb" "$T/said" && runs $REDIS && [ "$(get)" = "php says 42" ]'
yes "at the start of the computer it is no error" 'BHSERVE_OWNER_UID=1 n start all'
rm "$T/fails-mariadb"; n stop all >/dev/null
yes "switched off, it stays off" 'n disable redis | grep "won.t auto-start"; ! grep -x redis "$H/config/enabled"; n start all; ! runs $REDIS; R=$?; n stop all; [ $R = 0 ]'
yes "without the root part nginx is left alone" 'BHSERVE_SKIP_ROOT_ROLES=1 n start all; R=1; pgrep -f "nginx: master.* $H/nginx/nginx.conf" || R=0; n stop all; [ $R = 0 ]'

# ── one of them ──
yes "a cache starts and stops" 'n start memcached | grep "memcached start" && runs memcached && n stop memcached | grep "memcached stop" && ! runs memcached'
fresh
yes "restart stops, then starts" 'n start redis; : > "$T/asked"; n restart redis; [ "$(grep -oE "stop|start" "$T/asked" | xargs)" = "stop start" ] && runs $REDIS; R=$?; n stop redis; [ $R = 0 ]'
yes "one that is not installed is told" 'n start mysql | grep "mysql not installed"'
yes "PHP starts and stops, with and without the @" 'n start php$V | grep "php-fpm php@$V started" && n stop php@$V | grep stopped'
yes "a version that is none" '! n start php@../x > "$T/said" && grep "unknown PHP version" "$T/said"'
yes "a tool is no server" 'n start fnm | grep "is a tool"'
yes "an unknown one is refused" '! n start nothing > "$T/said" && grep "unknown target nothing" "$T/said"'
touch "$T/running"; n start redis >/dev/null; touch "$T/fails-$REDIS"
yes "one that did not stop is not called restarted" '! n restart redis > "$T/said" && ! grep "redis start$" "$T/said" && runs $REDIS'
rm "$T/fails-$REDIS"; n stop redis >/dev/null

# ── the script asks the new engine first ──
mkdir -p "$T/crash"; cp "$ROOT/engine/bhserve" "$ROOT/engine/platform-linux.sh" "$T/crash/"; printf '#!/bin/bash\n[ "$1" = _ ] && exit 64\necho half done; exit 101\n' > "$T/crash/bhserve-engine"; chmod +x "$T/crash/bhserve-engine"
yes "after a crash the old code does not do it again" '! bash "$T/crash/bhserve" enable nothing-at-all > "$T/said" 2>&1; R=$?; cat "$T/said"; [ $R = 0 ] && grep "ended unexpectedly (101)" "$T/said" && ! grep "unknown service" "$T/said"'
printf '#!/bin/bash\nexit 101\n' > "$T/crash/bhserve-engine"
yes "an engine that does not run at all: the old code does it" '! bash "$T/crash/bhserve" enable nothing-at-all > "$T/said" 2>&1; cat "$T/said"; grep "unknown" "$T/said"'
fresh
yes "the names are left to the old script" 'n start dnsmasq; grep -x "start dnsmasq" "$T/old" && touch "$T/old-fails" && ! n stop dnsmasq; R=$?; rm -f "$T/old-fails"; [ $R = 0 ]'
yes "two at once don't get in each other's way" 'n start all > "$T/one" & n start all > "$T/two"; R=$?; wait $! && [ $R = 0 ] && [ "$(get)" = "php says 42" ] && [ "$(pgrep -f "nginx: master.* $H/nginx/nginx.conf" | wc -l | tr -d " ")" = 1 ]'
n stop all >/dev/null

# ── php.ini ──
yes "php.ini is found, and only its place is printed" 'I="$(n php ini path $V)"; [ -f "$I" ] && [ "$(wc -l <<<"$I" | tr -d " ")" = 1 ]'
if [ $MAC = no ]; then yes "it is a copy of our own" '[ "$(n php ini path $V)" = "$H/php/ini/$V/php.ini" ]'; fi
yes "a saved php.ini counts at once" 'n start php$V; A="$(cat "$H/run/php-$V.pid")"; n php ini reload $V | grep reloaded && [ "$(cat "$H/run/php-$V.pid")" != "$A" ]; R=$?; n stop php$V; [ $R = 0 ] && n php ini reload $V | grep "not running"'
yes "a version that is not here" '! n php ini path 9.9'
yes "no tunnel, no list" '[ -z "$(n tunnel list)" ]'

# ── Homebrew ──
if [ $MAC = yes ]; then
  fresh
  yes "PHP and its ionCube are listed" 'n php status > "$T/said"; cat "$T/said"; grep "php@$V .*PHP $V .*ionCube: no" "$T/said"'
  yes "a package is installed" 'n install mailpit | grep "mailpit installed" && [ -x "$P/bin/mailpit" ] && grep -x "install mailpit" "$T/asked"'
  yes "one that is there is left alone" 'fresh; n install mailpit | grep "already installed" && [ ! -s "$T/asked" ]'
  yes "only its links failed: it is installed" 'touch "$T/links"; n install mkcert | grep "mkcert installed"; R=$?; rm "$T/links"; [ $R = 0 ]'
  yes "one that fails is told, the next one is still installed" 'touch "$T/no-httpd"; ! n install httpd nothing fnm > "$T/said"; R=$?; rm "$T/no-httpd"; cat "$T/said"; [ $R = 0 ] && grep "brew install httpd failed" "$T/said" && grep "unknown service: nothing" "$T/said" && grep "fnm installed" "$T/said"'
  yes "an update starts a running one again" 'n start mailpit; fresh; n update mailpit > "$T/said"; cat "$T/said"; grep "mailpit now" "$T/said" && [ "$(grep -oE "stop|start" "$T/asked" | xargs)" = "stop start" ] && runs mailpit'
  yes "a stopped one stays stopped" 'n stop mailpit; n update mailpit; ! runs mailpit'
  yes "still old: not updated" 'touch "$T/no-mailpit"; ! n update mailpit > "$T/said"; R=$?; rm "$T/no-mailpit"; [ $R = 0 ] && grep "mailpit was not updated" "$T/said"'
  yes "a package the update broke is repaired" 'echo rust > "$T/hurts"; fresh; n update mailpit > "$T/said"; cat "$T/said"; grep "rust repaired" "$T/said" && grep -x "reinstall rust" "$T/asked"'
  yes "one that was broken before is not touched" 'echo rust > "$T/broken"; fresh; n update mailpit; ! grep reinstall "$T/asked"; R=$?; rm "$T/broken"; [ $R = 0 ]'
  yes "one that can not be repaired is told once" 'echo rust > "$T/hurts"; touch "$T/stays"; n update mailpit > "$T/said"; rm -f "$T/stays" "$T/broken"; [ "$(grep -c "couldn.t repair rust" "$T/said")" = 1 ]'
  yes "update all goes through every one" 'fresh; n update all > "$T/said"; cat "$T/said"; for s in mailpit mkcert fnm redis; do grep -x "upgrade $s" "$T/asked" || exit 1; done; grep "all services updated" "$T/said"'
  yes "one that does not stop is not removed" 'n start mailpit; touch "$T/fails-mailpit"; fresh; ! n uninstall mailpit > "$T/said"; R=$?; rm "$T/fails-mailpit"; cat "$T/said"; [ $R = 0 ] && ! grep "^uninstall" "$T/asked" && [ -e "$P/bin/mailpit" ]'
  yes "removed: stopped first" 'n start mailpit; fresh; n uninstall mailpit | grep "mailpit uninstalled" && [ "$(sed -n 1p "$T/asked")" = "services stop mailpit" ] && ! runs mailpit && [ ! -e "$P/bin/mailpit" ]'
fi
yes "more words than it knows are not its" 'n start nginx extra; [ $? = 64 ]'
exit $FAIL
