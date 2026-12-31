#!/bin/bash
# Runs one function of the last engine that was a shell script ($ENGINE_LIB: it without its last part), with stand-ins for
# databases, servers and tools. For old-engine.sh.
T_ARGS=("$@"); set --
. "$ENGINE_LIB"
set -euo pipefail
# The same computer of stand-ins that today's engine sees (world.sh).
BREW_PREFIX="$HOME/.computer"; PORTS_RULES="$BREW_PREFIX/system/etc/pf.anchors/com.biswashost.bhserve"; PORTS_DAEMON="$BREW_PREFIX/system/Library/LaunchDaemons/com.biswashost.bhserve.ports.plist"
# stand-ins
# databases are files: see fake/mysql. The real ones of this computer are never reached.
_fake="$(cd "$(dirname "$0")/fake" && pwd)"
MYSQL_CLI(){ echo "$_fake/mysql"; }; PSQL_CLI(){ echo "$_fake/psql"; }; PG_BIN(){ echo "$_fake/$1"; }
eval "real_$(declare -f db_ready_rootblank)"
eval "real_$(declare -f site_install_wordpress)"
eval "real_$(declare -f node_secure)"
db_ready_rootblank(){ [ ! -f "$BHSERVE_HOME/dbdown" ]; }
MKCERT(){ echo "$_fake/mkcert"; }
svc_installed(){ case "$1" in mkcert) [ -f "$BHSERVE_HOME/has-mkcert" ] ;; php@*|httpd|nginx|mailpit) return 0 ;; mongodb) [ -f "$BHSERVE_HOME/has-mongodb" ] ;; *) return 1 ;; esac; }
render_fpm_pool(){ :; }; fpm_start(){ :; }; apache_start(){ :; }; apache_running(){ return 1; }; apache_reload(){ :; }
nginx_running(){ return 1; }; nginx_start(){ :; }; nginx_restart(){ echo restarted >> "$BHSERVE_HOME/restarts"; }; nginx_reload(){ :; }
maybe_reload_nginx(){ :; }; NGINX_BIN(){ echo "$BHSERVE_HOME/fake-nginx"; }; brew(){ :; }; cmd_cert(){ :; }
mac_ca_trust(){ :; }; _bh_trust(){ :; }; _bh_ca_trust(){ :; }   # never the trust of this computer
node_secure(){ :; }
site_install_wordpress(){ echo "wordpress in $1 with $2"; }   # the real one downloads it: downloads.sh
# Nothing in a test may become root or install something, also where sudo needs no password (GitHub).
sudo(){ echo "sudo in a test: $*" >&2; return 1; }; ols_install(){ return 1; }
if [ "$(uname)" = Linux ]; then hosts_sync_all(){ :; }; bh_engine(){ echo "$*" >> "$BHSERVE_HOME/engine.log"; }; fi
PATH="${T_BIN:+$T_BIN:}$PATH"   # a test's own curl; the engine sets PATH itself on Linux
"${T_ARGS[@]}"
