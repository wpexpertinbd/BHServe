#!/bin/bash
# What is downloaded (crates/bhserve-core/src/get.rs): real downloads must leave the right files; and with a curl that
# fails, what is there must stay. Scratch folders only. Needs the internet.
#   cargo build -p bhserve-core && engine/tests/downloads.sh      (macOS and Linux)
#   ONLY="WordPress" picks the tests with this in their name.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)" && T="$(cd "$T" && pwd -P)" || exit 1; trap 'rm -rf "${T:?}"' EXIT
. "$ROOT/engine/tests/world.sh"
# A curl that goes wrong as $FAKE says, for addresses that end with $AT. The others are really downloaded, each of them once.
REAL_CURL="$(command -v curl)"; export REAL_CURL CACHE="$T/cache" FAKE="" AT=""; mkdir "$CACHE" "$T/bin"
cat > "$T/bin/curl" <<'C'
#!/bin/bash
to=""; args=(); for ((i = 1; i <= $#; i++)); do if [ "${!i}" = -o ]; then i=$((i + 1)); to="${!i}"; else args+=("${!i}"); fi; done
url="${!#}"; f="$CACHE/$(printf %s "$url" | tr -c 'A-Za-z0-9.\n' _)"
until mkdir "$f.lock" 2>/dev/null; do sleep 0.1; done
rc=0; [ -f "$f" ] || { "$REAL_CURL" "${args[@]}" -o "$f.part" && mv "$f.part" "$f"; } || rc=$?; rmdir "$f.lock"; [ "$rc" = 0 ] || exit "$rc"
if [ -n "$FAKE" ]; then case "$url" in *"$AT") case "$FAKE" in
  gone) echo "curl: (22) The requested URL returned error: 404" >&2; exit 22 ;;
  page) f="$CACHE/page"; echo "<html>please log in to this network</html>" > "$f" ;;
  empty) f=/dev/null ;;
  half) head -c 100000 "$f" > "$to"; exit ;;
esac ;; esac; fi
if [ -n "$to" ]; then cat "$f" > "$to"; else cat "$f"; fi
C
chmod +x "$T/bin/curl"
wrong() { FAKE="$1" AT="$2" b "${@:3}"; }
K=0; JOBS=()
t() { case "$1" in *"${ONLY:-}"*) ;; *) return 0 ;; esac; K=$((K+1)); ( out="$(set -e; use "$T/$K"; b init >/dev/null; export PATH="$T/bin:$PATH"; eval "$2" 2>&1)"; rc=$?; if [ "$rc" = 0 ]; then echo "ok    $1"; else echo "FAIL  $1"; echo "$out" | tail -12; fi ) > "$T/result$K" 2>&1 & JOBS+=($!); }
nothing_left() { [ -z "$(ls -d "$H"/tmp/get-* "$H"/apps/*.new "$H"/apps/*.old "$H"/*.new "$H"/*.old 2>/dev/null)" ]; }
pma='mkdir -p "$H/apps/phpmyadmin"; echo old > "$H/apps/phpmyadmin/index.php"; echo "mine" > "$H/apps/phpmyadmin/config.inc.php"'
pma_stays='[ "$(cat "$H/apps/phpmyadmin/index.php")" = old ] && [ "$(cat "$H/apps/phpmyadmin/config.inc.php")" = mine ] && nothing_left'

