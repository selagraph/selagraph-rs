#!/usr/bin/env bash
# Tests of action-check/check.sh: engine path handling, SARIF output and exit
# code propagation, against a fake engine that emits a SARIF document.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$repo_root/action-check/check.sh"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

cat > "$work/fake-selagraph" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "$1" != "check" ] || [ "$2" != "--format" ] || [ "$3" != "sarif" ]; then
  echo "fake selagraph: unexpected arguments: $*" >&2
  exit 2
fi
shift 3
failed=0
for file in "$@"; do
  case "$file" in
    *broken*) failed=1 ;;
  esac
done
if [ "$failed" -eq 1 ]; then
  cat <<'JSON'
{"$schema":"https://json.schemastore.org/sarif-2.1.0.json","version":"2.1.0","runs":[{"tool":{"driver":{"name":"selagraph","version":"0.0.0-test"}},"results":[{"ruleId":"SG-Lex-001","level":"error","message":{"text":"broken document"}}]}]}
JSON
  exit 1
fi
printf '{"$schema":"https://json.schemastore.org/sarif-2.1.0.json","version":"2.1.0","runs":[{"tool":{"driver":{"name":"selagraph","version":"0.0.0-test"}},"results":[]}]}\n'
EOF
chmod +x "$work/fake-selagraph"

mkdir -p "$work/docs"
printf '~~ Scope\ntype: iso-standard.section.scope\n' > "$work/docs/clean.sel"
printf '{\ntype: note\n' > "$work/docs/broken.sel"

fail() {
  echo "test-action-check: FAIL: $*" >&2
  exit 1
}

# A clean document: exit 0 and an empty SARIF result set.
out="$work/github-output-clean"
: > "$out"
GITHUB_OUTPUT="$out" INPUT_FILES="$work/docs/clean.sel" \
  INPUT_ENGINE_PATH="$work/fake-selagraph" INPUT_SARIF_FILE="$work/clean.sarif" \
  bash "$script" || fail "a clean check exited non-zero"
grep -q "^sarif=$work/clean.sarif$" "$out" || fail "the sarif output is not reported"
grep -q '^exit=0$' "$out" || fail "the clean exit code is not reported"
python3 - "$work/clean.sarif" <<'PY'
import json, sys
data = json.load(open(sys.argv[1]))
assert data["version"] == "2.1.0"
assert data["runs"][0]["results"] == []
PY

# A document with diagnostics: exit 1, the SARIF result carries the rule.
out="$work/github-output-broken"
: > "$out"
set +e
GITHUB_OUTPUT="$out" INPUT_FILES="$work/docs/broken.sel" \
  INPUT_ENGINE_PATH="$work/fake-selagraph" INPUT_SARIF_FILE="$work/broken.sarif" \
  bash "$script"
status=$?
set -e
[ "$status" -eq 1 ] || fail "a failing check exited $status, expected 1"
grep -q '^exit=1$' "$out" || fail "the failing exit code is not reported"
grep -q '^sarif=' "$out" || fail "the failing sarif path is not reported"
python3 - "$work/broken.sarif" <<'PY'
import json, sys
data = json.load(open(sys.argv[1]))
results = data["runs"][0]["results"]
assert results and results[0]["ruleId"] == "SG-Lex-001", results
PY

# A missing engine path is diagnosed before running.
set +e
INPUT_ENGINE_PATH="$work/does-not-exist" INPUT_FILES="$work/docs/clean.sel" \
  INPUT_SARIF_FILE="$work/missing.sarif" bash "$script" > /dev/null 2> "$work/missing.txt"
status=$?
set -e
[ "$status" -eq 2 ] || fail "a missing engine path exited $status, expected 2"
grep -q 'engine-path is not executable' "$work/missing.txt" || fail "the missing engine is not reported"

# Installing from a fixture release through INPUT_BASE_URL/INPUT_INSTALL_TARGET.
fixtures="$work/fixtures"
release_dir="$fixtures/selagraph-cli-v0.0.0-test"
mkdir -p "$release_dir"
payload="$work/payload"
mkdir -p "$payload"
cp "$work/fake-selagraph" "$payload/selagraph"
tar -czf "$release_dir/selagraph-x86_64-unknown-linux-gnu.tar.gz" -C "$payload" selagraph
if command -v sha256sum >/dev/null 2>&1; then
  digest="$(sha256sum "$release_dir/selagraph-x86_64-unknown-linux-gnu.tar.gz" | awk '{print $1}')"
else
  digest="$(shasum -a 256 "$release_dir/selagraph-x86_64-unknown-linux-gnu.tar.gz" | awk '{print $1}')"
fi
printf '%s  %s\n' "$digest" 'selagraph-x86_64-unknown-linux-gnu.tar.gz' > "$release_dir/SHA256SUMS"
out="$work/github-output-install"
: > "$out"
GITHUB_OUTPUT="$out" INPUT_FILES="$work/docs/clean.sel" INPUT_VERSION="0.0.0-test" \
  INPUT_INSTALL_TARGET="x86_64-unknown-linux-gnu" INPUT_BASE_URL="file://$fixtures" \
  INPUT_SARIF_FILE="$work/installed.sarif" bash "$script" \
  || fail "an install-from-release check failed"
grep -q '^exit=0$' "$out" || fail "the installed check did not exit 0"
[ -s "$work/installed.sarif" ] || fail "the installed check wrote no SARIF"

echo "test-action-check: all action-check checks passed"
