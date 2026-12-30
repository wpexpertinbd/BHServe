#!/bin/bash
# The old engine (bash) and the new one (Rust, crates/bhserve-core) must answer the same: the same command in the same
# scratch folder, then text and exit code are compared (JSON: its content). Reads only; nothing outside the folder.
#   cargo build -p bhserve-core && engine/tests/compare.sh      (macOS and Linux)
#   engine/tests/compare.sh --here                              also compares the status of this user's own BHServe
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
NEW="${NEW:-$ROOT/target.noindex/debug/bhserve-engine}"; [ -x "$NEW" ] || { echo "not built: $NEW"; exit 1; }
# Linux has no old engine any more since 2.7: there OLD_ENGINE is the "engine" folder of version 2.6.0.
OLD_ENGINE="${OLD_ENGINE:-$([ "$(uname)" = Linux ] || echo "$ROOT/engine")}"
[ -n "$OLD_ENGINE" ] || { echo "SKIP  no old engine to compare with (OLD_ENGINE)"; exit 0; }
export LC_ALL=C   # both sort names by their bytes then
T="$(mktemp -d)" && [ -d "$T" ] && T="$(cd "$T" && pwd -P)" || { echo "no temporary folder"; exit 1; }
PIDS=()
trap 'kill ${PIDS[@]+"${PIDS[@]}"} 2>/dev/null; wait 2>/dev/null; rm -rf "${T:?}"' EXIT
# Alone in a folder: beside bhserve-engine it would ask the new engine.
mkdir "$T/old-engine" && cp "$OLD_ENGINE"/{bhserve,platform-linux.sh} "$T/old-engine/" || exit 1
OLD() { /bin/bash "$T/old-engine/bhserve" "$@"; }
FAIL=0; O="$T"   # O: where the two answers go

json_equal() { python3 - "$1" "$2" <<'PY'
import json, sys
a, b = (json.load(open(f)) for f in sys.argv[1:3])
def diff(path, x, y):
    if isinstance(x, dict) and isinstance(y, dict):
        for k in sorted(set(x) | set(y)): yield from diff(f"{path}.{k}", x.get(k, "(missing)"), y.get(k, "(missing)"))
    elif isinstance(x, list) and isinstance(y, list) and len(x) == len(y):
        for i, (m, n) in enumerate(zip(x, y)): yield from diff(f"{path}[{i}]", m, n)
    elif type(x) != type(y) or x != y: yield f"      {path}: old {x!r}, new {y!r}"
d = list(diff("", a, b))
if d: print("\n".join(d))
sys.exit(bool(d))
PY
}
same() { # what, command...
  local what="$1" a b; shift
  OLD "$@" > "$O/old" 2>/dev/null </dev/null; a=$?
  "$NEW" "$@" > "$O/new" 2>/dev/null </dev/null; b=$?
  if [ "$a" = "$b" ] && { cmp -s "$O/old" "$O/new" || { [ "$1" = api ] && [ "$a" = 0 ] && json_equal "$O/old" "$O/new"; }; }; then echo "ok    $what"
  else echo "FAIL  $what (exit: old $a, new $b)"; [ "$1" = api ] || diff "$O/old" "$O/new" | head -20; FAIL=1; fi
}
# The same in a copy of the folder, next to the others (one old status takes seconds). $1: changes the copy, in $H.
copy() { # change, what, command...
  local change="$1" d; shift; d="$(mktemp -d "$T/copy.XXXXXX")"
  ( O="$d"; cp -R "$H" "$d/home"; export BHSERVE_HOME="$d/home"; H="$BHSERVE_HOME"; S="$H/nginx/sites"; eval "$change" || exit 1; same "$@" > "$d/result" ) &
  JOBS+=($!)
}
copies_done() { local j n; for j in ${JOBS[@]+"${JOBS[@]}"}; do wait "$j" || { echo "FAIL  a comparison ended early"; FAIL=1; }; done
  n="$(cat "$T"/copy.*/result | grep -cE '^(ok|FAIL) ')"; [ "$n" = "${#JOBS[@]}" ] || { echo "FAIL  $n answers for ${#JOBS[@]} comparisons"; FAIL=1; }
  JOBS=(); cat "$T"/copy.*/result; if grep -q ^FAIL "$T"/copy.*/result; then FAIL=1; fi; rm -rf "${T:?}"/copy.*; }
JOBS=()
yes() { if eval "$2"; then echo "ok    $1"; else echo "FAIL  $1   [$2]"; FAIL=1; fi; }

if [ "${1:-}" = --here ]; then for c in api status doctor "logs --list" logs; do same "this computer: $c" $c; done; fi

# HOME stays: Homebrew keeps there which sources it trusts, and shows nothing of the others.
U="$T/home"; export BHSERVE_HOME="$U/.bhserve"; H="$BHSERVE_HOME"; mkdir -p "$U"
same "before the first setup: api" api
same "before the first setup: status" status
same "before the first setup: logs" logs

