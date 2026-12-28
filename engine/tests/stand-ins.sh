#!/bin/bash
# Runs one function of the engine ($ENGINE_LIB: the engine without its last part) with stand-ins for databases, servers
# and tools. For engine.sh and compare-files.sh.
T_ARGS=("$@"); set --
. "$ENGINE_LIB"
set -euo pipefail
if [ "$(uname)" = Linux ]; then BREW_PREFIX=""; fi
# stand-ins
mysql_run(){ # databases are files
  local q="$2" n; n="$(sed -n 's/^[^`]*`\([^`]*\)`.*/\1/p' <<<"$q")"
  [ ! -f "$BHSERVE_HOME/dbdown" ] || return 1
  echo "$q" >> "$BHSERVE_HOME/sql.log"; mkdir -p "$BHSERVE_HOME/db"
  case "$q" in "CREATE DATABASE \`"*) [ ! -e "$BHSERVE_HOME/db/$n" ] && : > "$BHSERVE_HOME/db/$n" ;;
    "CREATE DATABASE IF"*) : > "$BHSERVE_HOME/db/$n" ;; USE*) [ -e "$BHSERVE_HOME/db/$n" ] ;; DROP*) rm -f "$BHSERVE_HOME/db/$n" ;; esac; }
db_ready_rootblank(){ [ ! -f "$BHSERVE_HOME/dbdown" ]; }
svc_installed(){ case "$1" in php@*|httpd|nginx|mailpit) return 0 ;; *) return 1 ;; esac; }
render_fpm_pool(){ :; }; fpm_start(){ :; }; apache_start(){ :; }; apache_running(){ return 1; }; apache_reload(){ :; }
nginx_running(){ return 1; }; nginx_start(){ :; }; nginx_restart(){ echo restarted >> "$BHSERVE_HOME/restarts"; }; nginx_reload(){ :; }
maybe_reload_nginx(){ :; }; NGINX_BIN(){ echo "$BHSERVE_HOME/fake-nginx"; }; brew(){ :; }; cmd_cert(){ :; }
node_secure(){ mkdir -p "$BH_HOME/certs"; echo cert > "$BH_HOME/certs/$1.pem"; echo key > "$BH_HOME/certs/$1-key.pem"; }
site_install_wordpress(){ echo "wordpress in $1 with $2"; }   # the real one downloads it
# Nothing in a test may become root or install something, also where sudo needs no password (GitHub).
sudo(){ echo "sudo in a test: $*" >&2; return 1; }; SUDO=sudo; _apt(){ return 1; }; _apt_update_once(){ return 1; }; ols_install(){ return 1; }
if [ "$(uname)" = Linux ]; then hosts_sync_all(){ :; }; _bh_other_user(){ return 1; }; fi
"${T_ARGS[@]}"
