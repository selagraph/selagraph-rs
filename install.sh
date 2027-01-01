#!/bin/sh
# Install the selagraph command line from its GitHub release (selagraph/selagraph-rs#154).
#
#   curl -fsSL https://raw.githubusercontent.com/selagraph/selagraph-rs/main/install.sh | sh
#   curl -fsSL .../install.sh | sh -s -- --version 0.0.19 --to /usr/local/bin
#
# The script downloads the release archive for the host platform, verifies its
# SHA-256 checksum against the release's `SHA256SUMS`, verifies the Sigstore
# keyless signature of `SHA256SUMS` with `cosign` when it is installed, and
# installs the `selagraph` binary.
#
# Supported platforms: x86_64 / aarch64 Linux (glibc or musl), macOS
# (x86_64, arm64) and x86_64 Windows (the zip archive, from Git Bash with
# unzip). The install directory defaults to `$HOME/.local/bin` (or
# `/usr/local/bin` when run as root).
#
# Options:
#   --version <v>      install the selagraph-cli-v<v> release (default: latest)
#   --to <dir>         install into <dir> (default: $HOME/.local/bin)
#   --base-url <url>   download from another release base URL
#   --no-verify-signature  skip the cosign signature check (the SHA-256
#                      checksum is always verified)
#   --print-asset      print the release asset name for the host and exit
#   --help             print this usage
#
# Environment: SELAGRAPH_VERSION, SELAGRAPH_INSTALL_DIR, SELAGRAPH_BASE_URL
# and SELAGRAPH_INSTALL_TARGET (override the detected target triple, for
# tests and cross-installs).

set -eu

REPO="selagraph/selagraph-rs"
DEFAULT_BASE_URL="https://github.com/${REPO}/releases/download"

VERSION="${SELAGRAPH_VERSION:-}"
INSTALL_DIR="${SELAGRAPH_INSTALL_DIR:-}"
BASE_URL="${SELAGRAPH_BASE_URL:-$DEFAULT_BASE_URL}"
VERIFY_SIGNATURE=1
PRINT_ASSET=0
TARGET_OVERRIDE="${SELAGRAPH_INSTALL_TARGET:-}"

usage() {
  sed -n '2,30p' "$0" 2>/dev/null || cat <<'EOF'
Install the selagraph command line from its GitHub release.
Usage: install.sh [--version <v>] [--to <dir>] [--base-url <url>] [--print-asset]
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      VERSION="${2:-}"
      shift 2
      ;;
    --version=*)
      VERSION="${1#--version=}"
      shift
      ;;
    --to)
      INSTALL_DIR="${2:-}"
      shift 2
      ;;
    --to=*)
      INSTALL_DIR="${1#--to=}"
      shift
      ;;
    --base-url)
      BASE_URL="${2:-}"
      shift 2
      ;;
    --base-url=*)
      BASE_URL="${1#--base-url=}"
      shift
      ;;
    --no-verify-signature)
      VERIFY_SIGNATURE=0
      shift
      ;;
    --print-asset)
      PRINT_ASSET=1
      shift
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      echo "install.sh: unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

detect_target() {
  if [ -n "$TARGET_OVERRIDE" ]; then
    echo "$TARGET_OVERRIDE"
    return
  fi
  os="$(uname -s)"
  arch="$(uname -m)"
  case "$os" in
    Darwin)
      case "$arch" in
        x86_64|amd64) echo "x86_64-apple-darwin" ;;
        arm64|aarch64) echo "aarch64-apple-darwin" ;;
        *) echo "install.sh: unsupported macOS architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    Linux)
      libc="${SELAGRAPH_INSTALL_LIBC:-gnu}"
      case "$libc" in
        musl) libc_suffix="musl" ;;
        *) libc_suffix="gnu" ;;
      esac
      case "$arch" in
        x86_64|amd64) echo "x86_64-unknown-linux-${libc_suffix}" ;;
        aarch64|arm64)
          if [ "$libc_suffix" = "musl" ]; then
            echo "install.sh: no aarch64-unknown-linux-musl release exists; use the gnu build" >&2
            exit 1
          fi
          echo "aarch64-unknown-linux-gnu"
          ;;
        *) echo "install.sh: unsupported Linux architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    MINGW*|MSYS*|CYGWIN*)
      case "$arch" in
        x86_64|amd64) echo "x86_64-pc-windows-msvc" ;;
        *) echo "install.sh: unsupported Windows architecture: $arch" >&2; exit 1 ;;
      esac
      ;;
    *)
      echo "install.sh: unsupported operating system: $os" >&2
      exit 1
      ;;
  esac
}

TARGET="$(detect_target)"
case "$TARGET" in
  *windows-msvc) ASSET="selagraph-${TARGET}.zip"; EXT="zip" ;;
  *) ASSET="selagraph-${TARGET}.tar.gz"; EXT="tar.gz" ;;
esac
if [ "$PRINT_ASSET" -eq 1 ]; then
  echo "$ASSET"
  exit 0
fi

download() {
  url="$1"
  out="$2"
  case "$url" in
    file://*)
      curl -fsSL "$url" -o "$out"
      ;;
    *)
      curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --retry-delay 2 "$url" -o "$out"
      ;;
  esac
}

