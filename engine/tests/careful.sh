#!/bin/bash
# Where the new engine is more careful than the old one was (compare-files.sh has what is the same): deleting, undoing,
# two commands at once, and results that have to be told. Scratch folders only; no servers, no admin rights.
#   cargo build -p bhserve-core && engine/tests/careful.sh      (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"; [ -x "$NEW" ] || { echo "not built: $NEW"; exit 1; }
T="$(mktemp -d)" && T="$(cd "$T" && pwd -P)" || exit 1; trap 'chmod -R u+rwx "${T:?}"; rm -rf "${T:?}"' EXIT
mkdir "$T/engine"; cp "$ROOT"/engine/{platform-linux.sh,adminer-login.php,mongo-admin.php} "$NEW" "$T/engine/"
sed '/^case "${1:-doctor}" in$/,$d' "$ROOT/engine/bhserve" > "$T/engine/lib.sh"
export BHSERVE_GUI=1 ENGINE_LIB="$T/engine/lib.sh"
b() { /bin/bash "$ROOT/engine/tests/stand-ins.sh" "$@" </dev/null 2>&1; }
use() { export HOME="$1" BHSERVE_HOME="$1/.bhserve"; H="$BHSERVE_HOME"; S="$H/nginx/sites"; W="$HOME/BHServe/www"; }
use "$T/start"; mkdir -p "$W/fe"
{ b cmd_init && b cmd_site add shop --type php && b cmd_site add o && b cmd_nodesite add app --fe-dir "$W/fe" --fe-port 3000; } >/dev/null || { echo "FAIL  the start"; exit 1; }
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
all_goes='b cmd_site rm shop --purge; [ ! -e "$W/shop" ] && [ ! -e "$H/db/shop" ] && [ ! -e "$S/shop.conf" ] && [ ! -e "$H/run/removing" ]'
stays='b cmd_site rm shop --purge; [ -d "$W/shop" ] && [ ! -e "$S/shop.conf" ]'
keeps='b cmd_site rm shop --purge; [ -e "$H/db/shop" ] && [ ! -e "$W/shop" ]'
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
t "an app added with a folder from here" "cd \"\$W\"; b cmd_nodesite add rel --fe-dir shop --fe-port 3009; grep -qF '\"fe_dir\": \"'\"\$W/shop\"'\"' \"\$H/node-sites/rel.json\" && $stays"
t "an older app with a folder nobody knows" "sed 's#\"fe_dir\": .*#\"fe_dir\": \"./shop\",#' \"\$H/node-sites/app.json\" > \"\$H/x\"; mv \"\$H/x\" \"\$H/node-sites/app.json\"; b cmd_site rm shop --purge; [ -d \"\$W/shop\" ] && [ -e \"\$H/db/shop\" ]"
if [ "$(id -u)" != 0 ]; then
  t "a folder of another site that can't be read" "mkdir -p \"\$W/shop/private/app\"; one \"root \$W/shop/private/app;\"; chmod 000 \"\$W/shop/private\"; b cmd_site rm shop --purge; chmod 700 \"\$W/shop/private\" && [ -e \"\$H/db/shop\" ]"
  t "a file that can't be deleted is no half removal" "mkdir \"\$H/keep\"; mv \"\$S/shop.conf\" \"\$H/keep/\"; ln -s \"\$H/keep/shop.conf\" \"\$S/shop.conf\"; chmod 500 \"\$H/sites-meta\"; ! b cmd_site rm shop; chmod 700 \"\$H/sites-meta\"; [ -L \"\$S/shop.conf\" ] && [ -f \"\$H/sites-meta/shop.db\" ]"
fi
t "BHServe's own folder" "b cmd_site root shop \"\$H/run\"; : > \"\$H/run/x\"; b cmd_site rm shop --purge; [ -e \"\$H/run/x\" ]"
t "WordPress with its settings one folder up" "mkdir \"\$W/o/pub\"; b cmd_site root o \"\$W/o/pub\"; echo \"define('DB_NAME', 'shop');\" > \"\$W/o/wp-config.php\"; $keeps"
t "settings on several lines" "printf \"define(\\n 'DB_NAME',\\n 'shop'\\n);\" > \"\$W/o/wp-config.php\"; $keeps"
t "the database's name in other letters" "echo 'DB_DATABASE=Shop' > \"\$W/o/.env\"; $keeps"
t "a Node site takes over the name: the database is no longer its own" "b cmd_nodesite add shop --fe-dir \"\$W/fe\" --fe-port 3010; b cmd_site rm shop --purge; [ -e \"\$H/db/shop\" ] && [ ! -e \"\$H/node-sites/shop.json\" ]"

