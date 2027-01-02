#!/bin/bash
# start, stop, restart, enable, disable, packages and the first setup, whole. Real nginx and PHP of this computer in a
# scratch folder (ports 18090 and 18091); databases, caches, Homebrew and systemd are stand-ins.
# Needs a development build: only that one looks at BHSERVE_TEST_PREFIX.
#   cargo build -p bhserve-core && engine/tests/commands.sh        (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"
T="$(mktemp -d /tmp/bhcmd.XXXXXX)" && T="$(cd "$T" && pwd -P)" || exit 1
MAC=no; [ "$(uname)" = Darwin ] && MAC=yes
P="$T/prefix"; export HOME="$T/home" BHSERVE_HOME="$T/home/.bhserve" BHSERVE_GUI=1 BHSERVE_TEST_PREFIX="$P" BH_T="$T"
H="$BHSERVE_HOME"; W="$HOME/BHServe/www"
mkdir -p "$T/engine" "$P/fake" "$P/bin" "$P/etc" "$P/usr/sbin" "$P/usr/bin" "$P/usr/local/bin" "$W/shop"; touch "$T/running" "$T/asked"
# A release build would work with the real Homebrew of this computer.
grep -q BHSERVE_TEST_PREFIX "$NEW" || { echo "$NEW is not a development build"; exit 1; }
cp "$NEW" "$T/engine/bhserve-engine" || exit 1; cp "$ROOT/engine/adminer-login.php" "$T/engine/"
end() { pkill -f "^$P/sbin/dnsmasq"; for f in "$H"/run/*.pid; do [ -f "$f" ] && kill "$(cat "$f")" 2>/dev/null; done; sleep 0.5; rm -rf "${T:?}"; }
trap end EXIT

# ── stand-ins ──

control() { cat <<'S'
[ ! -e "$BH_T/fails-$2" ] || { echo "Error: $2 does not want to"; exit 1; }
case "$1" in start) echo "$2" >> "$BH_T/running" ;; stop) { grep -vxF "$2" "$BH_T/running" > "$BH_T/r"; mv "$BH_T/r" "$BH_T/running"; } ;; esac
S
}
{ echo '#!/bin/bash'; cat <<'S'; control; } > "$P/bin/brew"
echo "$*" >> "$BH_T/asked"; P="$BHSERVE_TEST_PREFIX"; n="${2##*/}"
keg() { mkdir -p "$P/opt" "$P/Cellar/$n/$1/bin" "$P/bin"; printf '#!/bin/bash\necho "%s v%s"\n' "$n" "$1" | tee "$P/Cellar/$n/$1/bin/$n" "$P/Cellar/$n/$1/bin/$n-server" >/dev/null; chmod +x "$P/Cellar/$n/$1/bin/"*
  case "$n" in php@*) [ ! -e "$BH_T/a-php" ] || { cp "$BH_T/a-php" "$P/Cellar/$n/$1/bin/php"; mkdir -p "$P/Cellar/$n/$1/lib/php/20210902"; touch "$P/Cellar/$n/$1/lib/php/20210902/"{opcache,intl}.so; } ;; esac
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
printf '#!/bin/bash\ncase "$1" in bootstrap|load) "$BHSERVE_TEST_PREFIX/sbin/dnsmasq" --keep-in-foreground -C "$BHSERVE_HOME/dns/bhserve-dns.conf" >/dev/null 2>&1 & exit 0 ;; bootout) exit 1 ;; esac\nn=100; while read -r s; do n=$((n+1)); printf "%%s\\t0\\tsh.brew.%%s\\n" $n "$s"; done < "$BH_T/running"\n' > "$P/fake/launchctl"
{ echo '#!/bin/bash'; echo 'if [ "$1" = is-active ]; then shift; for u in "$@"; do grep -qxF "$u" "$BH_T/running" && echo active || echo inactive; done; exit 0; fi'
  echo 'echo "$*" >> "$BH_T/asked"'; control; } > "$P/fake/systemctl"
