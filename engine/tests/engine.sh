#!/bin/bash
# Tests of the engine's own logic in a scratch folder: no services, no admin rights, nothing outside it.
#   engine/tests/engine.sh        (macOS and Linux)
#   NEW=.../bhserve-engine engine/tests/engine.sh      the same with the new engine beside it
# The engine is loaded without its last part (the command line); databases, servers and tools are stand-ins.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)"; T="$(cd "$T" && pwd -P)"; trap 'rm -rf "${T:?}"' EXIT
export HOME="$T/home" BHSERVE_HOME="$T/home/.bhserve" BHSERVE_GUI=1
W="$HOME/BHServe/www"; mkdir -p "$W" "$T/engine"
cp "$ROOT"/engine/platform-linux.sh "$T/engine/"
sed '/^case "${1:-doctor}" in$/,$d' "${ENGINE:-$ROOT/engine/bhserve}" > "$T/engine/lib.sh"
if [ -n "${NEW:-}" ]; then cp "$NEW" "$T/engine/bhserve-engine" || exit 1; fi
FAIL=0
yes(){ if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1   [$2]"; FAIL=1; fi; }

export ENGINE_LIB="$T/engine/lib.sh"
b(){ /bin/bash "$ROOT/engine/tests/stand-ins.sh" "$@" </dev/null; }
j(){ python3 -c 'import json,sys; d=json.load(sys.stdin); print(eval(sys.argv[1]))' "$1"; }
plan(){ b cmd_site plan "$1" --json | j "$2"; }
S="$BHSERVE_HOME/nginx/sites"

b cmd_init >/dev/null
if [ -n "${NEW:-}" ]; then
  yes "(control) the new engine does the settings" '[ "$(b bh_files config set autostart false | grep -c "set autostart = false")" = 1 ]'
  yes "a program that reads its input does not take the next lines" '[ "$(b eval "maybe_reload_nginx(){ cat; echo nginx; }; apache_reload(){ cat; echo apache; }; bh_files_ask(){ printf \"next reload apache\\nnext reload nginx\\nok end\\n\"; }; bh_files x" | grep -cE "^(nginx|apache)$|end")" = 3 ]'
  yes "a new engine that crashed is an error, and the old code does not start over" 'b eval "bh_files_ask(){ return 101; }; bh_files x" >/dev/null; [ $? = 1 ]'
  yes "one that can not start here leaves it to the old code" 'b eval "bh_files_ask(){ return 126; }; bh_files x" >/dev/null; [ $? = 64 ]'
  yes "(control) it does not take what has not moved" 'b bh_files site nothing x; [ $? = 64 ]'
fi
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

# ── versions of the web tools ──
A="$T/tools"; mkdir -p "$A"
printf '{\n  "name": "phpmyadmin",\n  "version": "5.2.3",\n  "x": { "version": "9.9" }\n}\n' > "$A/package.json"
printf '<?php\n/** Adminer - Compact database management\n* @version 6.3.3\n*/namespace\nAdminer;const\nVERSION="6.3.3";\xff\xfe\n' > "$A/adminer.php"
yes "phpMyAdmin's version is read" '[ "$(b tool_version phpmyadmin "$A")" = 5.2.3 ]'
yes "Adminer's version is read" '[ "$(b tool_version adminer "$A")" = 6.3.3 ]'
yes "a missing file gives no version and no failure" 'o="$(b tool_version adminer "$T/none")" && [ -z "$o" ]'
yes "other sites have none" '[ -z "$(b tool_version mailpit "$A")" ]'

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
printf '#!/bin/bash\nexit 1\n' > "$BHSERVE_HOME/fake-nginx"
yes "a check that fails without a word counts too" '! b cmd_config set http_port 9000 >/dev/null && [ "$(b jget http_port)" = 8088 ]'
printf '#!/bin/bash\necho "nginx: the configuration file x syntax is ok"; echo "nginx: [emerg] open() log failed (13: Permission denied)"; exit 1\n' > "$BHSERVE_HOME/fake-nginx"
yes "a log file of root is no reason to refuse" 'b cmd_config set http_port 9000 >/dev/null && b cmd_config set http_port 8088 >/dev/null'
# files of the user, and switched-off sites
printf 'server { listen 81; server_name mine.test; }\n' > "$S/mine.conf"; cp "$S/mine.conf" "$T/mine"
yes "an nginx file of the user is left alone" 'b cmd_config set tld devbox >/dev/null && cmp -s "$S/mine.conf" "$T/mine" && b cmd_config set tld test >/dev/null'
rm -f "$S/mine.conf"
b cmd_site php off 8.5 >/dev/null
yes "a switched-off site can be changed and stays off" '[ ! -f "$S/off.conf" ] && grep -q "php=php@8.5" "$S/off.conf.disabled"'
rm -f "$BHSERVE_HOME/fake-nginx"

# ── php.ini ──
I="$BHSERVE_HOME/php/ini/8.4"; mkdir -p "$I"
printf 'memory_limit = 128M\nupload_max_filesize = 77M ; mine\n;max_input_vars = 1000\nmax_execution_time = 30\n' > "$I/php.ini"
b fpm_defaults php@8.4 > "$T/def"
yes "BHServe's limits replace the ones php.ini comes with" 'grep -q "\[memory_limit\] = 512M" "$T/def" && grep -q "\[max_execution_time\] = 600" "$T/def" && grep -q "\[max_input_vars\] = 10000" "$T/def"'
yes "a value the user changed wins" '! grep -q upload_max_filesize "$T/def"'

# ── Node and Python ──
yes "a command with quotes and a backslash comes back as given" '[ "$(b njson "$BHSERVE_HOME/node-sites/app.json" fe_cmd)" = "node \"My App.js\" \\x" ]'
yes "the Node list ends well" 'b cmd_nodesite list >/dev/null'
yes "the Python list ends well" 'b cmd_pysite list >/dev/null'
yes "a dot in an API path is only a dot" 'b cmd_nodesite add dots --fe-dir "$W/be" --fe-port 3100 --be-dir "$W/be" --be-port 4100 --be-cmd x --api-paths "v1.0|api" >/dev/null && grep -qF "(v1\.0|api)" "$S/dots.conf"'
yes "a backend without a command is refused" '! b cmd_nodesite add bad --fe-dir "$W/be" --fe-port 3200 --be-dir "$W/be" --be-port 4200 >/dev/null'
yes "one port for both programs is refused" '! b cmd_nodesite add bad --fe-dir "$W/be" --fe-port 3200 --be-dir "$W/be" --be-port 3200 --be-cmd x >/dev/null'
b cmd_site disable dots >/dev/null; b cmd_nodesite add dots --fe-dir "$W/be" --fe-port 3101 >/dev/null
yes "a switched-off app stays off when it is changed" '[ ! -f "$S/dots.conf" ] && grep -q 3101 "$S/dots.conf.disabled"'
b cmd_site rm dots >/dev/null
yes "site rm removes an app completely" '[ ! -e "$S/dots.conf.disabled" ] && [ ! -e "$BHSERVE_HOME/node-sites/dots.json" ]'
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
touch -t 202001010000 "$BHSERVE_HOME/run/py-py.pid"; echo $other > "$T/n"; cp "$T/n" "$BHSERVE_HOME/run/py-py.pid"; touch -t 202001010000 "$BHSERVE_HOME/run/py-py.pid"
yes "nor one from a pid file of 2.0.2 that is older than the process" '! b py_proc_running py'
touch "$BHSERVE_HOME/run/py-py.pid"
yes "one really started by 2.0.2 is still ours" 'b py_proc_running py'
rm -f "$BHSERVE_HOME/run/py-py.pid"
echo $other > "$BHSERVE_HOME/run/php-8.4.pid"
yes "PHP's old number in another program is not PHP" '! b server_alive "$BHSERVE_HOME/run/php-8.4.pid"'
rm -f "$BHSERVE_HOME/run/php-8.4.pid"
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
yes "a folder inside another site stays too" '[ "$(plan inner "d[\"files\"][\"delete\"]")" = False ]'
b cmd_site rm inner >/dev/null; rm -rf "$W/shop/inner"
mkdir -p "$W/hidden/in"; sed -i.bak "s|DocumentRoot \".*\"|DocumentRoot \"$W/hidden/in\"|" "$BHSERVE_HOME/apache/sites/ap.conf"; rm -f "$BHSERVE_HOME/apache/sites/ap.conf.bak"
b cmd_site add hidden $P --type others >/dev/null
yes "a folder only Apache still knows counts" '[ "$(plan hidden "d[\"files\"][\"delete\"]")" = False ]'
b cmd_site add two $P --type php >/dev/null; b cmd_site add three $P --type others >/dev/null
printf "define( 'DB_NAME', 'two' );\n" > "$W/three/wp-config.php"
yes "a database another site's settings name stays" '[ "$(plan two "d[\"database\"][\"delete\"]")" = False ]'
printf "define( 'DB_NAME', 'two_b' );\n" > "$W/three/wp-config.php"; printf 'DB_DATABASE=xtwo\n' > "$W/three/.env"
yes "a similar name is another database" '[ "$(plan two "d[\"database\"][\"delete\"]")" = True ]'
yes "what to expect only goes with --purge" '! b cmd_site rm two --expect-db two >/dev/null && [ -f "$S/two.conf" ]'
b cmd_site add all $P --type others --root "$W" >/dev/null
yes "the folder of all sites stays" '[ "$(plan all "d[\"files\"][\"delete\"]")" = False ]'
mkdir -p "$T/outside"; ln -s "$T/outside" "$W/link"; b cmd_site add link $P --type others >/dev/null
yes "a link out of the home folder is not followed" '[ "$(plan link "d[\"files\"][\"delete\"]")" = False ]'
: > "$BHSERVE_HOME/dbdown"
yes "a failed drop is reported and nothing is deleted" '! b cmd_site rm demo.one --purge >/dev/null && [ -d "$W/demo.one" ] && [ -f "$S/demo.one.conf" ]'
rm -f "$BHSERVE_HOME/dbdown"
b cmd_site rm demo.one >/dev/null
yes "removing only the site keeps files and database" '[ -d "$W/demo.one" ] && [ -e "$BHSERVE_HOME/db/demo_one" ]'

# ── OpenLiteSpeed (Linux): it hears of every change, whatever else goes wrong ──
if [ "$(uname)" = Linux ] && [ -n "${NEW:-}" ]; then
  O="$T/ols/.bhserve"; L="$O/engine.log"; mkdir -p "$O"; OS="$O/nginx/sites"
  # The new engine's steps are only written down. The files "web-fails" and "ols-fails" say which one goes wrong.
  WEB="$(sed -n '/^maybe_reload_nginx()/,/^}/p' "$ROOT/engine/platform-linux.sh")"
  l(){ : > "$L"; BHSERVE_HOME="$O" b eval "$WEB"'; ols_install(){ :; }; bh_engine(){ echo "$*" >> "$BHSERVE_HOME/engine.log"; [ ! -e "$BHSERVE_HOME/${2:-none}-fails" ]; }; '"$*" >/dev/null 2>&1; }
  told(){ grep -qx "_step ols" "$L"; }
  l cmd_init
  yes "a new site for it" 'l cmd_site add one $P --type others --server ols && told && grep -q "server=ols" "$OS/one.conf"'
  yes "the only site goes off and on again" 'l cmd_site disable one && told && [ -f "$OS/one.conf.disabled" ] && l cmd_site enable one && told && [ -f "$OS/one.conf" ]'
  : > "$O/web-fails"
  yes "a new one where nginx fails after it: still its site, and it is said" '! l cmd_site add two $P --type others --server ols && told && grep -q "server=ols" "$OS/two.conf"'
  yes "the same for nginx: it has its database, and it is said" '! l cmd_site add three $P --type php && [ -f "$OS/three.conf" ] && [ -e "$O/db/three" ]'
  yes "away from it where nginx fails after it: it forgets the site" '! l cmd_site server two nginx && told && grep -q "server=nginx" "$OS/two.conf"'
  rm "$O/web-fails"; : > "$O/ols-fails"; mkdir -p "$W/new-root"
  yes "a new folder it was not told of is not done" '! l cmd_site root one "$W/new-root" && told'
  rm "$O/ols-fails"
  yes "and is told when the same is asked again" 'l cmd_site root one "$W/new-root" && told'
  yes "other sites are not its business" 'l cmd_site root two "$W/new-root" && ! told'
  yes "the only site, switched off, can be removed" 'l cmd_site rm two && l cmd_site rm three && l cmd_site disable one && l cmd_site rm one && [ -z "$(ls "$OS")" ]'
fi
yes "no database user is ever dropped with a site" '! grep -q "DROP USER" "$BHSERVE_HOME/sql.log"'
exit $FAIL
