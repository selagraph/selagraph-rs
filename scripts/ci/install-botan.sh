#!/usr/bin/env bash
# Build a minimal static Botan 3 into $PREFIX for botan-sys's pkg-config probe.
#
# Adapted from engyon/enprot ci/install.sh (BSD-2-Clause, Ribose Inc.).
#
# The engine delegates cryptography to enprot, whose botan crate links
# Botan 3 (on Unix through pkg-config: the botan-3 pkg-config module), and
# whose vendored-rnp feature compiles librnp with its own Botan through
# rnp-src. This script builds the pkg-config Botan from the same pinned
# source prepare-botan-src.sh extracts, with the same minimal module list and
# --amalgamation, so the two static archives carry one Botan version and one
# symbol set; the linker resolves every Botan symbol from the first archive
# and ignores the other.
#
# The build is static on purpose: the release binaries then carry Botan and
# librnp themselves and need no runtime library path (only the platform C++
# runtime, which the vendored librnp also links).
#
# Inputs (environment):
#   PREFIX               install prefix; default <repo>/target/ci-stack
#   BOTAN_SRC_DIR        prepared Botan source; default <repo>/target/ci-botan-src
#   BOTAN_MUSL_TARGET    set by setup-musl.sh (e.g. x86_64-linux-musl) when
#                        cross-building with the zig wrappers
#   BOTAN_PREFIX_BYPASS  (unused)

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$here/../.." && pwd)"
PREFIX="${PREFIX:-$repo_root/target/ci-stack}"
SRC_DIR="${BOTAN_SRC_DIR:-$repo_root/target/ci-botan-src}"
BUILD_DIR="$repo_root/target/ci-botan-build"
MODULES="$(tr -d '\n\r' < "$here/botan-modules")"
MUSL_TARGET="${BOTAN_MUSL_TARGET:-}"

mkdir -p "$PREFIX"
PREFIX="$(cd "$PREFIX" && pwd)"

# Fingerprint the expected install so a restored cache (or a Swatinem target
# cache) carrying a different Botan version or module list is rebuilt rather
# than reused.
botan_id="$(cat "$SRC_DIR/.ci-botan-id" 2>/dev/null || true)"
stamp="$PREFIX/.ci-stack-stamp"
expected_stamp="$botan_id|$MUSL_TARGET|$MODULES"
installed=false
if [ -e "$PREFIX/lib/libbotan-3.a" ] && [ -e "$PREFIX/lib/pkgconfig/botan-3.pc" ] \
  && [ "$(cat "$stamp" 2>/dev/null || true)" = "$expected_stamp" ]; then
  installed=true
fi

if [ "$installed" = "false" ]; then
  if [ ! -f "$SRC_DIR/configure.py.botan-src" ]; then
    echo "install-botan: $SRC_DIR is not a prepared Botan source (run scripts/ci/prepare-botan-src.sh first)" >&2
    exit 1
  fi

  if [ "$(uname -s)" = "Linux" ]; then
    # Fail fast + retry: the runners' azure apt mirrors occasionally stall
    # silently (an earlier hang ate every ubuntu job's timeout). Point the
    # list at archive.ubuntu.com, which responds, and cap apt's timeouts.
    missing=()
    for tool in make cmake pkg-config python3 git; do
      command -v "$tool" >/dev/null 2>&1 || missing+=("$tool")
    done
    if [ -z "$MUSL_TARGET" ]; then
      command -v g++ >/dev/null 2>&1 || missing+=("g++")
    fi
    if [ "${#missing[@]}" -gt 0 ]; then
      sudo sed -i 's|azure.archive.ubuntu.com|archive.ubuntu.com|' \
        /etc/apt/sources.list.d/ubuntu.sources 2>/dev/null || true
      APT_NET="-o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 -o Acquire::Retries=5"
      sudo apt-get $APT_NET update
      sudo apt-get $APT_NET install -y --no-install-recommends "${missing[@]}"
    fi
  else
    # macOS: build Botan from source like Linux. `brew install botan` on the
    # macos-15-intel runner has no bottle, so brew builds it and pulls
    # build-dep python@3.15 — whose link step collides with the runner's
    # framework Python symlinks and aborts the job. Only pkg-config (for
    # botan-sys's probe) and cmake (rnp-src) are needed beyond the Xcode CLT.
    command -v pkg-config >/dev/null 2>&1 || brew install pkgconf
    command -v cmake >/dev/null 2>&1 || brew install cmake
  fi

  configure_args=(
    --prefix="$PREFIX"
    --with-build-dir="$BUILD_DIR"
    --build-targets=static
    --without-documentation
    --no-install-python-module
    --amalgamation
    --minimized-build
    --enable-modules="$MODULES"
    --cxxflags=-std=c++20
  )
  if [ -n "$MUSL_TARGET" ]; then
    # The zig wrappers in target/ci-tools are clang-based and cross-target
    # the musl triple; tell configure.py both so it does not probe the host.
    arch="${MUSL_TARGET%%-*}"
    configure_args+=(
      --os=linux
      --cpu="$arch"
      --cc=clang
      --cc-bin="${BOTAN_CONFIGURE_CC_BIN:?BOTAN_CONFIGURE_CC_BIN is not set (run setup-musl.sh)}"
      --ar-command="${BOTAN_CONFIGURE_AR_COMMAND:-ar}"
    )
  fi

  echo "install-botan: configuring Botan into $PREFIX"
  (
    cd "$SRC_DIR"
    rm -rf "$BUILD_DIR"
    python3 configure.py.botan-src "${configure_args[@]}"
  )

  if command -v nproc >/dev/null 2>&1; then
    nproc="$(nproc)"
  else
    nproc="$(sysctl -n hw.ncpu)"
  fi
  echo "install-botan: compiling with $nproc jobs"
  (
    cd "$SRC_DIR"
    make -f "$BUILD_DIR/Makefile" -j"$nproc" libs
  )

  # The botan-src crate bundles a repacked Botan source without
  # src/scripts/install.py (make install cannot run); stage the same
  # outputs the crate's build() copies: the static archive, the generated
  # public headers, and the pkg-config file configure.py wrote for $PREFIX.
  mkdir -p "$PREFIX/lib/pkgconfig" "$PREFIX/include/botan-3/botan"
  cp "$BUILD_DIR/libbotan-3.a" "$PREFIX/lib/libbotan-3.a"
  cp -R "$BUILD_DIR/build/include/public/botan/." "$PREFIX/include/botan-3/botan/"
  cp "$BUILD_DIR/build/botan-3.pc" "$PREFIX/lib/pkgconfig/botan-3.pc"
  printf '%s\n' "$expected_stamp" > "$stamp"