cat > "$P/fake/sudo" <<'S'
#!/bin/bash
[ "$1" = -n ] || { echo "sudo would ask for a password" >&2; exit 1; }; shift
case "$1" in /*) exec "$@" ;; esac
[ -e "$BH_T/no-rule" ] && { echo "sudo: a password is required" >&2; exit 1; }
exec "$BHSERVE_TEST_PREFIX/fake/$@"
S
# What needs the administrator. Every line of "tasks" is one question.
{ cat <<'S'; echo 'control() {'; control; echo '}'; cat <<'S2'; } > "$P/fake/bhserve-admin"
#!/bin/bash
[ ! -e "$BH_T/says-no" ] || { echo asked >> "$BH_T/no"; exit 1; }
echo "$*" >> "$BH_T/tasks"; P="$BHSERVE_TEST_PREFIX"; SYS="$P/system"
S
put() { mkdir -p "$(dirname "$P/$1")"; printf '#!/bin/bash\nexit 0\n' > "$P/$1"; chmod +x "$P/$1"; }
place() { case "$1" in httpd) echo usr/sbin/apache2 ;; redis) echo usr/bin/redis-server ;; mailpit) echo usr/local/bin/mailpit ;; mkcert) echo usr/bin/mkcert ;; *) echo "usr/bin/$1" ;; esac; }
unit() { case "$1" in redis) echo redis-server ;; mongodb) echo mongod ;; *) echo "$1" ;; esac; }
one() {
  echo "  did: $*"
  [ ! -e "$BH_T/breaks-off" ] || [ "$1 $2 $3" = "package install nginx" ] || exit 9
  case "$1 $2 $(uname)" in
    "ols sites Linux") [ ! -e "$BH_T/fails-ols" ] ;;
    "ports on Darwin") [ ! -e "$BH_T/no-ports" ] || { echo "  ✗ port $3 can't be passed on here"; return 1; }
      rm -f "$BH_T/no-rule"; mkdir -p "$SYS/etc/pf.anchors" "$SYS/Library/LaunchDaemons"; : > "$SYS/Library/LaunchDaemons/com.biswashost.bhserve.ports.plist"
      { printf '# BHServe: these ports of this computer go to nginx, which runs as you instead of root.\n# Remove with: sudo bhserve helper uninstall\n'
        for p in "$3" "$4"; do echo "rdr on lo0 inet proto tcp from any to 127.0.0.1 port $p -> 127.0.0.1 port $((20000+p))"; done
        for p in "$3" "$4"; do echo "block return in quick on lo0 inet proto tcp from any to 127.0.0.1 port $((20000+p)) user != $(id -u)"; done; } > "$SYS/etc/pf.anchors/com.biswashost.bhserve" ;;
    "ports off Darwin") rm -f "$SYS/etc/pf.anchors/com.biswashost.bhserve" ;;
    "dns on Darwin") mkdir -p "$SYS/etc/resolver"; printf 'nameserver 127.0.0.1\nport 5300\n' > "$SYS/etc/resolver/$3"; rm -f "$SYS/Library/LaunchDaemons/homebrew.mxcl.dnsmasq.plist" ;;
    "ports on Linux") rm -f "$BH_T/no-rule"
      if [ -e "$BH_T/no-ports" ]; then printf '# bhserve-user-uid=%s\n# refused\n' "$(id -u)" > "$SYS/etc/sysctl.d/60-bhserve.conf"; return 7; fi
      echo 80 > "$SYS/proc/sys/net/ipv4/ip_unprivileged_port_start"; printf '# bhserve-user-uid=%s\nnet.ipv4.ip_unprivileged_port_start = 80\n' "$(id -u)" > "$SYS/etc/sysctl.d/60-bhserve.conf" ;;
    "names "*) shift; { echo "127.0.0.1 localhost"; echo "# BHSERVE-START (managed — do not edit; rewritten on site changes)"; for h in "$@"; do echo "127.0.0.1 $h"; done; echo "# BHSERVE-END"; } > "$SYS/etc/hosts" ;;
    service*) control "$2" "$(unit "$3")" ;;
    "package install Linux") [ ! -e "$BH_T/no-$3" ] || return 1; put "$(place "$3")" ;;
    "package remove Linux") rm -f "$P/$(place "$3")" ;;
    "package update Linux") [ ! -e "$BH_T/no-$3" ] ;;
  esac
}
S2
cat >> "$P/fake/bhserve-admin" <<'S'
case " $* " in *" + "*) ;; *) one "$@"; exit $? ;; esac
n=0; rc=0; words=()
for w in "$@" +; do
  if [ "$w" != + ]; then words+=("$w"); continue; fi
  n=$((n+1)); echo "@@task $n run"; r=0; one "${words[@]}" || r=$?; words=()
  if [ $r = 0 ]; then echo "@@task $n ok"; else echo "@@task $n fail"; [ $rc != 0 ] || rc=$r; fi
done
exit $rc
S
mkdir -p "$P/system/etc/sysctl.d" "$P/system/proc/sys/net/ipv4"; echo 80 > "$P/system/proc/sys/net/ipv4/ip_unprivileged_port_start"; echo "# bhserve-user-uid=$(id -u)" > "$P/system/etc/sysctl.d/60-bhserve.conf"   # set up already
echo "127.0.0.1 localhost" > "$P/system/etc/hosts"
printf '#!/bin/bash\necho "mariadb-server install ok installed"\n' > "$P/fake/dpkg-query"
put() { mkdir -p "$(dirname "$P/$1")"; printf '#!/bin/bash\nexit 0\n' > "$P/$1"; chmod +x "$P/$1"; }
if [ $MAC = yes ]; then
  B="$(dirname "$(command -v brew || echo /opt/homebrew/bin/brew)")"; B="${B%/bin}"; NGINX="$B/bin/nginx"; ln -s "$B/etc/nginx" "$P/etc/nginx"; ln -s "$NGINX" "$P/bin/nginx"
  for V in 8.5 8.4 8.3 8.2; do [ -x "$B/opt/php@$V/sbin/php-fpm" ] && { mkdir -p "$P/opt"; ln -s "$B/opt/php@$V" "$P/opt/php@$V"; break; }; done
  FPM="$P/opt/php@$V/sbin/php-fpm"; put opt/mariadb/bin/mariadb; put bin/redis-server; put bin/memcached; REDIS=redis
else
  NGINX=/usr/sbin/nginx; ln -s /etc/nginx "$P/etc/nginx"; ln -s "$NGINX" "$P/usr/sbin/nginx"
  for V in 8.5 8.4 8.3 8.2; do [ -x "/usr/sbin/php-fpm$V" ] && { ln -s "/usr/sbin/php-fpm$V" "$P/usr/sbin/php-fpm$V"; break; }; done
  FPM="$P/usr/sbin/php-fpm$V"; put usr/sbin/mariadbd; put system/usr/bin/certutil; put fake/certutil; put usr/bin/redis-server; put usr/bin/memcached; REDIS=redis-server
fi
chmod +x "$P"/fake/* "$P/bin/brew"
if [ ! -x "$NGINX" ] || [ ! -x "$FPM" ]; then echo "SKIP  no nginx or PHP on this computer"; exit 0; fi

n() { "$T/engine/bhserve-engine" "$@" </dev/null 2>&1; }
FAIL=0; yes() { if O="$(eval "$2" 2>&1 </dev/null)"; then echo "ok    $1"; else echo "FAIL  $1"; printf '%s\n' "$O" | tail -15; FAIL=1; fi; }
runs() { grep -qxF "$1" "$T/running"; }
fresh() { : > "$T/asked"; }
yes "without the first setup it says so" '! n start all > "$T/said" && grep -i "init" "$T/said"'
yes "the first setup's folders and settings" 'n init && [ -f "$H/config/bhserve.json" ] && [ -f "$H/nginx/nginx.conf" ]'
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

# engine/bhserve, the few lines that start the program
mkdir -p "$T/start"; cp "$ROOT/engine/bhserve" "$T/start/"; B="$T/start/bhserve"; E="$T/start/bhserve-engine"
printf '#!/bin/bash\necho "$# words, the last is <${!#}>"; echo "PATH=$PATH SUDO=${SUDO_USER:-none}"; cat; exit 7\n' > "$E"; chmod +x "$E"; ln -s "$B" "$T/link"
yes "the script gives the program every word, its input and its answer" 'for s in "$B" "$T/link"; do O="$(echo typed | bash "$s" db create "a  b")"; [ $? = 7 ] || exit 1; echo "$O"; echo "$O" | grep "3 words, the last is <a  b>" && echo "$O" | grep -x typed || exit 1; done'
yes "with the little an app from the Finder brings along" 'O="$(env -i PATH=/usr/bin:/bin SUDO_USER=x /bin/bash "$B" status)"; echo "$O"; if [ $MAC = yes ]; then [ "$O" != "${O#*PATH=/opt/homebrew/bin:}" ] && { [ "$(id -u)" = 0 ] || echo "$O" | grep "SUDO=none"; }; else echo "$O" | grep "PATH=/usr/local/sbin:"; fi'
if [ "$(id -u)" = 0 ]; then yes "as root for another user: that user does it" 'printf "#!/bin/bash\necho \"admin \$*\"\n" > "$T/bhserve-admin"; chmod +x "$T/bhserve-admin"; SUDO_UID=501 bash "$B" status | grep "admin as-user status"; R=$?; rm "$T/bhserve-admin"; [ $R = 0 ] && ! SUDO_UID=501 bash "$B" status > "$T/said" 2>&1 && grep "run it without sudo" "$T/said"'; fi
yes "a program that does not run here is told" 'printf "\177ELFnonsense" > "$E"; ! bash "$B" status > "$T/said" 2>&1; cat "$T/said"; grep "a part of BHServe does not run on this computer" "$T/said" && chmod -x "$E" && ! bash "$B" status > "$T/said" 2>&1 && grep "does not run on this computer" "$T/said"'
yes "and one that is missing" 'rm "$E"; ! bash "$B" status > "$T/said" 2>&1; cat "$T/said"; grep "a part of BHServe is missing: $E" "$T/said" && grep "virus scanner" "$T/said"'
fresh
yes "two at once don't get in each other's way" 'n start all > "$T/one" & n start all > "$T/two"; R=$?; wait $! && [ $R = 0 ] && [ "$(get)" = "php says 42" ] && [ "$(pgrep -f "nginx: master.* $H/nginx/nginx.conf" | wc -l | tr -d " ")" = 1 ]'
n stop all >/dev/null

# ── php.ini ──
yes "php.ini is found, and only its place is printed" 'I="$(n php ini path $V)"; [ -f "$I" ] && [ "$(wc -l <<<"$I" | tr -d " ")" = 1 ]'
if [ $MAC = no ]; then yes "it is a copy of our own" '[ "$(n php ini path $V)" = "$H/php/ini/$V/php.ini" ]'; fi
yes "a saved php.ini counts at once" 'n start php$V; A="$(cat "$H/run/php-$V.pid")"; n php ini reload $V | grep reloaded && [ "$(cat "$H/run/php-$V.pid")" != "$A" ]; R=$?; n stop php$V; [ $R = 0 ] && n php ini reload $V | grep "not running"'
yes "a version that is not here" '! n php ini path 9.9'
yes "no tunnel, no list" '[ -z "$(n tunnel list)" ]'

# ── the administrator (macOS) ──
tasks() { cat "$T/tasks" 2>/dev/null; }; again() { rm -f "$T/tasks" "$T/no"; : > "$T/asked"; }
if [ $MAC = yes ]; then
  yes "nothing so far needed a question" '! cat "$T/tasks"'
  names() { pgrep -f "^$P/sbin/dnsmasq .*$H/dns/bhserve-dns.conf"; }; mkdir -p "$P/sbin"
  printf '#!/bin/bash\nexec -a "$0" tail -f "$3"\n' > "$P/sbin/dnsmasq"; chmod +x "$P/sbin/dnsmasq"   # both names stay in the list of processes
  low() { sed "s/\"http_port\": .*/\"http_port\": \"$1\",/; s/\"https_port\": .*/\"https_port\": \"$2\",/" "$H/config/bhserve.json" > "$T/c" && cat "$T/c" > "$H/config/bhserve.json"
    sed "s/listen 127.0.0.1:[0-9]*;/listen 127.0.0.1:$1;/" "$H/nginx/sites/shop.conf" > "$T/c" && cat "$T/c" > "$H/nginx/sites/shop.conf"; }
  serves() { [ "$(curl -s -m 5 -H "Host: shop.test" "http://127.0.0.1:$1/")" = "php says 42" ]; }
  yes "a no: the names stay as they are" 'touch "$T/says-no"; ! n start dnsmasq > "$T/said"; R=$?; rm "$T/says-no"; cat "$T/said"; [ $R = 0 ] && grep "needs your password once" "$T/said" && ! names'
  yes "the names are set up with one question" 'again; n start dnsmasq > "$T/said"; R=$?; cat "$T/said"; tasks; [ $R = 0 ] && [ "$(tasks)" = "dns on test" ] && names && plutil -lint "$HOME/Library/LaunchAgents/com.biswashost.bhserve.dns.plist"'
  yes "from then on without one, and what runs is left alone" 'again; A="$(names)"; n dns | grep "already running" && [ "$(names)" = "$A" ] && [ ! -e "$T/tasks" ]'
  yes "they stop" 'n stop dnsmasq | grep "dnsmasq stopped" && ! names'
  yes "a service of root from an old version goes first" 'again; touch "$P/system/Library/LaunchDaemons/homebrew.mxcl.dnsmasq.plist" 2>/dev/null || { mkdir -p "$P/system/Library/LaunchDaemons"; touch "$P/system/Library/LaunchDaemons/homebrew.mxcl.dnsmasq.plist"; }; n start dnsmasq; [ "$(tasks)" = "dns on test" ] && names'
  n stop all >/dev/null; n stop dnsmasq >/dev/null; rm -r "$P/system/etc/resolver"; low 90 91
  yes "somebody who says no is asked once, the rest starts" 'again; touch "$T/says-no"; ! n start all > "$T/said"; R=$?; rm "$T/says-no"; cat "$T/said"; [ $R = 0 ] && [ "$(wc -l < "$T/no" | tr -d " ")" = 1 ] && grep "not started: dnsmasq nginx" "$T/said" && runs mariadb && ! serves 20090'
  yes "a port that can't be passed on: nginx does not run as root instead" 'again; touch "$T/no-ports"; ! n start nginx > "$T/said"; R=$?; rm "$T/no-ports"; cat "$T/said"; [ $R = 0 ] && grep "port 90 can.t be passed on" "$T/said" && [ "$(tasks)" = "ports on 90 91" ]'
  yes "ports and names: one question for both" 'again; n start all > "$T/said"; R=$?; cat "$T/said"; tasks; [ $R = 0 ] && [ "$(tasks)" = "ports on 90 91 + dns on test" ] && names && serves 20090 && ! grep "@@task" "$T/said"'
  yes "nothing is asked any more" 'again; n restart all; n restart nginx; [ ! -e "$T/tasks" ] && serves 20090'
  yes "password-less control goes, and nginx with it" 'again; n helper uninstall; [ "$(tasks)" = "ports off" ] && ! serves 20090 && n helper status | grep "not installed"'
  yes "and comes back" 'again; n helper install; [ "$(tasks)" = "ports on 90 91" ] && n helper | grep ": installed" && n start nginx && serves 20090'
  yes "ports that need no help: the old ones are free again" 'low 18090 18091; again; n restart nginx; [ "$(tasks)" = "ports off" ] && serves 18090'
  yes "after that nothing is asked" 'again; n restart nginx; [ ! -e "$T/tasks" ] && serves 18090'
  yes "a no before a restart: nothing was stopped" 'low 90 91; for w in nginx all; do again; touch "$T/says-no"; ! n restart $w > "$T/said"; R=$?; rm "$T/says-no"; cat "$T/said"; [ $R = 0 ] && [ "$(wc -l < "$T/no" | tr -d " ")" = 1 ] && grep "nothing was stopped" "$T/said" && serves 18090 || exit 1; done'
  n stop all >/dev/null; n stop dnsmasq >/dev/null
fi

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
  # A PHP without a settings folder of Homebrew's: it has only what BHServe's own folder loads, and can't load intl.
  cat > "$T/a-php" <<'S'
#!/bin/bash
case "$*" in *-v*) echo "PHP 8.1.34 (cli)"; exit ;; *-m*) ;; *) exit ;; esac
printf '[PHP Modules]\nCore\ncurl\nmbstring\n'; d="${PHP_INI_SCAN_DIR%:}"
if grep -qs '^extension=".*/intl.so"' "$d"/*.ini; then echo "PHP Warning:  PHP Startup: Unable to load dynamic library 'intl.so' (no ICU) in Unknown on line 0"; fi
if grep -qs '^zend_extension=".*/opcache.so"' "$d"/*.ini; then echo "Zend OPcache"; fi
S
  chmod +x "$T/a-php"
  yes "an update gives PHP what it lacks, and says what it can't" 'D="$H/php/conf.d/8.1"; n install php@8.1 > /dev/null; rm -f "$D"/10-*.ini; echo "; mine" > "$D/10-opcache.ini"; n update php@8.1 > "$T/said"; cat "$T/said"; ls "$D"; grep "; mine" "$D/10-opcache.ini" && grep "php@8.1 has opcache now" "$T/said" && grep "!.*can.t load intl: .*no ICU" "$T/said" && grep "^zend_extension=.*/lib/php/20210902/opcache.so" "$D/10-opcache.ini" && [ ! -e "$D/10-intl.ini" ]'
  yes "what it has is not added again" 'n update php@8.1 > "$T/said"; cat "$T/said"; ! grep "has opcache now" "$T/said"'
  rm "$T/a-php"
  yes "one that does not stop is not removed" 'n start mailpit; touch "$T/fails-mailpit"; fresh; ! n uninstall mailpit > "$T/said"; R=$?; rm "$T/fails-mailpit"; cat "$T/said"; [ $R = 0 ] && ! grep "^uninstall" "$T/asked" && [ -e "$P/bin/mailpit" ]'
  yes "removed: stopped first" 'n start mailpit; fresh; n uninstall mailpit | grep "mailpit uninstalled" && [ "$(sed -n 1p "$T/asked")" = "services stop mailpit" ] && ! runs mailpit && [ ! -e "$P/bin/mailpit" ]'
