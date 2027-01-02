#!/bin/bash
# Starting and stopping with real programs (PHP of this computer, small apps) in a scratch folder. nginx and the
# databases are stand-ins (world.sh); nothing needs admin rights.
#   cargo build -p bhserve-core && engine/tests/programs.sh        (macOS and Linux)
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
T="$(mktemp -d /tmp/bhprog.XXXXXX)" && T="$(cd "$T" && pwd -P)" || exit 1
. "$ROOT/engine/tests/world.sh"
use "$T/home"; W="$HOME/www"; mkdir -p "$W/a b"
end() { for f in "$H"/run/*.pid; do [ -f "$f" ] && kill "$(cat "$f")" 2>/dev/null; done; [ -z "${OTHER:-}" ] || kill "$OTHER" 2>/dev/null; sleep 0.3; rm -rf "${T:?}"; }
trap end EXIT
FAIL=0; yes() { if O="$(eval "$2" 2>&1)"; then echo "ok    $1"; else echo "FAIL  $1"; printf '%s\n' "$O" | tail -12; FAIL=1; fi; }
up() { [ -f "$H/run/$1.pid" ] && ps -p "$(cat "$H/run/$1.pid")" >/dev/null; }
soon() { local i; for i in $(seq 1 50); do eval "$1" && return 0; sleep 0.1; done; return 1; }
b init >/dev/null; real; mkdir -p "$H/node-sites" "$H/py-sites"
app() { printf '{\n"name": "%s",\n"domain": "%s.test",\n"fe_dir": "%s",\n"fe_cmd": "%s",\n"fe_port": "%s",\n"be_dir": "%s",\n"be_cmd": "%s",\n"be_port": "3902"\n}\n' "$1" "$1" "$2" "$3" 3901 "$4" "$5" > "$H/node-sites/$1.json"; }

# ── apps ──
app shop "$W/a b" 'echo \"port $PORT in $PWD\"; sleep 301 & sleep 302' "$W/a b" 'sleep 303'
yes "a Node site starts" 'b nodesite start shop | grep "shop fe started" && up node-shop-fe && up node-shop-be && [ -s "$H/run/node-shop-fe.pid.at" ]'
yes "with its port, in its folder" 'soon "grep -q \"port 3901 in $W/a b\" \"$H/logs/node-shop-fe.log\""'
yes "the web server is told" 'grep restarted "$H/restarts"'
yes "the status knows it runs" 'b nodesite list | grep "shop .*fe:running be:running"'
yes "started twice it runs once" 'P="$(cat "$H/run/node-shop-fe.pid")"; b nodesite start shop | grep "fe already running" && [ "$(cat "$H/run/node-shop-fe.pid")" = "$P" ]'
yes "stopped with everything it started" 'P="$(cat "$H/run/node-shop-fe.pid")"; K="$(pgrep -P "$P" | xargs)"; [ "$(wc -w <<<"$K")" -ge 1 ]; b nodesite stop shop; ! up node-shop-fe && for p in $P $K; do ! ps -p "$p" || exit 1; done; [ ! -e "$H/run/node-shop-fe.pid" ] && [ ! -e "$H/run/node-shop-fe.pid.at" ]'
app deaf "$W" "trap '' TERM; while :; do sleep 1; done" "" ""
yes "one that does not listen is ended too" 'b nodesite start deaf; sleep 0.3; P="$(cat "$H/run/node-deaf-fe.pid")"; b nodesite stop deaf; ! ps -p "$P"'
sleep 304 & OTHER=$!
yes "another program with the old number is left alone" 'b nodesite start shop; b nodesite stop shop; echo $OTHER > "$H/run/node-shop-fe.pid"; echo "Mon Dec  8 21:00:00 2025" > "$H/run/node-shop-fe.pid.at"; b nodesite stop shop; ps -p $OTHER'
app gone "$W/none" "sleep 305" "" ""
app wrong "$W/a b" "exit 3" "" ""
yes "one that ends at once is told" '! b nodesite start wrong > "$T/said" && grep "ended right after its start" "$T/said" && [ ! -e "$H/run/node-wrong-fe.pid" ]'
app half "$W/a b" "exit 3" "$W/a b" "sleep 307"
yes "and what was started for it goes too" '! b nodesite start half && ! up node-half-be && [ ! -e "$H/run/node-half-be.pid" ]'
yes "a missing folder is told" '! b nodesite start gone > "$T/said" && grep "dir not found" "$T/said"'
yes "a name that leads out of the folder" '! b nodesite start ../x && ! b nodesite start ""'
mkdir -p "$W/py/.venv/bin"; printf '#!/bin/sh\necho "own python $PORT"; exec sleep 306\n' > "$W/py/.venv/bin/python"; chmod +x "$W/py/.venv/bin/python"
printf '{\n"name": "api",\n"domain": "api.test",\n"dir": "%s",\n"cmd": "python app.py",\n"port": "5901",\n"venv": "yes",\n"pyver": "3.13"\n}\n' "$W/py" > "$H/py-sites/api.json"
yes "a Python site runs with its own environment" 'b pysite start api | grep "api started" && soon "grep -q \"own python 5901\" \"$H/logs/py-api.log\""'
yes "and stops" 'b pysite stop api; [ ! -e "$H/run/py-api.pid" ]'

# ── PHP ──
php_runs() { b api | python3 -c 'import json,sys; sys.exit(not [s for s in json.load(sys.stdin)["services"] if s["key"] == sys.argv[1] and s["running"]])' $KEY; }
if [ -z "$KEY" ]; then echo "SKIP  no PHP on this computer"; else
yes "PHP starts" 'b start $KEY | grep started && [ -S "$H/run/php-$L.sock" ] && php_runs'
yes "started twice it runs once" 'b start $KEY | grep "already running (pid $(cat "$H/run/php-$L.pid"))"'
yes "new settings start it again" 'P="$(cat "$H/run/php-$L.pid")"; b _test php $KEY | grep reloaded && [ "$(cat "$H/run/php-$L.pid")" != "$P" ] && php_runs'
yes "one that runs with an old file starts again with a new one" 'P="$(cat "$H/run/php-$L.pid")"; grep -v session.save_path "$H/php/php-$L.conf" > "$T/c" && cat "$T/c" > "$H/php/php-$L.conf"; b start $KEY && grep session.save_path "$H/php/php-$L.conf" && [ "$(cat "$H/run/php-$L.pid")" != "$P" ] && php_runs'
if [ "$(uname)" = Darwin ]; then   # macOS can end a PHP worker that asks for a Kerberos ticket; PostgreSQL's library does
echo '<?php echo "asks: ", getenv("PGGSSENCMODE");' > "$T/kerberos.php"
yes "a worker does not ask macOS for Kerberos" 'python3 "$ROOT/engine/tests/ask-php.py" "$H/run/php-$L.sock" "$T/kerberos.php" | grep "^asks: disable$"'
yes "one from before 3.0.3 that does starts again" 'P="$(cat "$H/run/php-$L.pid")"; grep -v PGGSSENCMODE "$H/php/php-$L.conf" > "$T/c" && cat "$T/c" > "$H/php/php-$L.conf"; b start $KEY; [ "$(cat "$H/run/php-$L.pid")" != "$P" ] && python3 "$ROOT/engine/tests/ask-php.py" "$H/run/php-$L.sock" "$T/kerberos.php" | grep "^asks: disable$"'
fi
old_pool() { sed -e "s/^pm = .*/pm = dynamic/" -e "s/^pm.process_idle_timeout.*/pm.start_servers = 2/" "$H/php/php-$L.conf" > "$T/c" && printf 'pm.min_spare_servers = 1\npm.max_spare_servers = 4\n' >> "$T/c"; cat "$T/c" > "$H/php/php-$L.conf"; }
yes "one from before 3.0.2 is not disturbed at its work" 'P="$(cat "$H/run/php-$L.pid")"; old_pool; b start $KEY | grep "already running (pid $P)" && ps -p "$P"'
yes "but starts with the new settings the next time" 'b stop $KEY; b start $KEY && grep "^pm = ondemand" "$H/php/php-$L.conf" && ! grep spare "$H/php/php-$L.conf" && php_runs'
yes "no worker waits for work nobody has" '! pgrep -P "$(cat "$H/run/php-$L.pid")"'
yes "PHP stops, and its socket is free" 'P="$(cat "$H/run/php-$L.pid")"; b stop $KEY | grep stopped; ! ps -p "$P"'
yes "stopped twice is no error" 'b stop $KEY | grep "not running"'
yes "a value in php.ini wins at the next start" 'mkdir -p "$H/php/ini/$L"; sleep 1.1; echo "memory_limit = 333M" > "$H/php/ini/$L/php.ini"; b start $KEY; b stop $KEY; ! grep "memory_limit" "$H/php/php-$L.conf" && grep "upload_max_filesize\] = 2048M" "$H/php/php-$L.conf"'
yes "settings PHP refuses are told, with its words" 'cp "$H/php/php-$L.conf" "$T/conf"; echo "nonsense = 1" >> "$H/php/php-$L.conf"; ! b start $KEY > "$T/said"; R=$?; cp "$T/conf" "$H/php/php-$L.conf"; [ $R = 0 ] && grep "failed to start" "$T/said" && grep -i "nonsense" "$T/said"'
yes "another program with the old number is left alone" 'echo $OTHER > "$H/run/php-$L.pid"; b stop $KEY; ps -p $OTHER'
yes "(control) and PHP starts after that" 'b start $KEY | grep started; b stop $KEY | grep stopped'
yes "two starts at once" 'b start $KEY > "$T/1" & b start $KEY > "$T/2" & wait %1 %2 2>/dev/null; sleep 0.2; cat "$T/1" "$T/2"; [ "$(cat "$T/1" "$T/2" | grep -c "php-fpm $KEY started")" = 1 ] && [ "$(cat "$T/1" "$T/2" | grep -c "already running")" = 1 ]; R=$?; b stop $KEY; [ $R = 0 ]'
fi
yes "nothing of it is left running" '! pgrep -f "$T/home/.bhserve" && ! ls "$H"/run/*.pid "$H"/run/*.said'
exit $FAIL
