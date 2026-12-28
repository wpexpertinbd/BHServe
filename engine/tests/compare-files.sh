#!/bin/bash
# The commands that change files, done by the old engine and by the new one (crates/bhserve-core): the same command from
# the same start must leave the same folder, say the same and end the same. Scratch folders only; no servers.
#   cargo build -p bhserve-core && engine/tests/compare-files.sh      (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"; [ -x "$NEW" ] || { echo "not built: $NEW"; exit 1; }
T="$(mktemp -d)" && T="$(cd "$T" && pwd -P)" || exit 1; trap 'rm -rf "${T:?}"' EXIT
mkdir "$T/old" "$T/new"
for d in old new; do
  cp "$ROOT/engine/platform-linux.sh" "$T/$d/"; sed '/^case "${1:-doctor}" in$/,$d' "$ROOT/engine/bhserve" > "$T/$d/lib.sh"
done
cp "$NEW" "$T/new/bhserve-engine"
export BHSERVE_GUI=1

run() { # old|new, command...
  local which="$1"; shift; ENGINE_LIB="$T/$which/lib.sh" /bin/bash "$ROOT/engine/tests/stand-ins.sh" "$@" </dev/null 2>&1; }
# The start: a site of every kind, made by the old engine.
export HOME="$T/start/home" BHSERVE_HOME="$T/start/home/.bhserve"; mkdir -p "$HOME"
b() { run old "$@" >/dev/null || { echo "FAIL  the start: $*"; exit 1; }; }
b cmd_init; W="$HOME/BHServe/www"; mkdir -p "$W/fe dir" "$W/be"
b cmd_site add shop --php 8.4 --type php --server nginx
b cmd_site add ap --php 8.4 --server apache; b cmd_site subdomain add ap www; b cmd_site subdomain add ap api
b cmd_site add off.one --php 7.4 --server apache; b cmd_site disable off.one
b cmd_site add lara --type laravel --php 8.5; b cmd_site add "space" --root "$HOME/My \`Sites\` & 'x'/ünï" --php php
b cmd_nodesite add app --fe-dir "$W/fe dir" --fe-cmd 'node "My App.js" \x' --fe-port 3000 --be-dir "$W/be" --be-cmd "php artisan" --be-port 4000 --api-paths "api|v1.0"
b cmd_nodesite add front --fe-dir "$W/fe dir" --fe-port 3001; b cmd_site subdomain add app api
b cmd_pysite add py --dir "$W/py" --port 5000 --venv no; b render_nginx_proxy_site mailpit mailpit.test 8025
for d in shop ap app; do : > "$BHSERVE_HOME/certs/$d.test.pem"; : > "$BHSERVE_HOME/certs/$d.test-key.pem"; done
: > "$BHSERVE_HOME/certs/shop.devbox.pem"; : > "$BHSERVE_HOME/certs/shop.devbox-key.pem"
JOBS=(); K=0
# what, change of the start (in $H, sites in $S), command...
# Wanted differences: the new engine takes the sites in the order of their names (the old one those switched off last), so
# messages are compared without their order; and after an error it says only the error, for nothing else has happened.
same() {
  local what="$1" change="$2"; shift 2; K=$((K+1))
  ( D="$T/case$K"; mkdir "$D"; export HOME="$D/home" BHSERVE_HOME="$D/home/.bhserve"; H="$BHSERVE_HOME"; S="$H/nginx/sites"
    for w in old new; do
      cp -Rp "$T/start/home" "$HOME"
      grep -rlF "$T/start/" "$HOME" | while IFS= read -r f; do LC_ALL=C sed "s#$T/start/#$D/#g" "$f" > "$D/f" && cat "$D/f" > "$f"; done
      eval "$change"
      run "$w" "$@" > "$D/said.$w"; echo "$?" > "$D/code.$w"
      rm -rf "${H:?}/tmp/before-change"   # the old engine's copy to go back to
      ( cd "$HOME" && find . \( -type f -o -type l \) | LC_ALL=C sort | while IFS= read -r f; do ls -l "$f" | cut -c1-10; echo "$f"; cat "$f"; done ) > "$D/files.$w"
      mv "$HOME" "$D/home.$w"
    done
    if [ "$(cat "$D/code.old")" != 0 ]; then for w in old new; do tail -1 "$D/said.$w" > "$D/f"; cat "$D/f" > "$D/said.$w"; done; fi
    for w in old new; do LC_ALL=C sort "$D/said.$w" > "$D/f"; cat "$D/f" > "$D/said.$w"; done
    if cmp -s "$D/code.old" "$D/code.new" && cmp -s "$D/said.old" "$D/said.new" && diff -r "$D/home.old" "$D/home.new" >/dev/null && cmp -s "$D/files.old" "$D/files.new"; then echo "ok    $what"
    else echo "FAIL  $what (exit: old $(cat "$D/code.old"), new $(cat "$D/code.new"))"; diff "$D/said.old" "$D/said.new" | head -10; diff "$D/files.old" "$D/files.new" | head -20; fi ) > "$T/result$K" 2>&1 &
  JOBS+=($!); if [ $((K % 8)) = 0 ]; then wait "${JOBS[@]}"; JOBS=(); fi
}
nginx_says() { printf '#!/bin/bash\n%s\n' "$1" > "$H/fake-nginx"; chmod +x "$H/fake-nginx"; }

