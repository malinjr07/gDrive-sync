#!/usr/bin/env bash
# Runs every automated check and writes reports to ./test-reports (Linux/macOS).
# Usage: scripts/run-all-tests.sh            (all checks)
#        scripts/run-all-tests.sh --quick    (skip coverage and pedantic lint)
set -u
cd "$(dirname "$0")/.."
OUT=test-reports
rm -rf "$OUT" && mkdir -p "$OUT"
SUMMARY="$OUT/summary.md"
QUICK=0; [ "${1:-}" = "--quick" ] && QUICK=1

{
  echo "# Test report"
  echo
  echo "- Date: $(date -Iseconds)"
  echo "- OS: $(uname -srm)"
  echo "- rustc: $(rustc --version 2>&1)"
  echo "- cargo: $(cargo --version 2>&1)"
  echo "- node: $(node --version 2>&1)"
  echo
  echo "| Step | Check | Result | Log |"
  echo "|---|---|---|---|"
} > "$SUMMARY"

step() { # step <id> <name> <logfile> <command...>
  local id="$1" name="$2" log="$3"; shift 3
  echo "==> [$id] $name"
  if "$@" > "$OUT/$log" 2>&1; then r="PASS"; else r="FAIL (exit $?)"; fi
  echo "| $id | $name | $r | $log |" >> "$SUMMARY"
  echo "    $r"
}

have() { command -v "$1" >/dev/null 2>&1 || cargo "$1" --version >/dev/null 2>&1; }

step BUILD "build UI (needed by the Tauri crate)" 00-ui-build.txt npm run build
step QA-001 "rustfmt" 01-fmt.txt cargo fmt --all --check
step QA-002 "clippy (deny warnings)" 02-clippy.txt cargo clippy --workspace --all-targets --locked -- -D warnings
if cargo nextest --version >/dev/null 2>&1; then
  step TEST "Rust tests (nextest)" 03-rust-tests.txt cargo nextest run --workspace --locked --profile ci
  cp target/nextest/ci/junit.xml "$OUT/rust-junit.xml" 2>/dev/null || true
else
  step TEST "Rust tests (cargo test)" 03-rust-tests.txt cargo test --workspace --locked --no-fail-fast
fi
step SEC-001 "keychain test (ignored tests)" 04-rust-ignored.txt cargo test -p gds-drive --locked -- --ignored
if have audit; then step SEC-016 "cargo audit" 05-cargo-audit.txt cargo audit; else echo "| SEC-016 | cargo audit | SKIPPED (install cargo-audit) | - |" >> "$SUMMARY"; fi
if have deny; then step SEC-017 "cargo deny" 06-cargo-deny.txt cargo deny check; else echo "| SEC-017 | cargo deny | SKIPPED (install cargo-deny) | - |" >> "$SUMMARY"; fi
if [ $QUICK -eq 0 ]; then
  if have llvm-cov; then
    step QA-004 "coverage (core + drive)" 07-coverage.txt cargo llvm-cov --locked -p gds-core -p gds-drive --summary-only --fail-under-lines 80
  else echo "| QA-004 | coverage | SKIPPED (install cargo-llvm-cov) | - |" >> "$SUMMARY"; fi
  step QA-002b "clippy pedantic (advisory)" 11-clippy-pedantic.txt cargo clippy --workspace --all-targets --locked -- -W clippy::pedantic
fi
step UI "JavaScript tests" 08-js-tests.txt npm run test:report
step QA-003 "eslint" 09-eslint.txt npm run lint
step SEC-016b "npm audit (high+)" 10-npm-audit.txt npm audit --audit-level=high
if command -v gitleaks >/dev/null 2>&1; then step SEC-023 "gitleaks" 12-gitleaks.txt gitleaks detect --no-banner --source .; else echo "| SEC-023 | gitleaks | SKIPPED (optional) | - |" >> "$SUMMARY"; fi

echo
echo "Done. Summary: $SUMMARY"
cat "$SUMMARY"
