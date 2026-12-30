#!/usr/bin/env bash
# Cross toolchain for x86_64-unknown-linux-musl.
#
# Adapted from engyon/enprot ci/build-static/pre/musl-common.sh and
# ci/build-static/pre/wrappers.sh (BSD-2-Clause, Ribose Inc.).
#
# The vendored C dependency stack (Botan via botan-src, zlib, bzip2, librnp)
# needs a C/C++ compiler that targets musl. Instead of a musl-cross-make
# toolchain, use zig cc/c++ — clang-based, bundled musl and libc++, one
# pinned tarball for the build host. The wrappers below are named without
# the target so rnp-src's plain CC/CXX reads, its CMake builds, and Botan's
# configure.py all reach the same cross compiler; RNP_CMAKE_TOOLCHAIN tells
# CMake it is cross-compiling.
#
# cargo-zigbuild provides the Rust linker for the target; this script
# prepares the C side and exports the environment for the steps and cargo
# invocations that follow.

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
ZIG_VERSION="${ZIG_VERSION:-0.13.0}"
ZIG_TARGET="${ZIG_TARGET:-x86_64-linux-musl}"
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
chmod +x "$TOOLS/zig-cc" "$TOOLS/zig-cxx"

cat > "$TOOLS/toolchain.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR x86_64)
set(CMAKE_C_COMPILER "$TOOLS/zig-cc")
set(CMAKE_CXX_COMPILER "$TOOLS/zig-cxx")
set(CMAKE_C_LINKER_DEPFILE_SUPPORTED FALSE)
set(CMAKE_CXX_LINKER_DEPFILE_SUPPORTED FALSE)
EOF

echo "setup-musl: zig $(zig version) targeting $ZIG_TARGET"

# Sourceable environment for local development (CI uses $GITHUB_ENV below).
{
  echo "export CC=\"$TOOLS/zig-cc\""
  echo "export CXX=\"$TOOLS/zig-cxx\""
  echo "export AR=ar"
  echo "export PATH=\"$ZIG_DIR:\$PATH\""
  echo "export BOTAN_MUSL_TARGET=$ZIG_TARGET"
  echo "export BOTAN_CONFIGURE_CC=clang"
  echo "export BOTAN_CONFIGURE_CC_BIN=\"$TOOLS/zig-cxx\""
  echo "export BOTAN_CONFIGURE_AR_COMMAND=ar"
  echo "export RNP_CMAKE_TOOLCHAIN=\"$TOOLS/toolchain.cmake\""
} >> "$repo_root/target/ci-env.sh"

if [ -n "${GITHUB_ENV:-}" ]; then
  {
    echo "CC=$TOOLS/zig-cc"
    echo "CXX=$TOOLS/zig-cxx"
    echo "AR=ar"
    echo "BOTAN_MUSL_TARGET=$ZIG_TARGET"
    echo "BOTAN_CONFIGURE_CC=clang"
    echo "BOTAN_CONFIGURE_CC_BIN=$TOOLS/zig-cxx"
    echo "BOTAN_CONFIGURE_AR_COMMAND=ar"
    echo "RNP_CMAKE_TOOLCHAIN=$TOOLS/toolchain.cmake"
  } >> "$GITHUB_ENV"
fi
