#!/bin/sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
cd "$SCRIPT_DIR"

CURRENT="$(awk -F'"' '/^version[[:space:]]*=/ { print $2; exit }' Cargo.toml)"
if [ -z "$CURRENT" ]; then
    echo "publish.sh: could not read version from Cargo.toml" >&2
    exit 1
fi

IFS=. read -r MAJOR MINOR PATCH <<EOF
$CURRENT
EOF

BUMP="${1:-patch}"
case "$BUMP" in
    patch) VERSION="${MAJOR}.${MINOR}.$((PATCH + 1))" ;;
    minor) VERSION="${MAJOR}.$((MINOR + 1)).0" ;;
    major) VERSION="$((MAJOR + 1)).0.0" ;;
    -h|--help)
        echo "Usage: ./publish.sh [patch|minor|major|X.Y.Z|vX.Y.Z]"
        echo "Current version: ${CURRENT}"
        exit 0
        ;;
    *)
        VERSION="${BUMP#v}"
        case "$VERSION" in
            *[!0-9.]*|""|*..*|.*|*.)
                echo "publish.sh: invalid version '$BUMP' (expected patch, minor, major, or X.Y.Z)" >&2
                exit 1
                ;;
        esac
        ;;
esac

TAG="v${VERSION}"

if [ -n "$(git status --porcelain)" ]; then
    echo "publish.sh: working tree has uncommitted changes; commit or stash them first." >&2
    exit 1
fi

if git rev-parse "$TAG" >/dev/null 2>&1; then
    echo "publish.sh: tag ${TAG} already exists." >&2
    exit 1
fi

echo "==> Running tests..."
cargo test

echo "==> Bumping version: ${CURRENT} -> ${VERSION} (${TAG})..."
awk -v ver="$VERSION" '
    !done && /^version[[:space:]]*=/ {
        sub(/"[^"]*"/, "\"" ver "\"")
        done = 1
    }
    { print }
' Cargo.toml > Cargo.toml.tmp
mv Cargo.toml.tmp Cargo.toml

# Refresh Cargo.lock with the new version before committing
cargo metadata --format-version 1 >/dev/null

git add Cargo.toml Cargo.lock
git commit -m "Release ${TAG}"
git tag -a "$TAG" -m "Release ${TAG}"

echo "==> Building and installing locally..."
./install.sh

echo "==> Pushing master and ${TAG} (triggers CI release build for Linux & macOS)..."
git push origin master "$TAG"

echo "Done! Released ${TAG} locally and triggered CI to publish ${TAG} + latest."
