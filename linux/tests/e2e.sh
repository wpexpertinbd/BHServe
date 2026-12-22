#!/bin/bash
# End-to-end test of the Linux engine on a THROWAWAY Ubuntu machine (CI runner): installs a real stack,
# creates a user, changes sudoers/sysctl. Never run it on a computer you use.
#   sudo BHSERVE_E2E=1 linux/tests/e2e.sh      (the .deb must be installed already)
set -uo pipefail
[ "${BHSERVE_E2E:-}" = 1 ] && [ "$(id -u)" = 0 ] || { echo "CI only: needs root and BHSERVE_E2E=1" >&2; exit 2; }
E=/usr/lib/bhserve/engine/bhserve U=bhtest FAIL=0
useradd -m -s /bin/bash "$U"; UIDN=$(id -u "$U"); H=/home/$U; B=$H/.bhserve
t(){ local name="$1"; shift; if "$@" >/tmp/e2e.out 2>&1; then echo "ok    $name"; else echo "FAIL  $name"; tail -15 /tmp/e2e.out; FAIL=1; fi; }
not(){ ! "$@"; }
# What pkexec gives the engine: root, a clean environment and PKEXEC_UID.
adm(){ env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin HOME=/root PKEXEC_UID="$UIDN" "$E" "$@" </dev/null; }
usr(){ runuser -u "$U" -- env -i PATH=/usr/bin:/bin HOME="$H" BHSERVE_GUI=1 "$E" "$@" </dev/null; }
owner(){ ps -o user= -p "$(cat "$1" 2>/dev/null || echo 0)" | grep -qx "$U"; }
web(){ curl -s -o /dev/null --max-time 5 http://127.0.0.1/; }
https(){ curl -fsS --max-time 10 --cacert "$H/.local/share/mkcert/rootCA.pem" "https://$1/" | grep -qi "$2"; }
chrome(){ runuser -u "$U" -- env HOME="$1" timeout 60 google-chrome --headless --no-sandbox --disable-gpu --user-data-dir="$1/chrome-e2e" --dump-dom "https://demo.test/" 2>/dev/null | grep -q "Your website is live now"; }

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

t "add a PHP site" adm site add demo --type php --server nginx
t "https works at once" https demo.test "website is live"
t "add an apache site" adm site add ap --type php --server apache
t "https on the apache site" https ap.test "website is live"
t "phpMyAdmin over https" https phpmyadmin.test phpmyadmin
t "certificate CA in the Firefox profile" bash -c "certutil -L -d sql:$FF | grep -E 'BHServe local CA .*C,,'"
if command -v google-chrome >/dev/null; then
  t "Chrome opens the site without a warning" chrome "$H"
  runuser -u "$U" -- mkdir -p "$H/untrusted"
  t "(control) Chrome without our CA refuses it" not chrome "$H/untrusted"
fi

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

t "setup can run again" adm bootstrap --web nginx --php auto --db mariadb --tools phpmyadmin
t "remove password-less control" adm helper uninstall
t "sudo rule and port setting gone" bash -c "[ ! -e /etc/sudoers.d/bhserve ] && [ ! -e /etc/sysctl.d/60-bhserve.conf ]"
t "site still served" https demo.test "website is live"
t "polkit action is valid" pkaction --action-id com.biswashost.bhserve
[ $FAIL = 0 ] && echo "ALL OK"; exit $FAIL