if [ -z "$VERSION" ]; then
  echo "install.sh: resolving the latest selagraph-cli release" >&2
  releases="$(mktemp)"
  trap 'rm -f "$releases"' EXIT
  download "https://api.github.com/repos/${REPO}/releases?per_page=50" "$releases"
  VERSION="$(grep -o '"tag_name"[[:space:]]*:[[:space:]]*"selagraph-cli-v[^"]*"' "$releases" \
    | head -n 1 | sed 's/.*selagraph-cli-v//; s/"$//')"
  if [ -z "$VERSION" ]; then
    echo "install.sh: could not find a selagraph-cli release; pass --version" >&2
    exit 1
  fi
fi
VERSION="${VERSION#v}"
TAG="selagraph-cli-v${VERSION}"
BASE_URL="${BASE_URL%/}"

if [ -z "$INSTALL_DIR" ]; then
  if [ "$(id -u)" -eq 0 ]; then
    INSTALL_DIR="/usr/local/bin"
  else
    INSTALL_DIR="${HOME}/.local/bin"
  fi
fi

WORKDIR="$(mktemp -d)"
cleanup() { rm -rf "$WORKDIR"; }
trap cleanup EXIT INT TERM

echo "install.sh: downloading ${ASSET} from ${TAG}" >&2
download "${BASE_URL}/${TAG}/${ASSET}" "${WORKDIR}/${ASSET}"

checksum_tool=""
if command -v sha256sum >/dev/null 2>&1; then
  checksum_tool="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
  checksum_tool="shasum -a 256"
else
  echo "install.sh: neither sha256sum nor shasum is available; cannot verify the download" >&2
  exit 1
fi

echo "install.sh: verifying the SHA-256 checksum" >&2
download "${BASE_URL}/${TAG}/SHA256SUMS" "${WORKDIR}/SHA256SUMS"
expected="$(grep -E "[[:space:]]\\*?${ASSET}\$" "${WORKDIR}/SHA256SUMS" | head -n 1 | awk '{print $1}')"
if [ -z "$expected" ]; then
  echo "install.sh: ${ASSET} is not listed in SHA256SUMS" >&2
  exit 1
fi
actual="$($checksum_tool "${WORKDIR}/${ASSET}" | awk '{print $1}')"
if [ "$actual" != "$expected" ]; then
  echo "install.sh: checksum mismatch for ${ASSET}" >&2
  echo "  expected: ${expected}" >&2
  echo "  actual:   ${actual}" >&2
  exit 1
fi

if [ "$VERIFY_SIGNATURE" -eq 1 ]; then
  bundle="${WORKDIR}/SHA256SUMS.bundle"
  if download "${BASE_URL}/${TAG}/SHA256SUMS.bundle" "$bundle" 2>/dev/null; then
    if command -v cosign >/dev/null 2>&1; then
      echo "install.sh: verifying the Sigstore signature of SHA256SUMS" >&2
      cosign verify-blob \
        --bundle "$bundle" \
        --certificate-identity-regexp "^https://github.com/${REPO}/" \
        --certificate-oidc-issuer "https://token.actions.githubusercontent.com" \
        "${WORKDIR}/SHA256SUMS" >/dev/null
    else
      echo "install.sh: cosign is not installed; verified the checksum over HTTPS only (install cosign to verify the release signature)" >&2
    fi
  elif [ "${SELAGRAPH_REQUIRE_SIGNATURE:-0}" = "1" ]; then
    echo "install.sh: SHA256SUMS.bundle is missing and SELAGRAPH_REQUIRE_SIGNATURE=1" >&2
    exit 1
  else
    echo "install.sh: SHA256SUMS.bundle is not published for this release; skipping the signature check" >&2
  fi
fi

if [ "$EXT" = "zip" ]; then
  if ! command -v unzip >/dev/null 2>&1; then
    echo "install.sh: unzip is required for the Windows archive" >&2
    exit 1
  fi
  unzip -q "${WORKDIR}/${ASSET}" -d "${WORKDIR}/unpacked"
else
  mkdir -p "${WORKDIR}/unpacked"
  tar -xzf "${WORKDIR}/${ASSET}" -C "${WORKDIR}/unpacked"
fi
binary="$(find "${WORKDIR}/unpacked" -type f \( -name selagraph -o -name selagraph.exe \) | head -n 1)"
if [ -z "$binary" ]; then
  echo "install.sh: the archive does not contain a selagraph binary" >&2
  exit 1
fi

mkdir -p "$INSTALL_DIR"
cp "$binary" "${INSTALL_DIR}/selagraph"
chmod 0755 "${INSTALL_DIR}/selagraph"
echo "install.sh: installed ${INSTALL_DIR}/selagraph" >&2
"${INSTALL_DIR}/selagraph" --version 2>/dev/null || true
case ":${PATH}:" in
  *":${INSTALL_DIR}:"*) ;;
  *) echo "install.sh: ${INSTALL_DIR} is not on PATH; add it to use \`selagraph\`" >&2 ;;
esac
