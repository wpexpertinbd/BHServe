#!/bin/bash
# check-signed.sh <deb>: is <deb>.sig BiswasHost's release signature for exactly this file?
# The same check, by the same code, as `bhserve self-update`.
set -euo pipefail
deb="$1"; P="$(cd "$(dirname "$0")/../.." && pwd)/engine/platform-linux.sh"
eval "$(sed -n "/^BHS_RELEASE_KEY=/p; /^bhs_signed(){/,/^}/p" "$P")"
if bhs_signed "$deb" "$(basename "$deb")" "$deb.sig"; then echo "signed: $(basename "$deb")"; else echo "NOT signed: $(basename "$deb")" >&2; exit 1; fi
