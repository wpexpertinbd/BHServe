#!/bin/bash
# All tests of the engine but compare.sh, side by side: each has its own folder and its own ports.
#   cargo build -p bhserve-core -p bhserve-admin && engine/tests/all.sh
cd "$(dirname "$0")/../.." || exit 1
export NEW="${NEW:-$PWD/target.noindex/debug/bhserve-engine}"
said="$(mktemp -d)" || exit 1; trap 'rm -rf "${said:?}"' EXIT
tests="compare-files careful programs servers downloads commands engine"
for t in $tests; do ( "engine/tests/$t.sh" > "$said/$t" 2>&1; echo $? > "$said/$t.code" ) & done
wait
bad=0
for t in $tests; do
  [ "$(cat "$said/$t.code")" = 0 ] || { bad=1; echo "::error::$t"; }
  echo "::group::$t: $(grep -c '^ok' "$said/$t") ok, $(grep -c '^FAIL' "$said/$t") failed"; cat "$said/$t"; echo "::endgroup::"
done
exit $bad