for a in "http_port 8080" "http_port 08081" "https_port 8443" "tld devbox" "tld test" "default_php 8.4" "default_php php" "default_php php@8.3" "default_web apache" "autostart true" "sites_root $T/x y/ünï" \
         "http_port 0" "http_port 65536" "http_port 8x" "https_port -1" "tld Test" "tld 1x" "tld a.b" "default_php 8" "default_php x;y" "default_web ols" "autostart yes" "sites_root www" "brew_prefix /x" "nothing 1"; do
  same "config set $a" : cmd_config set "${a%% *}" "${a#* }"
done
same "an empty sites folder" : cmd_config set sites_root ""
same "a sites folder with a quote" : cmd_config set sites_root '/a"b'
same "a line break in a value" : cmd_config set tld 'a
b'
same "both ports the same" : cmd_config set http_port 443
same "nginx accepts it" 'nginx_says "echo fine >&2"' cmd_config set http_port 81
same "nginx refuses it" 'nginx_says "echo \"nginx: [warn] x\" >&2; echo \"nginx: [emerg] bad thing in y:3\" >&2; exit 1"' cmd_config set tld devbox
same "nginx fails without a word" 'nginx_says "exit 1"' cmd_config set http_port 81
same "only its log file is the problem" 'nginx_says "echo \"the syntax is ok\"; echo \"[emerg] open() log\"; exit 1"' cmd_config set http_port 81
same "an nginx file of the user" 'echo "server { listen 81; server_name mine.test; }" > "$S/mine.conf"; echo x > "$S/.hidden.conf"; echo x > "$S/notes.txt"' cmd_config set tld devbox
same "a site without a folder" 'sed "/^    root /d" "$S/shop.conf" > "$H/x" && mv "$H/x" "$S/shop.conf"' cmd_config set http_port 81
same "a site without a folder, new ending" 'sed "/^    root /d" "$S/ap.conf" > "$H/x" && mv "$H/x" "$S/ap.conf"' cmd_config set tld devbox
same "a folder without quotes (old files)" 'sed "s/root \"\(.*\)\";/root \1;/" "$S/shop.conf" > "$H/x" && mv "$H/x" "$S/shop.conf"' cmd_config set http_port 81
same "a Node site without its settings" 'rm "$H/node-sites/app.json"' cmd_config set tld devbox
same "an Apache site that 2.0.2 made a plain proxy" 'run old render_nginx_proxy_site ap ap.test 8080 >/dev/null' cmd_config set http_port 81
same "a Node site that 2.0.2 made a plain proxy" 'run old render_nginx_proxy_site app app.test 3000 >/dev/null' cmd_config set tld devbox
same "a site under another name" 'sed "s/shop.test/other.test shop.test/" "$S/shop.conf" > "$H/x" && mv "$H/x" "$S/shop.conf"' cmd_config set tld devbox
same "no sites" 'rm "$S"/*' cmd_config set http_port 81
same "settings from before 2.0.3 with a zero" 'sed "s/: 80,/: 080,/" "$H/config/bhserve.json" > "$H/x" && cat "$H/x" > "$H/config/bhserve.json" && rm "$H/x"' cmd_config set https_port 8443

for a in "php shop 8.5" "php ap 8.3" "php off.one php" "php none 8.4" "php Shop 8.4" \
         "root shop /tmp" "root shop www" 'root shop /a;b' 'root shop /a"b' "root none /tmp" \
         "server shop apache" "server ap nginx" "server off.one nginx" "server ap apache" "server shop other" "server none nginx" \
         "enable shop" "enable off.one" "disable shop" "disable off.one" "disable app" "enable none" "disable ../x" \
         "subdomain add shop www" "subdomain add shop WWW.shop.test" "subdomain add shop a.b.test" "subdomain add ap www" "subdomain add ap zz" "subdomain add ap aa" "subdomain add app www" "subdomain add off.one www" \
         "subdomain add shop www.ap.test" "subdomain add shop ap.test" "subdomain add none www" "subdomain add mailpit www" \
         "subdomain rm ap www" "subdomain rm ap API.ap.test" "subdomain rm ap no" "subdomain rm app api" "subdomain rm none x"; do
  same "site $a" : cmd_site $a