# The new engine disappears after the database went: the old code must not delete by the old plan.
t "no change of engine in the middle" "b eval 'eval \"real_\$(declare -f bh_files_ask)\"; bh_files_ask(){ case \"\$*\" in *delete-folder*) return 127 ;; esac; real_bh_files_ask \"\$@\"; }; cmd_site rm shop --purge'; [ -d \"\$W/shop\" ] && [ -f \"\$S/shop.conf\" ] && [ ! -e \"\$H/db/shop\" ]"
t "another folder under the same name" "b eval 'eval \"real_\$(declare -f bh_db)\"; bh_db(){ real_bh_db \"\$@\"; mv \"\$HOME/BHServe/www/shop\" \"\$HOME/was\"; mkdir \"\$HOME/BHServe/www/shop\"; echo x > \"\$HOME/BHServe/www/shop/mine\"; }; cmd_site rm shop --purge'; [ -f \"\$W/shop/mine\" ] && [ -f \"\$S/shop.conf\" ]"
other='sleep 60 & P=$!; echo "$P sh.op" > "$H/run/removing"'
t "nothing else changes while a site is deleted" "$other; b cmd_site add sh-op --type php > \"\$H/said\"; grep -q 'is deleting the site sh.op' \"\$H/said\" && [ ! -e \"\$S/sh-op.conf\" ] && [ ! -e \"\$H/db/sh_op\" ] && ! b cmd_config set http_port 81; R=\$?; kill \$P; [ \$R = 0 ]"
t "(control) and it does when that has ended" "echo '99999999 sh.op' > \"\$H/run/removing\"; b cmd_config set http_port 81"

