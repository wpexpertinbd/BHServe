# For the tests beside this file: a computer of stand-ins, in the folder .computer of $HOME. Never the real databases,
# servers, packages, names or certificate trust of this one. Only a development build of the engine looks there.
#   use HOME     work in this home folder from now on (H = BHServe's own files, S = the site files, W = the sites)
#   b WORDS...   what the engine answers to them
# "has-mkcert" and "has-mongodb" in BHServe's own folder say what is installed there; fake/ says the rest.
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"
grep -q BHSERVE_TEST_PREFIX "$NEW" 2>/dev/null || { echo "not a development build of the engine: $NEW (cargo build -p bhserve-core)"; exit 1; }
STANDINS="$ROOT/engine/tests/fake"; export BHSERVE_GUI=1
mkdir -p "$T/engine" && cp "$ROOT"/engine/{bhserve,adminer-login.php,mongo-admin.php} "$NEW" "$T/engine/" || exit 1

use() { export HOME="$1" BHSERVE_HOME="$1/.bhserve" BHSERVE_TEST_PREFIX="$1/.computer"; H="$BHSERVE_HOME"; S="$H/nginx/sites"; W="$HOME/BHServe/www"; PC="$BHSERVE_TEST_PREFIX"; }
# is PROGRAM PLACES...: these places of the computer have it
is() { local p; for p in "${@:2}"; do mkdir -p "$PC/${p%/*}"; ln -sf "$STANDINS/$1" "$PC/$p"; done; }
new_computer() {
  local v
  is computer fake/{sudo,launchctl,systemctl,dpkg-query,bhserve-admin,security,pkill,certutil} system/usr/bin/certutil
  mkdir -p "$PC/system/tmp" "$PC/system/ports" "$PC/system/etc/sysctl.d" "$PC/system/proc/sys/net/ipv4"; : > "$PC/system/ports/80"; : > "$PC/system/tmp/mysql.sock"
  if [ "$(uname)" = Darwin ]; then
    is computer bin/{brew,nginx,httpd,mailpit}; is mysql bin/mysql opt/mariadb/bin/mariadb; is psql opt/postgresql@17/bin/psql; is createdb opt/postgresql@17/bin/createdb; is dropdb opt/postgresql@17/bin/dropdb
    for v in php php@8.5 php@8.4 php@8.3 php@7.4; do is computer "opt/$v/bin/php" "opt/$v/sbin/php-fpm"; done
  else
    is computer usr/sbin/{nginx,apache2} usr/local/bin/mailpit usr/local/lsws/bin/lswsctrl; is mysql usr/bin/mariadb; is psql usr/bin/psql; is createdb usr/lib/postgresql/17/bin/createdb; is dropdb usr/lib/postgresql/17/bin/dropdb
    for v in 8.5 8.4 8.3 7.4; do is computer "usr/bin/php$v" "usr/sbin/php-fpm$v"; done
    # Set up already: nginx may use its ports.
    echo 80 > "$PC/system/proc/sys/net/ipv4/ip_unprivileged_port_start"; echo "# bhserve-user-uid=$(id -u)" > "$PC/system/etc/sysctl.d/60-bhserve.conf"
    : > "$PC/system/etc/hosts"; mkdir -p "$PC/system/etc/systemd/system"; : > "$PC/system/etc/systemd/system/mailpit.service"
  fi
}
b() {
  [ -d "$PC" ] || new_computer
  if [ -e "$H/has-mkcert" ]; then is mkcert bin/mkcert usr/bin/mkcert; else rm -f "$PC/bin/mkcert" "$PC/usr/bin/mkcert"; fi
  rm -f "$PC/opt/mongodb-community/bin/mongod" "$PC/usr/bin/mongod" "$PC/system/ports/27017"
  if [ -e "$H/has-mongodb" ]; then is computer opt/mongodb-community/bin/mongod usr/bin/mongod; [ -e "$H/mongodb-off" ] || : > "$PC/system/ports/27017"; fi
  "$T/engine/bhserve-engine" "$@" </dev/null 2>&1
}
tasks() { cat "$H/tasks" 2>/dev/null; }
# The PHP of this very computer takes the place of its stand-in (KEY: which one, L: its number), and with "real web" its
# nginx and Apache too. NGINX, APACHE, KEY: empty where there is none.
real() {
  local b v at; [ -d "$PC" ] || new_computer
  at() { if [ -x "$1" ]; then ln -sfn "$1" "$PC/$2"; else rm -f "$PC/$2"; return 1; fi; }
  mkdir -p "$PC/etc"; KEY=""; NGINX=""; APACHE=""; b="$(command -v brew || echo /opt/homebrew/bin/brew)"; b="${b%/bin/brew}"
  if [ "${1:-}" != web ]; then :
  elif [ "$(uname)" = Darwin ]; then
    ln -sfn "$b/etc/nginx" "$PC/etc/nginx"
    at "$b/bin/nginx" bin/nginx && NGINX="$PC/bin/nginx"; at "$b/opt/httpd/bin/httpd" bin/httpd && APACHE="$PC/bin/httpd"; mkdir -p "$PC/opt/httpd"; ln -sfn "$b/opt/httpd/lib" "$PC/opt/httpd/lib"; ln -sfn "$b/etc/httpd" "$PC/etc/httpd"
  else
    ln -sfn /etc/nginx "$PC/etc/nginx"; ln -sfn /etc/apache2 "$PC/etc/apache2"; mkdir -p "$PC/usr/lib"; ln -sfn /usr/lib/apache2 "$PC/usr/lib/apache2"
    at /usr/sbin/nginx usr/sbin/nginx && NGINX="$PC/usr/sbin/nginx"; at /usr/sbin/apache2 usr/sbin/apache2 && APACHE="$PC/usr/sbin/apache2"
  fi
  for v in 8.5 8.4 8.3; do
    if [ "$(uname)" = Darwin ]; then at "$b/opt/php@$v/sbin/php-fpm" "opt/php@$v/sbin/php-fpm" || { rm -rf "$PC/opt/php@$v"; continue; }; else at "/usr/sbin/php-fpm$v" "usr/sbin/php-fpm$v" || continue; fi
    KEY="${KEY:-php@$v}"
  done
  L="${KEY#php@}"
}
