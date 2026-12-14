#!/usr/bin/env bash
# Build the static frontend and a fully static (musl) release binary.
#   scripts/build.sh [x86_64|aarch64]
set -Eeuo pipefail
cd "$(dirname "$0")/.."
ARCH="${1:-x86_64}"
TARGET="$ARCH-unknown-linux-musl"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"

echo "==> Building frontend"
(cd web && pnpm install --frozen-lockfile --silent && rm -rf .next out && pnpm build >/dev/null)

echo "==> Building mdbpanel for $TARGET"
cargo zigbuild --release --target "$TARGET" -p mdbpanel

mkdir -p dist
cp "target/$TARGET/release/mdbpanel" "dist/mdbpanel-$ARCH-linux"
(cd dist && sha256sum "mdbpanel-$ARCH-linux" > "mdbpanel-$ARCH-linux.sha256")
cp installer/install.sh dist/install.sh
ls -lh dist
