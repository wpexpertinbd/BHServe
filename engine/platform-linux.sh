# shellcheck shell=bash
# BHServe on Linux (Ubuntu/Debian: apt + systemd). Sourced by ./bhserve just before it looks at the command.
#
# This script runs as the user, always. Starting, stopping, installing and everything that needs the administrator belong
# to the new engine beside it (crates/bhserve-core, linux.rs), which asks for one of the few tasks of `bhserve-admin`.
# Here is only what the shared script has to know about this system.
#
# On Linux BREW_PREFIX is empty, so that "$BREW_PREFIX/<program>" is the real "/usr/…" path.

BREW_PREFIX=""
BREW="linux"   # not empty: "is Homebrew there?" is no question here
export PATH="/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:${PATH}"

# Without the new engine nothing works here. It answers 64 to a word it does not know.
bh_code=0; "$bh_new" _ >/dev/null 2>&1 || bh_code=$?
[ "$bh_code" = 64 ] || die "BHServe is not complete ($bh_new does not run) — install it again"
# It did not take these: something is wrong with the words behind them.
case "${1:-}" in
  start|stop|restart|enable|disable|install|update|uninstall|helper|loginitem|dns|bootstrap|self-update|self_update|selfupdate|api|status)
    no "bhserve $* — not a command"; usage; exit 1 ;;
  php) case "${2:-}" in mongodb) ;; *) die "usage: bhserve php {ioncube [version|all]|mongodb [version|all]|status|ini {path|reload} <ver>}" ;; esac ;;
esac
bh_engine(){ BHSERVE_HOME="$BH_HOME" "$bh_new" "$@" </dev/null; }