fi
# ── the administrator (Linux) ──
if [ $MAC = no ]; then
  low() { echo "$1" > "$P/system/proc/sys/net/ipv4/ip_unprivileged_port_start"; }
  before() { n stop all >/dev/null; rm -f "$P/system/etc/sysctl.d/60-bhserve.conf" "$T/no-ports" "$T/says-no"; touch "$T/no-rule"; low 20000; again; }
  yes "nothing so far needed a question" '! cat "$T/tasks"'
  before
  yes "the first start asks once and sets it up" 'n start all > "$T/said"; R=$?; cat "$T/said"; tasks; [ $R = 0 ] && [ "$(tasks)" = "ports on" ] && runs mariadb && [ "$(get)" = "php says 42" ]'
  yes "nginx runs as the user, and nothing is asked any more" 'again; n restart all; [ "$(stat -c %u "/proc/$(cat "$H/run/nginx.pid")")" = "$(id -u)" ] && [ ! -e "$T/tasks" ]'
  yes "a no before a restart: nothing was stopped" 'n start all; A="$(cat "$H/run/nginx.pid")"; rm -f "$P/system/etc/sysctl.d/60-bhserve.conf"; touch "$T/no-rule"; low 20000; for w in nginx all; do again; touch "$T/says-no"; ! n restart $w > "$T/said"; R=$?; rm "$T/says-no"; cat "$T/said"; [ $R = 0 ] && [ "$(wc -l < "$T/no")" = 1 ] && grep "nothing was stopped" "$T/said" && [ "$(cat "$H/run/nginx.pid")" = "$A" ] && [ "$(get)" = "php says 42" ] || exit 1; done'
  before
  yes "somebody who says no is asked once" 'touch "$T/says-no"; ! n start all > "$T/said"; R=$?; cat "$T/said"; [ $R = 0 ] && [ "$(wc -l < "$T/no")" = 1 ] && grep "not started" "$T/said"'
  yes "the next command asks again" 'rm "$T/no"; ! n start mariadb && [ "$(wc -l < "$T/no")" = 1 ]'
  before; touch "$T/no-ports"
  yes "a system that keeps its ports: nginx starts through the administrator" 'n start all; tasks; [ "$(tasks)" = "ports on
