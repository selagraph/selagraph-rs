#!/usr/bin/env bash
# Cross toolchain for x86_64-unknown-linux-musl.
#
# Adapted from engyon/enprot ci/build-static/pre/musl-common.sh and
# ci/build-static/pre/wrappers.sh (BSD-2-Clause, Ribose Inc.).
#
# The vendored C dependency stack (Botan via botan-src, zlib, bzip2, librnp)
# needs a C/C++ compiler that targets musl. Instead of a musl-cross-make
# toolchain, use zig cc/c++ — clang-based, bundled musl and libc++, one
# pinned tarball for the build host.
#
# rnp-src pulls its own build-dependencies (ureq, aws-lc-sys, ...) for the
# HOST, so a plain CC/CXX pointing at a musl compiler poisons those host
# builds: aws-lc-sys would hand the musl zig wrapper a host --target flag
# and fail. The ci-* wrappers therefore branch on $OUT_DIR, the same way
# enprot's cross wrappers do: a cargo target build scripts' OUT_DIR lives
# under target/<musl-triple>/ and gets zig; every other build (the host
# dependency tree, local use outside a build script) gets the host gcc/g++.
#
# cargo-zigbuild provides the Rust linker for the target; this script
# prepares the C side and exports the environment for the steps and cargo
# invocations that follow.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
ZIG_VERSION="${ZIG_VERSION:-0.13.0}"
ZIG_TARGET="${ZIG_TARGET:-x86_64-linux-musl}"
MUSL_TRIPLE="${MUSL_TRIPLE:-x86_64-unknown-linux-musl}"
TOOLS="$repo_root/target/ci-tools"
ZIG_DIR="${RUNNER_TEMP:-/tmp}/zig-linux-x86_64-$ZIG_VERSION"

mkdir -p "$TOOLS" "$repo_root/target/ci-zig-cache"

if ! command -v zig >/dev/null 2>&1; then
  if [ ! -x "$ZIG_DIR/zig" ]; then
    echo "setup-musl: downloading zig $ZIG_VERSION"
    curl -fsSL "https://ziglang.org/download/$ZIG_VERSION/zig-linux-x86_64-$ZIG_VERSION.tar.xz" \
      | tar -xJ -C "${RUNNER_TEMP:-/tmp}"
  fi
  export PATH="$ZIG_DIR:$PATH"
  if [ -n "${GITHUB_PATH:-}" ]; then
    echo "$ZIG_DIR" >> "$GITHUB_PATH"
  fi
fi

# Direct target compilers (used by install-botan.sh's own cross build, which
# runs outside any cargo build-script OUTPUT directory).
cat > "$TOOLS/zig-cc" <<EOF
#!/bin/sh
ZIG_GLOBAL_CACHE_DIR="$repo_root/target/ci-zig-cache"
export ZIG_GLOBAL_CACHE_DIR
exec zig cc -target $ZIG_TARGET "\$@"
EOF
cat > "$TOOLS/zig-cxx" <<EOF
#!/bin/sh
ZIG_GLOBAL_CACHE_DIR="$repo_root/target/ci-zig-cache"
export ZIG_GLOBAL_CACHE_DIR
exec zig c++ -target $ZIG_TARGET "\$@"
EOF

# OUT_DIR-branching wrappers exported as CC/CXX: target build scripts get
# zig, host builds get the host compiler.
cat > "$TOOLS/ci-cc" <<EOF
#!/bin/sh
case "\${OUT_DIR:-}" in
  */$MUSL_TRIPLE/*) exec "$TOOLS/zig-cc" "\$@" ;;
  *) exec gcc "\$@" ;;
esac
EOF
cat > "$TOOLS/ci-cxx" <<EOF
#!/bin/sh
case "\${OUT_DIR:-}" in
  */$MUSL_TRIPLE/*) exec "$TOOLS/zig-cxx" "\$@" ;;
  *) exec g++ "\$@" ;;
esac
EOF
chmod +x "$TOOLS/zig-cc" "$TOOLS/zig-cxx" "$TOOLS/ci-cc" "$TOOLS/ci-cxx"

cat > "$TOOLS/toolchain.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER "$TOOLS/ci-cc")
set(CMAKE_CXX_COMPILER "$TOOLS/ci-cxx")
set(CMAKE_C_LINKER_DEPFILE_SUPPORTED FALSE)
set(CMAKE_CXX_LINKER_DEPFILE_SUPPORTED FALSE)
EOF

echo "setup-musl: zig $(zig version) targeting $ZIG_TARGET"

# Sourceable environment for local development (CI uses $GITHUB_ENV below).
{
  echo "export CC=\"$TOOLS/ci-cc\""
  echo "export CXX=\"$TOOLS/ci-cxx\""
  echo "export AR=ar"
  echo "export PATH=\"$ZIG_DIR:\$PATH\""
  echo "export BOTAN_MUSL_TARGET=$ZIG_TARGET"
  echo "export BOTAN_CONFIGURE_CC=clang"
  echo "export BOTAN_CONFIGURE_CC_BIN=\"$TOOLS/ci-cxx\""
  echo "export BOTAN_CONFIGURE_AR_COMMAND=ar"
  echo "export RNP_CMAKE_TOOLCHAIN=\"$TOOLS/toolchain.cmake\""
  echo "export PKG_CONFIG_ALLOW_CROSS=1"
} >> "$repo_root/target/ci-env.sh"

if [ -n "${GITHUB_ENV:-}" ]; then
  {
    echo "CC=$TOOLS/ci-cc"
    echo "CXX=$TOOLS/ci-cxx"
    echo "AR=ar"
    echo "BOTAN_MUSL_TARGET=$ZIG_TARGET"
    echo "BOTAN_CONFIGURE_CC=clang"
    echo "BOTAN_CONFIGURE_CC_BIN=$TOOLS/ci-cxx"
    echo "BOTAN_CONFIGURE_AR_COMMAND=ar"
    echo "RNP_CMAKE_TOOLCHAIN=$TOOLS/toolchain.cmake"
    # botan-sys probes the cross-built botan-3.pc with pkg-config; the
    # pkg-config crate refuses a cross lookup unless this is set.
    echo "PKG_CONFIG_ALLOW_CROSS=1"
  } >> "$GITHUB_ENV"
fi
