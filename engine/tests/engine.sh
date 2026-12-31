#!/bin/bash
# The settings and every kind of site from their first day to their last, one command after the other, in a scratch
# folder with stand-ins (world.sh): no services, no admin rights, nothing outside it.
#   cargo build -p bhserve-core && engine/tests/engine.sh        (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)"; T="$(cd "$T" && pwd -P)"; trap 'rm -rf "${T:?}"' EXIT
. "$ROOT/engine/tests/world.sh"
use "$T/home"; mkdir -p "$W"
FAIL=0
yes(){ if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1   [$2]"; FAIL=1; fi; }
j(){ python3 -c 'import json,sys; d=json.load(sys.stdin); print(eval(sys.argv[1]))' "$1"; }
plan(){ b site plan "$1" --json | j "$2"; }
# What the app gets to see. setting KEY; seen sites|services NAME KEY
setting(){ b api | j "d['config']['$1']"; }
seen(){ b api | j "[x['$3'] for x in d['$1'] if x.get('name', x.get('key')) == '$2'][0]"; }

b init >/dev/null
# ── settings ──
b config set http_port 08088 >/dev/null; b config set https_port 8443 >/dev/null
yes "a port with a leading zero is saved as a number" 'python3 -c "import json;assert json.load(open(\"$H/config/bhserve.json\"))[\"http_port\"]==8088"'
sed -i.bak 's/8088/08088/' "$H/config/bhserve.json"; rm -f "$H/config/bhserve.json.bak"
yes "an old saved zero no longer breaks the port" '[ "$(setting http_port)" = 8088 ]'
yes "0 is refused" '! b config set http_port 0 >/dev/null'
yes "65536 is refused" '! b config set http_port 65536 >/dev/null'
b config set http_port 8088 >/dev/null
b enable nginx >/dev/null; for k in $(cat "$H/config/enabled"); do b disable "$k" >/dev/null; done
yes "the last auto-start entry can be switched off" '[ -f "$H/config/enabled" ] && [ ! -s "$H/config/enabled" ]'

# ── versions of the web tools ──
A="$H/apps"; mkdir -p "$A/phpmyadmin" "$A/adminer"; touch "$A/phpmyadmin/index.php" "$A/adminer/index.php"
for s in phpmyadmin adminer; do b site add $s --type others --root "$A/$s" >/dev/null; done
printf '{\n  "name": "phpmyadmin",\n  "version": "5.2.3",\n  "x": { "version": "9.9" }\n}\n' > "$A/phpmyadmin/package.json"
printf '<?php\n/** Adminer - Compact database management\n* @version 6.3.3\n*/namespace\nAdminer;const\nVERSION="6.3.3";\xff\xfe\n' > "$A/adminer/adminer.php"
yes "phpMyAdmin's version is read" '[ "$(seen sites phpmyadmin version)" = 5.2.3 ]'
yes "Adminer's version is read" '[ "$(seen sites adminer version)" = 6.3.3 ]'
rm "$A/adminer/adminer.php"
yes "a missing file gives no version and no failure" 'o="$(seen sites adminer version)" && [ -z "$o" ]'
for s in phpmyadmin adminer; do b site rm $s >/dev/null; done

# ── sites of every kind keep what they are ──
P="--php 8.4"   # for the site commands
b site add shop $P --type php --server nginx >/dev/null
b site add ap $P --type php --server apache >/dev/null
b site add off $P --type php --server apache >/dev/null
mkdir -p "$W/fe dir" "$W/be"
b nodesite add app --fe-dir "$W/fe dir" --fe-cmd 'node "My App.js" \x' --fe-port 3000 --be-dir "$W/be" --be-cmd "php artisan" --be-port 4000 --api-paths "api|storage" >/dev/null
b pysite add py --dir "$W/py" --port 5000 --venv no >/dev/null
b mailpit setup >/dev/null
yes "Mailpit's site has no version" 'o="$(seen sites mailpit version)" && [ -z "$o" ]'
b site subdomain add ap www >/dev/null; b site subdomain add app api >/dev/null
yes "Apache knows the subdomain" 'grep -q "ServerAlias www.ap.test" "$H/apache/sites/ap.conf"'
b site disable off >/dev/null
b config set http_port 8089 >/dev/null
yes "every site has the new port" '[ "$(cat "$S"/* | grep -c "listen 127.0.0.1:[0-9]*8089;")" = 6 ]'
yes "Node keeps both programs" 'grep -q "127.0.0.1:3000" "$S/app.conf" && grep -q "127.0.0.1:4000" "$S/app.conf" && grep -q "server=node" "$S/app.conf"'
yes "Node keeps its routes and subdomain" 'grep -q "(api|storage)" "$S/app.conf" && grep -q "api.app.test" "$S/app.conf"'
yes "Python stays Python" 'grep -q "server=python" "$S/py.conf" && grep -q "127.0.0.1:5000" "$S/py.conf"'
yes "Apache keeps PHP version and folder" 'grep -q "php=php@8.4 server=apache" "$S/ap.conf" && grep -q "root \"$W/ap\"" "$S/ap.conf"'
yes "a switched-off site stays off, with the new port" '[ ! -f "$S/off.conf" ] && grep -q 8089 "$S/off.conf.disabled"'
yes "Mailpit stays Mailpit" 'grep -q "127.0.0.1:8025" "$S/mailpit.conf"'
yes "PHP behind Apache is started too" 'b start all | grep -q "php-fpm php@8.4 started"'
# what 2.0.2 made of them
was(){ sed "s/server_name .*;/server_name $1.test $2.$1.test;/; s/8025/$3/g; s/mailpit/$1/g" "$S/mailpit.conf" > "$S/$1.conf"; }; was ap www 8080; was app api 4000
b config set http_port 8088 >/dev/null
yes "a site damaged by 2.0.2 is repaired" 'grep -q "server=apache" "$S/ap.conf" && grep -q "root \"$W/ap\"" "$S/ap.conf" && grep -q "127.0.0.1:3000" "$S/app.conf"'
# HTTPS on/off
: > "$H/has-mkcert"; rm -f "$H/restarts"
b secure ap.test >/dev/null; rc=$?; rm "$H/has-mkcert"
yes "HTTPS on ends well and restarts nginx once" '[ $rc = 0 ] && grep -q "8443 ssl" "$S/ap.conf" && [ "$(wc -l < "$H/restarts")" -eq 1 ]'
# a new ending
b config set tld devbox >/dev/null
yes "subdomains get the new ending" 'grep -q "server_name ap.devbox www.ap.devbox;" "$S/ap.conf" && grep -q "ServerAlias www.ap.devbox" "$H/apache/sites/ap.conf"'
yes "no old name is left" '! grep -rq "\.test[ ;]" "$S"'
yes "the Node settings too" 'grep -q "app.devbox" "$H/node-sites/app.json"'
b config set tld test >/dev/null
# nginx says no
printf '#!/bin/bash\necho "nginx: [emerg] bad thing" >&2; exit 1\n' > "$H/fake-nginx"; chmod +x "$H/fake-nginx"
yes "a change nginx refuses is reported" '! b config set http_port 9000 > "$T/out" && grep -q "bad thing" "$T/out"'
yes "and everything is as before" '[ "$(setting http_port)" = 8088 ] && ! grep -rq 9000 "$S" "$H/nginx/nginx.conf"'
printf '#!/bin/bash\nexit 1\n' > "$H/fake-nginx"
yes "a check that fails without a word counts too" '! b config set http_port 9000 >/dev/null && [ "$(setting http_port)" = 8088 ]'
printf '#!/bin/bash\necho "nginx: the configuration file x syntax is ok"; echo "nginx: [emerg] open() log failed (13: Permission denied)"; exit 1\n' > "$H/fake-nginx"
yes "a log file of root is no reason to refuse" 'b config set http_port 9000 >/dev/null && b config set http_port 8088 >/dev/null'
# files of the user, and switched-off sites
printf 'server { listen 81; server_name mine.test; }\n' > "$S/mine.conf"; cp "$S/mine.conf" "$T/mine"
yes "an nginx file of the user is left alone" 'b config set tld devbox >/dev/null && cmp -s "$S/mine.conf" "$T/mine" && b config set tld test >/dev/null'
rm -f "$S/mine.conf"
b site php off 8.5 >/dev/null
yes "a switched-off site can be changed and stays off" '[ ! -f "$S/off.conf" ] && grep -q "php=php@8.5" "$S/off.conf.disabled"'
rm -f "$H/fake-nginx"

# ── php.ini ──
I="$H/php/ini/8.4"; mkdir -p "$I"
printf 'memory_limit = 128M\nupload_max_filesize = 77M ; mine\n;max_input_vars = 1000\nmax_execution_time = 30\n' > "$I/php.ini"
b _test php php@8.4 >/dev/null; cp "$H/php/php-8.4.conf" "$T/def"
yes "BHServe's limits replace the ones php.ini comes with" 'grep -q "\[memory_limit\] = 512M" "$T/def" && grep -q "\[max_execution_time\] = 600" "$T/def" && grep -q "\[max_input_vars\] = 10000" "$T/def"'
yes "a value the user changed wins" '! grep -q upload_max_filesize "$T/def"'

# ── Node and Python ──
yes "a command with quotes and a backslash comes back as given" '[ "$(j "d[\"fe_cmd\"]" < "$H/node-sites/app.json")" = "node \"My App.js\" \\x" ]'
yes "the Node list ends well" 'b nodesite list >/dev/null'
yes "the Python list ends well" 'b pysite list >/dev/null'
yes "a dot in an API path is only a dot" 'b nodesite add dots --fe-dir "$W/be" --fe-port 3100 --be-dir "$W/be" --be-port 4100 --be-cmd x --api-paths "v1.0|api" >/dev/null && grep -qF "(v1\.0|api)" "$S/dots.conf"'
yes "a backend without a command is refused" '! b nodesite add bad --fe-dir "$W/be" --fe-port 3200 --be-dir "$W/be" --be-port 4200 >/dev/null'
yes "one port for both programs is refused" '! b nodesite add bad --fe-dir "$W/be" --fe-port 3200 --be-dir "$W/be" --be-port 3200 --be-cmd x >/dev/null'
b site disable dots >/dev/null; b nodesite add dots --fe-dir "$W/be" --fe-port 3101 >/dev/null
yes "a switched-off app stays off when it is changed" '[ ! -f "$S/dots.conf" ] && grep -q 3101 "$S/dots.conf.disabled"'
b site rm dots >/dev/null
yes "site rm removes an app completely" '[ ! -e "$S/dots.conf.disabled" ] && [ ! -e "$H/node-sites/dots.json" ]'
yes "an unknown npm part is refused" '! b nodesite npm app xx >/dev/null'
b pysite add py --dir "$W/py" --port 5000 --venv no --cmd "sleep 300" >/dev/null
b pysite start py >/dev/null; p="$(cat "$H/run/py-py.pid")"
yes "a program starts (without mkcert)" 'kill -0 $p'
b pysite add py --dir "$W/py" --port 5001 --venv no --cmd "sleep 301" >/dev/null
yes "changing a site stops its old program" '! kill -0 $p 2>/dev/null'
sleep 300 & other=$!; echo $other > "$H/run/py-py.pid"; echo "another time" > "$H/run/py-py.pid.at"
yes "a reused process number is not our program" '[ "$(seen sites py pyRunning)" = False ]'
b pysite stop py >/dev/null
yes "and is never stopped" 'kill -0 $other'
touch -t 202001010000 "$H/run/py-py.pid"; echo $other > "$T/n"; cp "$T/n" "$H/run/py-py.pid"; touch -t 202001010000 "$H/run/py-py.pid"
yes "nor one from a pid file of 2.0.2 that is older than the process" '[ "$(seen sites py pyRunning)" = False ]'
touch "$H/run/py-py.pid"
yes "one really started by 2.0.2 is still ours" '[ "$(seen sites py pyRunning)" = True ]'
rm -f "$H/run/py-py.pid"
echo $other > "$H/run/php-8.4.pid"
yes "PHP's old number in another program is not PHP" '[ "$(seen services php@8.4 running)" = False ]'
rm -f "$H/run/php-8.4.pid"
kill $other 2>/dev/null

# ── removing with files and database ──
: > "$H/db/old_db"
b site add old.db $P --type php >/dev/null        # its database was there before
b site add demo.one $P --type php >/dev/null
b site add plain $P --type others >/dev/null
b site add lar $P --type laravel --root "$W/A" >/dev/null
yes "a database made for the site is its own" '[ "$(plan demo.one "d[\"database\"][\"delete\"], d[\"database\"][\"name\"]")" = "(True, '"'demo_one'"')" ]'
yes "one that existed before is not" '[ "$(plan old.db "d[\"database\"][\"delete\"]")" = False ]'
yes "a site without a database has none" '[ "$(plan plain "d[\"database\"][\"delete\"]")" = False ]'
b site add demo-one $P --type others >/dev/null
yes "a name shared by two sites is not deleted" '[ "$(plan demo.one "d[\"database\"][\"delete\"]")" = False ]'
b site rm demo-one >/dev/null
yes "Laravel: the whole project" '[ "$(plan lar "d[\"files\"][\"path\"]")" = "$W/A" ]'
mkdir -p "$W/B/public"; b site root lar "$W/B/public" >/dev/null; b site disable lar >/dev/null
yes "after a new folder only that one, switched off or not" '[ "$(plan lar "d[\"files\"][\"path\"]")" = "$W/B/public" ]'
yes "what changed since the question stops it" '! b site rm lar --purge --expect-path "$W/A" --expect-db lar >/dev/null && [ -d "$W/B/public" ] && [ -e "$H/db/lar" ]'
b site rm lar --purge --expect-path "$W/B/public" --expect-db lar >/dev/null
yes "the shown folder goes, the old project stays" '[ ! -d "$W/B/public" ] && [ -d "$W/A" ] && [ ! -f "$S/lar.conf.disabled" ]'
b site add inner $P --type others --root "$W/shop/inner" >/dev/null
yes "a folder with another site in it stays" '[ "$(plan shop "d[\"files\"][\"delete\"]")" = False ]'
yes "a folder inside another site stays too" '[ "$(plan inner "d[\"files\"][\"delete\"]")" = False ]'
b site rm inner >/dev/null; rm -rf "$W/shop/inner"
mkdir -p "$W/hidden/in"; sed -i.bak "s|DocumentRoot \".*\"|DocumentRoot \"$W/hidden/in\"|" "$H/apache/sites/ap.conf"; rm -f "$H/apache/sites/ap.conf.bak"
b site add hidden $P --type others >/dev/null
yes "a folder only Apache still knows counts" '[ "$(plan hidden "d[\"files\"][\"delete\"]")" = False ]'
b site add two $P --type php >/dev/null; b site add three $P --type others >/dev/null
printf "define( 'DB_NAME', 'two' );\n" > "$W/three/wp-config.php"
yes "a database another site's settings name stays" '[ "$(plan two "d[\"database\"][\"delete\"]")" = False ]'
printf "define( 'DB_NAME', 'two_b' );\n" > "$W/three/wp-config.php"; printf 'DB_DATABASE=xtwo\n' > "$W/three/.env"
yes "a similar name is another database" '[ "$(plan two "d[\"database\"][\"delete\"]")" = True ]'
yes "what to expect only goes with --purge" '! b site rm two --expect-db two >/dev/null && [ -f "$S/two.conf" ]'
b site add all $P --type others --root "$W" >/dev/null
yes "the folder of all sites stays" '[ "$(plan all "d[\"files\"][\"delete\"]")" = False ]'
mkdir -p "$T/outside"; ln -s "$T/outside" "$W/link"; b site add link $P --type others >/dev/null
yes "a link out of the home folder is not followed" '[ "$(plan link "d[\"files\"][\"delete\"]")" = False ]'
: > "$H/dbdown"
yes "a failed drop is reported and nothing is deleted" '! b site rm demo.one --purge >/dev/null && [ -d "$W/demo.one" ] && [ -f "$S/demo.one.conf" ]'
rm -f "$H/dbdown"
b site rm demo.one >/dev/null
yes "removing only the site keeps files and database" '[ -d "$W/demo.one" ] && [ -e "$H/db/demo_one" ]'

# ── OpenLiteSpeed (Linux): it hears of every change, whatever else goes wrong ──
if [ "$(uname)" = Linux ]; then
  WAS="$HOME"; use "$T/ols"; mkdir -p "$W"
  # "nginx-fails" and "ols-fails" say which one goes wrong.
  l(){ rm -f "$H/tasks"; b "$@" > "$T/said"; }
  told(){ grep -q "ols sites" "$H/tasks" 2>/dev/null; }
  l init
  yes "a new site for it" 'l site add one $P --type others --server ols && told && grep -q "server=ols" "$S/one.conf"'
  yes "the only site goes off and on again" 'l site disable one && told && [ -f "$S/one.conf.disabled" ] && l site enable one && told && [ -f "$S/one.conf" ]'
  : > "$H/nginx-fails"
  yes "a new one where nginx fails after it: still its site, and it is said" '! l site add two $P --type others --server ols && told && grep -q "server=ols" "$S/two.conf"'
  yes "the same for nginx: it has its database, and it is said" '! l site add three $P --type php && [ -f "$S/three.conf" ] && [ -e "$H/db/three" ]'
  yes "away from it where nginx fails after it: it forgets the site" '! l site server two nginx && told && grep -q "server=nginx" "$S/two.conf"'
  rm "$H/nginx-fails"; : > "$H/ols-fails"; mkdir -p "$W/new-root"
  yes "a new folder it was not told of is not done" '! l site root one "$W/new-root" && told'
  rm "$H/ols-fails"
  yes "and is told when the same is asked again" 'l site root one "$W/new-root" && told'
  yes "other sites are not its business" 'l site root two "$W/new-root" && ! told'
  yes "the only site, switched off, can be removed" 'l site rm two && l site rm three && l site disable one && l site rm one && [ -z "$(ls "$S")" ]'
  use "$WAS"
fi
yes "no database user is ever dropped with a site" '! grep -q "DROP USER" "$H/sql.log"'
exit $FAIL
