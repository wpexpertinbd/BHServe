#!/bin/bash
# The commands that change files, done by the last engine that was a shell script and by today's (crates/bhserve-core): the
# same command from the same start must leave the same folder, say the same and end the same. Scratch folders and
# stand-ins only; no servers.
#   cargo build -p bhserve-core && engine/tests/compare-files.sh      (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d)" && T="$(cd "$T" && pwd -P)" || exit 1; trap 'rm -rf "${T:?}"' EXIT
. "$ROOT/engine/tests/world.sh"; . "$ROOT/engine/tests/old-engine.sh"

new() { b "$@" || exit $?; }   # as the old one ended
# The commands under the names the functions of the old script had.
for c in config init site secure unsecure nodesite pysite db; do eval "cmd_$c() { new $c \"\$@\"; }"; done
cmd_pma() { new _test files tool phpmyadmin "$SOCKET" "$T/engine/adminer-login.php"; }
cmd_adminer() { new _test adminer-login; }
render_nginx_proxy_site() { new _test files site proxy "$1" "$3"; }
vhost_rerender() { new _test files site rewrite "$1"; }
render_site_vhost() { new _test files site put "$1" "${5:-nginx}" "$4" "$3"; }
vhost_root_read() { sed -n 's/^ *root "\(.*\)";$/\1/p' "$1" | head -1; }
run() { # old|new, command...
  if [ "$1" = old ]; then old "${@:2}"; else ( use "$HOME"; BH_HOME="$H"; SOCKET=/tmp/fake.sock; "${@:2}" ); fi 2>&1; }
# The start: a site of every kind, made by the old engine.
export HOME="$T/start/home" BHSERVE_HOME="$T/start/home/.bhserve"; use "$HOME"; new_computer; mkdir -p "$H"; "$PC/fake/bhserve-admin" ports on 80 443   # macOS passes the ports on already
first() { run old "$@" >/dev/null || { echo "FAIL  the start: $*"; exit 1; }; }
first cmd_init; W="$HOME/BHServe/www"; mkdir -p "$W/fe dir" "$W/be"
first cmd_site add shop --php 8.4 --type php --server nginx
first cmd_site add ap --php 8.4 --server apache; first cmd_site subdomain add ap www; first cmd_site subdomain add ap api
first cmd_site add off.one --php 7.4 --server apache; first cmd_site disable off.one
first cmd_site add lara --type laravel --php 8.5; first cmd_site add "space" --root "$HOME/My \`Sites\` & 'x'/ünï" --php php
first cmd_nodesite add app --fe-dir "$W/fe dir" --fe-cmd 'node "My App.js" \x' --fe-port 3000 --be-dir "$W/be" --be-cmd "php artisan" --be-port 4000 --api-paths "api|v1.0"
first cmd_nodesite add front --fe-dir "$W/fe dir" --fe-port 3001; first cmd_site subdomain add app api
first cmd_pysite add py --dir "$W/py" --port 5000 --venv no; first render_nginx_proxy_site mailpit mailpit.test 8025
for d in shop ap app; do : > "$BHSERVE_HOME/certs/$d.test.pem"; : > "$BHSERVE_HOME/certs/$d.test-key.pem"; done
: > "$BHSERVE_HOME/certs/shop.devbox.pem"; : > "$BHSERVE_HOME/certs/shop.devbox-key.pem"
JOBS=(); K=0
# Everything below a folder: kind and rights, name, content. Not what the old one is not asked to do here: PHP's and
# Apache's own files (programs.sh, servers.sh), root's password before the last change (careful.sh), and the traces of the
# stand-ins. Wanted differences: nginx has 4 workers since 3.0.2, before that one for every processor core; and the text of
# the login pages of phpMyAdmin and Adminer, changed in 3.0.3 (looked at in careful.sh and in the tests of pma.rs).
cat > "$T/all.py" <<'PY_'
import os, sys, stat
top = sys.argv[1].encode(); out = sys.stdout.buffer; skip = (b'.computer', b'.bhserve/php', b'.bhserve/apache/httpd.conf', b'.bhserve/apache/default', b'.bhserve/restarts', b'.bhserve/tasks', b'.bhserve/engine.log', b'.bhserve/config/db-root.other')
def show(path, name):
    if name in skip or b'/php-sessions-' in name: return
    s = os.lstat(path); out.write(b'%s %s\n' % (stat.filemode(s.st_mode).encode(), name))
    if stat.S_ISLNK(s.st_mode): out.write(os.readlink(path) + b'\n')
    elif stat.S_ISREG(s.st_mode) and not name.endswith((b'apps/phpmyadmin/config.inc.php', b'/bhserve-signon.php', b'/bhserve-logout.php', b'apps/adminer/index.php')): out.write(open(path, 'rb').read().replace(b'worker_processes auto;', b'worker_processes 4;') + b'\n')
    elif stat.S_ISDIR(s.st_mode):
        for n in sorted(os.listdir(path)): show(path + b'/' + n, (name + b'/' if name else b'') + n)