done
same "a new folder with spaces" : cmd_site root shop "$T/case-new/My Sites & 'x'/ünï"
same "a Laravel site gets another folder" : cmd_site root lara "/tmp"
same "the same folder as before" : eval 'cmd_site root lara "$(vhost_root_read "$BH_HOME/nginx/sites/lara.conf")"'
same "a lost folder is found again" 'sed "/^    root /d" "$S/shop.conf" > "$H/x" && mv "$H/x" "$S/shop.conf"' cmd_site php shop 8.5
same "a lost folder that is nowhere" 'sed "/^    root /d" "$S/space.conf" > "$H/x" && mv "$H/x" "$S/space.conf"' cmd_site server space apache
same "a subdomain in a file changed by hand" 'echo "# mine" >> "$S/shop.conf"' cmd_site subdomain add shop www
same "a site on and off at once" 'cp "$S/shop.conf" "$S/shop.conf.disabled"; echo "# off" >> "$S/shop.conf.disabled"' cmd_site disable shop
for s in shop ap off.one lara app front py mailpit; do
  same "$s without its certificate" 'rm "$H/certs/"*' vhost_rerender "$s" "$s.test"
  same "$s with a certificate" ': > "$H/certs/$s.test.pem"; : > "$H/certs/$s.test-key.pem"' vhost_rerender "$s" "$s.test"
done
wait ${JOBS[@]+"${JOBS[@]}"}
# Wanted differences in the files: rights the user gave, and settings the engine does not know, stay.
D="$T/wanted"; mkdir "$D"; cp -Rp "$T/start/home" "$D/home"; export HOME="$D/home" BHSERVE_HOME="$D/home/.bhserve"; C="$BHSERVE_HOME/config/bhserve.json"; K=$((K+1))
chmod 600 "$C"; printf '{\n  "tld": "test",\n  "of_a_newer_version": [1]\n}\n' > "$C"
if run new cmd_config set autostart true >/dev/null && [ "$(ls -l "$C" | cut -c1-10)" = "-rw-------" ] && grep -q '"of_a_newer_version": \[1\]' "$C" && grep -q '"autostart": true' "$C"; then echo "ok    rights and unknown settings stay"; else echo "FAIL  rights and unknown settings stay"; fi > "$T/result$K"
echo '{ "tld": "test", ' > "$C"; cp "$C" "$D/damaged"; K=$((K+1))   # the old engine wrote a new file with its own defaults
if ! run new cmd_config set autostart true > "$D/said" && grep -q "is damaged" "$D/said" && cmp -s "$C" "$D/damaged"; then echo "ok    a damaged settings file is named and kept"; else echo "FAIL  a damaged settings file is named and kept"; fi > "$T/result$K"
# Refused with a reason, and nothing changes. The old engine made a PHP site of a Node site, believed any PHP version, and
# said nothing about a wrong subdomain.
refused() { # what it says, command...
  local says="$1"; shift; K=$((K+1)); local d="$T/refused$K"; mkdir "$d"
  cp -Rp "$T/start/home" "$d/home"
  if HOME="$d/home" BHSERVE_HOME="$d/home/.bhserve" run new cmd_site "$@" > "$d/said"; then echo "FAIL  site $*: not refused"
  elif grep -qF -- "$says" "$d/said" && diff -r "$T/start/home" "$d/home"; then echo "ok    refused: site $*"; else echo "FAIL  site $*"; cat "$d/said"; fi > "$T/result$K" 2>&1
}
refused "'app' is not a PHP site" php app 8.4
refused "'app' is not a PHP site" root app /tmp
refused "'py' is not a PHP site" server py apache
refused "unknown PHP version" php shop 'x;y'
refused "must end in .test" subdomain add shop x.example.com
refused "invalid subdomain" subdomain add shop -x
refused "invalid subdomain" subdomain add shop a_b
refused "matches canonical" subdomain add shop shop.test
FAIL=0; for i in $(seq 1 $K); do cat "$T/result$i"; grep -q '^ok ' "$T/result$i" || FAIL=1; done
[ "$FAIL" = 0 ] && echo "all $K the same"; exit $FAIL
