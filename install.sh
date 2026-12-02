#!/bin/sh
set -eu

REPO="dynaroars/vmacs"
INSTALL_DIR="${VMACS_INSTALL_DIR:-$HOME/.local/bin}"

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
    Linux)  OS="linux" ;;
    Darwin) OS="macos" ;;
    *)
        echo "vmacs: unsupported OS: $OS" >&2
        exit 1
        ;;
esac

case "$ARCH" in
    x86_64|amd64)  ARCH="x86_64" ;;
    aarch64|arm64) ARCH="aarch64" ;;
    *)
        echo "vmacs: unsupported architecture: $ARCH" >&2
        exit 1
        ;;
esac

ASSET="vmacs-${OS}-${ARCH}"
URL="https://github.com/${REPO}/releases/download/latest/${ASSET}"

mkdir -p "$INSTALL_DIR"
TMP="${INSTALL_DIR}/.vmacs.install.$$"
trap 'rm -f "$TMP"' EXIT

echo "Downloading ${ASSET} from ${REPO}..."
curl -fsSL "$URL" -o "$TMP"
chmod +x "$TMP"
mv "$TMP" "${INSTALL_DIR}/vmacs"

echo "Installed vmacs to ${INSTALL_DIR}/vmacs"
"${INSTALL_DIR}/vmacs" --version

case ":${PATH}:" in
    *":${INSTALL_DIR}:"*)
        echo "Ready! Run: vmacs [filename]"
        ;;
    *)
        echo ""
        echo "Add ${INSTALL_DIR} to your PATH to run 'vmacs' directly:"
        echo "  bash/zsh: export PATH=\"\$HOME/.local/bin:\$PATH\""
        echo "  fish:     fish_add_path \$HOME/.local/bin"
        ;;
esac
