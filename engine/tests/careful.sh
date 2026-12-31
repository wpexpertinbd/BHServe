#!/bin/bash
# Where the engine has to be careful: deleting, undoing, two commands at once, and results that have to be told. Scratch
# folders and stand-ins only (world.sh); no servers, no admin rights.
#   cargo build -p bhserve-core && engine/tests/careful.sh      (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)" && T="$(cd "$T" && pwd -P)" || exit 1; trap 'chmod -R u+rwx "${T:?}"; rm -rf "${T:?}"' EXIT
. "$ROOT/engine/tests/world.sh"
use "$T/start"; mkdir -p "$W/fe"
{ b init && b site add shop --type php && b site add o && b nodesite add app --fe-dir "$W/fe" --fe-port 3000; } >/dev/null || { echo "FAIL  the start"; exit 1; }
[ -e "$H/db/shop" ] && [ -f "$H/sites-meta/shop.db" ] || { echo "FAIL  the start has no database"; exit 1; }
K=0; FAIL=0; JOBS=()
# what, commands (in a copy of the start, the test's last result decides)
t() {   # ONLY=word: only the tests with this word
  case "$1" in *"${ONLY:-}"*) ;; *) return ;; esac
  K=$((K+1))
  ( cp -Rp "$T/start" "$T/$K"; use "$T/$K"
    grep -rlF "$T/start/" "$HOME" | while IFS= read -r f; do sed "s#$T/start/#$T/$K/#g" "$f" > "$T/f$K" && cat "$T/f$K" > "$f"; done
    if out="$(eval "$2" 2>&1)"; then echo "ok    $1"; else echo "FAIL  $1"; echo "$out" | tail -12; fi ) > "$T/result$K" 2>&1 &
  JOBS+=($!); if [ ${#JOBS[@]} -ge 8 ]; then wait "${JOBS[0]}"; JOBS=("${JOBS[@]:1}"); fi
}
# Something of another site makes the shop's folder (stays) or its database (keeps) one that is needed.
all_goes='b site rm shop --purge; [ ! -e "$W/shop" ] && [ ! -e "$H/db/shop" ] && [ ! -e "$S/shop.conf" ] && [ ! -e "$H/run/removing" ]'
stays='b site rm shop --purge; [ -d "$W/shop" ] && [ ! -e "$S/shop.conf" ]'
keeps='b site rm shop --purge; [ -e "$H/db/shop" ] && [ ! -e "$W/shop" ]'
one() { printf 'server { listen 127.0.0.1:80; server_name m.test; %s }' "$1" > "$S/m.conf"; }

t "(control) with nobody else all of it goes" "$all_goes"
t "(control) a file of the user with another folder" "one \"root '\$W/fe';\"; $all_goes"
t "a file on one line, quoted with '" "one \"root '\$W/shop';\"; $stays"
t "an alias in a file of the user" "one \"location /x { alias \$W/shop/x/; }\"; mkdir \"\$W/shop/x\"; $stays"
t "a folder on the next line" "one \$'root\\n  '\"\$W/shop;\"; $stays"
t "a folder with a variable" "one 'root '\"\$W\"'/shop/\$host;'; $stays"
t "a file that takes in another one" "one 'include more/*.conf;'; mkdir \"\$H/nginx/more\"; echo \"root \$W/shop;\" > \"\$H/nginx/more/a.conf\"; $stays"
t "an Apache file without an nginx file" "echo \"DocumentRoot '\$W/shop'\" > \"\$H/apache/sites/m.conf\"; $stays"
t "a link in this folder that another site goes through" "mkdir \"\$HOME/ext\"; ln -s \"\$HOME/ext\" \"\$W/shop/l\"; one \"root \$W/shop/l;\"; $stays"
t "an app added with a folder from here" "cd \"\$W\"; b nodesite add rel --fe-dir shop --fe-port 3009; grep -qF '\"fe_dir\": \"'\"\$W/shop\"'\"' \"\$H/node-sites/rel.json\" && $stays"
t "an older app with a folder nobody knows" "sed 's#\"fe_dir\": .*#\"fe_dir\": \"./shop\",#' \"\$H/node-sites/app.json\" > \"\$H/x\"; mv \"\$H/x\" \"\$H/node-sites/app.json\"; b site rm shop --purge; [ -d \"\$W/shop\" ] && [ -e \"\$H/db/shop\" ]"
if [ "$(id -u)" != 0 ]; then
  t "a folder of another site that can't be read" "mkdir -p \"\$W/shop/private/app\"; one \"root \$W/shop/private/app;\"; chmod 000 \"\$W/shop/private\"; b site rm shop --purge; chmod 700 \"\$W/shop/private\" && [ -e \"\$H/db/shop\" ]"
  t "a file that can't be deleted is no half removal" "mkdir \"\$H/keep\"; mv \"\$S/shop.conf\" \"\$H/keep/\"; ln -s \"\$H/keep/shop.conf\" \"\$S/shop.conf\"; chmod 500 \"\$H/sites-meta\"; ! b site rm shop; chmod 700 \"\$H/sites-meta\"; [ -L \"\$S/shop.conf\" ] && [ -f \"\$H/sites-meta/shop.db\" ]"
fi
t "BHServe's own folder" "b site root shop \"\$H/run\"; : > \"\$H/run/x\"; b site rm shop --purge; [ -e \"\$H/run/x\" ]"
t "WordPress with its settings one folder up" "mkdir \"\$W/o/pub\"; b site root o \"\$W/o/pub\"; echo \"define('DB_NAME', 'shop');\" > \"\$W/o/wp-config.php\"; $keeps"
t "settings on several lines" "printf \"define(\\n 'DB_NAME',\\n 'shop'\\n);\" > \"\$W/o/wp-config.php\"; $keeps"
t "the database's name in other letters" "echo 'DB_DATABASE=Shop' > \"\$W/o/.env\"; $keeps"
t "a Node site takes over the name: the database is no longer its own" "b nodesite add shop --fe-dir \"\$W/fe\" --fe-port 3010; b site rm shop --purge; [ -e \"\$H/db/shop\" ] && [ ! -e \"\$H/node-sites/shop.json\" ]"

t "another folder under the same name" "printf 'mv \"\$HOME/BHServe/www/shop\" \"\$HOME/was\"; mkdir \"\$HOME/BHServe/www/shop\"; echo x > \"\$HOME/BHServe/www/shop/mine\"' > \"\$H/on-drop\"; ! b site rm shop --purge > \"\$H/said\"; grep -q 'is already deleted' \"\$H/said\" && [ ! -e \"\$H/db/shop\" ] && [ -f \"\$W/shop/mine\" ] && [ -f \"\$S/shop.conf\" ]"
other='sleep 60 & P=$!; echo "$P sh.op" > "$H/run/removing"'
t "nothing else changes while a site is deleted" "$other; b site add sh-op --type php > \"\$H/said\"; grep -q 'is deleting the site sh.op' \"\$H/said\" && [ ! -e \"\$S/sh-op.conf\" ] && [ ! -e \"\$H/db/sh_op\" ] && ! b config set http_port 81; R=\$?; kill \$P; [ \$R = 0 ]"
t "(control) and it does when that has ended" "echo '99999999 sh.op' > \"\$H/run/removing\"; b config set http_port 81"

t "a start of nginx that fails is told, and the change stays" ": > \"\$H/has-mkcert\"; b secure shop.test; : > \"\$H/nginx-fails\"; ! b resecure shop.test > \"\$H/said\" && grep -q 'the change is saved, but this did not work: restart nginx' \"\$H/said\" && grep -q 'secured\|cert:' \"\$H/said\" && [ -f \"\$H/certs/shop.test.pem\" ]"
t "(control) one that works" "b site php shop 8.4 && grep -q 'php=php@8.4' \"\$S/shop.conf\""
t "HTTPS stays when its removal fails" "echo c > \"\$H/certs/app.test.pem\"; echo k > \"\$H/certs/app.test-key.pem\"; echo broken > \"\$H/node-sites/app.json\"; ! b unsecure app.test && [ \"\$(cat \"\$H/certs/app.test.pem\" \"\$H/certs/app.test-key.pem\")\" = \$'c\\nk' ]"
t "HTTPS stays when the site file can not be changed" "echo c > \"\$H/certs/lost.test.pem\"; echo k > \"\$H/certs/lost.test-key.pem\"; printf '# bhserve-meta server=node\nserver {\n    listen 127.0.0.1:18443 ssl;\n    server_name lost.test;\n    ssl_certificate %s/certs/lost.test.pem;\n}\n' \"\$H\" > \"\$H/nginx/sites/lost.conf\"; ! b unsecure lost.test; R=\$?; [ -f \"\$H/certs/lost.test.pem\" ] && [ -f \"\$H/certs/lost.test-key.pem\" ] || R=1; rm -f \"\$H/nginx/sites/lost.conf\" \"\$H/certs/lost.\"*; [ \$R = 0 ]"
t "(control) HTTPS goes" "echo c > \"\$H/certs/shop.test.pem\"; echo k > \"\$H/certs/shop.test-key.pem\"; b unsecure shop.test && [ -z \"\$(ls \"\$H/certs\" | grep shop)\" ]"
crt='has(){ grep -qx "$2" "$H/certs/$1.pem" && grep -qx "$2" "$H/certs/$1-key.pem"; }; : > "$H/has-mkcert"'
t "a certificate for every name of the site" "$crt; b site subdomain add shop api; b secure shop.test | grep 'secured: https://shop.test' && has shop.test 'shop.test api.shop.test' && grep -q 'certs/shop.test.pem;' \"\$S/shop.conf\" && grep -q restarted \"\$H/restarts\" && [ \"\$(ls -l \"\$H/certs/shop.test-key.pem\" | cut -c1-10)\" = -rw------- ] && [ -z \"\$(ls \"\$H/run\" | grep cert-)\" ]"
t "a site keeps the certificate it has when a new one fails" "$crt; b secure shop.test; cat \"\$H/certs/\"* > \"\$H/was\"; rm \"\$H/restarts\"; : > \"\$H/mkcert-breaks\"; ! b resecure shop.test > \"\$H/said\" && grep -q 'the key is broken' \"\$H/said\" && cat \"\$H/certs/\"* | cmp - \"\$H/was\" && [ ! -e \"\$H/restarts\" ]"
t "no HTTPS without its nginx file" "$crt; echo c > \"\$H/certs/app.test.pem\"; echo k > \"\$H/certs/app.test-key.pem\"; echo broken > \"\$H/node-sites/app.json\"; ! b secure app.test && [ \"\$(cat \"\$H/certs/app.test\"*)\" = \$'k\\nc' ]"
t "a new subdomain gets into the certificate" "$crt; b secure shop.test; b site subdomain add shop api | grep reissued && has shop.test 'shop.test api.shop.test'"
t "a new subdomain stays without a new certificate" "$crt; b secure shop.test; : > \"\$H/mkcert-breaks\"; ! b site subdomain add shop api > \"\$H/said\"; grep 'could not reissue' \"\$H/said\" && has shop.test shop.test && grep -q 'server_name shop.test api.shop.test' \"\$S/shop.conf\""
t "an address without a site, and what is none" "$crt; b secure other.test && has other.test other.test && for d in -install ../x a/b 'a b'; do ! b secure \"\$d\" || exit 1; done; [ \"\$(ls \"\$H/certs\" | grep -vc '^app')\" = 2 ]"
t "a new site has HTTPS at once" "$crt; b site add fresh | grep 'HTTPS enabled' && has fresh.test fresh.test && grep -q ssl \"\$S/fresh.conf\" && b nodesite add n --fe-dir \"\$W/fe\" --fe-port 3020 && has n.test n.test"
t "a site without the ending in the name of another" "$crt; b site add shop.x --https off; b secure shop.x.test && has shop.x.test shop.x.test && ! grep -q ssl_certificate \"\$S/shop.conf\""
t "old site files get their address before a start" "printf 'server {\n  listen 80;\n\tlisten 443 ssl;\n  listen [::1]:80;\n  # é listen 80;\n}' > \"\$S/m.conf\"; b start nginx && A=\$([ \$(uname) = Darwin ] && echo 20000 || echo 0) && [ \"\$(cat \"\$S/m.conf\")\" = \"\$(printf 'server {\n  listen 127.0.0.1:%s;\n\tlisten 127.0.0.1:%s ssl;\n  listen [::1]:80;\n  # é listen 80;\n}' \$((A+80)) \$((A+443)))\" ]"
for p in 'x)(/|$) { return 200; } location ~ (y' 'a;b' "a'b" 'a"b' 'a}b'; do
  export P="$p"; t "API paths: $p" "! b nodesite add n --fe-dir \"\$W/fe\" --fe-port 3020 --be-dir \"\$W/fe\" --be-cmd x --be-port 3021 --api-paths \"\$P\" && [ ! -e \"\$S/n.conf\" ]"
done
t "API paths already saved that way" "b nodesite add n --fe-dir \"\$W/fe\" --fe-port 3020 --be-dir \"\$W/fe\" --be-cmd x --be-port 3021; sed 's#\"api_paths\": .*#\"api_paths\": \"x) { } y\"#' \"\$H/node-sites/n.json\" > \"\$H/x\"; mv \"\$H/x\" \"\$H/node-sites/n.json\"; ! b config set http_port 81 && ! grep -q '127.0.0.1:81;' \"\$S/shop.conf\""
t "the same port in two spellings" "! b nodesite add n --fe-dir \"\$W/fe\" --fe-port 3000 --be-dir \"\$W/fe\" --be-cmd x --be-port 03000"
t "a PHP site is not removed as a Node site" "! b nodesite rm shop && ! b pysite rm app && [ -f \"\$S/shop.conf\" ] && [ -f \"\$H/sites-meta/shop.db\" ] && [ -f \"\$H/node-sites/app.json\" ]"
t "an old Node site is not removed as a Python site" "sed 's/server=node/server=proxy/' \"\$S/app.conf\" > \"\$H/x\"; mv \"\$H/x\" \"\$S/app.conf\"; ! b pysite rm app && [ -f \"\$H/node-sites/app.json\" ] && b nodesite rm app && [ ! -e \"\$S/app.conf\" ]"
t "a refused removal leaves the app running" "sed 's/npm run dev/sleep 300/' \"\$H/node-sites/app.json\" > \"\$H/x\"; mv \"\$H/x\" \"\$H/node-sites/app.json\"; b nodesite start app; A=\"\$(cat \"\$H/run/node-app-fe.pid\")\"; $other; ! b nodesite rm app; kill \$P; kill \$A && [ -f \"\$H/node-sites/app.json\" ]"
t "an old copy beside the files that are taken in" "one 'include more/*.conf;'; mkdir \"\$H/nginx/more\"; echo \"root \$W/shop;\" > \"\$H/nginx/more/a.conf.bak\"; $all_goes"
t "another program has the number by now" "$other; touch -t 202001010000 \"\$H/run/removing\"; b config set http_port 81; R=\$?; kill \$P; [ \$R = 0 ]"
t "a running app keeps running when the change is refused" "sed 's/npm run dev/sleep 300/' \"\$H/node-sites/app.json\" > \"\$H/x\"; mv \"\$H/x\" \"\$H/node-sites/app.json\"; b nodesite start app; A=\"\$(cat \"\$H/run/node-app-fe.pid\")\"; $other; ! b nodesite add app --fe-dir /x --fe-port 3001; kill \$P; kill \$A"
t "a sites folder with a comma" "b config set sites_root \"\$HOME/Work, Personal\"; b site add c; [ -f \"\$HOME/Work, Personal/c/index.php\" ]"
t "a folder's name that is no text" "! b site root shop \"\$HOME/\"\$'\\xff'"
t "a subdomain of an app whose settings can't be read" "printf '\\377' > \"\$H/node-sites/app.json\"; ! b site subdomain add shop app.test > \"\$H/said\" && grep -q 'already used' \"\$H/said\""
# ── databases and web tools ──
hidden="! grep -qi 'secret' \"\$H/calls.log\""
t "a password is on no command line" "for e in mysql pg; do BHSERVE_DB_PASSWORD=sEcret1 b db create n --engine \$e; b db passwd n --engine \$e --password sEcret2; done; BHSERVE_DB_PASSWORD=sEcret3 b db root-passwd; b site add later --type php; grep -q createdb \"\$H/calls.log\" && [ \"\$(cat \"\$H/dbusers/n\" \"\$H/dbusers/pg-n\" \"\$H/dbroot\")\" = sEcret2sEcret2sEcret3 ] && $hidden"
t "a password with everything in it" "P=\$'\\\\'\"' \\\"\\\$\\\$; DROP DATABASE shop; -- ü\"; for e in mysql pg; do b db create n --engine \$e --password \"\$P\"; done; [ \"\$(cat \"\$H/dbusers/n\")\" = \"\$P\" ] && [ \"\$(cat \"\$H/dbusers/pg-n\")\" = \"\$P\" ] && [ -e \"\$H/db/shop\" ]"
for n in mysql MySQL sys information_schema; do t "the server's own database $n" "! b db drop $n && ! b db create $n && ! grep -q DROP \"\$H/sql.log\""; done
t "PostgreSQL's own database" "! b db drop postgres --engine pg && ! grep -q dropdb \"\$H/calls.log\""
t "a database with the name of a login" "for n in root \"\$USER\"; do b db create \$n && ! b db passwd \$n --password x && ! b db create \$n --password x && b db drop \$n || exit 1; done; ! grep -q USER \"\$H/sql.log\" && [ ! -e \"\$H/db/root\" ]"
t "a user for a_b gets no other database" "b db create a_b --password x; grep -qF 'ON \`a\\_b\`.*' \"\$H/sql.log\""
t "the database's own words are told" ": > \"\$H/dbdown\"; b db create x > \"\$H/said\"; grep -q \"ERROR 2002\" \"\$H/said\" && grep -q 'is the server running' \"\$H/said\""
t "root's password that could not be changed is not saved" ": > \"\$H/dbdown\"; echo -n old > \"\$H/config/db-root.pw\"; ! b db root-passwd --password new && [ \"\$(cat \"\$H/config/db-root.pw\")\" = old ]"
t "root's password that can not be saved is not changed" "chmod 500 \"\$H/config\"; ! b db root-passwd --password new; R=\$?; chmod 700 \"\$H/config\"; [ \$R = 0 ] && [ ! -e \"\$H/dbroot\" ]"
# The computer went off while root's password was changed: SAVED OTHER, and the one the server has, some minutes ago; what is
# saved afterwards.
cut_off() { echo -n "$1" > "$H/config/db-root.pw"; [ -n "$1" ] || rm "$H/config/db-root.pw"; echo -n "$2" > "$H/config/db-root.other"; echo -n "$3" > "$H/dbroot"; touch -t 202001010000 "$H/config/db-root.other"; }
now() { [ "$(cat "$H/config/db-root.pw" 2>/dev/null)" = "$1" ] && [ ! -e "$H/config/db-root.other" ]; }
t "a password that was cut off: the server has the new one" "cut_off one two two; b db create x && [ -e \"\$H/db/x\" ] && now two && [ \"\$(ls -l \"\$H/config/db-root.pw\" | cut -c1-10)\" = -rw------- ]"
t "a password that was cut off: the server has the old one" "cut_off one two one; b db create x && [ -e \"\$H/db/x\" ] && now one"
t "a password that was cut off: it was to be none" "cut_off one '' ''; b db create x && now '' && [ ! -e \"\$H/config/db-root.pw\" ]"
t "a password that was cut off: it was the first one" "cut_off '' two two; : > \"\$H/dbown\"; b db create x && now two"
t "a password that was cut off: the server is off" "cut_off one two two; : > \"\$H/dbdown\"; ! b db create x; [ \"\$(cat \"\$H/config/db-root.pw\")\" = one ] && [ -e \"\$H/config/db-root.other\" ]"
t "a password that was cut off: the server starts" "cut_off one two two; b start mariadb; now two"
t "a changed password: the one before stays for a while" "b db root-passwd --password one && b db root-passwd --password two && b db create x && [ \"\$(cat \"\$H/config/db-root.other\")\" = one ] && [ \"\$(ls -l \"\$H/config/db-root.other\" | cut -c1-10)\" = -rw------- ] && touch -t 202001010000 \"\$H/config/db-root.other\" && b db create y && now two"
t "a changed password the server lost with its last seconds" "b db root-passwd --password one && b db root-passwd --password two && echo -n one > \"\$H/dbroot\" && b db create x && [ -e \"\$H/db/x\" ] && now one"
t "a password in the environment is not the saved one" "cut_off '' two two; MYSQL_PWD=two b db create x && now two"
t "nor is one in a settings file of this computer" "cut_off one two two; echo -n two > \"\$H/dbfile\"; b db create x && now two"
if [ "$(id -u)" != 0 ]; then t "a password that can't be saved is not lost by the next change" "cut_off one two two; rm \"\$H/config/db-root.pw\"; mkdir -p \"\$H/config/db-root.pw/x\"; ! b db root-passwd --password three && [ \"\$(cat \"\$H/config/db-root.other\")\" = two ] && [ \"\$(cat \"\$H/dbroot\")\" = two ]"; fi
t "root's saved password opens the door" ": > \"\$H/dbown\"; b db root-passwd --password one && b db root-passwd --password two && b db create x && [ \"\$(b db root-status)\" = set ] && [ -e \"\$H/db/x\" ] && [ \"\$(ls -l \"\$H/config/db-root.pw\" | cut -c1-10)\" = -rw------- ]"
t "a login that may do nothing is not taken" ": > \"\$H/dbanyone\"; b db create x && [ -e \"\$H/db/x\" ]"
t "a site does not take root's password away" "b db root-passwd --password mine; b site add n --type php && [ -e \"\$H/db/n\" ] && [ \"\$(cat \"\$H/dbroot\")\" = mine ]"
t "a root password BHServe doesn't know stays, and is told" "echo -n theirs > \"\$H/dbroot\"; b _test db root-ready | grep -q \"doesn't know\" && [ \"\$(cat \"\$H/dbroot\")\" = theirs ]"
t "a new server's root gets an empty password" "echo -n invalid > \"\$H/dbroot\"; b _test db root-ready && [ ! -s \"\$H/dbroot\" ]"
t "a database made by hand is not a site's" "rm \"\$H/db/shop\"; b db create shop; b site rm shop --purge; [ -e \"\$H/db/shop\" ] && [ ! -e \"\$W/shop\" ]"
t "nor one that differs in capitals" "rm \"\$H/db/shop\"; b db create Shop; [ ! -e \"\$H/sites-meta/shop.db\" ]"
if [ "$(id -u)" != 0 ]; then t "no new database when the sites' ones can't be read" "chmod 000 \"\$H/sites-meta/shop.db\"; ! b db create x && [ ! -e \"\$H/db/x\" ]"; fi
t "root's login that can't be looked at is not changed" ": > \"\$H/dbblind\"; echo -n theirs > \"\$H/dbroot\"; ! b _test db root-ready && [ \"\$(cat \"\$H/dbroot\")\" = theirs ]"
t "a newly installed server gets the saved password" "echo -n mine > \"\$H/config/db-root.pw\"; echo -n invalid > \"\$H/dbroot\"; b _test db root-ready && [ \"\$(cat \"\$H/dbroot\")\" = mine ]"
t "a saved password that is not the server's is told" "echo -n mine > \"\$H/config/db-root.pw\"; echo -n theirs > \"\$H/dbroot\"; b _test db root-ready | grep -q \"doesn't know\""
if [ "$(uname)" = Linux ]; then t "the folder of a removed PostgreSQL is not used" "mkdir -p \"\$PC/usr/lib/postgresql/18/bin\"; b db create pgx --engine pg; grep createdb \"\$H/calls.log\""; fi
t "too long for PostgreSQL" "N=\$(printf 'a%.0s' \$(seq 64)); ! b db drop \$N --engine pg && ! grep -q dropdb \"\$H/calls.log\""
t "PHP by its word default" "b site php shop default && b site add d --php default && ! b site add e --php nonsense && D=\"\$(sed -n 's/.*php=\\(php@[0-9.]*\\).*/\\1/p' \"\$S/o.conf\")\" && grep -q \"php=\$D\" \"\$S/shop.conf\" && grep -q \"php=\$D\" \"\$S/d.conf\" && [ ! -e \"\$S/e.conf\" ]"
t "a site is not deleted with half of an answer" "! b site rm shop --purge --expect-path \"\$W/shop\" --expect-db > \"\$H/said\"; grep -q 'needs a value' \"\$H/said\" && [ -d \"\$W/shop\" ] && [ -e \"\$H/db/shop\" ] && [ -f \"\$S/shop.conf\" ]"
t "one name is one app" "! b pysite add app --dir \"\$W/fe\" --port 5001 > \"\$H/said\"; grep -q 'already the name of another app' \"\$H/said\" && [ ! -e \"\$H/py-sites/app.json\" ] && b nodesite add app --fe-dir \"\$W/fe\" --fe-port 3001"
t "two apps with one name from before can be changed and removed" "printf '{\n\"name\": \"app\",\n\"dir\": \"%s\",\n\"port\": \"5001\"\n}\n' \"\$W/fe\" > \"\$H/x\"; mkdir -p \"\$H/py-sites\"; mv \"\$H/x\" \"\$H/py-sites/app.json\"; b nodesite add app --fe-dir \"\$W/fe\" --fe-port 3002 && b site rm app && [ ! -e \"\$H/py-sites/app.json\" ] && [ ! -e \"\$H/node-sites/app.json\" ]"
t "WordPress that is there needs no database of ours" "mkdir -p \"\$W/mysql\"; : > \"\$W/mysql/wp-load.php\"; b site add mysql --type wordpress > \"\$H/said\" && grep -q 'already present' \"\$H/said\""
t "a wrong command is not repeated with its password" "! b dbb root-passwd --password sEcret > \"\$H/said\" 2>&1; grep -q 'bhserve dbb' \"\$H/said\" && ! grep -q sEcret \"\$H/said\""
t "no WordPress without a database" "! b site add mysql --type wordpress > \"\$H/said\"; grep -q 'not installed' \"\$H/said\" && [ -f \"\$S/mysql.conf\" ] && [ \"\$(ls \"\$W/mysql\")\" = index.php ]"
t "on Linux Shop is another database than shop" "echo 0 > \"\$H/dbtwo\"; b db create SHOP; b db drop SHOP; [ -f \"\$H/sites-meta/shop.db\" ]"
t "a site can't take the server's own database" "! b _test db site-new mysql mysql; [ ! -e \"\$H/sites-meta/mysql.db\" ]"
t "no database is made while a site is deleted" "$other; b db create x > \"\$H/said\"; kill \$P; grep -q 'is deleting the site' \"\$H/said\" && [ ! -e \"\$H/db/x\" ]"
t "phpMyAdmin's files are private and complete" "mkdir -p \"\$H/apps/phpmyadmin\"; b db root-passwd --password \"it's\"; D=\"\$H/apps/phpmyadmin\"; [ \"\$(ls -l \"\$D\"/*.php | grep -c '^-rw-------')\" = 3 ] && grep -qE \"blowfish_secret'\] = '[0-9a-f]{32}'\" \"\$D/config.inc.php\" && [ \"\$(cat \"\$H/config/db-root.pw\")\" = \"it's\" ] && ! grep -q \"'it.*'s'\" \"\$D\"/*.php && grep -qF \"'\$H/config/db-root.pw'\" \"\$D/bhserve-signon.php\" && grep -q 'END BH-LOCAL' \"\$D/bhserve-signon.php\" && ! grep -q '@@' \"\$D\"/*.php"
t "our login page is never taken for Adminer" "mkdir -p \"\$H/apps/adminer\"; cp \"\$ROOT/engine/adminer-login.php\" \"\$H/apps/adminer/index.php\"; ! b _test files tool adminer /tmp/x.sock \"\$ROOT/engine/adminer-login.php\" '' no && [ ! -e \"\$H/apps/adminer/adminer.php\" ]"
t "MongoDB" ": > \"\$H/has-mongodb\"; b db create mo --engine mongodb --password sEcret && b db create m2 --engine mongodb && b db list --json | grep -q '{\"name\":\"mo\",\"engine\":\"mongodb\",\"hasUser\":true,\"user\":\"mo\"}' && b db list | grep -q m2 && ! b db drop admin --engine mongodb && b db drop mo --engine mongodb && [ ! -e \"\$H/db/mongo-mo\" ] && $hidden"
t "MongoDB that is not installed, or does not run" "! b db create mo --engine mongodb > \"\$H/said\"; grep -q 'not installed' \"\$H/said\" && : > \"\$H/has-mongodb\" && : > \"\$H/mongodb-off\" && ! b db create mo --engine mongodb > \"\$H/said\"; grep -q 'start it first' \"\$H/said\""
t "MongoDB without PHP's part" ": > \"\$H/has-mongodb\"; : > \"\$H/php-without\"; ! b db create mo --engine mongodb > \"\$H/said\"; grep -q 'bhserve php mongodb' \"\$H/said\""
wait ${JOBS[@]+"${JOBS[@]}"}
for i in $(seq 1 $K); do cat "$T/result$i"; grep -q '^ok ' "$T/result$i" || FAIL=1; done
exit $FAIL
