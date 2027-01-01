#!/usr/bin/env bash
# Run `selagraph check --format sarif` for the selagraph/action-check
# composite action and write the SARIF report for upload.
#
# Inputs (environment, set by action.yml):
#   INPUT_FILES          paths to check (space-separated file or directory names)
#   INPUT_VERSION        selagraph-cli release version to install (empty: the
#                        preinstalled `selagraph`, else the latest release)
#   INPUT_ENGINE_PATH    path to a selagraph binary (skips installation)
#   INPUT_SARIF_FILE     SARIF output path (default selagraph.sarif)
#   INPUT_BASE_URL       release base URL (tests/mirrors)
#
# Outputs written to $GITHUB_OUTPUT: `sarif=<path>` and `exit=<code>`.
set -euo pipefail

files="${INPUT_FILES:-.}"
version="${INPUT_VERSION:-}"
engine_path="${INPUT_ENGINE_PATH:-}"
sarif="${INPUT_SARIF_FILE:-selagraph.sarif}"
base_url="${INPUT_BASE_URL:-https://github.com/selagraph/selagraph-rs/releases/download}"

case "$sarif" in
  /*) ;;
  *) sarif="$(pwd)/${sarif}" ;;
esac
mkdir -p "$(dirname "$sarif")"

cleanup_dir=""
# shellcheck disable=SC2329
cleanup() {
  if [ -n "$cleanup_dir" ]; then
    rm -rf "$cleanup_dir"
  fi
}
trap cleanup EXIT

download_to() {
  url="$1"
  out="$2"
  case "$url" in
    file://*) curl -fsSL "$url" -o "$out" ;;
    *) curl -fsSL --proto '=https' --tlsv1.2 --retry 3 --retry-delay 2 "$url" -o "$out" ;;
  esac
}

install_engine() {
  target_override="${INPUT_INSTALL_TARGET:-}"
  if [ -n "$target_override" ]; then
    target="$target_override"
  else
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os" in
      Linux)
        case "$arch" in
          x86_64|amd64) target="x86_64-unknown-linux-gnu" ;;
          aarch64|arm64) target="aarch64-unknown-linux-gnu" ;;
          *) echo "action-check: unsupported Linux architecture: $arch" >&2; return 1 ;;
        esac
        ;;
      Darwin)
        case "$arch" in
          x86_64|amd64) target="x86_64-apple-darwin" ;;
          arm64|aarch64) target="aarch64-apple-darwin" ;;
          *) echo "action-check: unsupported macOS architecture: $arch" >&2; return 1 ;;
        esac
        ;;
      *) echo "action-check: unsupported operating system: $os" >&2; return 1 ;;
    esac
  fi
  if [ -z "$version" ]; then
    releases="$(mktemp)"
    download_to "https://api.github.com/repos/selagraph/selagraph-rs/releases?per_page=50" "$releases"
    version="$(grep -o '"tag_name"[[:space:]]*:[[:space:]]*"selagraph-cli-v[^"]*"' "$releases" \
      | head -n 1 | sed 's/.*selagraph-cli-v//; s/"$//')"
    rm -f "$releases"
    if [ -z "$version" ]; then
      echo "action-check: could not find a selagraph-cli release; set the version input" >&2
      return 1
    fi
  fi
  version="${version#v}"
  tag="selagraph-cli-v${version}"
  asset="selagraph-${target}.tar.gz"
  cleanup_dir="$(mktemp -d)"
  download_to "${base_url%/}/${tag}/${asset}" "${cleanup_dir}/${asset}"
  download_to "${base_url%/}/${tag}/SHA256SUMS" "${cleanup_dir}/SHA256SUMS"
  expected="$(grep -E "[[:space:]]\\*?${asset}\$" "${cleanup_dir}/SHA256SUMS" | head -n 1 | awk '{print $1}')"
  if [ -z "$expected" ]; then
    echo "action-check: ${asset} is not listed in SHA256SUMS" >&2
    return 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "${cleanup_dir}/${asset}" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "${cleanup_dir}/${asset}" | awk '{print $1}')"
  else
    echo "action-check: neither sha256sum nor shasum is available" >&2
    return 1
  fi
  if [ "$actual" != "$expected" ]; then
    echo "action-check: checksum mismatch for ${asset}" >&2
    return 1
  fi
  mkdir -p "${cleanup_dir}/unpacked"
  tar -xzf "${cleanup_dir}/${asset}" -C "${cleanup_dir}/unpacked"
  engine="$(find "${cleanup_dir}/unpacked" -type f -name selagraph | head -n 1)"
  chmod 0755 "$engine"
  echo "$engine"
}

echo "action-check: files: ${files}" >&2
if [ -n "$engine_path" ]; then
  if [ ! -x "$engine_path" ] && ! command -v "$engine_path" >/dev/null 2>&1; then
    echo "action-check: engine-path is not executable: ${engine_path}" >&2
    exit 2
  fi
  engine="$engine_path"
elif [ -z "$version" ] && command -v selagraph >/dev/null 2>&1; then
  engine="selagraph"
else
  engine="$(install_engine)"
  echo "action-check: installed selagraph ${version} at ${engine}" >&2
fi

set +e
# Word splitting of `files` is intentional: the input is a space-separated
# list of files and directories.
# shellcheck disable=SC2086
"$engine" check --format sarif $files > "$sarif"
code=$?
set -e

echo "action-check: sarif: ${sarif}" >&2
if [ -n "${GITHUB_OUTPUT:-}" ]; then
  {
    echo "sarif=${sarif}"
    echo "exit=${code}"
  } >> "$GITHUB_OUTPUT"
fi
exit "$code"
