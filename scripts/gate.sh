#!/usr/bin/env bash
# Run every repository verification, cheapest first, stopping at the first
# failure and naming the step that failed. Run from the repository root:
#   nix develop -c bash scripts/gate.sh
set -euo pipefail
cd "$(dirname "$(dirname "$(readlink -f "$0")")")" || exit 1

run_step() {
  local label=$1
  shift
  printf '\n==> gate: %s\n' "$label"
  if ! "$@"; then
    printf '\ngate: FAILED at step: %s\n' "$label" >&2
    exit 1
  fi
}

run_step "file sizes" bash scripts/check-file-sizes.sh .
run_step "rust formatting" cargo fmt --all -- --check
run_step "nix formatting" nixfmt --check flake.nix
run_step "clippy" cargo clippy --workspace --all-targets --features integration-tests -- -D warnings
run_step "unit tests" cargo test -p apply4k

printf '\ngate: all steps passed\n'