t "a reload that fails is told" "! b eval 'maybe_reload_nginx(){ return 1; }; cmd_site php shop 8.4' && grep -q 'php=php@8.4' \"\$S/shop.conf\""
t "(control) one that works" "b eval 'maybe_reload_nginx(){ return 0; }; cmd_site php shop 8.4'"
t "a next step gets its words, not files or a second name" "b eval 'ols_site_file(){ echo \"<\$1>\"; }; bh_files_ask(){ echo \"next ols-site a *\"; }; bh_files x' | grep -qxF '<a *>'"
t "HTTPS stays when its removal fails" "echo c > \"\$H/certs/app.test.pem\"; echo k > \"\$H/certs/app.test-key.pem\"; echo broken > \"\$H/node-sites/app.json\"; ! b cmd_unsecure app.test && [ \"\$(cat \"\$H/certs/app.test.pem\" \"\$H/certs/app.test-key.pem\")\" = \$'c\\nk' ]"
t "HTTPS stays when the site file can not be changed" "echo c > \"\$H/certs/lost.test.pem\"; echo k > \"\$H/certs/lost.test-key.pem\"; printf '# bhserve-meta server=node\nserver {\n    listen 127.0.0.1:18443 ssl;\n    server_name lost.test;\n    ssl_certificate %s/certs/lost.test.pem;\n}\n' \"\$H\" > \"\$H/nginx/sites/lost.conf\"; ! b cmd_unsecure lost.test; R=\$?; [ -f \"\$H/certs/lost.test.pem\" ] && [ -f \"\$H/certs/lost.test-key.pem\" ] || R=1; rm -f \"\$H/nginx/sites/lost.conf\" \"\$H/certs/lost.\"*; [ \$R = 0 ]"
t "(control) HTTPS goes" "echo c > \"\$H/certs/shop.test.pem\"; echo k > \"\$H/certs/shop.test-key.pem\"; b cmd_unsecure shop.test && [ -z \"\$(ls \"\$H/certs\" | grep shop)\" ]"
crt='has(){ grep -qx "$2" "$H/certs/$1.pem" && grep -qx "$2" "$H/certs/$1-key.pem"; }; : > "$H/has-mkcert"'
t "a certificate for every name of the site" "$crt; b cmd_site subdomain add shop api; b cmd_secure shop.test | grep 'secured: https://shop.test' && has shop.test 'shop.test api.shop.test' && grep -q 'certs/shop.test.pem;' \"\$S/shop.conf\" && grep -q restarted \"\$H/restarts\" && [ \"\$(ls -l \"\$H/certs/shop.test-key.pem\" | cut -c1-10)\" = -rw------- ] && [ -z \"\$(ls \"\$H/run\" | grep cert-)\" ]"
t "a site keeps the certificate it has when a new one fails" "$crt; b cmd_secure shop.test; cat \"\$H/certs/\"* > \"\$H/was\"; rm \"\$H/restarts\"; : > \"\$H/mkcert-breaks\"; ! b cmd_resecure shop.test > \"\$H/said\" && grep -q 'the key is broken' \"\$H/said\" && cat \"\$H/certs/\"* | cmp - \"\$H/was\" && [ ! -e \"\$H/restarts\" ]"
t "no HTTPS without its nginx file" "$crt; echo broken > \"\$H/node-sites/app.json\"; ! b cmd_secure app.test && [ \"\$(cat \"\$H/certs/app.test\"*)\" = \$'key\ncert' ]"
t "a new subdomain gets into the certificate" "$crt; b cmd_secure shop.test; b cmd_site subdomain add shop api | grep reissued && has shop.test 'shop.test api.shop.test'"
t "a new subdomain stays without a new certificate" "$crt; b cmd_secure shop.test; : > \"\$H/mkcert-breaks\"; b cmd_site subdomain add shop api | grep 'could not reissue' && has shop.test shop.test && grep -q 'server_name shop.test api.shop.test' \"\$S/shop.conf\""
t "an address without a site, and what is none" "$crt; b cmd_secure other.test && has other.test other.test && for d in -install ../x a/b 'a b'; do ! b cmd_secure \"\$d\" || exit 1; done; [ \"\$(ls \"\$H/certs\" | grep -vc '^app')\" = 2 ]"
t "a new site has HTTPS at once" "$crt; b cmd_site add fresh | grep 'HTTPS enabled' && has fresh.test fresh.test && grep -q ssl \"\$S/fresh.conf\" && b real_node_secure n.test && has n.test n.test"
t "a site without the ending in the name of another" "$crt; b cmd_site add shop.x --https off; b cmd_secure shop.x.test && has shop.x.test shop.x.test && ! grep -q ssl_certificate \"\$S/shop.conf\""
t "old site files get their address before a start" "printf 'server {\n  listen 80;\n\tlisten 443 ssl;\n  listen [::1]:80;\n  # é listen 80;\n}' > \"\$S/m.conf\"; b bh_files nginx all && [ \"\$(cat \"\$S/m.conf\")\" = \"\$(printf 'server {\n  listen 127.0.0.1:%s;\n\tlisten 127.0.0.1:%s ssl;\n  listen [::1]:80;\n  # é listen 80;\n}' \$(b listen_port 80) \$(b listen_port 443))\" ]"
for p in 'x)(/|$) { return 200; } location ~ (y' 'a;b' "a'b" 'a"b' 'a}b'; do
  export P="$p"; t "API paths: $p" "! b cmd_nodesite add n --fe-dir \"\$W/fe\" --fe-port 3020 --be-dir \"\$W/fe\" --be-cmd x --be-port 3021 --api-paths \"\$P\" && [ ! -e \"\$S/n.conf\" ]"
