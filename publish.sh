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
        echo "publish.sh: unsupported OS: $OS" >&2
        exit 1
        ;;
esac

case "$ARCH" in
    x86_64|amd64)  ARCH="x86_64" ;;
    aarch64|arm64) ARCH="aarch64" ;;
    *)
        echo "publish.sh: unsupported architecture: $ARCH" >&2
        exit 1
        ;;
esac

ASSET="vmacs-${OS}-${ARCH}"

echo "==> Running tests & release build..."
cargo test
cargo build --release

echo "==> Installing locally to ${INSTALL_DIR}/vmacs..."
mkdir -p "$INSTALL_DIR"
TMP_BIN="${INSTALL_DIR}/.vmacs.install.$$"
cp target/release/vmacs "$TMP_BIN"
chmod +x "$TMP_BIN"
mv "$TMP_BIN" "${INSTALL_DIR}/vmacs"
"${INSTALL_DIR}/vmacs" --version

echo "==> Pushing master..."
git push origin master

if command -v gh >/dev/null 2>&1; then
    SHA="$(git rev-parse --short=7 HEAD)"
    TS="$(git log -1 --format=%ct)"
    TMP_DIR="$(mktemp -d)"
    trap 'rm -rf "$TMP_DIR"' EXIT
    cp target/release/vmacs "${TMP_DIR}/${ASSET}"
    printf '%s %s\n' "$SHA" "$TS" > "${TMP_DIR}/COMMIT"

    echo "==> Uploading ${ASSET} (${SHA}) to GitHub 'latest' release..."
    gh release upload latest "${TMP_DIR}/${ASSET}" "${TMP_DIR}/COMMIT" \
        --clobber -R "$REPO"
    echo "Done! Local binary updated and ${ASSET} (${SHA}) published to latest."
else
    echo "Note: 'gh' not found; pushed to master and CI will publish latest."
fi