t "phpMyAdmin the first time" 'b _test get phpmyadmin install; A="$H/apps/phpmyadmin"; grep -q "\"name\": \"phpmyadmin\"" "$A/package.json"; [ -f "$A/index.php" ]; [ -d "$A/vendor" ]; [ -d "$A/js/dist" ]; nothing_left'
t "phpMyAdmin with its login, ready to use" 'b pma install; grep -q "auth_type" "$H/apps/phpmyadmin/config.inc.php"; [ -f "$S/phpmyadmin.conf" ]; nothing_left'
t "phpMyAdmin's update keeps its settings" "$pma"'; b _test get phpmyadmin update; [ "$(cat "$H/apps/phpmyadmin/config.inc.php")" = mine ] && ! grep -qx old "$H/apps/phpmyadmin/index.php" && nothing_left'
t "Adminer with MongoDB" ': > "$H/has-mongodb"; b _test adminer update; grep -q adminer.org "$H/apps/adminer/adminer.php"; grep -qi mongo "$H/apps/adminer/mongo.php"; grep -q BHServe "$H/apps/adminer/index.php"; nothing_left'
t "Adminer that is there is not downloaded again" 'mkdir -p "$H/apps/adminer"; echo mine > "$H/apps/adminer/adminer.php"; b _test adminer install; [ "$(cat "$H/apps/adminer/adminer.php")" = mine ]'
t "Adminer of before 2.0.1 gets its new name" 'mkdir -p "$H/apps/adminer"; echo "old @link https://www.adminer.org/" > "$H/apps/adminer/index.php"; b _test adminer install; [ "$(cat "$H/apps/adminer/adminer.php")" = "old @link https://www.adminer.org/" ] && grep -q BHServe "$H/apps/adminer/index.php"'
# The user's own files in the web tools' folders.
each_mine() { local f; for f; do [ "$(cat "$f")" = mine ] || { echo "not as it was: $f"; exit 1; }; done; }
own_pma() {
  local A="$H/apps/phpmyadmin" f; b pma install; mkdir -p "$A/tmp"
  for f in mine.php themes/mine/style.css js/mine/x.js libraries/mine.php; do mkdir -p "$(dirname "$A/$f")"; echo mine > "$A/$f"; done
  # The second one as after an update that was cut off before the login files were written, the third without the list.
  for f in 1 2 3; do
    b _test get phpmyadmin update; each_mine "$A/mine.php" "$A/themes/mine/style.css" "$A/js/mine/x.js" "$A/libraries/mine.php"
    grep -q auth_type "$A/config.inc.php"; [ -f "$A/bhserve-signon.php" ]; [ -f "$A/bhserve-logout.php" ]; nothing_left; [ $f != 2 ] || rm "$A/.bhserve-files"
  done
  b pma uninstall > "$H/said"; grep -q "left your other files" "$H/said"; [ ! -e "$S/phpmyadmin.conf" ]
  [ "$(cd "$A" && find . -type f | sort | tr '\n' ' ')" = "./.bhserve-files ./js/mine/x.js ./libraries/mine.php ./mine.php ./themes/mine/style.css " ]
  b db root-passwd; [ ! -e "$A/config.inc.php" ]
  b pma install; each_mine "$A/mine.php" "$A/themes/mine/style.css" "$A/js/mine/x.js" "$A/libraries/mine.php"; [ -f "$A/index.php" ]
}
t "phpMyAdmin with files of the user in it" own_pma
t "phpMyAdmin without any goes completely" 'b pma install; b pma uninstall; [ ! -e "$H/apps/phpmyadmin" ]'
t "Adminer beside a page of the user" 'A="$H/apps/adminer"; mkdir -p "$A"; echo mine > "$A/index.php"; echo mine > "$A/note.txt"; b _test adminer install > "$H/said"; b _test adminer update; b _test adminer-login; each_mine "$A/index.php" "$A/note.txt"; grep -q adminer.org "$A/adminer.php"; grep -q "your own page" "$H/said"; b adminer uninstall; [ "$(ls "$A" | tr "\n" " ")" = "index.php note.txt " ]; b adminer install; each_mine "$A/index.php" "$A/note.txt"; [ -f "$A/adminer.php" ]'
t "Adminer without any goes completely" 'b adminer install; [ -f "$H/apps/adminer/adminer.php" ]; b adminer uninstall; [ ! -e "$H/apps/adminer" ]'
wp() {
  printf '%s\n' "a'b\\c&/\$1 x" > "$H/config/db-root.pw"
  mkdir "$H/w"; b _test get wordpress "$H/w" shop_1; C="$H/w/wp-config.php"; cat "$C"
  [ -f "$H/w/wp-includes/version.php" ]; [ -f "$H/w/index.php" ]; [ ! -e "$H/w/wordpress" ]
  [ "$(grep -c "put your unique phrase" "$C")" = 0 ]; [ "$(grep -cE "'[A-Z_]+_(KEY|SALT)'" "$C")" = 8 ]
  [ "$(grep -oE "'[A-Z_]+_(KEY|SALT)', *'.*'" "$C" | cut -d, -f2- | sort -u | wc -l)" -eq 8 ]
  grep -q "'DB_NAME', 'shop_1'" "$C"; grep -q "'DB_USER', 'root'" "$C"; grep -qF "'a\\'b\\\\c&/\$1 x'" "$C"; nothing_left
}
t "WordPress, with a difficult password" wp
t "WordPress is not put over another site" 'mkdir "$H/w"; echo mine > "$H/w/index.php"; ! b _test get wordpress "$H/w" shop > "$H/said" || exit 1; grep "belongs to another site" "$H/said"; [ "$(ls "$H/w")" = index.php ] && [ "$(cat "$H/w/index.php")" = mine ]'
t "WordPress leaves the user's own files as they are" 'mkdir -p "$H/w/wp-content/themes/twentytwentyfive"; echo mine > "$H/w/wp-content/index.php.new.php"; for f in readme.html license.txt wp-content/index.php wp-content/themes/twentytwentyfive/style.css; do echo mine > "$H/w/$f"; done; b _test get wordpress "$H/w" shop; for f in readme.html license.txt wp-content/index.php wp-content/themes/twentytwentyfive/style.css; do [ "$(cat "$H/w/$f")" = mine ]; done; [ -f "$H/w/wp-content/themes/twentytwentyfive/functions.php" ]; [ -f "$H/w/wp-load.php" ]; [ "$(cat "$H/w/wp-content/index.php.new.php")" = mine ]; [ -z "$(find "$H/w" -name "*.part")" ]; nothing_left'
[ "$(uname)" = Linux ] || t "ionCube" 'b php ioncube 8.4; [ "$(ls "$H/ioncube/ioncube" | grep -c "^ioncube_loader_mac_.*so$")" -ge 5 ]; grep -q "ioncube_loader_mac_8.4.so" "$H/php/conf.d/8.4/00-ioncube.ini"; nothing_left'
t "WordPress that can't be downloaded: the site goes on" '! wrong gone latest.zip site add w --type wordpress > "$H/said" || exit 1; grep -q "not WordPress" "$H/said"; [ -f "$S/w.conf" ]; [ "$(ls "$W/w")" = index.php ]; nothing_left'
t "half of WordPress is not WordPress" 'mkdir "$H/w"; ! wrong half latest.zip _test get wordpress "$H/w" shop || exit 1; [ -z "$(ls "$H/w")" ] && nothing_left'
for how in gone page empty half; do
  t "phpMyAdmin, $how: the old one stays" "$pma; ! wrong $how all-languages.zip _test get phpmyadmin update || exit 1; $pma_stays"
  [ "$(uname)" = Linux ] || t "ionCube, $how: the old one stays" 'mkdir -p "$H/ioncube/ioncube"; echo old > "$H/ioncube/ioncube/x.so"; ! wrong '$how' 64.zip php ioncube 8.4 || exit 1; [ "$(cat "$H/ioncube/ioncube/x.so")" = old ] && nothing_left'
