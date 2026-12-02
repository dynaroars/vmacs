#!/bin/sh
set -eu

REPO="dynaroars/vmacs"
INSTALL_DIR="${VMACS_INSTALL_DIR:-$HOME/.local/bin}"

SCRIPT_DIR=""
if [ -f "$0" ]; then
    SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
fi

mkdir -p "$INSTALL_DIR"
TMP="${INSTALL_DIR}/.vmacs.install.$$"
trap 'rm -f "$TMP"' EXIT

if [ "${1:-}" != "--remote" ] \
    && [ -n "$SCRIPT_DIR" ] \
    && [ -f "${SCRIPT_DIR}/Cargo.toml" ] \
    && grep -q '^name = "vmacs"' "${SCRIPT_DIR}/Cargo.toml" \
    && command -v cargo >/dev/null 2>&1; then
    echo "Building vmacs locally from ${SCRIPT_DIR}..."
    (cd "$SCRIPT_DIR" && cargo build --release)
    cp "${SCRIPT_DIR}/target/release/vmacs" "$TMP"
else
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

    echo "Downloading ${ASSET} from ${REPO}..."
    curl -fsSL "$URL" -o "$TMP"
fi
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
