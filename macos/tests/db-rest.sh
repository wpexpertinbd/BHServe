#!/bin/bash
# The fast dev database gives its memory back while it has no work (crates/bhserve-core/src/db_rest.rs), with a MariaDB of
# this test's own in a folder of its own: the user's databases are never asked. About a minute. Needs Homebrew's mariadb.
set -u
# Nothing of these may lead the test's own questions to another server.
PW=""; unset MYSQL_HOST MARIADB_HOST MYSQL_TCP_PORT MYSQL_UNIX_PORT MYSQL_PWD
cd "$(dirname "$0")/../.." || exit 1
B=${MARIADB:-$(brew --prefix mariadb)}
T=$(mktemp -d "${TMPDIR:-/tmp}/bhrest.XXXXXX") || exit 1
T=$(cd "$T" && pwd -P)
bad=0
ok() { if [ "$2" = "$3" ]; then echo " ok  $1"; else echo " FAIL $1: $2, not $3"; bad=1; fi; }
end() {
    [ -f "$T/pid" ] && kill "$(cat "$T/pid")" 2>/dev/null
    for _ in $(seq 1 60); do [ -e "$T/pid" ] || break; sleep .25; done
    rm -rf "${T:?}"
}
trap end EXIT

# A temp folder of its own, for every server here: MariaDB deletes all `#sql…` files in it when it starts, also those the
# user's own server works with at that moment. That one can crash then (it did, 2027-01-02).
mkdir "$T/tmp"; export TMPDIR="$T/tmp"
# As `db fast on` leaves it, but for 1 GB.
mkdir -p "$T/var/mysql" "$T/home/run" "$T/system/tmp" "$T/bin" "$T/etc/my.cnf.d" "$T/home/config" "$T/user"
ln -s "$B/bin/mariadb" "$T/bin/mysql"
FAST="$T/etc/my.cnf.d/bhserve-fast.cnf"
printf '[mysqld]\ninnodb_buffer_pool_size        = 1024M\n' > "$FAST"
# A settings file that names another computer must not matter.
printf '[client]\nhost=192.0.2.1\nsocket=/nowhere\ninit-command="create database from_settings"\n' > "$T/user/.my.cnf"
S="$T/system/tmp/mysql.sock"
"$B/bin/mariadb-install-db" --no-defaults --basedir="$B" --datadir="$T/var/mysql" --tmpdir="$T/tmp" --auth-root-authentication-method=normal >/dev/null 2>&1 </dev/null
server() {
    "$B/bin/mariadbd" --no-defaults --basedir="$B" --datadir="$T/var/mysql" --tmpdir="$T/tmp" --socket="$S" --skip-networking --pid-file="$T/pid" \
        --innodb-flush-log-at-trx-commit=2 --innodb-doublewrite=0 --innodb-buffer-pool-size=1024M --innodb-log-file-size=512M >"$T/log" 2>&1 </dev/null &
    for _ in $(seq 1 80); do q "select 1" >/dev/null 2>&1 && return; sleep .25; done
    echo "the test's MariaDB did not start"; tail -5 "$T/log"; exit 1
}
q() { "$B/bin/mariadb" --no-defaults --host=localhost --protocol=socket -u root ${PW:+"-p$PW"} -S "$S" -N -e "$1" </dev/null; }
size() { q "select @@innodb_buffer_pool_size div 1048576"; }
memory() { footprint -p "$(cat "$T/pid")" 2>/dev/null | awk '/Footprint:/ {for (i=1;i<NF;i++) if ($i=="Footprint:") {v=$(i+1); u=$(i+2)}} END {print int(u=="GB" ? v*1024 : v)}'; }
TEST=$(cargo test -p bhserve --lib --no-run 2>&1 | sed -n 's/.*(\(.*bhserve_lib-[^)]*\)).*/\1/p')
[ -x "$TEST" ] || { echo "the app's tests could not be built"; exit 1; }
# look <seconds> <quiet seconds> [more environment]
look() {
    local n=$1 quiet=$2; shift 2
    env HOME="$T/user" MYSQL_HOST=192.0.2.1 BHSERVE_HOME="$T/home" BHSERVE_TEST_PREFIX="$T" BHSERVE_TEST_LOOKS="$n" BHSERVE_TEST_QUIET="$quiet" "$@" \
        "$TEST" --ignored --exact db_rest::tests::with_a_server --nocapture 2>&1
}

