#!/bin/bash
# nginx, Apache and tunnels with the real nginx, Apache and PHP of this computer: in a scratch folder, nginx on port
# 18080 (HTTPS 18081), no admin rights. Databases and cloudflared are stand-ins. What is not installed is skipped, and
# so is Apache when its port 8080 is taken (BHServe itself may run here).
#   cargo build -p bhserve-core && engine/tests/servers.sh        (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
PORT="${PORT:-18080}"
T="$(mktemp -d /tmp/bhsrv.XXXXXX)" && T="$(cd "$T" && pwd -P)" || exit 1
. "$ROOT/engine/tests/world.sh"
use "$T/home"; mkdir -p "$W"
end() {
  for f in "$H"/run/*.pid; do [ -f "$f" ] && kill "$(cat "$f")" 2>/dev/null; done
  sleep 0.5; rm -rf "${T:?}"
}
trap end EXIT
FAIL=0; yes() { if O="$(eval "$2" 2>&1)"; then echo "ok    $1"; else echo "FAIL  $1"; printf '%s\n' "$O" | tail -12; FAIL=1; fi; }
get() { curl -s -m 5 -H "Host: $1.test" "http://127.0.0.1:$PORT/$2"; }
masters() { pgrep -f "nginx: master.* $H/nginx/nginx.conf"; }
free() { ! curl -s -m 2 -o /dev/null "http://127.0.0.1:$1/"; }

real web
if [ -z "$KEY" ] || [ -z "$NGINX" ]; then echo "SKIP  no nginx or PHP on this computer"; exit 0; fi
free "$PORT" || { echo "FAIL  port $PORT is taken"; exit 1; }
b init >/dev/null; b config set default_php "${KEY#php@}" >/dev/null; b config set http_port "$PORT" >/dev/null; b config set https_port "$((PORT+1))" >/dev/null
b site add shop --php "${KEY#php@}" --server nginx >/dev/null; mkdir -p "$W/shop"; echo '<?php echo "php says ", 40+2;' > "$W/shop/index.php"

# ── nginx ──
b stop nginx >/dev/null
yes "nginx starts, with PHP behind it" 'b start nginx | grep "nginx started" && b start $KEY && [ "$(get shop index.php)" = "php says 42" ]'
yes "started twice it runs once" 'b start nginx | grep "already running (pid $(cat "$H/run/nginx.pid"))" && [ "$(masters | wc -l | tr -d " ")" = 1 ]'
yes "new settings without a stop" 'P="$(cat "$H/run/nginx.pid")"; sed "s/server_name shop.test/server_name shop.test new.test/" "$H/nginx/sites/shop.conf" > "$T/c" && cat "$T/c" > "$H/nginx/sites/shop.conf"; b reload | grep "nginx reloaded" && sleep 0.5 && [ "$(get new index.php)" = "php says 42" ] && [ "$(cat "$H/run/nginx.pid")" = "$P" ]'
yes "broken settings are told and the sites stay up" 'cp "$H/nginx/sites/shop.conf" "$T/good"; echo "nonsense;" >> "$H/nginx/sites/shop.conf"; ! b reload > "$T/said"; R=$?; cp "$T/good" "$H/nginx/sites/shop.conf"; [ $R = 0 ] && grep nonsense "$T/said" && grep "kept the running config" "$T/said" && [ "$(get shop index.php)" = "php says 42" ]'
yes "nginx stops, and its port is free" 'b stop nginx | grep "nginx stopped" && ! masters && free $PORT && [ ! -e "$H/run/nginx.pid" ]'
yes "stopped twice is no error" 'b stop nginx | grep "nginx not running"'
yes "broken settings do not start" 'echo "nonsense;" >> "$H/nginx/sites/shop.conf"; ! b start nginx > "$T/said"; R=$?; cp "$T/good" "$H/nginx/sites/shop.conf"; [ $R = 0 ] && grep nonsense "$T/said" && ! masters'
yes "a taken port is told" 'python3 -c "import socket,time; s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind((\"127.0.0.1\", $PORT)); s.listen(); time.sleep(9)" & P=$!; sleep 0.7; ! b start nginx > "$T/said"; R=$?; kill $P; [ $R = 0 ] && grep "failed to start" "$T/said" && grep -i "in use" "$T/said"'
yes "one whose pid file is lost is stopped" 'b start nginx | grep started; rm "$H/run/nginx.pid"; b stop nginx | grep "nginx stopped" && ! masters'

# ── Apache ──
if [ -z "$APACHE" ]; then echo "SKIP  no Apache on this computer"
elif ! free 8080; then echo "SKIP  port 8080 is in use: Apache is not tested here"
else
  b start nginx >/dev/null
  b site server shop apache >/dev/null
  yes "a site runs behind Apache" 'b start apache; sleep 0.5; b start $KEY; [ "$(get shop index.php)" = "php says 42" ] && curl -sI "http://127.0.0.1:8080/" -H "Host: shop.test" | grep -i "server: apache"'
  yes "started twice it runs once" 'b start apache | grep "already running"'
  yes "Apache takes new settings without a stop" 'P="$(cat "$H/run/httpd.pid")"; b _test apache | grep reloaded && [ "$(cat "$H/run/httpd.pid")" = "$P" ]'
  yes "it does not answer for a site it has not" '[ "$(curl -s -o /dev/null -w "%{http_code}" -H "Host: other.test" http://127.0.0.1:8080/)" = 403 ]'
  yes "a site Apache did not take is told" 'echo "Nonsense on" > "$H/apache/sites/x.conf"; ! b site add late --type others --server apache > "$T/said"; R=$?; rm "$H/apache/sites/x.conf"; b site rm late; [ $R = 0 ] && grep "Nonsense" "$T/said"'
  yes "Apache stops, and its port is free" 'b stop apache | grep "apache stopped" && free 8080'
  yes "stopped twice is no error" 'b stop apache | grep "not running"'
  yes "settings Apache refuses are told, with its words" 'mkdir -p "$H/apache/sites"; echo "Nonsense on" > "$H/apache/sites/x.conf"; ! b start apache > "$T/said"; R=$?; rm "$H/apache/sites/x.conf"; [ $R = 0 ] && grep "Nonsense" "$T/said"'
  b stop nginx >/dev/null
fi

# ── tunnels ──
b start nginx >/dev/null
if [ "$(uname)" = Darwin ]; then CF="$PC/bin/cloudflared"; else CF="$H/bin/cloudflared"; mkdir -p "$H/bin"; fi
fake() { printf '#!/bin/bash\necho "$@" > "$HOME/asked"\n%s\n' "$1" > "$CF"; chmod +x "$CF"; }
fake 'echo "INF |  https://two-words.trycloudflare.com  |" >&2; while :; do sleep 1; done'
yes "a tunnel gives its address" 'b tunnel start shop | grep "public URL: https://two-words.trycloudflare.com" && [ "$(cat "$H/run/tunnel-shop.url")" = https://two-words.trycloudflare.com ]'
yes "it leads to this site only" 'grep -- "--url http://127.0.0.1:$PORT --http-host-header shop.test" "$HOME/asked"'
yes "started twice it runs once" 'b tunnel start shop | grep "already running"'
yes "it is in the list" 'b tunnel list | grep "shop.*two-words"'
yes "a stopped tunnel is closed" 'P="$(cat "$H/run/tunnel-shop.pid")"; b tunnel stop shop | grep stopped; sleep 0.2; ! ps -p "$P" && [ ! -e "$H/run/tunnel-shop.url" ] && [ ! -e "$H/run/tunnel-shop.pid" ]'
yes "a site that goes is not open to the internet any more" 'b site add gone --type others && b tunnel start gone && P="$(cat "$H/run/tunnel-gone.pid")" && ps -p "$P" && b site rm gone && sleep 0.2 && ! ps -p "$P" && [ ! -e "$H/run/tunnel-gone.pid" ]'
fake 'echo "ERR no network" >&2; sleep 0.3; exit 1'
yes "one that ends at once is told" '! b tunnel start shop > "$T/said" && grep "exited early" "$T/said"'
yes "a site that is not there" '! b tunnel start nosite'
fake 'echo "ERR Post \"https://api.trycloudflare.com/tunnel\": timeout" >&2; sleep 0.5; echo "https://a-b.trycloudflare.com" >&2; while :; do sleep 1; done'
yes "Cloudflare's own address is not the site's" 'b tunnel start shop | grep "public URL: https://a-b.try"; R=$?; b tunnel stop shop; [ $R = 0 ]'
fake 'sleep 60'
yes "others can start and stop while a tunnel waits" 'b tunnel start shop > "$T/said" & sleep 2; S=$SECONDS; b tunnel stop shop; [ $((SECONDS-S)) -lt 8 ]; R=$?; wait %1; [ $R = 0 ]'

# ── all of it ──
fake 'echo "https://two-words.trycloudflare.com" >&2; while :; do sleep 1; done'
yes "Stop All ends the tunnel, nginx and PHP" 'b tunnel start shop; b start $KEY; b stop all; ! masters && [ ! -e "$H/run/tunnel-shop.pid" ] && [ ! -e "$H/run/php-$L.pid" ] && ! pgrep -f "php-fpm: master.*$H/"'
yes "nothing of it is left running" '! pgrep -f "$T/home" && ! ls "$H"/run/*.pid "$H"/run/*.said'
exit $FAIL
