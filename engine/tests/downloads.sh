#!/bin/bash
# What is downloaded, by the old engine and by the new one (crates/bhserve-core/src/get.rs): real downloads must leave the
# same files; and with a curl that fails, what is there must stay. Scratch folders only. Needs the internet.
#   cargo build -p bhserve-core && engine/tests/downloads.sh      (macOS and Linux)
#   ONLY="WordPress" picks the tests with this in their name.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"; [ -x "$NEW" ] || { echo "not built: $NEW"; exit 1; }
# Linux has no old engine any more since 2.7: there OLD_ENGINE is the "engine" folder of version 2.6.0.
OLD_ENGINE="${OLD_ENGINE:-$([ "$(uname)" = Linux ] || echo "$ROOT/engine")}"
[ -n "$OLD_ENGINE" ] || { echo "SKIP  no old engine to compare with (OLD_ENGINE)"; exit 0; }
T="$(mktemp -d)" && T="$(cd "$T" && pwd -P)" || exit 1; trap 'rm -rf "${T:?}"' EXIT
mkdir "$T/old" "$T/new" "$T/bin"
for d in old new; do
  E="$ROOT/engine"; [ $d = new ] || E="$OLD_ENGINE"
  cp "$E/platform-linux.sh" "$E/adminer-login.php" "$T/$d/"; sed '/^case "${1:-doctor}" in$/,$d' "$E/bhserve" > "$T/$d/lib.sh"