done
t "API paths already saved that way" "b cmd_nodesite add n --fe-dir \"\$W/fe\" --fe-port 3020 --be-dir \"\$W/fe\" --be-cmd x --be-port 3021; sed 's#\"api_paths\": .*#\"api_paths\": \"x) { } y\"#' \"\$H/node-sites/n.json\" > \"\$H/x\"; mv \"\$H/x\" \"\$H/node-sites/n.json\"; ! b cmd_config set http_port 81 && ! grep -q '127.0.0.1:81;' \"\$S/shop.conf\""
t "the same port in two spellings" "! b cmd_nodesite add n --fe-dir \"\$W/fe\" --fe-port 3000 --be-dir \"\$W/fe\" --be-cmd x --be-port 03000"
t "a PHP site is not removed as a Node site" "! b cmd_nodesite rm shop && ! b cmd_pysite rm app && [ -f \"\$S/shop.conf\" ] && [ -f \"\$H/sites-meta/shop.db\" ] && [ -f \"\$H/node-sites/app.json\" ]"
t "an old Node site is not removed as a Python site" "sed 's/server=node/server=proxy/' \"\$S/app.conf\" > \"\$H/x\"; mv \"\$H/x\" \"\$S/app.conf\"; ! b cmd_pysite rm app && [ -f \"\$H/node-sites/app.json\" ] && b cmd_nodesite rm app && [ ! -e \"\$S/app.conf\" ]"
t "a refused removal leaves the app running" "$other; b eval 'node_stop_proc(){ echo stopped >> \"\$BHSERVE_HOME/stops\"; }; cmd_nodesite rm app'; kill \$P; [ ! -e \"\$H/stops\" ] && [ -f \"\$H/node-sites/app.json\" ]"
t "an old copy beside the files that are taken in" "one 'include more/*.conf;'; mkdir \"\$H/nginx/more\"; echo \"root \$W/shop;\" > \"\$H/nginx/more/a.conf.bak\"; $all_goes"
t "another program has the number by now" "$other; touch -t 202001010000 \"\$H/run/removing\"; b cmd_config set http_port 81; R=\$?; kill \$P; [ \$R = 0 ]"
t "a running app keeps running when the change is refused" "b eval 'node_stop_proc(){ echo stopped >> \"\$BHSERVE_HOME/stops\"; }; bh_files_ask(){ echo \"no x\"; return 1; }; cmd_nodesite add app --fe-dir /x --fe-port 3001'; [ ! -e \"\$H/stops\" ]"
t "a sites folder with a comma" "b cmd_config set sites_root \"\$HOME/Work, Personal\"; b cmd_site add c; [ -f \"\$HOME/Work, Personal/c/index.php\" ]"
t "a folder's name that is no text" "! \"\$NEW\" _files --prefix p --nginx n --user u --group g -- site root shop \"\$HOME/\"\$'\\xff'"
t "a subdomain of an app whose settings can't be read" "printf '\\377' > \"\$H/node-sites/app.json\"; ! b cmd_site subdomain add shop app.test > \"\$H/said\" && grep -q 'already used' \"\$H/said\""
# ── databases and web tools ──
hidden="! grep -qi 'secret' \"\$H/calls.log\""
t "a password is on no command line" "for e in mysql pg; do BHSERVE_DB_PASSWORD=sEcret1 b cmd_db create n --engine \$e; b cmd_db passwd n --engine \$e --password sEcret2; done; BHSERVE_DB_PASSWORD=sEcret3 b cmd_db root-passwd; b cmd_site add later --type php; grep -q createdb \"\$H/calls.log\" && [ \"\$(cat \"\$H/dbusers/n\" \"\$H/dbusers/pg-n\" \"\$H/dbroot\")\" = sEcret2sEcret2sEcret3 ] && $hidden"
t "a password with everything in it" "P=\$'\\\\'\"' \\\"\\\$\\\$; DROP DATABASE shop; -- ü\"; for e in mysql pg; do b cmd_db create n --engine \$e --password \"\$P\"; done; [ \"\$(cat \"\$H/dbusers/n\")\" = \"\$P\" ] && [ \"\$(cat \"\$H/dbusers/pg-n\")\" = \"\$P\" ] && [ -e \"\$H/db/shop\" ]"
for n in mysql MySQL sys information_schema; do t "the server's own database $n" "! b cmd_db drop $n && ! b cmd_db create $n && ! grep -q DROP \"\$H/sql.log\""; done
t "PostgreSQL's own database" "! b cmd_db drop postgres --engine pg && ! grep -q dropdb \"\$H/calls.log\""
t "a database with the name of a login" "for n in root \"\$USER\"; do b cmd_db create \$n && ! b cmd_db passwd \$n --password x && ! b cmd_db create \$n --password x && b cmd_db drop \$n || exit 1; done; ! grep -q USER \"\$H/sql.log\" && [ ! -e \"\$H/db/root\" ]"
t "a user for a_b gets no other database" "b cmd_db create a_b --password x; grep -qF 'ON \`a\\_b\`.*' \"\$H/sql.log\""
t "the database's own words are told" ": > \"\$H/dbdown\"; b cmd_db create x > \"\$H/said\"; grep -q \"ERROR 2002\" \"\$H/said\" && grep -q 'is the server running' \"\$H/said\""
t "root's password that could not be changed is not saved" ": > \"\$H/dbdown\"; echo -n old > \"\$H/config/db-root.pw\"; ! b cmd_db root-passwd --password new && [ \"\$(cat \"\$H/config/db-root.pw\")\" = old ]"
t "root's password that can not be saved is not changed" "chmod 500 \"\$H/config\"; ! b cmd_db root-passwd --password new; R=\$?; chmod 700 \"\$H/config\"; [ \$R = 0 ] && [ ! -e \"\$H/dbroot\" ]"
t "root's saved password opens the door" ": > \"\$H/dbown\"; b cmd_db root-passwd --password one && b cmd_db root-passwd --password two && b cmd_db create x && [ \"\$(b cmd_db root-status)\" = set ] && [ -e \"\$H/db/x\" ] && [ \"\$(ls -l \"\$H/config/db-root.pw\" | cut -c1-10)\" = -rw------- ]"
t "a login that may do nothing is not taken" ": > \"\$H/dbanyone\"; b cmd_db create x && [ -e \"\$H/db/x\" ]"
t "a site does not take root's password away" "b cmd_db root-passwd --password mine; b bh_db root-ready && b bh_db site-new n n && [ \"\$(cat \"\$H/dbroot\")\" = mine ]"
t "a root password BHServe doesn't know stays, and is told" "echo -n theirs > \"\$H/dbroot\"; b bh_db root-ready | grep -q \"doesn't know\" && [ \"\$(cat \"\$H/dbroot\")\" = theirs ]"
t "a new server's root gets an empty password" "echo -n invalid > \"\$H/dbroot\"; b bh_db root-ready && [ ! -s \"\$H/dbroot\" ]"
t "a database made by hand is not a site's" "rm \"\$H/db/shop\"; b cmd_db create shop; b cmd_site rm shop --purge; [ -e \"\$H/db/shop\" ] && [ ! -e \"\$W/shop\" ]"
t "nor one that differs in capitals" "rm \"\$H/db/shop\"; b cmd_db create Shop; [ ! -e \"\$H/sites-meta/shop.db\" ]"
if [ "$(id -u)" != 0 ]; then t "no new database when the sites' ones can't be read" "chmod 000 \"\$H/sites-meta/shop.db\"; ! b cmd_db create x && [ ! -e \"\$H/db/x\" ]"; fi
t "root's login that can't be looked at is not changed" ": > \"\$H/dbblind\"; echo -n theirs > \"\$H/dbroot\"; ! b bh_db root-ready && [ \"\$(cat \"\$H/dbroot\")\" = theirs ]"
t "a newly installed server gets the saved password" "echo -n mine > \"\$H/config/db-root.pw\"; echo -n invalid > \"\$H/dbroot\"; b bh_db root-ready && [ \"\$(cat \"\$H/dbroot\")\" = mine ]"
t "a saved password that is not the server's is told" "echo -n mine > \"\$H/config/db-root.pw\"; echo -n theirs > \"\$H/dbroot\"; b bh_db root-ready | grep -q \"doesn't know\""
t "too long for PostgreSQL" "N=\$(printf 'a%.0s' \$(seq 64)); ! b cmd_db drop \$N --engine pg && ! grep -q dropdb \"\$H/calls.log\""
t "no WordPress without a database" "b cmd_site add mysql --type wordpress > \"\$H/said\"; grep -q 'not installed' \"\$H/said\" && ! grep -q 'wordpress in' \"\$H/said\" && [ -f \"\$S/mysql.conf\" ]"
t "root on Linux: the names are checked before the old code does it" ": > \"\$H/dbown\"; echo -n x > \"\$H/dbroot\"; for n in mysql a-b; do b eval \"bh_db_more=(--or-old yes); bh_db drop \$n mysql\"; [ \$? = 1 ] || exit 1; done; b eval 'bh_db_more=(--or-old yes); bh_db drop shop mysql'; [ \$? = 64 ]"
t "the old code keeps a needed login too" "b eval 'bh_db(){ return 64; }; cmd_db create root; cmd_db drop root; cmd_db drop shop'; grep -c 'DROP USER' \"\$H/sql.log\" | grep -qx 1"
t "on Linux Shop is another database than shop" "echo 0 > \"\$H/dbtwo\"; b cmd_db create SHOP; b cmd_db drop SHOP; [ -f \"\$H/sites-meta/shop.db\" ]"
old="b eval 'bh_db(){ return 64; };"
t "the old code: made by hand is not a site's" "rm \"\$H/db/shop\"; $old cmd_db create shop'; [ ! -e \"\$H/sites-meta/shop.db\" ]"
t "the old code: root's password and its copy" "$old cmd_db root-passwd --password one' && [ \"\$(cat \"\$H/config/db-root.pw\")\" = one ] && : > \"\$H/dbdown\" && ! $old cmd_db root-passwd --password two' && [ \"\$(cat \"\$H/config/db-root.pw\" \"\$H/dbroot\")\" = oneone ] && [ ! -e \"\$H/config/db-root.pw.new\" ]"
t "a site can't take the server's own database" "! b eval 'bh_db_more=(--or-old yes); bh_db site-new mysql mysql'; [ ! -e \"\$H/sites-meta/mysql.db\" ]"
t "no database is made while a site is deleted" "$other; b cmd_db create x > \"\$H/said\"; kill \$P; grep -q 'is deleting the site' \"\$H/said\" && [ ! -e \"\$H/db/x\" ]"
t "phpMyAdmin's files are private and complete" "mkdir -p \"\$H/apps/phpmyadmin\"; b cmd_db root-passwd --password \"it's\"; D=\"\$H/apps/phpmyadmin\"; [ \"\$(ls -l \"\$D\"/*.php | grep -c '^-rw-------')\" = 3 ] && grep -qE \"blowfish_secret'\] = '[0-9a-f]{32}'\" \"\$D/config.inc.php\" && [ \"\$(cat \"\$H/config/db-root.pw\")\" = \"it's\" ] && ! grep -q \"'it.*'s'\" \"\$D\"/*.php && grep -qF \"'\$H/config/db-root.pw'\" \"\$D/bhserve-signon.php\" && grep -q 'END BH-LOCAL' \"\$D/bhserve-signon.php\" && ! grep -q '@@' \"\$D\"/*.php"
t "our login page is never taken for Adminer" "mkdir -p \"\$H/apps/adminer\"; cp \"\$ROOT/engine/adminer-login.php\" \"\$H/apps/adminer/index.php\"; ! b cmd_adminer _login && [ ! -e \"\$H/apps/adminer/adminer.php\" ]"
mongo="svc_installed(){ :; }; mongo_up(){ :; }; mongo_php(){ echo php@8.5; }; php_cli(){ echo \"\\\$_fake/php\"; }"
t "MongoDB" "m(){ b eval \"$mongo; cmd_db \$*\"; }; m create mo --engine mongodb --password sEcret && m create m2 --engine mongodb && m list --json | grep -q '{\"name\":\"mo\",\"engine\":\"mongodb\",\"hasUser\":true,\"user\":\"mo\"}' && m list | grep -q m2 && ! m drop admin --engine mongodb && m drop mo --engine mongodb && [ ! -e \"\$H/db/mongo-mo\" ] && $hidden"
t "MongoDB without PHP's part" "! b eval 'svc_installed(){ :; }; mongo_up(){ :; }; mongo_php(){ return 1; }; cmd_db create mo --engine mongodb' > \"\$H/said\"; grep -q 'bhserve php mongodb' \"\$H/said\""
t "the old code: a WordPress site gets root's password" "printf %s \"a'b\\\\c/&d put your unique phrase here\" > \"\$H/config/db-root.pw\"; mkdir \"\$H/wp\"; echo \"x database_name_here username_here 'password_here'\" > \"\$H/wp/wp-config-sample.php\"; echo 'k put your unique phrase here' >> \"\$H/wp/wp-config-sample.php\"; sed -n '/^site_install_wordpress/,/^}/p' \"\$ENGINE_LIB\" > \"\$H/f\"; b eval '. \"\$BHSERVE_HOME/f\"; bh_get(){ return 64; }; curl(){ echo salt; }; unzip(){ :; }; cp(){ if [ \"\$1\" = -R ]; then :; else command cp \"\$@\"; fi; }; site_install_wordpress \"\$BHSERVE_HOME/wp\" db1'; grep -qF \"x db1 root 'a\\\\'b\\\\\\\\c/&d put your unique phrase here'\" \"\$H/wp/wp-config.php\" && grep -qx salt \"\$H/wp/wp-config.php\""
wait ${JOBS[@]+"${JOBS[@]}"}
for i in $(seq 1 $K); do cat "$T/result$i"; grep -q '^ok ' "$T/result$i" || FAIL=1; done
exit $FAIL