server
q "create database t; use t; create table b(id int primary key, h char(32), p varchar(900)) engine=innodb; insert into b select seq, md5(seq), repeat('y',900) from seq_1_to_700000;"
before=$(memory)
look 3 60 > "$T/out"; ok "a minute is not over: it stays" "$(size) $(grep -c rests=true "$T/out")" "1024 0"
look 8 3 > "$T/out"; ok "quiet: small" "$(size)" 256
after=$(memory); echo "     memory: $before MB with its work, $after MB at rest"
ok "its memory is free again" "$([ "$after" -lt $((before * 6 / 10)) ] && echo yes)" yes

# The app was ended and comes back: it knows the small size as its own. Work wakes it, without one failed question.
(for i in 1 2 3 4 5 6; do q "select count(distinct h) from t.b" || echo "a question failed"; done) > "$T/work" 2>&1 &
look 8 60 > "$T/out"; wait $!
ok "work: all its memory" "$(size)" 1024
ok "the work went on meanwhile" "$(sort -u "$T/work")" 700000

look 6 2 BHSERVE_TEST_WAKE=1 > "$T/out"
ok "it was small, and the end of the app woke it" "$(grep -c rests=true "$T/out" | sed 's/^[1-9].*/some/') $(size)" "some 1024"

look 6 2 > "$T/out"; ok "it was small again" "$(size)" 256
mv "$FAST" "$FAST.off"; look 2 60 > "$T/out"; ok "the small size is ours only with the fast setting" "$(size)" 256; mv "$FAST.off" "$FAST"
(sleep 2; mv "$FAST" "$FAST.off") & look 5 60 > "$T/out"; wait $!; ok "the setting goes while it is small: full" "$(size)" 1024; mv "$FAST.off" "$FAST"

q "set global innodb_buffer_pool_size=256*1048576"
(q "select count(distinct h) from t.b; select count(distinct h) from t.b" >/dev/null) & look 4 60 > "$T/out"; wait $!
ok "256 MB of the user's own stay, also with work" "$(size)" 256
q "set global innodb_buffer_pool_size=1024*1048576"
(sleep 2; q "set global innodb_buffer_pool_size=256*1048576") & look 7 3 BHSERVE_TEST_WAKE=1 > "$T/out"; wait $!
ok "also when they come while it watches, and at the end of the app" "$(size) $(grep -c rests=true "$T/out")" "256 0"
q "set global innodb_buffer_pool_size=640*1048576"
look 5 2 > "$T/out"; ok "another size of the user's own stays" "$(size)" 640
q "set global innodb_buffer_pool_size=1024*1048576"
mkdir -p "$T/other/system/tmp"; ln -s "$T/bin" "$T/etc" "$T/other/"; ln "$S" "$T/other/system/tmp/mysql.sock"
look 5 2 BHSERVE_TEST_PREFIX="$T/other" > "$T/out"; ok "a server with its data somewhere else: nothing changes" "$([ -S "$T/other/system/tmp/mysql.sock" ] && size)" 1024

q "alter user root@localhost identified by 'x y'"; PW='x y'
look 5 2 > "$T/out"; ok "a login it does not have: nothing changes" "$(size)" 1024
printf 'x y' > "$T/home/config/db-root.pw"
look 5 2 > "$T/out"; ok "with the saved password: small" "$(size)" 256
ok "the user's settings file was not used" "$(q "show databases like 'from_settings'")" ""
exit $bad
