#!/bin/bash
# Where the new engine is more careful than the old one was (compare-files.sh has what is the same): deleting, undoing,
# two commands at once, and results that have to be told. Scratch folders only; no servers, no admin rights.
#   cargo build -p bhserve-core && engine/tests/careful.sh      (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"; [ -x "$NEW" ] || { echo "not built: $NEW"; exit 1; }
T="$(mktemp -d)" && T="$(cd "$T" && pwd -P)" || exit 1; trap 'chmod -R u+rwx "${T:?}"; rm -rf "${T:?}"' EXIT
mkdir "$T/engine"; cp "$ROOT/engine/platform-linux.sh" "$NEW" "$T/engine/"
sed '/^case "${1:-doctor}" in$/,$d' "$ROOT/engine/bhserve" > "$T/engine/lib.sh"
export BHSERVE_GUI=1 ENGINE_LIB="$T/engine/lib.sh"
b() { /bin/bash "$ROOT/engine/tests/stand-ins.sh" "$@" </dev/null 2>&1; }
use() { export HOME="$1" BHSERVE_HOME="$1/.bhserve"; H="$BHSERVE_HOME"; S="$H/nginx/sites"; W="$HOME/BHServe/www"; }
use "$T/start"; mkdir -p "$W/fe"
{ b cmd_init && b cmd_site add shop --type php && b cmd_site add o && b cmd_nodesite add app --fe-dir "$W/fe" --fe-port 3000; } >/dev/null || { echo "FAIL  the start"; exit 1; }
[ -e "$H/db/shop" ] && [ -f "$H/sites-meta/shop.db" ] || { echo "FAIL  the start has no database"; exit 1; }
K=0; FAIL=0; JOBS=()
# what, commands (in a copy of the start, the test's last result decides)
t() {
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
t "another folder under the same name" "b eval 'eval \"real_\$(declare -f mysql_run)\"; mysql_run(){ real_mysql_run \"\$@\"; mv \"\$HOME/BHServe/www/shop\" \"\$HOME/was\"; mkdir \"\$HOME/BHServe/www/shop\"; echo x > \"\$HOME/BHServe/www/shop/mine\"; }; cmd_site rm shop --purge'; [ -f \"\$W/shop/mine\" ] && [ -f \"\$S/shop.conf\" ]"
other='sleep 60 & P=$!; echo "$P sh.op" > "$H/run/removing"'
t "nothing else changes while a site is deleted" "$other; b cmd_site add sh-op --type php > \"\$H/said\"; grep -q 'is deleting the site sh.op' \"\$H/said\" && [ ! -e \"\$S/sh-op.conf\" ] && [ ! -e \"\$H/db/sh_op\" ] && ! b cmd_config set http_port 81; R=\$?; kill \$P; [ \$R = 0 ]"
t "(control) and it does when that has ended" "echo '99999999 sh.op' > \"\$H/run/removing\"; b cmd_config set http_port 81"

t "a reload that fails is told" "! b eval 'maybe_reload_nginx(){ return 1; }; cmd_site php shop 8.4' && grep -q 'php=php@8.4' \"\$S/shop.conf\""
t "(control) one that works" "b eval 'maybe_reload_nginx(){ return 0; }; cmd_site php shop 8.4'"
t "a next step gets its words, not files or a second name" "b eval 'ols_site_file(){ echo \"<\$1>\"; }; bh_files_ask(){ echo \"next ols-site a *\"; }; bh_files x' | grep -qxF '<a *>'"
t "HTTPS stays when its removal fails" "echo c > \"\$H/certs/app.test.pem\"; echo k > \"\$H/certs/app.test-key.pem\"; echo broken > \"\$H/node-sites/app.json\"; ! b cmd_unsecure app.test && [ \"\$(cat \"\$H/certs/app.test.pem\" \"\$H/certs/app.test-key.pem\")\" = \$'c\\nk' ]"
t "(control) HTTPS goes" "echo c > \"\$H/certs/shop.test.pem\"; echo k > \"\$H/certs/shop.test-key.pem\"; b cmd_unsecure shop.test && [ -z \"\$(ls \"\$H/certs\" | grep shop)\" ]"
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
wait ${JOBS[@]+"${JOBS[@]}"}
for i in $(seq 1 $K); do cat "$T/result$i"; grep -q '^ok ' "$T/result$i" || FAIL=1; done
exit $FAIL