mkdir -p "$H"/{config,run,logs,php,nginx/sites,apache/sites,node-sites,py-sites}
cat > "$H/config/bhserve.json" <<J
{
  "tld": "test",
  "http_port": 08080,
  "https_port": 8443,
  "default_php": "8.5",
  "default_web": "nginx",
  "sites_root": "$U/My \"Sites\"",
  "autostart": false
}
J
same "no sites, default auto-start" api
same "no sites: status" status

S="$H/nginx/sites"
site() { # name, header, body
  printf '# BHServe site: %s  (%s.test)  %s\nserver {\n  listen 127.0.0.1:8080;\n%s\n}\n' "$1" "$1" "$2" "$3" > "$S/$1.conf"; }
site plain   "php=php@8.4 server=nginx"  "  server_name plain.test;
  root $U/www/plain;"
site quoted  "php=php@8.5 server=nginx"  "  server_name quoted.test api.quoted.test  www.quoted.test;
  root \"$U/My Sites/a \\\"b\\\"/ünï\";
  ssl_certificate /c.pem;"
site apache  "php=php@7.4 server=apache" "  server_name apache.test;
	root	/x/apache;"
site ols     "php=php@8.3 server=ols"    "  server_name ols.test;"
site noname  "php=php server=nginx"      "  root /x;"
site under   "php=- server=proxy"        "  server_name _ b.test;"
site node    "php=- server=node"         "  server_name node.test;"
site nodeoff "php=- server=node"         "  server_name nodeoff.test;"
site lost    "php=- server=node"         "  server_name lost.test;"
site py      "php=- server=python"       "  server_name py.test;"
site pylost  "php=- server=python"       "  server_name pylost.test;"
site mailpit "php=- server=proxy"        "  server_name mailpit.test;"
site phpmyadmin "php=php@8.5 server=nginx" "  server_name phpmyadmin.test;
  root $T/pma;"
site adminer "php=php@8.5 server=nginx"  "  server_name adminer.test;
  root \"$T/my adminer\";"
mv "$S/adminer.conf" "$S/adminer.conf.disabled"; cp "$S/plain.conf" "$S/off.one.conf.disabled"
: > "$S/empty.conf"; echo 'server { server_name hand.test; }' > "$S/hand.conf"; echo x > "$S/.hidden.conf"; echo x > "$S/notes.txt"
mkdir -p "$T/pma" "$T/my adminer"
printf '{\n  "name": "phpmyadmin",\n  "version": "5.2.3",\n' > "$T/pma/package.json"
printf '<?php\n/** Adminer\n* @version 6.3.3\n*/\xff' > "$T/my adminer/adminer.php"
app() { printf '{\n"name": "%s",\n"fe_dir": "%s",\n"fe_port": "3000",\n"fe_cmd": "npm run dev -- --x=\\"1\\" C:\\\\y",\n"be_dir": "%s",\n"be_port": "8000",\n"be_cmd": "",\n"api_paths": "api|storage"\n}\n' "$1" "$U/fe" "$2" > "$H/node-sites/$1.json"; }
app node "$U/be"; app nodeoff ""
printf '{\n"name": "py",\n"dir": "/a b",\n"port": "5000",\n"cmd": "python app.py",\n"venv": "yes",\n"pyver": "3.13"\n}\n' > "$H/py-sites/py.json"

