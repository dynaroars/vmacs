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

if [ "$(uname -s)" = "Linux" ]; then
    DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}"
    APP_DIR="${DATA_DIR}/applications"
    ICON_DIR="${DATA_DIR}/icons/hicolor/256x256/apps"
    if [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}${XDG_CURRENT_DESKTOP:-}" ] || [ -d "$APP_DIR" ]; then
        mkdir -p "$APP_DIR" "$ICON_DIR"
        if [ -n "$SCRIPT_DIR" ] && [ -f "${SCRIPT_DIR}/vmacs.png" ]; then
            cp "${SCRIPT_DIR}/vmacs.png" "${ICON_DIR}/vmacs.png"
            rm -f "${DATA_DIR}/icons/hicolor/scalable/apps/vmacs.svg"
            ICON_NAME="vmacs"
        else
            ICON_NAME="accessories-text-editor"
        fi
        VEX_BIN=""
        if [ -x "${INSTALL_DIR}/vex" ]; then
            VEX_BIN="${INSTALL_DIR}/vex"
        elif command -v vex >/dev/null 2>&1; then
            VEX_BIN="$(command -v vex)"
        fi
        if [ -n "$VEX_BIN" ]; then
            EXEC_LINE="\"${VEX_BIN}\" -i vmacs -- \"${INSTALL_DIR}/vmacs\" %f"
            TERM_LINE="false"
            WM_CLASS_LINE="StartupWMClass=vmacs"
        else
            EXEC_LINE="\"${INSTALL_DIR}/vmacs\" %f"
            TERM_LINE="true"
            WM_CLASS_LINE=""
        fi
        cat > "${APP_DIR}/vmacs.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=vmacs
GenericName=Text Editor
Comment=Minimalist terminal Emacs editor
Exec=${EXEC_LINE}
Icon=${ICON_NAME}
Terminal=${TERM_LINE}
${WM_CLASS_LINE:+${WM_CLASS_LINE}
}Categories=Utility;TextEditor;ConsoleOnly;
Keywords=editor;text;emacs;terminal;
MimeType=text/plain;text/markdown;text/x-tex;application/x-shellscript;
EOF
        if command -v gtk-update-icon-cache >/dev/null 2>&1; then
            gtk-update-icon-cache -f -t "${DATA_DIR}/icons/hicolor" 2>/dev/null || true
        fi
        if command -v update-desktop-database >/dev/null 2>&1; then
            update-desktop-database "$APP_DIR" 2>/dev/null || true
        fi
        if command -v kbuildsycoca6 >/dev/null 2>&1; then
            kbuildsycoca6 2>/dev/null || true
        fi
        echo "Installed desktop launcher to ${APP_DIR}/vmacs.desktop"
    fi
fi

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
