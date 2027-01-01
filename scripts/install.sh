#!/bin/sh
set -eu

# ErisScript installer for Linux, macOS, and Android (Termux).
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/ErisScript/erisscript/main/scripts/install.sh | sh
# When shipped inside a release archive, this script can also install the
# neighboring bundle directly.

REPO="ErisScript/erisscript"
RELEASES_URL="https://github.com/$REPO/releases"

usage() {
  cat <<'EOF'
Usage: install.sh [--version <tag>]

Download and install ErisScript from GitHub Releases.

Options:
  --version <tag>   Release tag to install (e.g. v1.4.3). Defaults to latest.
  -h, --help        Show this help.

Environment:
  ERIS_VERSION      Same as --version
  ERIS_HOME         Installation directory (default: ~/.local/share/erisscript)
  ERIS_BIN_DIR      Directory for the eris symlink (default: ~/.local/bin)
EOF
}

VERSION="${ERIS_VERSION:-}"
while [ $# -gt 0 ]; do
  case "$1" in
    --version)
      if [ $# -lt 2 ]; then
        echo "error: --version requires a tag" >&2
        exit 1
      fi
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#--version=}"
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

detect_platform() {
  os="$(uname -s)"
  arch="$(uname -m)"

  case "$os" in
    Linux)
      is_android=0
      if [ -n "${TERMUX_VERSION:-}" ] || [ "$(uname -o 2>/dev/null || true)" = "Android" ]; then
        is_android=1
      fi
      if [ "$is_android" = "1" ]; then
        case "$arch" in
          aarch64|arm64) arch="arm64" ;;
          x86_64|amd64) arch="x64" ;;
          i386|i686) arch="x86" ;;
          *)
            echo "error: unsupported Android architecture: $arch" >&2
            exit 1
            ;;
        esac
        PLATFORM="android-$arch"
      else
        case "$arch" in
          x86_64|amd64) arch="x64" ;;
          i386|i686) arch="x86" ;;
          aarch64|arm64) arch="arm64" ;;
          *)
            echo "error: unsupported Linux architecture: $arch" >&2
            exit 1
            ;;
        esac
        PLATFORM="linux-$arch"
      fi
      ;;
    Darwin)
      case "$arch" in
        x86_64|amd64) arch="x64" ;;
        arm64|aarch64) arch="arm64" ;;
        *)
          echo "error: unsupported macOS architecture: $arch" >&2
          exit 1
          ;;
      esac
      PLATFORM="macos-$arch"
      ;;
    *)
      echo "error: unsupported operating system: $os" >&2
      echo "On Windows, use erisscript-windows-x64-setup.exe from GitHub Releases." >&2
      exit 1
      ;;
  esac
}

if [ -n "${PREFIX:-}" ] && [ -d "$PREFIX" ]; then
  # Android / Termux
  INSTALL_DIR="${ERIS_HOME:-$PREFIX/opt/erisscript}"
  BIN_LINK_DIR="${ERIS_BIN_DIR:-$PREFIX/bin}"
else
  INSTALL_DIR="${ERIS_HOME:-$HOME/.local/share/erisscript}"
  BIN_LINK_DIR="${ERIS_BIN_DIR:-$HOME/.local/bin}"
fi

validate_payload() {
  src="$1"
  if [ ! -d "$src/lib" ]; then
    echo "error: payload is missing lib/ (incomplete archive)" >&2
    exit 1
  fi
  case "$PLATFORM" in
    android-*)
      # Android bundles are runtime-only: no compiler binary is shipped.
      ;;
    *)
      if [ ! -f "$src/bin/eris" ]; then
        echo "error: payload is missing bin/eris (incomplete archive)" >&2
        exit 1
      fi
      ;;
  esac
}

install_payload() {
  src="$1"
  # Validate first: nothing under $INSTALL_DIR is touched until the payload
  # is known to be complete.
  validate_payload "$src"
  echo "Installing ErisScript into $INSTALL_DIR"
  mkdir -p "$INSTALL_DIR" "$BIN_LINK_DIR"
  # Stage the new payload next to the existing install, then swap it in.
  # A failed copy leaves the current installation untouched.
  stage="$INSTALL_DIR/.staging"
  rm -rf "$stage"
  mkdir -p "$stage"
  for sub in bin lib std include selfhost; do
    if [ -d "$src/$sub" ]; then
      cp -R "$src/$sub" "$stage/$sub"
    fi
  done
  for sub in bin lib std include selfhost; do
    rm -rf "$INSTALL_DIR/$sub"
    if [ -d "$stage/$sub" ]; then
      mv "$stage/$sub" "$INSTALL_DIR/$sub"
    fi
  done
  rm -rf "$stage"
  if [ -f "$INSTALL_DIR/bin/eris" ]; then
    chmod +x "$INSTALL_DIR/bin/eris"
    ln -sf "$INSTALL_DIR/bin/eris" "$BIN_LINK_DIR/eris"
  fi
}