done
cp "$NEW" "$T/new/bhserve-engine"
export BHSERVE_GUI=1
run() { local which="$1"; shift; ENGINE_LIB="$T/$which/lib.sh" /bin/bash "$ROOT/engine/tests/stand-ins.sh" "$@" </dev/null 2>&1; }
use() { export HOME="$T/$1" BHSERVE_HOME="$T/$1/.bhserve"; H="$BHSERVE_HOME"; mkdir -p "$HOME"; run old cmd_init >/dev/null; }
# A curl that goes wrong as $FAKE says, for addresses that end with $AT. The others are really downloaded, each of them once.
REAL_CURL="$(command -v curl)"; export REAL_CURL CACHE="$T/cache" FAKE="" AT=""; mkdir "$CACHE"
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
export T_BIN="$T/bin"
wrong() { FAKE="$1" AT="$2" run new "${@:3}"; }
K=0; JOBS=()
t() { case "$1" in *"${ONLY:-}"*) ;; *) return 0 ;; esac; K=$((K+1)); ( out="$(set -e; use "$K"; eval "$2" 2>&1)"; rc=$?; if [ "$rc" = 0 ]; then echo "ok    $1"; else echo "FAIL  $1"; echo "$out" | tail -12; fi ) > "$T/result$K" 2>&1 & JOBS+=($!); }
# The same command by both, then the same files in this folder. (The words are the same too, but for the times.)
both() { local dir="$1"; shift
  H1="$H"; run old "$@" > "$T/said$K.old" || { cat "$T/said$K.old"; return 1; }; mv "$H1/$dir" "$H1/by-old"; rm -f "$H1"/run/*.lock
  run new "$@" > "$T/said$K.new" || { cat "$T/said$K.new"; return 1; }; diff "$T/said$K.old" "$T/said$K.new" && diff -r -x config.inc.php -x "loaders.zip" -x ".bundle-*" "$H1/by-old" "$H1/$dir"; }
nothing_left() { [ -z "$(ls -d "$H"/tmp/get-* "$H"/apps/*.new "$H"/apps/*.old "$H"/*.new "$H"/*.old 2>/dev/null)" ]; }
pma='mkdir -p "$H/apps/phpmyadmin"; echo old > "$H/apps/phpmyadmin/index.php"; echo "mine" > "$H/apps/phpmyadmin/config.inc.php"'
pma_stays='[ "$(cat "$H/apps/phpmyadmin/index.php")" = old ] && [ "$(cat "$H/apps/phpmyadmin/config.inc.php")" = mine ] && nothing_left'

t "phpMyAdmin the first time" 'both apps/phpmyadmin pma_files install; nothing_left'
t "phpMyAdmin's update keeps its settings" "$pma"'; run new bh_get phpmyadmin update; [ "$(cat "$H/apps/phpmyadmin/config.inc.php")" = mine ] && ! grep -qx old "$H/apps/phpmyadmin/index.php" && nothing_left'
t "Adminer with MongoDB" ': > "$H/has-mongodb"; both apps/adminer adminer_files update; [ -f "$H/apps/adminer/mongo.php" ] && nothing_left'
t "Adminer that is there is not downloaded again" 'mkdir -p "$H/apps/adminer"; echo mine > "$H/apps/adminer/adminer.php"; run new adminer_files install; [ "$(cat "$H/apps/adminer/adminer.php")" = mine ]'
t "Adminer of before 2.0.1 gets its new name" 'mkdir -p "$H/apps/adminer"; echo mine > "$H/apps/adminer/index.php"; run new adminer_files install; [ "$(cat "$H/apps/adminer/adminer.php")" = mine ] && grep -q BHServe "$H/apps/adminer/index.php"'
wp() {
  printf '%s\n' "a'b\\c&/\$1 x" > "$H/config/db-root.pw"
  mkdir "$H/by-old" "$H/w"; run old real_site_install_wordpress "$H/by-old" shop_1; run new real_site_install_wordpress "$H/w" shop_1
  for d in by-old w; do
    [ "$(grep -c "put your unique phrase" "$H/$d/wp-config.php")" = 0 ]; [ "$(grep -cE "'[A-Z_]+_(KEY|SALT)'" "$H/$d/wp-config.php")" = 8 ]
    grep -vE "'[A-Z_]+_(KEY|SALT)'" "$H/$d/wp-config.php" > "$H/x"; mv "$H/x" "$H/$d/wp-config.php"
  done
  diff -r "$H/by-old" "$H/w"; grep DB_PASSWORD "$H/w/wp-config.php"; grep -qF "'a\\'b\\\\c&/\$1 x'" "$H/w/wp-config.php"; nothing_left
}
t "WordPress, with a difficult password" wp
t "WordPress is not put over another site" 'mkdir "$H/w"; echo mine > "$H/w/index.php"; run new real_site_install_wordpress "$H/w" shop | grep "belongs to another site"; [ "$(ls "$H/w")" = index.php ] && [ "$(cat "$H/w/index.php")" = mine ]'
t "the old code: WordPress is not put over another site" 'mkdir "$H/w"; echo mine > "$H/w/index.php"; run old real_site_install_wordpress "$H/w" shop | grep "belongs to another site"; [ "$(ls "$H/w")" = index.php ] && [ "$(cat "$H/w/index.php")" = mine ]'
[ "$(uname)" = Linux ] || t "ionCube" 'both ioncube php_ioncube; nothing_left'
t "WordPress that can't be downloaded: the site goes on" 'mkdir "$H/w"; wrong gone latest.zip real_site_install_wordpress "$H/w" shop | grep -q "not WordPress"; [ -z "$(ls "$H/w")" ] && nothing_left'
t "half of WordPress is not WordPress" 'mkdir "$H/w"; wrong half latest.zip real_site_install_wordpress "$H/w" shop; [ -z "$(ls "$H/w")" ] && nothing_left'
for how in gone page empty half; do
  t "phpMyAdmin, $how: the old one stays" "$pma; ! wrong $how all-languages.zip bh_get phpmyadmin update || exit 1; $pma_stays"
  t "ionCube, $how: the old one stays" 'mkdir -p "$H/ioncube/ioncube"; echo old > "$H/ioncube/ioncube/x.so"; ! wrong '$how' 64.zip bh_get ioncube arm64 || exit 1; [ "$(cat "$H/ioncube/ioncube/x.so")" = old ] && nothing_left'
done
for how in gone page empty; do
  t "Adminer, $how: the old one stays" ': > "$H/has-mongodb"; mkdir -p "$H/apps/adminer"; for f in adminer.php mongo.php; do echo old > "$H/apps/adminer/$f"; done; ! wrong '$how' latest.php adminer_files update || exit 1; [ "$(cat "$H/apps/adminer/adminer.php" "$H/apps/adminer/mongo.php")" = "old
old" ] && nothing_left'
done
t "Adminer without its MongoDB part" ': > "$H/has-mongodb"; mkdir -p "$H/apps/adminer"; echo old > "$H/apps/adminer/mongo.php"; wrong page mongo.php adminer_files update; grep -q adminer.org "$H/apps/adminer/adminer.php" && [ ! -e "$H/apps/adminer/mongo.php" ]'
t "an update that was cut off in the middle" "$pma"'; mv "$H/apps/phpmyadmin" "$H/apps/phpmyadmin.old"; mkdir -p "$H/apps/phpmyadmin.new" "$H/tmp/get-phpmyadmin-99999"; ! wrong gone all-languages.zip bh_get phpmyadmin update || exit 1; '"$pma_stays"
t "two updates at once" "$pma"'; run new bh_get phpmyadmin update & run new bh_get phpmyadmin update; wait $!; [ "$(cat "$H/apps/phpmyadmin/config.inc.php")" = mine ] && [ -f "$H/apps/phpmyadmin/libraries/constants.php" -o -d "$H/apps/phpmyadmin/libraries" ] && nothing_left'
t "a link in its place is not followed" 'mkdir -p "$H/apps" "$HOME/ext"; echo x > "$HOME/ext/keep"; ln -s "$HOME/ext" "$H/apps/phpmyadmin"; run new bh_get phpmyadmin update; [ -f "$HOME/ext/keep" ] && [ ! -L "$H/apps/phpmyadmin" ]'

FAIL=0; for ((i = 1; i <= K; i++)); do wait "${JOBS[$((i-1))]}"; cat "$T/result$i"; grep -q '^FAIL' "$T/result$i" && FAIL=1; done
exit "$FAIL"