show(top, b'')
PY_
# what, change of the start (in $H, sites in $S), command...
# Wanted differences: the new engine takes the sites in the order of their names (the old one those switched off last), so
# messages are compared without their order; and after an error it says only the error, for nothing else has happened.
same() {   # ONLY=word: only the tests with this word
  case "$1" in *"${ONLY:-}"*) ;; *) return ;; esac
  local what="$1" change="$2"; shift 2; K=$((K+1))
  ( D="$T/case$K"; mkdir "$D"; export HOME="$D/home" BHSERVE_HOME="$D/home/.bhserve"; H="$BHSERVE_HOME"; S="$H/nginx/sites"
    for w in old new; do
      cp -Rp "$T/start/home" "$HOME"
      grep -rlF "$T/start/" "$HOME" --exclude-dir=fake | while IFS= read -r f; do LC_ALL=C sed "s#$T/start/#$D/#g" "$f" > "$D/f" && cat "$D/f" > "$f"; done
      eval "$change"
      run "$w" "$@" > "$D/said.$w"; echo "$?" > "$D/code.$w"
      rm -rf "${H:?}/tmp/before-change" "${H:?}/run/files.lock" "${H:?}/run/programs.lock" "${H:?}/run/removing" "${H:?}/sql.log" "${H:?}/calls.log"   # the old engine's copy to go back to, the new one's locks
      python3 "$T/all.py" "$HOME" > "$D/files.$w"
      mv "$HOME" "$D/home.$w"
    done
    if [ "$(cat "$D/code.old")" != 0 ]; then for w in old new; do tail -1 "$D/said.$w" > "$D/f"; cat "$D/f" > "$D/said.$w"; done; fi
    for w in old new; do grep -v "php-fpm pool:\|nginx started\|nginx main config" "$D/said.$w" | LC_ALL=C sort > "$D/f"; cat "$D/f" > "$D/said.$w"; done
    if cmp -s "$D/code.old" "$D/code.new" && cmp -s "$D/said.old" "$D/said.new" && cmp -s "$D/files.old" "$D/files.new"; then echo "ok    $what"
    else echo "FAIL  $what (exit: old $(cat "$D/code.old"), new $(cat "$D/code.new"))"; diff "$D/said.old" "$D/said.new" | head -10; diff "$D/files.old" "$D/files.new" | head -20; fi ) > "$T/result$K" 2>&1 &
  JOBS+=($!); if [ ${#JOBS[@]} -ge 10 ]; then wait "${JOBS[0]}"; JOBS=("${JOBS[@]:1}"); fi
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

same "the first setup" 'rm -rf "${H:?}"' cmd_init
same "the first setup once more" ': > "$H/nginx/nginx.conf"' cmd_init
same "HTTPS goes" : cmd_unsecure shop.test
same "HTTPS goes where there is none" : cmd_unsecure lara.test
same "HTTPS goes from an address without a site" ': > "$H/certs/x.test.pem"' cmd_unsecure x.test
same "HTTPS of a switched-off site goes" ': > "$H/certs/off.one.test.pem"; : > "$H/certs/off.one.test-key.pem"' cmd_unsecure off.one.test
for a in "php shop 8.5" "php ap 8.3" "php off.one php" "php none 8.4" "php Shop 8.4" \
         "root shop /tmp" "root shop www" 'root shop /a;b' 'root shop /a"b' "root none /tmp" \
         "server shop apache" "server ap nginx" "server off.one nginx" "server ap apache" "server shop other" "server none nginx" \
         "enable shop" "enable off.one" "disable shop" "disable off.one" "disable app" "disable ../x" \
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
mkdir -p "$T/start/home/BHServe/www/off.one"   # was never made with a page of its own
for a in "add new" "add new.one --php 8.3" "add new --server apache" "add new --type laravel" "add new --type php" "add new --https off" \
         "add shop --https off" "add shop --server apache" "add ap --php 8.5" "add ap --server nginx" "add off.one" "add lara" "add app --https off" "add mailpit" \
         "add New" "add new --type x" "add new --https maybe" "add new --root /a;b" "add new --nothing"; do
  same "site $a" : cmd_site $a
done
same "a folder with spaces" : eval 'cmd_site add new --root "$HOME/My New/ünï"'
same "a site that is there both on and off" 'cp "$S/shop.conf" "$S/shop.conf.disabled"' cmd_site add shop
same "records of an earlier site" 'echo new > "$H/sites-meta/new.db"; echo /x > "$H/sites-meta/new.root"; : > "$H/certs/new.test.pem"; : > "$H/certs/new.test-key.pem"' cmd_site add new --https off
same "with a certificate left behind" ': > "$H/certs/new.test.pem"; : > "$H/certs/new.test-key.pem"' cmd_site add new
W=/srv/w
same "a Node site" : cmd_nodesite add n1 --fe-dir "$W/a b" --fe-port 3100 --fe-cmd 'say "hi" \\x ünï'
same "a Node site with a backend" : cmd_nodesite add n1 --fe-dir $W --fe-port 3100 --be-dir $W/be --be-port 4100 --be-cmd "php x" --api-paths "v1.0|(a|b)" --node 22
same "a Node site is changed, its subdomain stays" : cmd_nodesite add app --fe-dir $W --fe-port 3111
same "a switched-off Node site is changed" 'mv "$S/app.conf" "$S/app.conf.disabled"' cmd_nodesite add app --fe-dir $W --fe-port 3111
same "a PHP site becomes a Node site" 'rm "$H/sites-meta/shop.db"' cmd_nodesite add shop --fe-dir $W --fe-port 3111   # with its record: careful.sh
same "a Node port that is none" : cmd_nodesite add n1 --fe-dir $W --fe-port '30;x'
same "a Node backend port that is none" : cmd_nodesite add n1 --fe-dir $W --fe-port 3000 --be-port 70000
same "a Node name with a dot" : cmd_nodesite add n.1 --fe-dir $W --fe-port 3000
same "a Python site" : eval 'cmd_pysite add p1 --dir "$HOME/p 1" --port 5100 --venv no --cmd "python \"a b.py\"" --python 12'
same "a Python site is changed" : eval 'cmd_pysite add py --dir "$HOME/p" --port 5101 --venv no'
same "a Python port that is none" : eval 'cmd_pysite add p1 --dir "$HOME/p" --port 0 --venv no'
for s in shop ap off.one lara app front py mailpit space none; do
  same "remove $s" : cmd_site rm "$s"
  same "what would be deleted with $s" : cmd_site plan "$s" --json
  same "remove $s with everything" : cmd_site rm "$s" --purge
done
same "remove a Node site its own way" : cmd_nodesite rm app
same "remove a Python site its own way" : cmd_pysite rm py
D1='cmd_site add db1 --type php >/dev/null; mkdir -p "$HOME/o"'
plan_after() { same "plan: $1" : eval "$D1; $2; cmd_site plan ${3:-db1} --json"; same "remove: $1" : eval "$D1; $2; cmd_site rm ${3:-db1} --purge; ls \"\$BHSERVE_HOME/db\""; }
plan_after "with its database" :
plan_after "the database server is off" ': > "$BHSERVE_HOME/dbdown"'
plan_after "another site with the same database name" 'cmd_site add db-1 >/dev/null; cmd_site add db.1 --type php >/dev/null' db-1
plan_after "another site in the same folder" 'cmd_site add o --root "$HOME/BHServe/www/db1" >/dev/null'
plan_after "another site inside" 'cmd_site add o --root "$HOME/BHServe/www/db1/in" >/dev/null'
plan_after "another site around it" 'cmd_site add o --root "$HOME/o" >/dev/null; cmd_site root db1 "$HOME/o/in" >/dev/null'
plan_after "a site for the whole sites folder" 'cmd_site add o --root "$HOME/BHServe/www" >/dev/null'
plan_after "the whole sites folder itself" 'cmd_site add o --root "$HOME/BHServe/www" >/dev/null' o
plan_after "the home folder" 'cmd_site add o --root "$HOME" >/dev/null' o
plan_after "a folder with BHServe in it" 'cmd_site add o --root "$HOME/.bhserve" >/dev/null' o
plan_after "a link to a folder" 'ln -s "$HOME/o" "$HOME/l"; cmd_site add x --root "$HOME/l" >/dev/null; cmd_site add y --root "$HOME/o" >/dev/null' x
plan_after "a link out of the home folder" 'ln -s /usr/share "$HOME/l"; printf "# BHServe site: x  (x.test)  php=php server=nginx\n    root \"%s\";\n" "$HOME/l" > "$BHSERVE_HOME/nginx/sites/x.conf"' x
plan_after "a Node app in it" 'cmd_nodesite add n --fe-dir "$HOME/BHServe/www/db1" --fe-port 3100 >/dev/null'
plan_after "another WordPress uses the database" 'cmd_site add o >/dev/null; echo "define( \"DB_NAME\", \"db1\" );" > "$HOME/BHServe/www/o/wp-config.php"'
plan_after "another Laravel uses it" 'cmd_site add o --type laravel >/dev/null; echo "DB_DATABASE=db1" > "$HOME/BHServe/www/o/.env"'
plan_after "a similar name in another site" 'cmd_site add o >/dev/null; echo "DB_DATABASE=db12" > "$HOME/BHServe/www/o/.env"'
plan_after "a Laravel project" 'cmd_site add l --type laravel >/dev/null' l
plan_after "a Laravel project moved elsewhere" 'cmd_site add l --type laravel >/dev/null; cmd_site root l "$HOME/o" >/dev/null' l
plan_after "a folder that is gone" 'rm -r "$HOME/BHServe/www/db1"'
same "something changed since the question" : cmd_site rm shop --purge --expect-path /other --expect-db ""
same "a web tool" : render_site_vhost phpmyadmin phpmyadmin.test /srv/pma php@8.4
same "a web tool under Apache, there already" : render_site_vhost ap ap.test /srv/pma php@8.4 apache
same "Mailpit" : render_nginx_proxy_site mailpit mailpit.test 8025
same "Mailpit for the first time" 'rm "$S/mailpit.conf"' render_nginx_proxy_site mailpit mailpit.test 8025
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
  if use "$d/home" && b site "$@" > "$d/said"; then echo "FAIL  site $*: not refused"
  elif grep -qF -- "$says" "$d/said" && rm -f "$d/home/.bhserve/run/files.lock" "$d/home/.bhserve/run/removing" && diff -r -x .computer "$T/start/home" "$d/home"; then echo "ok    refused: site $*"; else echo "FAIL  site $*"; cat "$d/said"; fi > "$T/result$K" 2>&1
}
refused "'app' is not a PHP site" php app 8.4
refused "'app' is not a PHP site" root app /tmp
refused "'py' is not a PHP site" server py apache
refused "unknown PHP version" php shop 'x;y'
refused "must end in .test" subdomain add shop x.example.com
refused "invalid subdomain" subdomain add shop -x
refused "invalid subdomain" subdomain add shop a_b
refused "matches canonical" subdomain add shop shop.test
refused "no site 'none'" enable none
refused "root must be an absolute path" add new --root www
refused "--server must be" add new --server nonsense
# Databases. (A password with a ' is in careful.sh: macOS' bash 3.2 made the old engine write it wrong.) (fake/mysql stands in for all of them) and the web tools' logins.
some='for d in a_b pg-p1; do : > "$H/db/$d"; done; echo x > "$H/dbusers/a_b"; echo x > "$H/dbusers/pg-p1"'
for a in "list" "list --json" "root-status" "create x" "create shop" "create a-b" "create x --engine nothing" "create x --engine mongodb" "drop shop" "drop a_b" "drop nothing" \
         "passwd a_b" "passwd a_b --password new" "create p2 --engine pg" "create p1 --engine pg" "drop p1 --engine pg" "drop p3 --engine postgres" "passwd p1 --engine pg --password z"; do
  same "db $a" "$some" cmd_db $a
done
same "db create with a password" "$some" cmd_db create x --password "b\\c\"d ü; -- \`x\` \$HOME"
same "a new password in PostgreSQL" "$some" cmd_db create p2 --engine pg --password "b\\c"
for a in "list" "list --json" "root-status" "create x" "drop shop" "passwd a_b --password new" "create p2 --engine pg"; do same "the server is off: db $a" ': > "$H/dbdown"' cmd_db $a; done
same "the server is off: root's password" ': > "$H/dbdown"' cmd_db root-passwd --password x
pma='mkdir -p "$H/apps/phpmyadmin"; printf "%s\n" "<?php" "\$cfg['"'"'blowfish_secret'"'"'] = '"'"'0123456789abcdef0123456789abcdef'"'"';" > "$H/apps/phpmyadmin/config.inc.php"'
same "phpMyAdmin's login" "$pma" cmd_pma _login
same "phpMyAdmin's login with a password" "$pma; printf %s 'b\\c @@PW@@' > \"\$H/config/db-root.pw\"" cmd_pma _login
same "no phpMyAdmin" : cmd_pma _login
same "root gets a password" "$pma" cmd_db root-passwd --password "x\\y"
same "root's password goes" "$pma; echo -n p > \"\$H/config/db-root.pw\"; echo -n p > \"\$H/dbroot\"" cmd_db root-passwd
same "Adminer's login" 'mkdir -p "$H/apps/adminer"; echo "@link https://www.adminer.org/" > "$H/apps/adminer/adminer.php"; echo "// Generated by BHServe: older" > "$H/apps/adminer/index.php"' cmd_adminer _login
same "Adminer from before 2.0.1" 'mkdir -p "$H/apps/adminer"; echo "@link https://www.adminer.org/" > "$H/apps/adminer/index.php"' cmd_adminer _login
same "no Adminer" : cmd_adminer _login
wait
# Twenty changes at once, half of them to the settings: none is lost and every file is whole.
K=$((K+1)); D="$T/many"; mkdir "$D"; cp -Rp "$T/start/home" "$D/home"
( export HOME="$D/home" BHSERVE_HOME="$D/home/.bhserve"; L=()
  for i in 1 2 3 4 5 6 7 8 9; do run new cmd_site subdomain add shop "s$i" >/dev/null & L+=($!); run new cmd_config set http_port "808$i" >/dev/null & L+=($!); done
  run new cmd_config set default_web apache >/dev/null & L+=($!); run new cmd_config set autostart true >/dev/null & L+=($!); wait "${L[@]}"
  C="$BHSERVE_HOME/config/bhserve.json"; N="$BHSERVE_HOME/nginx/sites/shop.conf"; P="$(sed -n 's/.*"http_port": \([0-9]*\),/\1/p' "$C")"
  if grep -q '"default_web": "apache"' "$C" && grep -q '"autostart": true' "$C" && [ "$(grep -o 's[1-9]\.shop\.test' "$N" | sort -u | grep -c .)" = 9 ] \
    && [ "$(cat "$BHSERVE_HOME"/nginx/sites/* | grep -c "listen 127.0.0.1:$P;")" = "$(ls "$BHSERVE_HOME/nginx/sites" | grep -c .)" ] && ! ls "$BHSERVE_HOME"/*/*.new >/dev/null 2>&1; then echo "ok    twenty changes at once"
  else echo "FAIL  twenty changes at once"; cat "$C"; grep -h listen "$BHSERVE_HOME"/nginx/sites/*; grep server_name "$N"; fi ) > "$T/result$K" 2>&1
FAIL=0; for i in $(seq 1 $K); do cat "$T/result$i"; grep -q '^ok ' "$T/result$i" || FAIL=1; done
[ "$FAIL" = 0 ] && echo "all $K the same"; exit $FAIL