print_result() {
  echo "Installed!"
  if [ -f "$INSTALL_DIR/bin/eris" ]; then
    echo "  eris -> $BIN_LINK_DIR/eris"
    case ":$PATH:" in
      *":$BIN_LINK_DIR:"*) ;;
      *) echo "  Add $BIN_LINK_DIR to your PATH." ;;
    esac
  else
    echo "  Runtime and standard library installed (no compiler binary for $PLATFORM)."
  fi
  echo "  ERIS_RUNTIME=$INSTALL_DIR/lib/liberis_rt_self.a"
}

# Local bundle mode (when run as ./install.sh inside a release archive).
SCRIPT_DIR=""
case "$0" in
  */*)
    if [ -f "$0" ]; then
      SCRIPT_DIR="$(CDPATH= cd -P -- "$(dirname -- "$0")" && pwd)"
    fi
    ;;
  install.sh)
    SCRIPT_DIR="$(CDPATH= cd -P -- "$(pwd)" && pwd)"
    ;;
esac

if [ -n "$SCRIPT_DIR" ] && [ -d "$SCRIPT_DIR/bin" ] && [ -d "$SCRIPT_DIR/lib" ]; then
  detect_platform
  install_payload "$SCRIPT_DIR"
  print_result
  exit 0
fi

command -v curl >/dev/null 2>&1 || {
  echo "error: curl is required" >&2
  exit 1
}
command -v tar >/dev/null 2>&1 || {
  echo "error: tar is required" >&2
  exit 1
}

detect_platform

# Only platforms with a published release asset can be installed remotely.
# Fail here, before any download, instead of requesting an asset that cannot
# exist (detect_platform maps Linux aarch64 to linux-arm64, for which no
# release asset is published).
case "$PLATFORM" in
  linux-x64|linux-x86|macos-x64|macos-arm64|android-arm64|android-x64|android-x86) ;;
  *)
    echo "error: no prebuilt release is published for $PLATFORM" >&2
    echo "Supported platforms: linux-x64, linux-x86, macos-x64, macos-arm64, android-arm64, android-x64, android-x86" >&2
    exit 1
    ;;
esac

case "$VERSION" in
  ""|latest)
    final_url="$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$RELEASES_URL/latest")" || {
      echo "error: failed to resolve the latest release" >&2
      exit 1
    }
    TAG="${final_url##*/}"
    case "$TAG" in
      v*) ;;
      *)
        echo "error: failed to determine the latest release tag" >&2
        exit 1
        ;;
    esac
    ;;
  v*|nightly)
    TAG="$VERSION"
    ;;
  *)
    TAG="v$VERSION"
    ;;
esac

ARCHIVE="erisscript-${PLATFORM}.tar.gz"
URL="$RELEASES_URL/download/$TAG/$ARCHIVE"

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/erisscript.XXXXXX")"
trap 'rm -rf "$TMP_DIR"' 0 1 2 15

echo "Downloading ErisScript $TAG for $PLATFORM..."
if ! curl -fsSL "$URL" -o "$TMP_DIR/$ARCHIVE"; then
  echo "error: failed to download $URL" >&2
  echo "A prebuilt binary for $PLATFORM may not be available for $TAG." >&2
  exit 1
fi

# Verify the archive against the release's SHA256SUMS when one is published.
# Releases cut before SHA256SUMS existed cannot be verified; warn in that
# case, but an archive that fails a published checksum is never installed.
SUMS_URL="$RELEASES_URL/download/$TAG/SHA256SUMS"
if curl -fsSL "$SUMS_URL" -o "$TMP_DIR/SHA256SUMS"; then
  expected="$(awk -v f="$ARCHIVE" '{ name = $2; sub(/^\*/, "", name); if (name == f) { print $1; exit } }' "$TMP_DIR/SHA256SUMS")"
  if [ -z "$expected" ]; then
    echo "error: SHA256SUMS for $TAG does not list $ARCHIVE" >&2
    exit 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    actual="$(sha256sum "$TMP_DIR/$ARCHIVE" | awk '{print $1}')"
  elif command -v shasum >/dev/null 2>&1; then
    actual="$(shasum -a 256 "$TMP_DIR/$ARCHIVE" | awk '{print $1}')"
  else
    echo "error: sha256sum or shasum is required to verify the download" >&2
    exit 1
  fi
  if [ "$actual" != "$expected" ]; then
    echo "error: checksum mismatch for $ARCHIVE" >&2
    echo "  expected: $expected" >&2
    echo "  actual:   $actual" >&2
    exit 1
  fi
  echo "Verified $ARCHIVE against SHA256SUMS."
else
  echo "warning: $TAG does not publish SHA256SUMS; the archive cannot be verified." >&2
fi

tar -xzf "$TMP_DIR/$ARCHIVE" -C "$TMP_DIR"
SRC="$TMP_DIR/erisscript-$PLATFORM"
if [ ! -d "$SRC" ]; then
  echo "error: archive does not contain erisscript-$PLATFORM" >&2
  exit 1
fi

install_payload "$SRC"
print_result
