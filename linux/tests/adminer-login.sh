#!/bin/bash
# Logs in to BHServe's Adminer with the automatic login, like a click on "Open …".
#   adminer-login.sh https://adminer.test <server|pgsql|mongo> <user> [host header]
# "server" is Adminer's name for MariaDB/MySQL. With a host header the login must be refused (on Windows
# nginx hangs up on a foreign address, so there may be no page at all).
set -uo pipefail
B=$1 D=$2 U=$3 H=${4:-}; J=$(mktemp -d); trap 'rm -rf "$J"' EXIT
g(){ if [ -n "$H" ]; then set -- -H "Host: $H" "$@"; fi; curl -skL -m 20 -c "$J/c" -b "$J/c" "$@"; }
g "$B/" -o "$J/form"
g "$B/?bhs=$D" -o "$J/link"   # the link behind the app's Adminer buttons: it opens this server by itself
auto="getElementById(.bhs-$D.)[.]submit"
tok=$(sed -nE "s/.*name=.token. value=.([0-9a-f:]+).*/\1/p" "$J/form" | head -1)
g -o "$J/page" -w "answer %{http_code} after %{time_total}s\n" --data-urlencode "auth[driver]=$D" -d 'auth[server]=' --data-urlencode "auth[username]=$U" \
  -d 'auth[password]=bhserve-automatic-login' -d 'auth[db]=' --data-urlencode "token=$tok" "$B/"
if [ -n "$H" ]; then touch "$J/form" "$J/link" "$J/page"; ! grep -q "id=.bhs-" "$J/form" && ! grep -q "$auto" "$J/link" && ! grep -q "name=.logout." "$J/page"; exit; fi
grep -q "id=.bhs-$D" "$J/form" || { echo "no automatic login on the page"; head -c 600 "$J/form"; exit 1; }
grep -q "$auto" "$J/link" || { echo "the direct link does not log in"; exit 1; }
grep -q "name=.logout." "$J/page" || { echo "not logged in"; sed 's/<[^>]*>/ /g' "$J/page" | tr -s ' \n' | tail -c 900; exit 1; }
