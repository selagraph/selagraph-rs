# Install the static MSVC native stack enprot links on Windows:
# Botan 3 (static, /MT) + bzip2 + zlib + json-c + librnp, all into $Env:PREFIX.
#
# Adapted from engyon/enprot ci/install.ps1 (BSD-2-Clause, Ribose Inc.).
# enprot's vendored-rnp feature (rnp-src) is an MSYS2-gcc build and not ready
# on MSVC; on Windows enprot links the prebuilt static librnp from this
# stack instead (RNP_INCLUDE_DIR / RNP_LIB_DIR), and its botan crate links
# the static botan-3.lib through botan-sys's `static` feature.
#
# Environment:
#   PREFIX         install prefix; default <repo>/target/ci-stack (forward slashes)
#   BOTAN_VERSION  Botan release to build; default 3.7.0
#
# The epilogue preserves any RUSTFLAGS already in the environment (CI sets
# -D warnings) and appends -L native=$PREFIX/lib, which botan-sys's static
# link probe needs.

$ErrorActionPreference = "Stop"
$REPO_ROOT = $PWD

# Export one variable for the rest of the CI job ($GITHUB_ENV), and record it
# in target/ci-env.ps1 for local development (` . .\target\ci-env.ps1`).
function Set-StackEnv([string]$Name, [string]$Value) {
    Set-Item -Path "Env:$Name" -Value $Value
    if ($Env:GITHUB_ENV) {
        echo "$Name=$Value" | Out-File -Append -Encoding ascii $Env:GITHUB_ENV
    }
    "`$Env:$Name = '$Value'" | Out-File -Append -Encoding ascii (Join-Path $REPO_ROOT 'target/ci-env.ps1')
}

$BOTAN_MODULES = "$((Get-Content (Join-Path $PSScriptRoot 'botan-modules')) -join ',')"
if (-not $Env:BOTAN_VERSION) {
    $Env:BOTAN_VERSION = "3.7.0"
}

# setup msvc compiler environment
$vswhere = "${Env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vspath = & "$vswhere" -latest -property installationPath
Import-Module "$vspath\Common7\Tools\Microsoft.VisualStudio.DevShell.dll"
Enter-VsDevShell -VsInstallPath "$vspath" -DevCmdArguments '-arch=x64 -no_logo' -SkipAutomaticLocation

