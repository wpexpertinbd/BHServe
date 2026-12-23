#!/bin/bash
# Tests of the engine's own logic in a scratch folder: no services, no admin rights, nothing outside it.
#   engine/tests/engine.sh        (macOS and Linux)
# The engine is loaded without its last part (the command line); databases, servers and tools are stand-ins.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)"; T="$(cd "$T" && pwd -P)"; trap 'rm -rf "${T:?}"' EXIT
export HOME="$T/home" BHSERVE_HOME="$T/home/.bhserve" BHSERVE_GUI=1
W="$HOME/BHServe/www"; mkdir -p "$W" "$T/engine"
cp "$ROOT"/engine/platform-linux.sh "$T/engine/"
sed '/^case "${1:-doctor}" in$/,$d' "${ENGINE:-$ROOT/engine/bhserve}" > "$T/engine/lib.sh"
FAIL=0
yes(){ if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1   [$2]"; FAIL=1; fi; }

cat > "$T/run.sh" <<'RUN'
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
if [ "$(uname)" = Linux ]; then hosts_sync_all(){ :; }; _bh_other_user(){ return 1; }; fi
"${T_ARGS[@]}"
RUN
export ENGINE_LIB="$T/engine/lib.sh"
b(){ /bin/bash "$T/run.sh" "$@" </dev/null; }
j(){ python3 -c 'import json,sys; d=json.load(sys.stdin); print(eval(sys.argv[1]))' "$1"; }
plan(){ b cmd_site plan "$1" --json | j "$2"; }
S="$BHSERVE_HOME/nginx/sites"

b cmd_init >/dev/null
# ── settings ──
b cmd_config set http_port 08088 >/dev/null; b cmd_config set https_port 8443 >/dev/null
yes "a port with a leading zero is saved as a number" 'python3 -c "import json;assert json.load(open(\"$BHSERVE_HOME/config/bhserve.json\"))[\"http_port\"]==8088"'
sed -i.bak 's/8088/08088/' "$BHSERVE_HOME/config/bhserve.json"; rm -f "$BHSERVE_HOME/config/bhserve.json.bak"
yes "an old saved zero no longer breaks the port" '[ "$(b jget http_port)" = 8088 ]'
yes "0 is refused" '! b cmd_config set http_port 0 >/dev/null'
yes "65536 is refused" '! b cmd_config set http_port 65536 >/dev/null'
b cmd_config set http_port 8088 >/dev/null
b enable_svc nginx; for k in $(cat "$(b ENABLED_FILE)"); do b disable_svc "$k"; done
yes "the last auto-start entry can be switched off" '[ ! -s "$(b ENABLED_FILE)" ]'

# ── sites of every kind keep what they are ──
P="--php 8.4"
b cmd_site add shop $P --type php --server nginx >/dev/null
b cmd_site add ap $P --type php --server apache >/dev/null
b cmd_site add off $P --type php --server apache >/dev/null
mkdir -p "$W/fe dir" "$W/be"
b cmd_nodesite add app --fe-dir "$W/fe dir" --fe-cmd 'node "My App.js" \x' --fe-port 3000 --be-dir "$W/be" --be-cmd "php artisan" --be-port 4000 --api-paths "api|storage" >/dev/null
b cmd_pysite add py --dir "$W/py" --port 5000 --venv no >/dev/null
b render_nginx_proxy_site mailpit mailpit.test 8025 >/dev/null
b cmd_site subdomain add ap www >/dev/null; b cmd_site subdomain add app api >/dev/null
yes "Apache knows the subdomain" 'grep -q "ServerAlias www.ap.test" "$BHSERVE_HOME/apache/sites/ap.conf"'
b cmd_site disable off >/dev/null
b cmd_config set http_port 8089 >/dev/null
yes "every site has the new port" '[ "$(cat "$S"/* | grep -c "listen 127.0.0.1:[0-9]*8089;")" = 6 ]'
yes "Node keeps both programs" 'grep -q "127.0.0.1:3000" "$S/app.conf" && grep -q "127.0.0.1:4000" "$S/app.conf" && grep -q "server=node" "$S/app.conf"'
yes "Node keeps its routes and subdomain" 'grep -q "(api|storage)" "$S/app.conf" && grep -q "api.app.test" "$S/app.conf"'
yes "Python stays Python" 'grep -q "server=python" "$S/py.conf" && grep -q "127.0.0.1:5000" "$S/py.conf"'
yes "Apache keeps PHP version and folder" 'grep -q "php=php@8.4 server=apache" "$S/ap.conf" && grep -q "root \"$W/ap\"" "$S/ap.conf"'
yes "a switched-off site stays off, with the new port" '[ ! -f "$S/off.conf" ] && grep -q 8089 "$S/off.conf.disabled"'
yes "Mailpit stays Mailpit" 'grep -q "127.0.0.1:8025" "$S/mailpit.conf"'
yes "PHP behind Apache is started too" '[ "$(b site_php_keys)" = "php@8.4" ]'
# what 2.0.2 made of them
b render_nginx_proxy_site ap ap.test 8080 >/dev/null; b render_nginx_proxy_site app app.test 4000 >/dev/null
b cmd_config set http_port 8088 >/dev/null
yes "a site damaged by 2.0.2 is repaired" 'grep -q "server=apache" "$S/ap.conf" && grep -q "root \"$W/ap\"" "$S/ap.conf" && grep -q "127.0.0.1:3000" "$S/app.conf"'
# HTTPS on/off
mkdir -p "$BHSERVE_HOME/certs"; : > "$BHSERVE_HOME/certs/ap.test.pem"; : > "$BHSERVE_HOME/certs/ap.test-key.pem"; rm -f "$BHSERVE_HOME/restarts"
b _rerender_site_vhost ap.test >/dev/null; rc=$?
yes "HTTPS on ends well and restarts nginx once" '[ $rc = 0 ] && grep -q "8443 ssl" "$S/ap.conf" && [ "$(wc -l < "$BHSERVE_HOME/restarts")" -eq 1 ]'
# a new ending
b cmd_config set tld devbox >/dev/null
yes "subdomains get the new ending" 'grep -q "server_name ap.devbox www.ap.devbox;" "$S/ap.conf" && grep -q "ServerAlias www.ap.devbox" "$BHSERVE_HOME/apache/sites/ap.conf"'
yes "no old name is left" '! grep -rq "\.test[ ;]" "$S"'
yes "the Node settings too" 'grep -q "app.devbox" "$BHSERVE_HOME/node-sites/app.json"'
b cmd_config set tld test >/dev/null
# nginx says no
printf '#!/bin/bash\necho "nginx: [emerg] bad thing" >&2; exit 1\n' > "$BHSERVE_HOME/fake-nginx"; chmod +x "$BHSERVE_HOME/fake-nginx"
yes "a change nginx refuses is reported" '! b cmd_config set http_port 9000 > "$T/out" && grep -q "bad thing" "$T/out"'
yes "and everything is as before" '[ "$(b jget http_port)" = 8088 ] && ! grep -rq 9000 "$S" "$BHSERVE_HOME/nginx/nginx.conf"'
rm -f "$BHSERVE_HOME/fake-nginx"

# ── Node and Python ──
yes "a command with quotes and a backslash comes back as given" '[ "$(b njson "$BHSERVE_HOME/node-sites/app.json" fe_cmd)" = "node \"My App.js\" \\x" ]'
yes "the Node list ends well" 'b cmd_nodesite list >/dev/null'
yes "the Python list ends well" 'b cmd_pysite list >/dev/null'
yes "an unknown npm part is refused" '! b cmd_nodesite npm app xx >/dev/null'
b cmd_pysite add py --dir "$W/py" --port 5000 --venv no --cmd "sleep 300" >/dev/null
b cmd_pysite start py >/dev/null; p="$(cat "$BHSERVE_HOME/run/py-py.pid")"
yes "a program starts (without mkcert)" 'kill -0 $p'
b cmd_pysite add py --dir "$W/py" --port 5001 --venv no --cmd "sleep 301" >/dev/null
yes "changing a site stops its old program" '! kill -0 $p 2>/dev/null'
sleep 300 & other=$!; echo $other > "$BHSERVE_HOME/run/py-py.pid"; echo "another time" > "$BHSERVE_HOME/run/py-py.pid.at"
yes "a reused process number is not our program" '! b py_proc_running py'
b cmd_pysite stop py >/dev/null
yes "and is never stopped" 'kill -0 $other'
kill $other 2>/dev/null

# ── removing with files and database ──
: > "$BHSERVE_HOME/db/old_db"
b cmd_site add old.db $P --type php >/dev/null        # its database was there before
b cmd_site add demo.one $P --type php >/dev/null
b cmd_site add plain $P --type others >/dev/null
b cmd_site add lar $P --type laravel --root "$W/A" >/dev/null
yes "a database made for the site is its own" '[ "$(plan demo.one "d[\"database\"][\"delete\"], d[\"database\"][\"name\"]")" = "(True, '"'demo_one'"')" ]'
yes "one that existed before is not" '[ "$(plan old.db "d[\"database\"][\"delete\"]")" = False ]'
yes "a site without a database has none" '[ "$(plan plain "d[\"database\"][\"delete\"]")" = False ]'
b cmd_site add demo-one $P --type others >/dev/null
yes "a name shared by two sites is not deleted" '[ "$(plan demo.one "d[\"database\"][\"delete\"]")" = False ]'
b cmd_site rm demo-one >/dev/null
yes "Laravel: the whole project" '[ "$(plan lar "d[\"files\"][\"path\"]")" = "$W/A" ]'
mkdir -p "$W/B/public"; b cmd_site root lar "$W/B/public" >/dev/null; b cmd_site disable lar >/dev/null
yes "after a new folder only that one, switched off or not" '[ "$(plan lar "d[\"files\"][\"path\"]")" = "$W/B/public" ]'
yes "what changed since the question stops it" '! b cmd_site rm lar --purge --expect-path "$W/A" --expect-db lar >/dev/null && [ -d "$W/B/public" ] && [ -e "$BHSERVE_HOME/db/lar" ]'
b cmd_site rm lar --purge --expect-path "$W/B/public" --expect-db lar >/dev/null
yes "the shown folder goes, the old project stays" '[ ! -d "$W/B/public" ] && [ -d "$W/A" ] && [ ! -f "$S/lar.conf.disabled" ]'
b cmd_site add inner $P --type others --root "$W/shop/inner" >/dev/null
yes "a folder with another site in it stays" '[ "$(plan shop "d[\"files\"][\"delete\"]")" = False ]'
b cmd_site add all $P --type others --root "$W" >/dev/null
yes "the folder of all sites stays" '[ "$(plan all "d[\"files\"][\"delete\"]")" = False ]'
mkdir -p "$T/outside"; ln -s "$T/outside" "$W/link"; b cmd_site add link $P --type others >/dev/null
yes "a link out of the home folder is not followed" '[ "$(plan link "d[\"files\"][\"delete\"]")" = False ]'
: > "$BHSERVE_HOME/dbdown"
yes "a failed drop is reported and nothing is deleted" '! b cmd_site rm demo.one --purge >/dev/null && [ -d "$W/demo.one" ] && [ -f "$S/demo.one.conf" ]'
rm -f "$BHSERVE_HOME/dbdown"
b cmd_site rm demo.one >/dev/null
yes "removing only the site keeps files and database" '[ -d "$W/demo.one" ] && [ -e "$BHSERVE_HOME/db/demo_one" ]'
yes "no database user is ever dropped with a site" '! grep -q "DROP USER" "$BHSERVE_HOME/sql.log"'
if [ "$(uname)" = Linux ]; then
  rm -f "$S"/*
  yes "no site left: no address left, no failure" 'o="$(b _bh_all_domains)" && [ -z "$o" ]'
fi
exit $FAIL
