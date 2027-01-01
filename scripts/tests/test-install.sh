#!/usr/bin/env bash
# Tests of install.sh: platform asset mapping, checksum verification, the
# signature gate and installation from a local file:// release (fixture).
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="$repo_root/install.sh"
target="x86_64-unknown-linux-gnu"
asset="selagraph-${target}.tar.gz"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fixtures="$work/fixtures"
release_dir="$fixtures/selagraph-cli-v0.0.0-test"
mkdir -p "$release_dir"
payload="$work/payload"
mkdir -p "$payload"
cat > "$payload/selagraph" <<'EOF'
#!/bin/sh
echo "selagraph 0.0.0-test"
EOF
chmod +x "$payload/selagraph"
tar -czf "$release_dir/$asset" -C "$payload" selagraph
if command -v sha256sum >/dev/null 2>&1; then
  digest="$(sha256sum "$release_dir/$asset" | awk '{print $1}')"
else
  digest="$(shasum -a 256 "$release_dir/$asset" | awk '{print $1}')"
fi
printf '%s  %s\n' "$digest" "$asset" > "$release_dir/SHA256SUMS"

fail() {
  echo "test-install: FAIL: $*" >&2
  exit 1
}

# The platform mapping resolves the host target (or the explicit override).
mapped="$(SELAGRAPH_INSTALL_TARGET="$target" sh "$script" --print-asset)"
[ "$mapped" = "$asset" ] || fail "print-asset: $mapped != $asset"

# A clean install from the fixture release verifies the checksum and installs
# an executable binary.
dest="$work/bin"
SELAGRAPH_INSTALL_TARGET="$target" sh "$script" \
  --version 0.0.0-test --to "$dest" --base-url "file://$fixtures" \
  --no-verify-signature > "$work/out.txt" 2> "$work/err.txt" \
  || { cat "$work/err.txt" >&2; fail "clean install failed"; }
[ -x "$dest/selagraph" ] || fail "the binary was not installed executable"
grep -q 'selagraph 0.0.0-test' "$work/out.txt" || fail "the version output is missing"
grep -q 'verifying the SHA-256 checksum' "$work/err.txt" || fail "the checksum step is not reported"

# A tampered archive fails the checksum check.
printf 'tampered' >> "$release_dir/$asset"
if SELAGRAPH_INSTALL_TARGET="$target" sh "$script" \
  --version 0.0.0-test --to "$work/bad" --base-url "file://$fixtures" \
  --no-verify-signature > /dev/null 2> "$work/mismatch.txt"; then
  fail "a checksum mismatch was accepted"
fi
grep -q 'checksum mismatch' "$work/mismatch.txt" || fail "the mismatch is not reported"

# Restore the good archive; a missing signature bundle fails when signatures
# are required.
tar -czf "$release_dir/$asset" -C "$payload" selagraph
if command -v sha256sum >/dev/null 2>&1; then
  digest="$(sha256sum "$release_dir/$asset" | awk '{print $1}')"
else
  digest="$(shasum -a 256 "$release_dir/$asset" | awk '{print $1}')"
fi
printf '%s  %s\n' "$digest" "$asset" > "$release_dir/SHA256SUMS"
if SELAGRAPH_INSTALL_TARGET="$target" SELAGRAPH_REQUIRE_SIGNATURE=1 sh "$script" \
  --version 0.0.0-test --to "$work/nosig" --base-url "file://$fixtures" \
  > /dev/null 2> "$work/nosig.txt"; then
  # On a machine without cosign the missing bundle is only a warning unless
  # signatures are required; with the bundle absent it must fail.
  if ! grep -q 'SHA256SUMS.bundle is not published' "$work/nosig.txt"; then
    fail "unexpected result for a missing signature bundle"
  fi
  fail "a missing signature bundle was accepted with SELAGRAPH_REQUIRE_SIGNATURE=1"
fi
grep -q 'SHA256SUMS.bundle is missing' "$work/nosig.txt" || fail "the missing bundle is not reported"

# With cosign on PATH and a bundle present the signature is verified; a fake
# cosign records the invocation.
mkdir -p "$work/cosign-bin"
cat > "$work/cosign-bin/cosign" <<'EOF'
#!/bin/sh
printf '%s\n' "$@" > "$(dirname "$0")/cosign.args"
exit 0
EOF
chmod +x "$work/cosign-bin/cosign"
printf 'bundle' > "$release_dir/SHA256SUMS.bundle"
PATH="$work/cosign-bin:$PATH" SELAGRAPH_INSTALL_TARGET="$target" sh "$script" \
  --version 0.0.0-test --to "$work/signed" --base-url "file://$fixtures" \
  > /dev/null 2> "$work/signed.txt" \
  || { cat "$work/signed.txt" >&2; fail "a signed install failed"; }
grep -q 'verify-blob' "$work/cosign-bin/cosign.args" || fail "cosign verify-blob was not called"
grep -q 'verifying the Sigstore signature' "$work/signed.txt" || fail "the signature step is not reported"

echo "test-install: all install.sh checks passed"
