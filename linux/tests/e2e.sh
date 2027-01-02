#!/bin/bash
# End-to-end test of the Linux engine on a THROWAWAY Ubuntu machine (CI runner): installs a real stack,
# creates a user, changes sudoers/sysctl. Never run it on a computer you use.
#   sudo BHSERVE_E2E=1 OLD_ENGINE=folder linux/tests/e2e.sh      (the .deb must be installed already)
# OLD_ENGINE: the folder `engine` of version 2.6.0. Its status must say the same as ours.
set -uo pipefail
[ "${BHSERVE_E2E:-}" = 1 ] && [ "$(id -u)" = 0 ] || { echo "CI only: needs root and BHSERVE_E2E=1" >&2; exit 2; }
E=/usr/lib/bhserve/engine/bhserve U=bhtest FAIL=0
useradd -m -s /bin/bash "$U"; UIDN=$(id -u "$U"); H=/home/$U; B=$H/.bhserve
t(){ local name="$1"; shift; if "$@" >/tmp/e2e.out 2>&1; then echo "ok    $name"; else echo "FAIL  $name"; tail -15 /tmp/e2e.out; FAIL=1; fi; }
not(){ ! "$@"; }
# Root, a clean environment and PKEXEC_UID: `pkexec bhserve …`. The engine goes back to the user and asks for single tasks,
# as it does with the app.
adm(){ env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root PKEXEC_UID="$UIDN" "$E" "$@" </dev/null; }
usr(){ runuser -u "$U" -- env -i PATH=/usr/bin:/bin HOME="$H" BHSERVE_GUI=1 "$E" "$@" </dev/null; }
NEW=/usr/lib/bhserve/engine/bhserve-engine; ADMIN=/usr/lib/bhserve/bhserve-admin
OLD="$(mktemp -d)"; cp "$OLD_ENGINE"/{bhserve,platform-linux.sh} "$OLD/"; for n in nginx apache2; do cp "$OLD_ENGINE/as-user.sh" "$OLD/$n-as-user"; done; chmod -R a+rX "$OLD"
agree(){ local c
  for c in status doctor "logs --list"; do diff <(E="$OLD/bhserve" usr $c 2>&1) <(E=$NEW usr $c 2>&1) || return 1; done
  python3 - <(E="$OLD/bhserve" usr api) <(E=$NEW usr api) <<'PY'
import json, sys
a, b = (json.load(open(f)) for f in sys.argv[1:3])
def rows(d): return {(k, r.get("key") or r["name"], f): v for k in ("services", "sites") for r in d[k] for f, v in r.items()} | {k: v for k, v in d.items() if k not in ("services", "sites")}
a, b = rows(a), rows(b); d = [f"{k}: old {a.get(k)!r}, new {b.get(k)!r}" for k in sorted(set(a) | set(b), key=str) if a.get(k) != b.get(k)]
print("\n".join(d)); sys.exit(bool(d))
PY
}
owner(){ ps -o user= -p "$(cat "$1" 2>/dev/null || echo 0)" | grep -qx "$U"; }
web(){ ( exec 3<>/dev/tcp/127.0.0.1/80 ) 2>/dev/null; }
https(){ local out; out="$(curl -fsSL -b "" --max-time 10 --cacert "$H/.local/share/mkcert/rootCA.pem" "https://$1")" && grep -qi "$2" <<<"$out"; }
# $1 = home folder, $2 = text expected in the page or in Chrome's own log. No pipe: `grep -q` ends early, and
# with pipefail the program it cuts off would count as a failure.
# env -i: with the runner's own XDG_CONFIG_HOME Chrome can't write its files and crashes at start.
chrome(){ local out; out="$(runuser -u "$U" -- env -i PATH=/usr/bin:/bin HOME="$1" timeout 60 google-chrome --headless --no-sandbox --disable-gpu --user-data-dir="$1/chrome-e2e" --dump-dom "https://demo.test/" 2>&1)" || true
  grep -q -- "$2" <<<"$out" || { tail -c 1500 <<<"$out"; return 1; }; }

# a Firefox profile that exists before setup
FF="$H/.mozilla/firefox/abc.default"; runuser -u "$U" -- mkdir -p "$FF"; runuser -u "$U" -- certutil -N --empty-password -d "sql:$FF"

adm bootstrap --web apache --php auto --db mariadb --tools phpmyadmin,mailpit > /tmp/boot.out 2>&1; rc=$?
grep '^@@step' "$B/logs/setup.log"
if [ $rc != 0 ]; then FAIL=1; echo "FAIL  bootstrap rc=$rc"; cat /tmp/boot.out; tail -80 "$B/logs/setup.log"; fi
t "every setup step ok" not grep -q '^@@step .* fail' "$B/logs/setup.log"
t "nginx runs as the user" owner "$B/run/nginx.pid"
t "apache runs as the user" owner "$B/run/httpd.pid"
t "php-fpm runs as the user" bash -c "ps -eo user,args | grep 'php-fpm: master' | grep '$B' | grep -q '^$U '"
t "nothing root-owned left in ~/.bhserve" bash -c "[ -z \"\$(find $B $H/.local/share/mkcert ! -user $U -print -quit)\" ]"
t "user got no general sudo" not runuser -u "$U" -- sudo -n true
t "user cannot run nginx as root" not runuser -u "$U" -- sudo -n /usr/sbin/nginx -v
t "user cannot stop other services" not runuser -u "$U" -- sudo -n /usr/bin/systemctl stop ssh
t "api says password-less + boot" bash -c "$(declare -f usr); U=$U H=$H E=$E; usr api | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d[\"helper\"] and d[\"loginitem\"] and d[\"config\"][\"autostart\"]'"

t "old and new engine say the same after setup" agree
t "add a PHP site" adm site add demo --type php --server nginx
t "https works at once" https demo.test "website is live"
t "add an apache site" adm site add ap --type php --server apache
t "https on the apache site" https ap.test "website is live"
t "phpMyAdmin over https" https phpmyadmin.test phpmyadmin
t "certificate CA in the Firefox profile" bash -c "certutil -L -d sql:$FF | grep -E 'BHServe local CA .*C,,'"
if command -v google-chrome >/dev/null; then
  t "Chrome opens the site without a warning" chrome "$H" "Your website is live now"
  runuser -u "$U" -- mkdir -p "$H/untrusted"
  t "(control) Chrome without our CA refuses it" chrome "$H/untrusted" "net_error -202"
fi

t "(control) the probe sees the web server" web
t "user stops everything, no password" usr stop all
t "web is down" not web
t "database is down" not systemctl is-active --quiet mariadb
t "user starts everything, no password" usr start all
t "web is up" https demo.test "website is live"
t "database is up" systemctl is-active --quiet mariadb
t "user restarts nginx" usr restart nginx
t "still up" https demo.test "website is live"

usr stop all >/dev/null 2>&1
systemctl stop bhserve >/dev/null 2>&1
t "boot unit starts" systemctl start bhserve
t "boot unit runs as the user" bash -c "[ \"\$(systemctl show -p User --value bhserve)\" = $U ]"
t "site is up after boot" https demo.test "website is live"
t "database is up after boot" systemctl is-active --quiet mariadb
t "nginx after boot is the user's" owner "$B/run/nginx.pid"
t "user can stop what boot started" usr stop all
t "really stopped" not web

# must be able to fail: a changed site is served only if root's reload really reached nginx
t "user starts everything again" usr start all
t "a new site reaches the running nginx" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; out=\$(adm site add rl --type php --server nginx 2>&1); echo \"\$out\"; ! grep -qi 'invalid\|no desktop user\|not running' <<<\"\$out\" && grep -q 'nginx reloaded' <<<\"\$out\""
# The program that is root: tasks of its list only, and only for the one who asked.
admin(){ env -i PATH=/usr/bin:/bin PKEXEC_UID="$UIDN" "$ADMIN" "$@" </dev/null; }
t "it belongs to root" test "$(stat -c '%U %a' "$ADMIN" /usr/lib/bhserve | xargs)" = "root 755 root 755"
t "(control) a task of the list" admin names demo.test
t "nothing else is a task" bash -c "$(declare -f admin); ADMIN=$ADMIN UIDN=$UIDN; for w in 'sh -c id' 'names ../x' 'names a.test;id' 'package install vim' 'package install' 'service start ssh' 'service stop systemd-logind' 'service start ../x' 'ioncube ../../x' 'update x y' 'dns on test+x' 'names demo.test + sh'; do admin \$w >/dev/null 2>&1; [ \$? = 2 ] || { echo \"accepted: \$w\"; exit 1; }; done"
t "one wrong task: none is done" bash -c "$(declare -f admin); ADMIN=$ADMIN UIDN=$UIDN; cp /etc/hosts /tmp/hosts; ! admin names evil.test + sh && cmp /etc/hosts /tmp/hosts"
t "the user can't be it" not runuser -u "$U" -- "$ADMIN" names demo.test
t "without the app nobody is asked, and nothing is done" bash -c "$(declare -f usr); U=$U H=$H E=$E; cp /etc/hosts /tmp/hosts; usr site add noask --type php --server nginx; cmp /etc/hosts /tmp/hosts"
adm site rm noask >/dev/null 2>&1
t "apache was remembered as the default" grep -q '"default_web": *"apache"' "$B/config/bhserve.json"
t "asking for MySQL keeps MariaDB" adm bootstrap --web apache --php auto --db mysql --tools phpmyadmin
t "MariaDB still installed" dpkg-query -W mariadb-server
useradd -m bhother
t "a second user cannot take it over" not env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root PKEXEC_UID="$(id -u bhother)" "$E" helper install
rm -f "$B/logs/setup.log"; ln -s /etc/bhserve-canary "$B/logs/setup.log"; chown -h "$U" "$B/logs/setup.log"
t "setup can run again" adm bootstrap --web nginx --php auto --db mariadb --tools phpmyadmin
t "nothing was written through the user's link" test ! -e /etc/bhserve-canary
t "nginx is the default now" grep -q '"default_web": *"nginx"' "$B/config/bhserve.json"
t "Adminer can be added later" adm adminer install
t "Adminer over https" https adminer.test adminer
L="$(dirname "$(readlink -f "$0")")/adminer-login.sh"
t "Adminer logs in to MariaDB by itself" "$L" https://adminer.test server root
PG="$(adm api | grep -o 'postgresql@[0-9]*' | head -1)"
t "fnm installs and fits this computer" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; adm install fnm && /usr/local/bin/fnm --version"
t "PostgreSQL installs ($PG)" adm install "$PG"
t "PostgreSQL starts, no password" usr start "$PG"
for i in 1 2 3 4 5 6 7 8 9 10; do [ -S /var/run/postgresql/.s.PGSQL.5432 ] && break; sleep 0.5; done
t "old and new engine say the same with PostgreSQL" agree
t "Adminer logs in to PostgreSQL by itself" "$L" https://adminer.test pgsql "$U"
t "the user can create a PostgreSQL database" usr db create e2epg --engine pg
t "another address gets no automatic login" "$L" https://127.0.0.1 server root evil.example
t "another Linux user gets no automatic login" bash -c "runuser -u nobody -- bash -s -- https://adminer.test server root adminer.test < '$L'"
signon(){ curl -sk -o /dev/null -w '%{http_code}' "$@" https://phpmyadmin.test/bhserve-signon.php; }
t "phpMyAdmin's automatic login works here" [ "$(signon)" = 302 ]
t "and not through a tunnel" [ "$(signon -H 'CF-Connecting-IP: 203.0.113.5')" = 403 ]
t "nor for another Linux user" [ "$(runuser -u nobody -- curl -sk -o /dev/null -w '%{http_code}' https://phpmyadmin.test/bhserve-signon.php)" = 403 ]
ln -sfn /etc/bhserve-canary "$B/run/adminer-login.new"; rm -f "$B/apps/adminer/bhserve-login.php"; adm adminer install >/dev/null 2>&1
t "root did not write through a link in the user's folder" test ! -e /etc/bhserve-canary
# Links planted where site actions write: root must not follow any of them.
plant(){ ln -sfn /etc/bhserve-canary "$1"; chown -h "$U" "$1"; }
mkdir -p /usr/local/lsws   # OpenLiteSpeed on the computer changes nothing for other sites
plant "$B/nginx/sites/trap.conf"; plant "$B/certs/trap.test.pem"; plant "$B/certs/trap.test-key.pem"; plant "$B/apache/sites/trap.conf"
adm site add trap --type php --server apache >/dev/null 2>&1; adm secure trap.test >/dev/null 2>&1
adm nodesite add trap --fe-dir "$H" --fe-port 3999 >/dev/null 2>&1
t "a site action did not write through links" test ! -e /etc/bhserve-canary
rm -f "$B"/nginx/sites/trap.conf "$B"/apache/sites/trap.conf "$B"/certs/trap.test*.pem "$B"/node-sites/trap.json
# a site that is only NAMED ols is an ordinary one
mkdir -p "$H/BHServe/www"; ln -sfn /etc/bhserve-canary-dir "$H/BHServe/www/ols"; chown -h "$U" "$H/BHServe/www/ols"; mkdir -p /etc/bhserve-canary-dir
adm site add ols --type php --server nginx >/dev/null 2>&1
t "a site named ols doesn't make root write through a link" test ! -e /etc/bhserve-canary-dir/index.php
adm site rm ols >/dev/null 2>&1; rm -f "$H/BHServe/www/ols"; rmdir /etc/bhserve-canary-dir
rmdir /usr/local/lsws
t "a sites folder outside the home" adm config set sites_root /srv/bhsites
t "root doesn't make it" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; ! adm site add srv --type php --server nginx > /tmp/said 2>&1; r=\$?; cat /tmp/said; [ \$r = 0 ] && grep -qF \"sudo install -d -o \\\"\\\$USER\\\" '/srv/bhsites/srv'\" /tmp/said && [ ! -e /srv/bhsites ]"
install -d -o "$U" /srv/bhsites
t "a site in it" adm site add srv --type php --server nginx
t "it is served" https srv.test "website is live"
t "and goes" adm site rm srv
adm config set sites_root "$H/BHServe/www" >/dev/null
# nothing in a folder of the user is ever run by root
mkdir -p /srv/pyapp/.venv/bin; printf '#!/bin/sh\nid -u >> /tmp/bh-who\nexit 0\n' > /srv/pyapp/.venv/bin/python; chmod +x /srv/pyapp/.venv/bin/python; chown -R "$U" /srv/pyapp; rm -f /tmp/bh-who
t "a Python app outside the home" adm pysite add pyout --dir /srv/pyapp --port 5999
t "its python was run, and only as the user" test "$(sort -u /tmp/bh-who)" = "$UIDN"
adm pysite rm pyout >/dev/null 2>&1; rm -rf /srv/pyapp; rm -f /tmp/bh-who
t "a folder the user can't make is not made by root" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; ! adm site root demo /srv/bhnew/demo > /tmp/said 2>&1; r=\$?; cat /tmp/said; [ \$r = 0 ] && grep -q 'sudo install -d' /tmp/said && [ ! -e /srv/bhnew ]"
install -d -o "$U" /srv/bhnew
t "one inside a folder of the user is" adm site root demo /srv/bhnew/demo
t "and is the user's" test "$(stat -c %U /srv/bhnew/demo)" = "$U"
usr nodesite add nodeapp --fe-dir "$H" --fe-port 3998 >/dev/null 2>&1
t "an app has no folder to change" not adm site root nodeapp /srv/bhnone
t "and none was made" test ! -e /srv/bhnone
adm nodesite rm nodeapp >/dev/null 2>&1
mkdir /srv/rootonly; ln -s /etc /srv/rootonly/l
t "nor through a link" not adm site root demo /srv/rootonly/l/bh-canary
t "nothing is there" test ! -e /etc/bh-canary
adm site root demo "$H/BHServe/www/demo" >/dev/null; rmdir /srv/bhnew/demo /srv/bhnew; rm /srv/rootonly/l; rmdir /srv/rootonly
t "another ending, with admin rights" adm config set tld devbox
t "it is in the site's file" grep -q 'server_name demo.devbox' "$B/nginx/sites/demo.conf"
t "and back" adm config set tld test
t "HTTPS off" adm unsecure demo.test
t "its certificate is gone" test ! -e "$B/certs/demo.test.pem"
t "HTTPS on again" adm secure demo.test
t "https works after that" https demo.test "website is live"
t "another web server for the site" adm site server demo apache
t "https through apache" https demo.test "website is live"
t "and back" adm site server demo nginx
t "https through nginx" https demo.test "website is live"
plan(){ usr site plan "$1" --json | python3 -c "import json,sys; d=json.load(sys.stdin); print($2)"; }
hasdb(){ mariadb -N -e "SHOW DATABASES LIKE '$1'" | grep -qx "$1"; }
t "the plan names the site's own folder and database" test "$(plan rl "d['files']['path'],d['files']['delete'],d['database']['name'],d['database']['delete']")" = "$H/BHServe/www/rl True rl True"
t "(control) the database is there" hasdb rl
t "a changed answer stops the removal" not adm site rm rl --purge --expect-path "$H/BHServe/www/rl" --expect-db other
t "nothing went" bash -c "[ -d '$H/BHServe/www/rl' ] && [ -f '$B/nginx/sites/rl.conf' ]"
mariadb -e 'CREATE DATABASE mine'; adm site add mine --type php --server nginx >/dev/null 2>&1
t "a site takes over no database of yours" adm site rm mine --purge
t "yours is still there" hasdb mine
# root with a password: everything goes on with it, and nothing takes it away again
t "root gets a password" usr db root-passwd --password "it's \\ 1"
t "the user can still make a database" usr db create afterpw --password "x'y"
t "its user logs in" bash -c "MYSQL_PWD=\"x'y\" mariadb -u afterpw -N -e 'CREATE TABLE afterpw.t(i INT)'"
t "Adminer still logs in by itself" "$L" https://adminer.test server root
adm site add withpw --type php --server nginx >/dev/null 2>&1
t "root still has it" test "$(usr db root-status)" = set
t "root's password goes again" usr db root-passwd --password ""
t "the new site got its database" hasdb withpw
t "a server's own database is refused" not usr db drop mysql
t "a database goes with its user" bash -c "$(declare -f usr); $(declare -p E U H UIDN B); usr db drop afterpw && [ -z \"\$(mariadb -N -e \"SELECT user FROM mysql.user WHERE user='afterpw'\")\" ]"
t "a site can go" adm site rm rl --purge --expect-path "$H/BHServe/www/rl" --expect-db rl
t "its database is gone" bash -c 'all="$(mariadb -N -e "SHOW DATABASES")" && ! grep -qx rl <<<"$all"'
# php.ini: what the editor shows is what the site's PHP uses, and it belongs to the user
K="php@$(usr api | python3 -c 'import json,sys; print(json.load(sys.stdin)["config"]["default_php"].replace("php@",""))')"; INI="$(usr php ini path "$K")"
t "php.ini is the user's own copy" bash -c "[ -f '$INI' ] && [ \"\$(stat -c %U '$INI')\" = $U ] && case '$INI' in $B/*) ;; *) exit 1 ;; esac"
t "the same one for root" test "$(adm php ini path "$K")" = "$INI"
echo 'memory_limit = 333M' >> "$INI"; echo '<?php echo ini_get("memory_limit");' > "$H/BHServe/www/demo/ini.php"; chown "$U:" "$H/BHServe/www/demo/ini.php"
t "PHP restarts with it" usr php ini reload "$K"
t "the site uses it" https demo.test/ini.php 333M
t "a subdomain" adm site subdomain add demo www
t "on Apache too" adm site server demo apache
t "it reaches its own site" bash -c "curl -skL --resolve www.demo.test:443:127.0.0.1 https://www.demo.test/ini.php | grep -q 333M"
t "back to nginx" adm site server demo nginx
t "(control) Mailpit is running" systemctl is-active --quiet mailpit
t "Mailpit updates while it runs" adm update mailpit
t "and runs again" systemctl is-active --quiet mailpit
t "an unknown service is a failure" not adm update nosuch
t "its files and address are gone" bash -c "[ ! -e '$B/nginx/sites/rl.conf' ] && ! grep -q ' rl\.test' /etc/hosts"
t "site files belong to the user" bash -c "[ -z \"\$(find $H/BHServe ! -user $U -print -quit)\" ]"
t "a local user without a role stays out" not runuser -u nobody -- psql -d postgres -c 'select 1'
t "MongoDB installs" adm install mongodb
t "PHP can use it" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; php${K#php@} -m | grep -ix mongodb"
t "MongoDB starts" usr start mongodb
t "only this computer can reach MongoDB" bash -c "ss -ltnH 'sport = :27017' | grep -q '127.0.0.1:27017' && ! ss -ltnH 'sport = :27017' | grep -vE '(127.0.0.1|\[::1\]):27017'"
t "MongoDB database" usr db create shopm --engine mongodb
t "it is in the list" bash -c "$(declare -f usr); $(declare -p E U H UIDN B); usr db list --json | grep -q 'shopm\",\"engine\":\"mongodb'"
t "MongoDB's own databases are refused" not usr db create admin --engine mongodb
t "Adminer logs in to MongoDB by itself" "$L" https://adminer.test mongo ""

# PHP as an older BHServe left it: an update adds what sites need. PHP's server says itself what it loads.
V="${K#php@}"; loads(){ local m x; m="$(php-fpm"$V" -m 2>&1)"; for x in "$@"; do grep -qix -- "$x" <<<"$m" || { echo "not loaded: $x"; echo "$m"; return 1; }; done; }
t "(control) a new PHP has what sites need" loads curl gd intl mbstring mysqli pdo_mysql pgsql soap gmp bcmath zip "Zend OPcache" "the ionCube PHP Loader" mongodb
DEBIAN_FRONTEND=noninteractive apt-get remove -y "php$V-soap" "php$V-gmp" "php$V-intl" > /dev/null 2>&1
rm -f /etc/php/"$V"/{fpm,cli}/conf.d/00-bhserve-ioncube.ini; phpdismod -v "$V" mongodb
for x in soap gmp intl "the ionCube PHP Loader" mongodb; do t "(control) $x is gone" not loads "$x"; done
t "PHP updates" adm update "$K"
cp /tmp/e2e.out /tmp/php-update.out
t "and has all of it again" loads intl soap gmp "Zend OPcache" "the ionCube PHP Loader" mongodb
t "it says what it added" grep -E "added for PHP $V: .*php$V-intl" /tmp/php-update.out
t "the next update adds nothing" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; adm update $K | tee /dev/stderr | grep -q 'is up to date' && ! adm update $K | grep -E 'added for|ionCube is on'"
t "Adminer still logs in to MongoDB" "$L" https://adminer.test mongo ""
[ $FAIL = 0 ] || { echo "--- PHP says"; dpkg-query -W "php*-mongodb" mongodb-org-server; tail -n 25 "$B"/logs/*php* "$B"/logs/*fpm* "$B"/logs/*adminer* /var/log/php*fpm*.log 2>/dev/null | cut -c1-300; tail -5 /var/log/mongodb/mongod.log | cut -c1-300; }
t "Adminer updates" adm adminer update
t "MongoDB login after the update" "$L" https://adminer.test mongo ""
t "MongoDB database goes" usr db drop shopm --engine mongodb
t "MongoDB stops" usr stop mongodb
t "automatic login after the update" "$L" https://adminer.test server root
adm stop "$PG" >/dev/null 2>&1
t "Adminer uninstalls" adm adminer uninstall
t "its files and address are gone" bash -c "[ ! -e '$B/apps/adminer' ] && [ ! -e '$B/nginx/sites/adminer.conf' ]"
t "phpMyAdmin updates" adm pma update
t "phpMyAdmin still opens" https phpmyadmin.test phpmyadmin
t "phpMyAdmin uninstalls" adm pma uninstall
t "a tool name the user's own site has is refused" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; mkdir -p $B/apps && sed 's#demo#adminer#g' $B/nginx/sites/demo.conf > $B/nginx/sites/adminer.conf; ! adm adminer uninstall && ! adm adminer install && ! grep -q apps/adminer $B/nginx/sites/adminer.conf"
rm -f "$B/nginx/sites/adminer.conf"
gone(){ [ ! -e /etc/sudoers.d/bhserve ] && [ ! -e /etc/sysctl.d/60-bhserve.conf ]; }
t "remove password-less control" adm helper uninstall
t "sudo rule and port setting gone" gone
adm stop all >/dev/null 2>&1
t "the user alone can't start nginx now" not usr start nginx
t "the next start sets it up again" adm start all
t "for good" usr restart all
t "nginx is the user's" owner "$B/run/nginx.pid"
t "site served" https demo.test "website is live"
# A system that keeps its ports to itself: nginx still runs as the user, with one right more, and every start asks.
adm stop all >/dev/null 2>&1; adm helper uninstall >/dev/null 2>&1
P=/proc/sys/net/ipv4/ip_unprivileged_port_start; mount --bind $P $P && mount -o remount,ro,bind $P
t "(control) the setting can't be changed" bash -c "! echo 80 > $P"
t "everything starts all the same" adm start all
t "nginx is the user's there too" owner "$B/run/nginx.pid"
t "old and new engine say the same there" agree
t "site served there" https demo.test "website is live"
t "a new site there" adm site add oldm --type php --server nginx
t "https on it" https oldm.test "website is live"
t "and it goes again" adm site rm oldm --purge
t "restart asks and works" adm restart nginx
t "served again" https demo.test "website is live"
# "nginx -t" says "syntax is ok" about this one, and nginx does not start with it.
printf 'access_log /nowhere/at/all.log;\n' > "$B/nginx/sites/badlog.conf"; chown "$U:" "$B/nginx/sites/badlog.conf"
t "settings nginx would not start with: no restart" not adm restart nginx
t "it runs on" https demo.test "website is live"
rm "$B/nginx/sites/badlog.conf"
umount $P
t "turning it on from the Dashboard, when the system allows it" adm helper install
t "nginx starts without a password" usr restart nginx
t "site served, now without help" https demo.test "website is live"
t "turning it on twice is fine" adm helper install
# What a version up to 2.6 left running as root.
adm install memcached >/dev/null 2>&1; adm stop all >/dev/null 2>&1; adm helper uninstall >/dev/null 2>&1; nginx -c "$B/nginx/nginx.conf" -p "$B/nginx" 2>/dev/null
t "(control) nginx of root" bash -c "ps -eo user,args | grep '^root .*nginx: maste[r]'"
t "starting a database is not its business" adm start mariadb
t "it runs on" bash -c "ps -eo user,args | grep '^root .*nginx: maste[r]'"
t "nor is removing something else" adm uninstall memcached
t "it still runs" bash -c "ps -eo user,args | grep '^root .*nginx: maste[r]'"
t "a start replaces it" adm start all
t "with one of the user" bash -c "! ps -eo user,args | grep '^root .*nginx: maste[r]'"
t "which serves" https demo.test "website is live"
chown -R "$U:" "$B"
t "polkit action is valid" bash -c "pkaction --verbose --action-id com.biswashost.bhserve | tee /tmp/action | grep -q auth_admin_keep && grep -q '/usr/lib/bhserve/bhserve-admin' /tmp/action"   # its exit code is 1 on old polkit even when found
# OpenLiteSpeed, the real one
soon(){ local i; for i in 1 2 3 4 5 6 7 8 9 10; do if "$@"; then return 0; fi; sleep 1; done; return 1; }
ols(){ pgrep -f 'lshttpd|litespeed' >/dev/null; }
t "OpenLiteSpeed installs" adm install openlitespeed
t "it starts without a site" adm start ols
t "(control) it runs" ols
t "a new site for it" adm site add lite --type php --server ols
echo '<?php echo "made by ".$_SERVER["SERVER_SOFTWARE"];' > "$H/BHServe/www/lite/index.php"; chown "$U:" "$H/BHServe/www/lite/index.php"
t "it serves the site" soon https lite.test "made by LiteSpeed"
t "the only one can go off" adm site disable lite
t "and on again" adm site enable lite
t "served again" soon https lite.test "made by LiteSpeed"
t "the site goes to nginx" adm site server lite nginx
t "which serves it" soon https lite.test "made by nginx"
t "nothing listens for sites it does not have" soon bash -c "[ -z \"\$(ss -ltnH 'sport = :8088')\" ]"
t "back to it" adm site server lite ols
t "served by it" soon https lite.test "made by LiteSpeed"
t "it can be removed with its site" bash -c "$(declare -f adm); E=$E UIDN=$UIDN; adm site rm lite && adm uninstall openlitespeed"
[ $FAIL = 0 ] || tail -n 30 /usr/local/lsws/logs/error.log 2>/dev/null | cut -c1-250
t "start at boot is on" adm loginitem enable
t "setup without the box" adm bootstrap --web nginx --php auto --db mariadb --tools phpmyadmin --no-boot
t "switches it off" bash -c "[ ! -e /etc/systemd/system/bhserve.service ] && [ ! -e '$H/.config/autostart/com.biswashost.bhserve-tray.desktop' ]"
adm loginitem enable >/dev/null 2>&1; loginctl enable-linger "$U"
t "(control) it is there again" test -e /etc/systemd/system/bhserve.service
# As with a BHServe folder that is not ~/.bhserve: the unit names it. The other two are somebody else's.
port=8191
for d in bh.x bhzx bhzx/srv/bh.x; do
  mkdir -p "/srv/$d/nginx"; echo "pid /srv/$d/pid; error_log /srv/$d/log; events {} http { access_log off; server { listen 127.0.0.1:$port; } }" > "/srv/$d/nginx/nginx.conf"
  chown -R "$U:" "/srv/$d"; runuser -u "$U" -- nginx -c "/srv/$d/nginx/nginx.conf"; port=$((port + 1))
done
at(){ pgrep -f "nginx: master process .* -c /srv/${1//./\\.}/nginx/" >/dev/null; }
sed -i '/^Environment=BHSERVE_OWNER_UID=/a Environment=BHSERVE_HOME=/srv/bh.x' /etc/systemd/system/bhserve.service
t "(control) three more web servers" bash -c "$(declare -f at); at bh.x && at bhzx && at bhzx/srv/bh.x"
t "the package goes" dpkg -r bhserve
t "the web server of another BHServe folder stopped" not at bh.x
t "and somebody else's did not" bash -c "$(declare -f at); at bhzx && at bhzx/srv/bh.x"
pkill -f "nginx: master process .*/srv/bhzx/"
t "nothing of it is left in the system" bash -c "[ ! -e /etc/systemd/system/bhserve.service ] && [ ! -e /etc/sudoers.d/bhserve ] && [ ! -e /etc/sysctl.d/60-bhserve.conf ] && [ ! -e '$H/.config/autostart/com.biswashost.bhserve-tray.desktop' ]"
t "its web server stopped" not web
t "sites, settings and databases stay" bash -c "[ -f '$H/BHServe/www/demo/ini.php' ] && [ -f '$B/nginx/sites/demo.conf' ] && systemctl is-active --quiet mariadb"
t "the account's own linger setting stays" test -e "/var/lib/systemd/linger/$U"
[ $FAIL = 0 ] && echo "ALL OK"; exit $FAIL