if (-not $Env:PREFIX) {
    $Env:PREFIX = (Join-Path $PWD 'target/ci-stack').Replace('\', '/')
}
$WORKDIR = (Join-Path $PWD 'target/ci-stack-build').Replace('\', '/')
$Env:Path = "$Env:PREFIX/lib;$Env:Path"

# Cached-install skip: when the workflow restores a warm target/ci-stack
# cache (actions/cache, keyed on this script + botan-modules + BOTAN_VERSION),
# the entire C stack below is already in place — skip ~30 min of builds. The
# epilogue (RNP_* / RUSTFLAGS exports, sanity checks) still runs
# unconditionally. The stamp catches a stale directory restored by another
# cache (Swatinem's target cache) carrying a different version or module set.
$STAMP = Join-Path $Env:PREFIX ".ci-stack-stamp"
$EXPECTED_STAMP = "$($Env:BOTAN_VERSION)|$BOTAN_MODULES"
$stampOk = (Test-Path $STAMP) -and ((Get-Content -Raw -Path $STAMP).Trim() -eq $EXPECTED_STAMP)
$stackCacheHit = (Test-Path (Join-Path $Env:PREFIX "lib/botan-3.lib")) -and `
                 (Test-Path (Join-Path $Env:PREFIX "lib/rnp.lib")) -and $stampOk
if (-not $stackCacheHit) {

  # Start from a clean staging tree: the Swatinem target cache may have
  # restored a half-built target/ci-stack-build from an earlier failed run
  # (its cache-on-failure save), and git clone refuses a non-empty directory.
  if (Test-Path -LiteralPath $WORKDIR) { Remove-Item -Recurse -Force -LiteralPath $WORKDIR }
  New-Item -ItemType Directory -Force -Path $WORKDIR | Out-Null
  Set-Location -LiteralPath $WORKDIR

  # -------------------- 0. BZip2 (librnp find_package REQUIRED) --------------------
  # librnp's src/lib/CMakeLists.txt calls find_package(BZip2 REQUIRED)
  # unconditionally — even with ENABLE_BZIP2=OFF. Chocolatey's bzip2
  # only ships the exe + DLL, not a .lib. Build from source instead.
  $bzip2Ver = "1.0.8"
  & curl -fsSL "https://github.com/libarchive/bzip2/archive/refs/tags/bzip2-$bzip2Ver.tar.gz" -o bzip2.tar.gz
  if ($LASTEXITCODE -ne 0) { throw "bzip2 download failed" }
  tar -xzf bzip2.tar.gz
  if ($LASTEXITCODE -ne 0) { throw "bzip2 extract failed" }
  $bzip2Dir = Get-ChildItem -Directory -Filter "bzip2-*" | Select-Object -First 1
  Push-Location -LiteralPath $bzip2Dir.FullName
  # bzip2's Makefile is Unix-oriented. For MSVC we compile the single
  # source file that produces the library.
  & cl /O2 /MT /c blocksort.c huffman.c crctable.c randtable.c compress.c decompress.c bzlib.c
  if ($LASTEXITCODE -ne 0) { throw "bzip2 compile failed" }
  & lib /OUT:bzip2.lib blocksort.obj huffman.obj crctable.obj randtable.obj compress.obj decompress.obj bzlib.obj
  if ($LASTEXITCODE -ne 0) { throw "bzip2 archive failed" }
  New-Item -ItemType Directory -Force -Path "$Env:PREFIX/include" | Out-Null
  New-Item -ItemType Directory -Force -Path "$Env:PREFIX/lib" | Out-Null
  Copy-Item bzlib.h "$Env:PREFIX/include/"
  Copy-Item bzip2.lib "$Env:PREFIX/lib/"
  $Env:BZIP2_INCLUDE_DIR = "$Env:PREFIX/include"
  $Env:BZIP2_LIBRARY = "$Env:PREFIX/lib/bzip2.lib"
  Pop-Location

  # -------------------- 0b. ZLIB (librnp find_package REQUIRED) --------------------
  $zlibVer = "1.3.1"
  & curl -fsSL "https://github.com/madler/zlib/releases/download/v$zlibVer/zlib-$zlibVer.tar.gz" -o zlib.tar.gz
  if ($LASTEXITCODE -ne 0) { throw "zlib download failed" }
  tar -xzf zlib.tar.gz
  if ($LASTEXITCODE -ne 0) { throw "zlib extract failed" }
  $zlibDir = Get-ChildItem -Directory -Filter "zlib-*" | Select-Object -First 1
  Push-Location -LiteralPath $zlibDir.FullName
  # zlib has a CMake build — use it for MSVC compatibility. STATIC
  # build: CMake's default is BUILD_SHARED_LIBS=ON which produces
  # zlib1.dll + zlib.lib (import lib). The resulting binary would
  # fail at runtime with STATUS_DLL_NOT_FOUND. Force static so the
  # code is embedded in the final binary.
  # zlib's CMake names the static target `zlibstatic` -> output
  # `zlibstatic.lib`. Rename to `zlib.lib` after install so both
  # rnp's find_package(ZLIB) and enprot's `static=zlib` link
  # directive resolve to the same file.
  New-Item -ItemType Directory -Force -Path build | Out-Null
  Push-Location build
  & cmake .. `
      -DCMAKE_INSTALL_PREFIX="$Env:PREFIX" `
      -DCMAKE_BUILD_TYPE=Release `
      -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded `
      -DBUILD_SHARED_LIBS=OFF
  if ($LASTEXITCODE -ne 0) { throw "zlib cmake configure failed" }
  & cmake --build . --config Release --parallel $Env:NUMBER_OF_PROCESSORS
  if ($LASTEXITCODE -ne 0) { throw "zlib cmake build failed" }
  & cmake --install . --config Release
  if ($LASTEXITCODE -ne 0) { throw "zlib cmake install failed" }
  Pop-Location
  Pop-Location
  $staticZlib = Join-Path $Env:PREFIX "lib/zlibstatic.lib"
  $targetZlib = Join-Path $Env:PREFIX "lib/zlib.lib"
  if (Test-Path $staticZlib) {
      Copy-Item $staticZlib $targetZlib -Force
  }
  $Env:ZLIB_ROOT = "$Env:PREFIX"

  # -------------------- 1. Botan (static, MT runtime) --------------------
  & git clone --depth 1 --branch "$Env:BOTAN_VERSION" https://github.com/randombit/botan
  if ($LASTEXITCODE -ne 0) { throw "botan clone failed" }
  Push-Location -LiteralPath botan
  & python .\configure.py --prefix="$Env:PREFIX" --without-documentation `
    --build-targets=static --minimized-build `
    --enable-modules="$BOTAN_MODULES" --msvc-runtime=MT `
    --cc=msvc --os=windows
  if ($LASTEXITCODE -ne 0) { throw "botan configure failed" }
  &{
    $ErrorActionPreference = 'Continue'
    nmake install
  }
  if ($LASTEXITCODE -ne 0) { throw "botan nmake install failed" }
  Pop-Location

  # -------------------- 2. JSON-C (librnp hard dep) --------------------
  & git clone --depth 1 --branch json-c-0.17-20230812 https://github.com/json-c/json-c.git (Join-Path $WORKDIR "json-c-src")
  if ($LASTEXITCODE -ne 0) { throw "json-c clone failed" }
  New-Item -ItemType Directory -Force -Path (Join-Path $WORKDIR "json-c-src/build") | Out-Null
  Push-Location -LiteralPath (Join-Path $WORKDIR "json-c-src/build")
  & cmake .. `
      -DCMAKE_BUILD_TYPE=Release `
      -DBUILD_SHARED_LIBS=OFF `
      -DBUILD_TESTING=OFF `
      -DCMAKE_INSTALL_PREFIX="$Env:PREFIX" `
      -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded
  if ($LASTEXITCODE -ne 0) { throw "json-c cmake configure failed" }
  & cmake --build . --config Release --parallel $Env:NUMBER_OF_PROCESSORS
  if ($LASTEXITCODE -ne 0) { throw "json-c cmake build failed" }
  & cmake --install . --config Release
  if ($LASTEXITCODE -ne 0) { throw "json-c cmake install failed" }
  Pop-Location

  # -------------------- 3. librnp --------------------
  $RNP_VERSION = "0.19.0-rc.2"
  & git clone --branch "v$RNP_VERSION" --depth 1 https://github.com/rnpgp/rnp.git (Join-Path $WORKDIR "rnp-src")
  if ($LASTEXITCODE -ne 0) { throw "rnp clone failed" }
  Push-Location -LiteralPath (Join-Path $WORKDIR "rnp-src")
  & git submodule update --init --recursive
  if ($LASTEXITCODE -ne 0) { throw "rnp submodule update failed" }
  Pop-Location

  New-Item -ItemType Directory -Force -Path (Join-Path $WORKDIR "rnp-src/build") | Out-Null
  Push-Location -LiteralPath (Join-Path $WORKDIR "rnp-src/build")

  # Point librnp's CMake at the just-built botan + json-c. Disable the
  # features that need botan modules we don't ship (PQC needs DILITHIUM,
  # KYBER; crypto-refresh needs HKDF which is enabled but they also want
  # the broader refresh surface).
  # Provide stub dirent.h + getopt.h — rnp's CMake find_path() calls these
  # REQUIRED for the CLI tool (src/rnp/), but we only need the library
  # (librnp) for rnp-rs. The stubs satisfy find_path without adding
  # real POSIX compat code.
  # Stub POSIX headers — rnp's LIBRARY code (not just CLI) uses
  # opendir/readdir/S_ISDIR internally for key-store directory listing.
  # MSVC doesn't ship these. Use tronkko/dirent — a well-known Windows
  # port of POSIX dirent.h that provides the full API.
  & curl -fsSL "https://raw.githubusercontent.com/tronkko/dirent/1.24/include/dirent.h" -o "$Env:PREFIX/include/dirent.h"
  if ($LASTEXITCODE -ne 0) { throw "dirent download failed" }
  Set-Content -Path "$Env:PREFIX/include/getopt.h" -Value "/* stub — not used by librnp library */"
  # getopt stub lib — CMake find_library needs an actual .lib file.
  Set-Content -Path "$Env:PREFIX/include/getopt_stub.c" -Value "int __enprot_getopt_stub(void) { return 0; }"
  Push-Location "$Env:PREFIX/include"
  & cl /c /MT getopt_stub.c 2>&1 | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "getopt stub compile failed" }
  & lib /OUT:"$Env:PREFIX/lib/getopt.lib" getopt_stub.obj 2>&1 | Out-Null
  if ($LASTEXITCODE -ne 0) { throw "getopt stub archive failed" }
  Pop-Location

  & cmake .. `
      -DCMAKE_BUILD_TYPE=Release `
      -DBUILD_SHARED_LIBS=OFF `
      -DBUILD_TESTING=OFF `
      -DENABLE_DOC=OFF `
      -DCRYPTO_BACKEND=botan `
      -DENABLE_PQC=OFF `
      -DENABLE_CRYPTO_REFRESH=OFF `
      -DENABLE_COMPRESSION=OFF `
      -DENABLE_BZIP2=OFF `
      -DENABLE_ZLIB=OFF `
      -DCMAKE_INSTALL_PREFIX="$Env:PREFIX" `
      -DBOTAN_INCLUDE_DIR="$Env:PREFIX/include/botan-3" `
      -DBOTAN_LIBRARY="$Env:PREFIX/lib/botan-3.lib" `
      -DJSON-C_INCLUDE_DIR="$Env:PREFIX/include/json-c" `
      -DJSON-C_LIBRARY="$Env:PREFIX/lib/json-c.lib" `
      -DDIRENT_INCLUDE_DIR="$Env:PREFIX/include" `
      -DGETOPT_INCLUDE_DIR="$Env:PREFIX/include" `
      -DGETOPT_LIBRARY="$Env:PREFIX/lib/getopt.lib" `
      -DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded `
      -DCMAKE_C_FLAGS="/DBOTAN_DLL=" `
      -DCMAKE_CXX_FLAGS="/DBOTAN_DLL="
  if ($LASTEXITCODE -ne 0) { throw "librnp cmake configure failed" }

  # Build ONLY the librnp target, not the CLI tools (rnp/rnpkeys).
  # The CLI needs dirent.h/getopt.h (stubs above satisfy find_path
  # but not actual compilation of CLI source).
  & cmake --build . --config Release --target librnp --parallel $Env:NUMBER_OF_PROCESSORS
  if ($LASTEXITCODE -ne 0) { throw "librnp cmake build failed" }

  # cmake --install installs headers + library correctly, then FAILS
  # when trying to install the unbuilt rnp.exe CLI. That error is
  # expected — we only built the librnp target. Tolerate it: the
  # headers and .lib are already in place by the time the error fires.
  $ErrorActionPreference = 'SilentlyContinue'
  & cmake --install . --config Release 2>$null
  $ErrorActionPreference = 'Stop'
  $Error.Clear()
  $global:LASTEXITCODE = 0

  Pop-Location

  Set-Content -Path $STAMP -Value $EXPECTED_STAMP -NoNewline
}

# -------------------- 4. Tell rnp-rs where to find it --------------------
# rnp-rs's build.rs reads RNP_INCLUDE_DIR / RNP_LIB_DIR if set.
$Env:RNP_INCLUDE_DIR = "$Env:PREFIX/include"
$Env:RNP_LIB_DIR     = "$Env:PREFIX/lib"
Set-StackEnv "RNP_INCLUDE_DIR" "$Env:PREFIX/include"
Set-StackEnv "RNP_LIB_DIR" "$Env:PREFIX/lib"

# Make the just-built static libs findable globally. botan-sys's static
# feature independently emits `cargo:rustc-link-lib=static=botan-3` and
# needs the .lib on the link search path; RUSTFLAGS is the global mechanism
# that applies to every rustc invocation, including dependency compilation.
# Preserve any RUSTFLAGS the caller set (CI's -D warnings). Do not add a
# POSIX path remap here: cargo invoked from Git Bash (as the release action
# does) lets MSYS translate `/usr/local/cargo=/cargo` into a `C:\Program
# Files\...` path split at the space, which rustc rejects.
$rustflags = $Env:RUSTFLAGS
if (-not $rustflags) { $rustflags = "" }
if ($rustflags -notmatch '-L\s+native=') {
    $rustflags = ("$rustflags -L native=$Env:PREFIX/lib").Trim()
}
# The static MSVC stack's system libraries. rnp-sys's non-vendored link path
# emits only `dylib=rnp`; librnp's file-utils references SHGetFolderPathW
# (shell32.lib), and statically linked Botan/librnp need the Win32 system
# libraries rnp-sys's vendored path emits (crypt32, ws2_32, user32, bcrypt).
if ($rustflags -notmatch 'link-arg=shell32\.lib') {
    foreach ($lib in @('shell32.lib', 'crypt32.lib', 'ws2_32.lib', 'advapi32.lib', 'user32.lib', 'bcrypt.lib')) {
        $rustflags += " -C link-arg=$lib"
    }
}
$Env:RUSTFLAGS = $rustflags
Set-StackEnv "RUSTFLAGS" $rustflags

# PREFIX is available to cargo build (enprot's build.rs links the static
# json-c/sexpp/bzip2/zlib from $PREFIX/lib).
Set-StackEnv "PREFIX" "$Env:PREFIX"

# Sanity check: rnp.h must be present.
$Expected = Join-Path $Env:PREFIX "include/rnp/rnp.h"
if (-not (Test-Path $Expected)) {
    throw "librnp header missing at $Expected"
}
Write-Host "==> Botan + json-c + librnp built and installed to $Env:PREFIX"