# Programs that look like ours, and files whose number belongs to another program now.
run() { bash -c 'exec -a "$1" sleep 300' _ "$1" & LAST=$!; PIDS+=($LAST); disown; }
birth() { if [ -r "/proc/$1/stat" ]; then sed 's/.*) //' "/proc/$1/stat" | awk '{print $20}'; else ps -o lstart= -p "$1"; fi; }
run "nginx: master process nginx -c $H/nginx/nginx.conf"; echo $LAST > "$H/run/nginx.pid"
run "httpd -f /somebody/else.conf"; echo $LAST > "$H/run/httpd.pid"
run "php-fpm: master process ($H/php/php-fpm-8.4.conf)"; echo $LAST > "$H/run/php-8.4.pid"
echo 999999 > "$H/run/php-8.5.pid"; echo "no number" > "$H/run/php-8.3.pid"; : > "$H/run/php-8.2.pid"
run "node server.js"; echo $LAST > "$H/run/node-node-fe.pid"; sleep 0.3; birth $LAST > "$H/run/node-node-fe.pid.at"
echo $LAST > "$H/run/node-node-be.pid"; echo "Mon Jan  1 00:00:00 2024" > "$H/run/node-node-be.pid.at"
echo $LAST > "$H/run/node-nodeoff-be.pid"                 # there is no backend in the settings
run "python app.py"; echo $LAST > "$H/run/py-py.pid"      # started by 2.0.2: no start time
run "cloudflared tunnel --url x"; echo $LAST > "$H/run/tunnel-plain.pid"; echo "https://a-b.trycloudflare.com" > "$H/run/tunnel-plain.url"
run "sleep"; echo $LAST > "$H/run/tunnel-quoted.pid"; echo "https://old.trycloudflare.com" > "$H/run/tunnel-quoted.url"
touch "$H"/php/php-{8.4,8.5,default}.conf
sleep 0.3
same "sites of every kind, running and not" api
yes "(control) running programs were recognised" 'python3 -c "
import json; d=json.load(open(\"$T/new\")); s={x[\"name\"]:x for x in d[\"sites\"]}; v={x[\"key\"]:x for x in d[\"services\"]}
assert v[\"nginx\"][\"running\"] and not v[\"httpd\"][\"running\"] and v[\"php@8.4\"][\"running\"] and not v[\"php@8.5\"][\"running\"]
assert s[\"node\"][\"feRunning\"] and not s[\"node\"][\"beRunning\"] and s[\"py\"][\"pyRunning\"]
assert s[\"plain\"][\"tunnel\"] and not s[\"quoted\"][\"tunnel\"] and s[\"adminer\"][\"version\"]==\"6.3.3\" and not s[\"adminer\"][\"enabled\"]"'
same "status" status

# Reading writes nothing, and other people's files can't stop it.
files() { (cd "$H" && find . -exec ls -ldn {} + && find . -type f -exec cksum {} +); }
files > "$T/before"; for c in api status doctor "logs --list" logs; do "$NEW" $c >/dev/null; done; files > "$T/after"
yes "reading changes no file" 'diff "$T/before" "$T/after"'
copy 'mkfifo "$S/pipe.conf" "$H/run/php-8.1.pid"; ln -s /dev/zero "$S/zero.conf"; s=$SECONDS; "$NEW" api > "$O/x" && [ $((SECONDS-s)) -lt 15 ] && python3 -m json.tool "$O/x" >/dev/null && rm "$S/pipe.conf" "$S/zero.conf" "$H/run/php-8.1.pid"' "pipes and files without end do not stop it" api
copy 'mkdir "$O/written"; site adminer "php=php@8.5 server=nginx" "  root -e1w$O/written;"' "a site folder is never a command for sed" api
for j in ${JOBS[@]+"${JOBS[@]}"}; do wait "$j"; done
yes "nothing was written" '! find "$T" -path "*/written/*" | grep -q .'
copies_done

# The old engine's hand-over: 0 and 1 are answers, anything else means it does the work itself.
F="$T/front"; mkdir "$F"; cp "$T/old-engine/bhserve" "$T/old-engine/platform-linux.sh" "$F/"; ln -s "$F/bhserve" "$T/linked"
front() { printf '#!/bin/sh\n%s\n' "$1" > "$F/bhserve-engine"; chmod +x "$F/bhserve-engine"; /bin/bash "$T/linked" logs --list > "$T/answer" 2>/dev/null; C=$?; }
front 'echo "new $*"';         yes "the new engine is asked, also through a link" '[ $C = 0 ] && [ "$(cat "$T/answer")" = "new logs --list" ]'
front 'echo no; exit 1';       yes "its error is the answer"                      '[ $C = 1 ] && [ "$(cat "$T/answer")" = no ]'
for end in 'exit 64' 'kill -9 $$'; do front "$end"; yes "the old one answers after '$end'" '[ $C = 0 ] && [ "$(cat "$T/answer")" = "[]" ]'; done

copy 'printf "nginx\nphp@8.4\nredis\n" > "$H/config/enabled"' "chosen auto-start" api
copy ': > "$H/config/enabled"' "nothing starts by itself" api
for p in php php@8.4 9.9 ""; do
  copy "sed 's/\"default_php\": .*/\"default_php\": \"$p\",/' \"$H/config/bhserve.json\" > \"\$H/config/bhserve.json\"" "default PHP '$p'" api
done
copy 'site bare "php=php@8.4 server=nginx" "  fastcgi_pass unix:$H/run/php-default.sock;"' "a site on the unnumbered PHP" api
copy : "doctor" doctor
copies_done

seq 1 3000 > "$H/logs/nginx-error.log"; printf 'a\nb' > "$H/logs/x y.log"; : > "$H/logs/empty.log"; echo x > "$H/logs/other.txt"
same "logs --list" logs --list; same "logs" logs; same "logs, number of lines" logs nginx-error.log 7
same "log without a last line break" logs "x y.log" 1; same "empty log" logs empty.log; same "no such log" logs nothing.log
same "a log outside the folder is refused" logs ../config/bhserve.json; same "the same with a slash" logs /etc/hosts

# Wanted differences
echo '{ "tld": "test", ' > "$H/config/bhserve.json"
yes "a damaged settings file is named (bash printed JSON nobody could read)" '! "$NEW" api > "$T/new" && grep -q "bhserve.json is damaged" "$T/new"'
yes "a command that has not moved is not answered" '"$NEW" site rm plain > "$T/new" 2>&1; [ $? = 64 ] && [ ! -s "$T/new" ] && [ -f "$S/plain.conf" ]'
[ "$FAIL" = 0 ] && echo "all equal"; exit $FAIL