done
for how in gone page empty; do
  t "Adminer, $how: the old one stays" ': > "$H/has-mongodb"; mkdir -p "$H/apps/adminer"; for f in adminer.php mongo.php; do echo old > "$H/apps/adminer/$f"; done; ! wrong '$how' latest.php _test adminer update || exit 1; [ "$(cat "$H/apps/adminer/adminer.php" "$H/apps/adminer/mongo.php")" = "old
old" ] && nothing_left'
done
t "Adminer without its MongoDB part" ': > "$H/has-mongodb"; mkdir -p "$H/apps/adminer"; echo old > "$H/apps/adminer/mongo.php"; wrong page mongo.php _test adminer update; grep -q adminer.org "$H/apps/adminer/adminer.php" && [ ! -e "$H/apps/adminer/mongo.php" ]'
t "an update that was cut off in the middle" "$pma"'; mv "$H/apps/phpmyadmin" "$H/apps/phpmyadmin.old"; mkdir -p "$H/apps/phpmyadmin.new" "$H/tmp/get-phpmyadmin-99999"; ! wrong gone all-languages.zip _test get phpmyadmin update || exit 1; '"$pma_stays"
t "two updates at once" "$pma"'; b _test get phpmyadmin update & b _test get phpmyadmin update; wait $!; [ "$(cat "$H/apps/phpmyadmin/config.inc.php")" = mine ] && [ -f "$H/apps/phpmyadmin/libraries/constants.php" -o -d "$H/apps/phpmyadmin/libraries" ] && nothing_left'
t "a link in its place is not followed" 'mkdir -p "$H/apps" "$HOME/ext"; echo x > "$HOME/ext/keep"; ln -s "$HOME/ext" "$H/apps/phpmyadmin"; b _test get phpmyadmin update; [ -f "$HOME/ext/keep" ] && [ ! -L "$H/apps/phpmyadmin" ]'

FAIL=0; for ((i = 1; i <= K; i++)); do wait "${JOBS[$((i-1))]}"; cat "$T/result$i"; grep -q '^FAIL' "$T/result$i" && FAIL=1; done
exit "$FAIL"