fi

if [ ! -f "$stamp" ]; then
  printf '%s\n' "$expected_stamp" > "$stamp"
fi

if [ ! -e "$PREFIX/lib/libbotan-3.a" ]; then
  echo "install-botan: libbotan-3.a missing from $PREFIX/lib" >&2
  exit 1
fi
if [ ! -e "$PREFIX/lib/pkgconfig/botan-3.pc" ]; then
  echo "install-botan: botan-3.pc missing from $PREFIX/lib/pkgconfig" >&2
  exit 1
fi

echo "install-botan: Botan 3 installed in $PREFIX"

# Sourceable environment for local development (CI uses $GITHUB_ENV below).
{
  echo "export PKG_CONFIG_PATH=\"$PREFIX/lib/pkgconfig\${PKG_CONFIG_PATH:+:\$PKG_CONFIG_PATH}\""
  echo "export LD_LIBRARY_PATH=\"$PREFIX/lib\${LD_LIBRARY_PATH:+:\$LD_LIBRARY_PATH}\""
  echo "export DYLD_LIBRARY_PATH=\"$PREFIX/lib\${DYLD_LIBRARY_PATH:+:\$DYLD_LIBRARY_PATH}\""
} >> "$repo_root/target/ci-env.sh"

if [ -n "${GITHUB_ENV:-}" ]; then
  {
    echo "PKG_CONFIG_PATH=$PREFIX/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
    echo "LD_LIBRARY_PATH=$PREFIX/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
    echo "DYLD_LIBRARY_PATH=$PREFIX/lib${DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}"
  } >> "$GITHUB_ENV"
fi

# Point the linker at the libstdc++ of the default C++ compiler. The
# vendored librnp build compiles Botan with that compiler (g++), but rustc's
# bundled rust-lld linker (the default on recent stable/beta
# x86_64-unknown-linux-gnu) does not search GCC's private library
# directories, so a libstdc++ reference from the C++ objects can go
# unresolved when the system runtime is older than the compiler headers.
# Adding the compiler's own libstdc++ directory keeps the linked runtime and
# the compiled objects consistent.
if [ "$(uname -s)" = "Linux" ] && [ -z "$MUSL_TARGET" ]; then
  stdcxx_path="$(g++ -print-file-name=libstdc++.so 2>/dev/null || true)"
  if [ -n "$stdcxx_path" ] && [ -e "$stdcxx_path" ]; then
    stdcxx_dir="$(cd "$(dirname "$stdcxx_path")" && pwd)"
    extra="-L native=$stdcxx_dir"
    rustflags="${RUSTFLAGS:-}"
    case " $rustflags " in
      *" $extra "*) ;;
      *)
        new_rustflags="$extra"
        if [ -n "$rustflags" ]; then
          new_rustflags="$rustflags $extra"
        fi
        export RUSTFLAGS="$new_rustflags"
        echo "export RUSTFLAGS=\"$new_rustflags\"" >> "$repo_root/target/ci-env.sh"
        if [ -n "${GITHUB_ENV:-}" ]; then
          echo "RUSTFLAGS=$new_rustflags" >> "$GITHUB_ENV"
        fi
        echo "install-botan: linking libstdc++ from $stdcxx_dir"
        ;;
    esac
  fi
fi