web start" ] && runs mariadb'
  yes "and it is not tried again" 'again; n start nginx; [ "$(tasks)" = "web start" ]'
  low 80; n stop nginx; n start nginx; low 20000
  yes "restart all where nginx was not chosen: it is not brought back" 'cp "$H/config/enabled" "$T/enabled"; n disable nginx; again; n restart all; tasks; R=0; ! grep web "$T/tasks" 2>/dev/null || R=1; ! kill -0 "$(cat "$H/run/nginx.pid")" 2>/dev/null || R=1; cp "$T/enabled" "$H/config/enabled"; low 80; n start nginx; low 20000; [ $R = 0 ]'
  yes "a restart there: asked before anything stops, and the administrator changes the one for the other" 'again; A="$(cat "$H/run/nginx.pid")"; n restart nginx > "$T/said"; R=$?; cat "$T/said"; tasks; [ $R = 0 ] && [ "$(tasks)" = "web start" ] && [ "$(cat "$H/run/nginx.pid")" = "$A" ] && kill -0 "$A"'
  yes "a no there: it runs on" 'again; A="$(cat "$H/run/nginx.pid")"; touch "$T/says-no"; ! n restart all > "$T/said"; R=$?; rm "$T/says-no"; cat "$T/said"; [ $R = 0 ] && grep "nothing was stopped" "$T/said" && kill -0 "$A" && [ "$(get)" = "php says 42" ]'
  before; low 1024
  yes "a stop asks for all services at once" 'echo mariadb >> "$T/running"; echo '"$REDIS"' >> "$T/running"; n stop all; tasks; [ "$(tasks)" = "service stop mariadb + service stop redis" ] && [ ! -s "$T/running" ]'
  yes "one that fails there is told" 'again; touch "$T/fails-mariadb"; echo mariadb > "$T/running"; ! n stop mariadb > "$T/said"; R=$?; rm "$T/fails-mariadb"; : > "$T/running"; cat "$T/said"; [ $R = 0 ] && grep "journalctl -u mariadb" "$T/said"'
  rm -f "$T/no-rule"; again
  yes "names: only when they changed" 'n _test names && [ "$(tasks)" = "names shop.test" ] && again && n _test names && [ ! -e "$T/tasks" ]'
  yes "a new site is served at once" 'n start php$V; n start nginx; again; sed "s/shop.test/blog.test www.blog.test/" "$H/nginx/sites/shop.conf" > "$H/nginx/sites/blog.conf"; n _test web && [ "$(tasks)" = "names blog.test shop.test www.blog.test" ] && [ "$(curl -s -m 5 -H "Host: www.blog.test" http://127.0.0.1:18090/)" = "php says 42" ]; R=$?; rm "$H/nginx/sites/blog.conf"; n _test web; [ $R = 0 ]'
  yes "names that nobody wrote are told, the site stays" 'touch "$T/says-no"; sed -i "s/shop.test/shop.test new.test/" "$H/nginx/sites/shop.conf"; ! n _test web > "$T/said"; R=$?; rm "$T/says-no"; cat "$T/said"; [ $R = 0 ] && grep "won.t open yet" "$T/said" && [ "$(curl -s -m 5 -H "Host: new.test" http://127.0.0.1:18090/)" = "php says 42" ]'
  yes "no site left, no name left" 'again; mv "$H/nginx/sites/shop.conf" "$T/shop.conf"; n _test names; mv "$T/shop.conf" "$H/nginx/sites/"; [ "$(tasks)" = "names" ] && ! grep test "$P/system/etc/hosts"'
  yes "a site that can't be read: no list is made without it" 'again; chmod 000 "$H/nginx/sites/shop.conf"; ! n _test names > "$T/said"; R=$?; chmod 644 "$H/nginx/sites/shop.conf"; cat "$T/said"; [ $R = 0 ] && grep "shop can.t be read" "$T/said" && [ ! -e "$T/tasks" ]'
  put usr/local/lsws/bin/lswsctrl; sed "s/shop.test/ls.test/; s/server=nginx/server=ols/" "$H/nginx/sites/shop.conf" > "$H/nginx/sites/ls.conf"
  if [ "$(id -u)" != 0 ]; then yes "and none from a folder that shows only its names" 'again; chmod 444 "$H/nginx/sites"; ! n _test names > "$T/said"; R=$?; chmod 755 "$H/nginx/sites"; cat "$T/said"; [ $R = 0 ] && [ ! -e "$T/tasks" ]'; fi
  yes "OpenLiteSpeed gets the list of its sites" 'again; n _test ols; tasks; [ "$(tasks)" = "ols sites ls ls.test,new.test $W/shop $V" ]'
  yes "and none, when one of the sites can't be read" 'again; chmod 000 "$H/nginx/sites/shop.conf"; ! n _test ols > "$T/said"; R=$?; chmod 644 "$H/nginx/sites/shop.conf"; cat "$T/said"; [ $R = 0 ] && grep "left as it is" "$T/said" && [ ! -e "$T/tasks" ]'
  yes "start all says that it did not start" 'touch "$T/fails-ols"; ! n start all > "$T/said"; R=$?; rm "$T/fails-ols"; cat "$T/said"; [ $R = 0 ] && grep "not started: openlitespeed" "$T/said"'
  yes "the last of its sites can be taken from it" 'rm "$H/nginx/sites/ls.conf"; again; n start ols; tasks; [ "$(tasks)" = "ols sites + service start openlitespeed" ]'
  rm -rf "$P/usr/local/lsws"; again; touch "$T/no-fnm"
  yes "several packages, one question" '! n install mailpit nothing fnm redis > "$T/said"; R=$?; cat "$T/said"; tasks; [ $R = 0 ] && [ "$(tasks)" = "package install mailpit + package install fnm" ] && grep "unknown service: nothing" "$T/said" && grep "redis already installed" "$T/said" && ! grep "@@task" "$T/said"'
  rm "$T/no-fnm"; again
  yes "an update starts a running Mailpit again" 'n start mailpit; again; n update mailpit; tasks; [ "$(tasks)" = "package update mailpit + service restart mailpit" ]'
  yes "one that is not there can not be updated" 'again; ! n update httpd > "$T/said"; R=$?; cat "$T/said"; [ $R = 0 ] && grep "httpd not installed" "$T/said" && [ ! -e "$T/tasks" ]'
  yes "removed" 'again; n uninstall mailpit && [ "$(tasks)" = "package remove mailpit" ] && [ ! -e "$P/usr/local/bin/mailpit" ]'
  yes "all PHP versions are listed" 'n php status > "$T/said"; cat "$T/said"; grep "php@$V .*PHP $V .*ionCube: no" "$T/said"'
  yes "words of the setup are checked first" 'again; ! n bootstrap --db oracle && [ ! -e "$T/tasks" ]'
  yes "a no at the setup ends it" 'touch "$T/says-no"; ! n bootstrap --php "php@$V" --db none --tools "" --no-boot > "$T/said"; R=$?; rm "$T/says-no"; cat "$T/said"; [ $R = 0 ] && [ "$(wc -l < "$T/no")" = 1 ] && ! grep "@@step" "$H/logs/setup.log"'
  yes "a no with an old log that can't be deleted: nothing of it counts" 'echo "@@step php ok" > "$H/logs/setup.log"; chmod 555 "$H/logs"; again; touch "$T/says-no"; ! n bootstrap --php "php@$V" --db none --tools "" --no-boot; R=$?; rm "$T/says-no"; chmod 755 "$H/logs"; cat "$H/logs/setup.log"; [ $R = 0 ] && ! grep "@@step" "$H/logs/setup.log"'
  yes "a setup that breaks off: what was not done is not called done" 'again; touch "$T/breaks-off"; ! n bootstrap --php "php@$V" --db none --tools "" --no-boot > "$T/said"; R=$?; rm "$T/breaks-off"; cat "$T/said" "$H/logs/setup.log"; [ $R = 0 ] && grep "^@@setup " "$H/logs/setup.log" && grep "@@step php fail" "$H/logs/setup.log" && grep "@@step https fail" "$H/logs/setup.log" && ! grep "@@step php ok" "$H/logs/setup.log"'
  yes "removing the package with damaged settings: what BHServe set up goes" 'C="$H/config/bhserve.json"; cp "$C" "$T/c.json"; echo "{" > "$C"; again; n loginitem disable && n helper uninstall; R=$?; cp "$T/c.json" "$C"; tasks; [ $R = 0 ] && [ "$(tasks)" = "boot off
ports off" ]'
  yes "everything, where MySQL is: MariaDB does not take its place" 'printf "#!/bin/bash\necho \"mysql-server-8.0 install ok installed\"\n" > "$P/fake/dpkg-query"; again; n install all >/dev/null; tasks | tee "$T/said"; grep "package install nginx\|package install httpd" "$T/said" && ! grep "mariadb\|mysql" "$T/said"'
  n stop all >/dev/null
fi
yes "damaged settings: nothing is started, and it says why" 'C="$H/config/bhserve.json"; cp "$C" "$T/c.json"; echo "{" > "$C"; ! n start nginx > "$T/said"; R=$?; cp "$T/c.json" "$C"; [ $R = 0 ] && grep "bhserve.json is damaged" "$T/said"'
yes "more words than it knows: it says how it is written" '! n start nginx extra > "$T/said" && grep "usage: bhserve start" "$T/said"'
yes "a word it does not know: the list" '! n nonsense > "$T/said" && grep "not a command" "$T/said" && grep "bhserve site add" "$T/said"'
exit $FAIL
