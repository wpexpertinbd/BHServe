#!/bin/bash
# check-signed.sh <deb>: is <deb>.sig BiswasHost's release signature for exactly this file?
# The same check, by the same code, as `bhserve self-update`.
set -euo pipefail
cargo run -q --locked --manifest-path "$(cd "$(dirname "$0")/../.." && pwd)/Cargo.toml" -p bhserve-admin --example check_signed -- "$1"
