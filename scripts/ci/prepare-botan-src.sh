#!/usr/bin/env bash
# Prepare the Botan source tree that the vendored librnp build compiles.
#
# Adapted from engyon/enprot ci/build-librnp.sh and ci/botan-modules
# (BSD-2-Clause, Ribose Inc.).
#
# rnp-src (enprot's vendored-rnp dependency) builds librnp from source and
# compiles Botan with it through the botan-src crate. botan-src forwards only
# the options listed in its configure() helper to the environment
# (BOTAN_CONFIGURE_*), and it does not forward --minimized-build: without it
# every auto-loaded Botan module is compiled, and that full build dominates a
# cold compile (tens of minutes on a hosted runner).
#
# This script unpacks the very same Botan tarball the botan-src crate bundles
# into a stable workspace path (target/ci-botan-src) and wraps configure.py
# so that --minimized-build and the module list in scripts/ci/botan-modules
# apply to every Botan the vendored build compiles. BOTAN_SRC_DIR then points
# botan-src at the prepared tree. Combined with BOTAN_CONFIGURE_AMALGAMATION=1
# a cold Botan build drops to a couple of minutes.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
modules="$(tr -d '\n\r' < "$here/botan-modules")"
src_dir="$repo_root/target/ci-botan-src"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"

# The crate source (with its bundled Botan tarball) must be in the cargo
# cache. cargo fetch downloads dependency sources without compiling.
(cd "$repo_root" && cargo fetch --locked --quiet)

# Pick the botan-src version Cargo.lock pins (rnp-src requires an exact
# botan-src version; another cached botan-src crate must not be selected).
botan_src_version="$(awk '/^name = "botan-src"$/{getline; gsub(/[" ]/, "", $3); print $3; exit}' "$repo_root/Cargo.lock")"
if [ -z "$botan_src_version" ]; then
  echo "prepare-botan-src: Cargo.lock pins no botan-src package" >&2
  exit 1
fi
crate="$(ls -1 "$cargo_home"/registry/cache/*/"botan-src-$botan_src_version.crate" 2>/dev/null | head -n 1 || true)"
if [ -z "$crate" ]; then
  echo "prepare-botan-src: no botan-src-$botan_src_version crate in $cargo_home/registry/cache" >&2
  exit 1
fi

tmp="$(mktemp -d "${RUNNER_TEMP:-/tmp}/botan-src.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT

# Expand the crate archive to reach vendor/Botan-X.Y.Z.tar.xz, then expand
# the pinned Botan source.
tar -xzf "$crate" -C "$tmp"
vendor_xz="$(find "$tmp" -name 'Botan-*.tar.xz' -type f | head -n 1)"
if [ -z "$vendor_xz" ]; then
  echo "prepare-botan-src: $crate carries no vendor/Botan-*.tar.xz" >&2
  exit 1
fi
tar -xJf "$vendor_xz" -C "$tmp"
configure_py="$(find "$tmp" -name configure.py -type f | head -n 1)"
if [ -z "$configure_py" ]; then
  echo "prepare-botan-src: the Botan tarball carries no configure.py" >&2
  exit 1
fi
botan_top="$(dirname "$configure_py")"

rm -rf "$src_dir"
mkdir -p "$(dirname "$src_dir")"
mv "$botan_top" "$src_dir"
# The repacked tarball carries no release.toml; record the crate version the
# source came from so later steps can fingerprint the install.
printf '%s\n' "$botan_src_version" > "$src_dir/.ci-botan-id"

mv "$src_dir/configure.py" "$src_dir/configure.py.botan-src"
cat > "$src_dir/configure.py" <<'PY'
#!/usr/bin/env python3
"""configure.py wrapper: minimized Botan build with the CI module list.

botan-src does not forward --minimized-build (see scripts/ci/prepare-botan-src.sh).
Append it here, and the module list from BOTAN_CONFIGURE_ENABLE_MODULES when
botan-src did not already pass one.
"""
import os
import subprocess
import sys

here = os.path.dirname(os.path.abspath(__file__))
args = sys.argv[1:]
if "--minimized-build" not in args:
    args.append("--minimized-build")
modules = os.environ.get("BOTAN_CONFIGURE_ENABLE_MODULES", "")
if modules and not any(arg.startswith("--enable-modules") for arg in args):
    args.append("--enable-modules=" + modules)
sys.exit(subprocess.call([sys.executable, os.path.join(here, "configure.py.botan-src")] + args))
PY
chmod +x "$src_dir/configure.py"

echo "prepare-botan-src: minimal Botan source ready at $src_dir"
echo "prepare-botan-src: modules: $modules"

# Sourceable environment for local development (CI uses $GITHUB_ENV below).
{
  echo "export BOTAN_SRC_DIR=\"$src_dir\""
  echo "export BOTAN_CONFIGURE_AMALGAMATION=1"
  echo "export BOTAN_CONFIGURE_ENABLE_MODULES=\"$modules\""
} > "$repo_root/target/ci-env.sh"

if [ -n "${GITHUB_ENV:-}" ]; then
  {
    echo "BOTAN_SRC_DIR=$src_dir"
    echo "BOTAN_CONFIGURE_AMALGAMATION=1"
    echo "BOTAN_CONFIGURE_ENABLE_MODULES=$modules"
  } >> "$GITHUB_ENV"
fi
