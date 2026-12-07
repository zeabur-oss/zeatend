#!/usr/bin/env bash
# The short checks: each needs about a minute to set up a runner and its dev shell but much less
# to run. `lint.sh` runs both groups one after another; CI runs them side by side. The cargo group
# stays in one process because its steps share the target/ lock.
set -euo pipefail
cd "$(dirname "$0")/../.."
source scripts/lib.sh

# The format checks; the pre-commit hook (scripts/hooks/pre-commit) runs them too.
fmt() {
  cargo fmt --all --check
  nixfmt --check flake.nix
}

static() {
  fmt
  shellcheck scripts/*.sh scripts/ci/*.sh scripts/hooks/pre-commit
  jactionlint
}

cargo_checks() {
  cargo lint
  RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --locked
  cargo deny --locked check
  bun install --frozen-lockfile
  node_modules/.bin/zeabur-oss-levels
}

case "${1:-all}" in
  fmt) fmt ;;
  static) static ;;
  cargo) cargo_checks ;;
  all) static; cargo_checks ;;
  *) echo "usage: lint.sh [fmt|static|cargo]" >&2; exit 2 ;;
esac