# ── what there is ────────────────────────────────────────────────────────────
# The PostgreSQL version of this computer: the installed one, else the one its Ubuntu/Debian has
# (16 on 24.04, 18 on 26.04 — a fixed 16 could not be installed there).
_pg_ver(){
  local d; for d in /usr/lib/postgresql/*/bin/postgres; do [ -x "$d" ] && { d="${d#/usr/lib/postgresql/}"; echo "${d%%/*}"; }; done | sort -rn | head -1 | grep . && return 0
  case "$(. /etc/os-release 2>/dev/null; echo "${ID:-}${VERSION_ID:-}")" in   # known ones without the slower apt question
    ubuntu22.04) echo 14; return ;; ubuntu24.04) echo 16; return ;; ubuntu26.04) echo 18; return ;;
    debian12) echo 15; return ;; debian13) echo 17; return ;; esac
  apt-cache depends postgresql 2>/dev/null | sed -n 's/.*Depends: postgresql-\([0-9][0-9]*\)$/\1/p' | head -1 | grep . || echo 16
}
_PG_VER="$(_pg_ver)"
# key | package | program (without the first slash) | role. No "php" alone: every PHP has its version here.
services() {
  sed "s/@PG@/$_PG_VER/g" <<'EOF'
php@8.6|php8.6-fpm|usr/sbin/php-fpm8.6|php
php@8.5|php8.5-fpm|usr/sbin/php-fpm8.5|php
php@8.4|php8.4-fpm|usr/sbin/php-fpm8.4|php
php@8.3|php8.3-fpm|usr/sbin/php-fpm8.3|php
php@8.2|php8.2-fpm|usr/sbin/php-fpm8.2|php
php@8.1|php8.1-fpm|usr/sbin/php-fpm8.1|php
php@8.0|php8.0-fpm|usr/sbin/php-fpm8.0|php
php@7.4|php7.4-fpm|usr/sbin/php-fpm7.4|php
nginx|nginx|usr/sbin/nginx|web
httpd|apache2|usr/sbin/apache2|web
openlitespeed|openlitespeed|usr/local/lsws/bin/lswsctrl|web
mariadb|mariadb-server|usr/sbin/mariadbd|db
mysql|mysql-server|usr/sbin/mysqld|db
postgresql@@PG@|postgresql-@PG@|usr/lib/postgresql/@PG@/bin/postgres|db
mongodb|mongodb-org-server|usr/bin/mongod|db
redis|redis-server|usr/bin/redis-server|cache
memcached|memcached|usr/bin/memcached|cache
dnsmasq|dnsmasq|usr/sbin/dnsmasq|dns
mkcert|mkcert|usr/bin/mkcert|tls
mailpit|mailpit|usr/local/bin/mailpit|mail
fnm|fnm|usr/local/bin/fnm|node
python|python3-venv|usr/bin/python3|python
EOF
}
# MariaDB and MySQL both have a /usr/sbin/mysqld, and only one of them can be installed: the package says which.
svc_installed(){
  case "$1" in
    mariadb) dpkg-query -W -f='${Status}\n' mariadb-server  2>/dev/null | grep 'ok installed' >/dev/null ;;
    mysql)   dpkg-query -W -f='${Status}\n' 'mysql-server*' 2>/dev/null | grep 'ok installed' >/dev/null ;;
    # python3 is always there; what sites need is the package that makes virtual environments
    python)  dpkg-query -W -f='${Status}\n' python3-venv    2>/dev/null | grep 'ok installed' >/dev/null ;;
    *)       local p; p="$(svc_probe "$1")"; [ -n "$p" ] && [ -x "$BREW_PREFIX/$p" ] ;;
  esac
}

NGINX_BIN(){ echo /usr/sbin/nginx; }
APACHE_BIN(){ echo /usr/sbin/apache2; }
FNM_BIN(){ local f; for f in /usr/local/bin/fnm /usr/bin/fnm; do [ -x "$f" ] && { echo "$f"; return; }; done; echo /usr/local/bin/fnm; }
php_fpm_bin(){
  local key="$1" v
  if [ "$key" = "php" ]; then v="$(jget default_php 8.5)"; v="${v#php@}"; else v="${key#php@}"; fi
  echo "/usr/sbin/php-fpm$v"
}
# When the chosen default is not installed, the newest that is. A version somebody named stays as it is.
php_key(){
  local v="${1:-}" was_default=0
  case "$v" in ""|default) v="$(jget default_php 8.5)"; was_default=1 ;; esac
  case "$v" in php) echo php; return ;; php@*) v="${v#php@}" ;; esac
  if [ "$was_default" = 1 ] && [ ! -x "/usr/sbin/php-fpm$v" ]; then
    local nf; nf="$(ls /usr/sbin/php-fpm* 2>/dev/null | grep -oE '[0-9]+\.[0-9]+' | sort -rV | head -1)"
    [ -n "$nf" ] && v="$nf"
  fi
  echo "php@$v"
}

# ── starting and stopping: the new engine's ──────────────────────────────────
brew_svc(){ bh_engine "$1" "$2"; }   # start|stop|restart, key
brew(){ if [ "${1:-}" = services ]; then bh_engine "$2" "$3"; fi; }
brew_svc_running(){
  local unit
  case "$1" in postgresql*) unit=postgresql ;; mongodb*) unit=mongod ;; redis*) unit=redis-server ;; *) unit="${1%-server}" ;; esac
  systemctl is-active --quiet "$unit"
}
nginx_start(){ bh_engine start nginx; }
nginx_restart(){ bh_engine restart nginx; }
apache_start(){ bh_engine start httpd; }
fpm_start(){ bh_engine start "$1"; }
fpm_stop(){ bh_engine stop "$1"; }
# The names in /etc/hosts follow the sites; then nginx reads its files again, or starts.
hosts_sync_all(){ bh_engine _step names; }
nginx_reload(){ bh_engine _step web; }
_bh_later=""   # set while OpenLiteSpeed has to know a site before nginx sends visitors there
_bh_go_on=""   # set while a site is added: a name that could not be set up must not keep it from its database and HTTPS
_bh_web_failed=0
maybe_reload_nginx(){
  if [ -n "$_bh_later" ]; then return 0; fi
  if bh_engine _step web; then _bh_web_failed=0; return 0; fi
  _bh_web_failed=1; [ -n "$_bh_go_on" ]
}

# ── databases ────────────────────────────────────────────────────────────────
MYSQL_CLI(){ local c; for c in /usr/bin/mariadb /usr/bin/mysql; do [ -x "$c" ] && { echo "$c"; return; }; done; echo /usr/bin/mariadb; }
PSQL_CLI(){ echo /usr/bin/psql; }
PG_BIN(){ echo "/usr/lib/postgresql/$(_pg_ver)/bin/$1"; }
db_default_socket(){ echo /run/mysqld/mysqld.sock; }
adminer_pg_login(){ printf "'user' => '%s', 'server' => ':/var/run/postgresql', 'probe' => 'unix:///var/run/postgresql/.s.PGSQL.5432'" "$USER_NAME"; }
# A MariaDB that BHServe did not install may know only the system's root. In a terminal sudo can ask for the password.
BH_DB_SUDO=""
if [ "$EUID" != 0 ] && [ "${BHSERVE_GUI:-}" != 1 ] && [ -t 2 ]; then BH_DB_SUDO=sudo; fi
bh_db_more=(--sudo "$BH_DB_SUDO")
db_ready_rootblank(){
  local key i rc=0
  if svc_installed mariadb; then key=mariadb; elif svc_installed mysql; then key=mysql; else return 1; fi
  brew_svc_running "$key" || brew_svc start "$key" >/dev/null 2>&1 || true
  for i in $(seq 1 15); do
    if mysql_run -e "SELECT 1" >/dev/null 2>&1 || { [ -n "$BH_DB_SUDO" ] && brew_svc_running "$key"; }; then bh_db root-ready || rc=$?; [ "$rc" != 1 ]; return; fi
    sleep 1
  done
  warn "$key lets only the system's administrator in as root — give it a password once, in a terminal: bhserve db root-passwd --password <password>"
  return 1
}
# phpMyAdmin, Adminer and WordPress need PHP's mysqli. The version stays the one that was asked for.
db_ext_ensure(){
  local key b; key="$(php_key "${1:-default}")"; b="$(php_fpm_bin "$key")"
  if [ -x "$b" ] && ! "$b" -m 2>/dev/null | grep -i '^mysqli$' >/dev/null; then
    { bh_engine _admin package install "php-mysql@${key#php@}" && if fpm_running "$key"; then bh_engine restart "$key"; fi; } >&2 \
      || warn "$key can't open MySQL databases yet: phpMyAdmin, Adminer and WordPress need its extension mysqli" >&2
  fi
  printf '%s\n' "$key"
}
php_cli(){ command -v "php${1#php@}" || echo /nonexistent; }
php_confd(){ echo /etc/bhserve/none; }   # apt switches the extension on, there is no folder of our own
mongo_conf(){ echo /etc/mongod.conf; }
mongo_ext_loaded(){ local b; b="$(php_fpm_bin "$1")"; [ -x "$b" ] && "$b" -m 2>/dev/null | grep -ix mongodb >/dev/null; }
mongo_ext_add(){ bh_engine _admin package install "php-mongodb@${1#php@}"; }

# ── Mailpit and tunnels ──────────────────────────────────────────────────────
mailpit_platform_setup(){ [ -f /etc/systemd/system/mailpit.service ] || bh_engine _admin package install mailpit; }
cloudflared_bin(){ echo "$BH_HOME/bin/cloudflared"; }
# In the user's own folder, so that the first tunnel needs no administrator.
cloudflared_install(){
  local arch url bin tmp
  case "$(uname -m)" in aarch64|arm64) arch=arm64 ;; armv7*|armhf|arm) arch=arm ;; *) arch=amd64 ;; esac
  url="https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-linux-$arch"
  bin="$(cloudflared_bin)"; tmp="$(mktemp)"
  hdr "Installing cloudflared  (linux-$arch)"
  mkdir -p "$(dirname "$bin")"
  if curl --proto =https --proto-redir =https -fsSL "$url" -o "$tmp" && [ -s "$tmp" ]; then
    install -m 0755 "$tmp" "$bin"; rm -f "$tmp"
    cloudflared_installed && { ok "cloudflared installed ($bin)"; return 0; } || { no "cloudflared install failed"; return 1; }
  fi
  rm -f "$tmp"; no "cloudflared download failed (network blocked?)"; return 1
}

# ── HTTPS ────────────────────────────────────────────────────────────────────
# This computer and its browsers have to believe our certificates: looked at whenever a certificate is made, because a
# browser can be new since last time.
_bh_untrusted=0
_bh_trust(){
  bh_engine _step trust || _bh_untrusted=1
  # mkcert would ask for the administrator by itself, in its own way.
  [ -f "$HOME/.local/share/mkcert/rootCA.pem" ] || die "HTTPS needs the administrator's approval once — try again"
}
eval "$(declare -f cmd_secure | sed '1s/^cmd_secure/_bh_shared_cmd_secure/')"
cmd_secure(){
  if [ $# -ge 1 ] && svc_installed mkcert; then _bh_trust; fi
  _bh_shared_cmd_secure "$@"
  [ "$_bh_untrusted" = 0 ] || die "https://$1 works, but this computer does not trust its certificate yet, so browsers will warn — approve the question and try again: bhserve secure $1"
}
eval "$(declare -f site_autosecure | sed '1s/^site_autosecure/_bh_shared_site_autosecure/')"
site_autosecure(){
  if svc_installed mkcert; then
    ( _bh_trust; exit "$_bh_untrusted" ) >/dev/null || _bh_untrusted=1
  fi
  _bh_shared_site_autosecure "$@"
}

# ── OpenLiteSpeed: a third server for sites, only here ───────────────────────
# nginx stays in front (names, HTTPS) and passes these sites on to it (127.0.0.1:8088). Its own files belong to the
# administrator and are made from the list of our sites.
have_ols_sites(){ grep -lq "server=ols" "$BH_HOME"/nginx/sites/*.conf 2>/dev/null; }
_bh_is_ols(){ local conf; conf="$(vhost_file "$1")"; [ -f "$conf" ] && [ "$(vhost_server "$conf")" = ols ]; }
_ols_apply(){ bh_engine _step ols || { no "OpenLiteSpeed still has its old settings — try again: bhserve start ols"; return 1; }; }
ols_install(){ svc_installed openlitespeed || bh_engine install openlitespeed; }

# A new site begins on nginx (database, HTTPS, first page) and changes over.
eval "$(declare -f site_add | sed '1s/^site_add/_bh_shared_site_add/')"
site_add(){
  local want_ols=0 prev="" a rc=0; local -a out=()
  for a in "$@"; do
    if [ "$prev" = "--server" ] && { [ "$a" = ols ] || [ "$a" = openlitespeed ]; }; then want_ols=1; a=nginx; fi
    out+=("$a"); prev="$a"
  done
  if [ "$want_ols" = 1 ]; then ols_install || die "OpenLiteSpeed install failed"; fi
  _bh_go_on=1
  _bh_shared_site_add ${out[@]+"${out[@]}"}
  _bh_go_on=""; rc="$_bh_web_failed"
  # It tells nginx once more.
  if [ "$want_ols" = 1 ]; then rc=0; ( site_set_server "$1" ols ) || rc=1; fi
  [ "$_bh_untrusted" = 0 ] || die "the site is there, but this computer does not trust its HTTPS certificate yet, so browsers will warn — approve the question and try again: bhserve secure $1.$(jget tld test)"
  return "$rc"
}
# Runs a function on its own: it can end the script, and what follows is done all the same. Its answer is in _bh_rc.
_bh_apart(){
  local was="$-"; set +e
  ( set -e; "$@" ); _bh_rc=$?
  case "$was" in *e*) set -e ;; esac
}
eval "$(declare -f site_set_server | sed '1s/^site_set_server/_bh_shared_site_set_server/')"
site_set_server() {
  [ $# -ge 2 ] || die "usage: bhserve site server <name> <nginx|apache|ols>"
  local was=0 before rc; valid_site_name "$1"
  if _bh_is_ols "$1"; then was=1; fi
  case "$2" in
    ols|openlitespeed)
      [ -f "$(vhost_file "$1")" ] || die "no site '$1'"
      ols_install || die "OpenLiteSpeed install failed"
      before="$(vhost_server "$(vhost_file "$1")")"
      _bh_later=1
      bh_did site server "$1" ols || die "$1 stays as it is"
      if ! _ols_apply; then
        if [ "$before" != ols ] && ( bh_did site server "$1" "$before" ) >/dev/null; then die "$1 stays on $before"; fi
        exit 1
      fi
      _bh_later=""; maybe_reload_nginx ;;
    nginx|apache)
      _bh_apart _bh_shared_site_set_server "$@"; rc="$_bh_rc"
      # The change can be saved although something after it went wrong.
      if [ "$was" = 1 ] && ! _bh_is_ols "$1"; then _ols_apply || rc=1; fi
      return "$rc" ;;
    *) die "server must be nginx, apache or ols" ;;
  esac
}
_bh_site_files(){ { cat "$BH_HOME"/nginx/sites/*.conf 2>/dev/null || true; } | cksum; }   # there can be none
# What else changes such a site: its server has the list of names, folders and PHP versions too.
_bh_ols_follows(){ # function, words of the command, the site's name
  local site="${*: -1}" was=0 rc=0 before
  if _bh_is_ols "$site"; then was=1; fi
  before="$(_bh_site_files)"
  # What it saved counts here too when something after it went wrong. And when nothing was left to save, OpenLiteSpeed may
  # still have the old settings from a time when it could not be told.
  _bh_apart "$1" "${@:2:$#-2}"; rc="$_bh_rc"
  if { [ "$was" = 1 ] || _bh_is_ols "$site"; } && { [ "$rc" = 0 ] || [ "$before" != "$(_bh_site_files)" ]; }; then _ols_apply || rc=1; fi
  return "$rc"
}
for _f in site_set_php site_set_root site_toggle site_subdomain site_rm; do eval "$(declare -f "$_f" | sed "1s/^$_f/_bh_shared_$_f/")"; done; unset _f
site_set_php(){   _bh_ols_follows _bh_shared_site_set_php   "$@" "${1:-}"; }
site_set_root(){  _bh_ols_follows _bh_shared_site_set_root  "$@" "${1:-}"; }
site_toggle(){    _bh_ols_follows _bh_shared_site_toggle    "$@" "${1:-}"; }
site_subdomain(){ if [ "${1:-list}" = list ]; then _bh_shared_site_subdomain "$@"; else _bh_ols_follows _bh_shared_site_subdomain "$@" "${2:-}"; fi; }
site_rm(){
  local a prev="" name=""
  for a in "$@"; do case "$prev:$a" in --expect-*) ;; *:--*) ;; *) name="$a" ;; esac; prev="$a"; done
  _bh_ols_follows _bh_shared_site_rm "$@" "$name"
}
# A new domain ending: the names are in /etc/hosts, and OpenLiteSpeed has its own list of them.
tld_changed(){
  local rc=0
  hosts_sync_all || rc=1
  if have_ols_sites; then _ols_apply || rc=1; fi
  return "$rc"
}
