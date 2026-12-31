# For compare-files.sh and compare.sh: the last engine that was a shell script, taken from git (or from the folder
# OLD_ENGINE): the one of 2.7.0 on macOS and of 2.6.0 on Linux, where 2.7 did not have one any more.
#   old FUNCTION WORDS...    one of its functions, with stand-ins for databases, servers and tools (stand-ins.sh)
mkdir -p "$T/script"
[ "$(uname)" = Darwin ] && OLD_COMMIT=087f80d || OLD_COMMIT=7265804
for f in bhserve platform-linux.sh adminer-login.php; do
  if [ -n "${OLD_ENGINE:-}" ]; then cat "$OLD_ENGINE/$f"; else git -C "$ROOT" show "$OLD_COMMIT:engine/$f"; fi > "$T/script/$f" || { echo "SKIP  no old engine to compare with: neither $OLD_COMMIT in git nor OLD_ENGINE"; exit 0; }
done
sed '/^case "${1:-doctor}" in$/,$d' "$T/script/bhserve" > "$T/script/lib.sh"
old() { ENGINE_LIB="$T/script/lib.sh" /bin/bash "$ROOT/engine/tests/stand-ins.sh" "$@" </dev/null 2>&1; }
