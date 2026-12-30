#!/usr/bin/env bash
set -euo pipefail

# ErisScript installer for Linux, macOS, and Android (Termux).
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [ -n "${PREFIX:-}" ] && [ -d "$PREFIX" ]; then
  # Android / Termux
  INSTALL_DIR="${ERIS_HOME:-$PREFIX/opt/erisscript}"
  BIN_LINK_DIR="${ERIS_BIN_DIR:-$PREFIX/bin}"
else
  INSTALL_DIR="${ERIS_HOME:-$HOME/.local/share/erisscript}"
  BIN_LINK_DIR="${ERIS_BIN_DIR:-$HOME/.local/bin}"
fi

echo "Installing ErisScript to $INSTALL_DIR"
mkdir -p "$INSTALL_DIR" "$BIN_LINK_DIR"
rm -rf "$INSTALL_DIR/bin" "$INSTALL_DIR/lib" "$INSTALL_DIR/std" "$INSTALL_DIR/include" "$INSTALL_DIR/selfhost"
cp -r "$SCRIPT_DIR/bin" "$INSTALL_DIR/bin"
cp -r "$SCRIPT_DIR/lib" "$INSTALL_DIR/lib"
cp -r "$SCRIPT_DIR/std" "$INSTALL_DIR/std"
if [ -d "$SCRIPT_DIR/include" ]; then
  cp -r "$SCRIPT_DIR/include" "$INSTALL_DIR/include"
fi
if [ -d "$SCRIPT_DIR/selfhost" ]; then
  cp -r "$SCRIPT_DIR/selfhost" "$INSTALL_DIR/selfhost"
fi

if [ -f "$INSTALL_DIR/bin/eris" ]; then
  chmod +x "$INSTALL_DIR/bin/eris"
  ln -sf "$INSTALL_DIR/bin/eris" "$BIN_LINK_DIR/eris"
fi

echo "Installed!"
echo "  ERIS_RUNTIME=$INSTALL_DIR/lib/liberis_rt_self.a"
echo "  Ensure $BIN_LINK_DIR is on your PATH."
