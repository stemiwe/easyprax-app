#!/bin/bash
# Run easyPrax 2 verification suites in one entry point (no ad-hoc env/PATH chains).
# Usage: client/scripts/verify.sh [all | rust | ui | smoke | smoke-core | meet | quick]
set -euo pipefail

PROJ=$(cd "$(dirname "$0")/../.." && pwd)
CLIENT=$PROJ/client
export PATH=$HOME/.cargo/bin:$HOME/.local/node/current/bin:$PATH

mode=${1:-all}

run_rust() {
  echo ">> cargo test --workspace"
  cargo test --manifest-path "$PROJ/Cargo.toml" --workspace -q
}

run_rust_quick() {
  echo ">> cargo test --workspace (skipping 1000-row stress test)"
  cargo test --manifest-path "$PROJ/Cargo.toml" --workspace -q -- --skip a_thousand_rows_in_one_go
}

run_ui() {
  echo ">> npm check + test + build"
  npm --prefix "$CLIENT" run -s check
  npm --prefix "$CLIENT" run -s test
  npm --prefix "$CLIENT" run -s build
}

run_smoke() {
  echo ">> npm smoke"
  npm --prefix "$CLIENT" run -s smoke
}

run_smoke_core() {
  echo ">> npm smoke:core"
  npm --prefix "$CLIENT" run -s smoke:core
}

run_meet() {
  echo ">> meet unittest"
  python3 -m unittest discover -s "$PROJ/meet" -p 'test_*.py'
}

case "$mode" in
  all)
    run_meet
    run_rust
    run_ui
    run_smoke
    run_smoke_core
    ;;
  quick)
    run_meet
    run_rust_quick
    run_ui
    ;;
  rust) run_rust ;;
  rust-quick) run_rust_quick ;;
  ui) run_ui ;;
  smoke) run_smoke ;;
  smoke-core) run_smoke_core ;;
  meet) run_meet ;;
  *) echo "usage: verify.sh [all|quick|rust|rust-quick|ui|smoke|smoke-core|meet]" >&2; exit 2 ;;
esac
echo ">> verify ($mode): OK"
