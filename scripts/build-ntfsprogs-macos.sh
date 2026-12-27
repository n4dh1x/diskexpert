#!/usr/bin/env bash
set -euo pipefail

PREFIX="${DISKEXPERT_PREFIX:-$HOME/.diskexpert}"
BUILD_DIR="$(mktemp -d "${TMPDIR:-/tmp}/diskexpert-ntfsprogs.XXXXXX")"
TARBALL_URL="${NTFS3G_TARBALL_URL:-https://www.tuxera.com/opensource/ntfs-3g_ntfsprogs-2022.10.3.tgz}"

cleanup() {
  rm -rf "$BUILD_DIR"
}
trap cleanup EXIT

echo "Downloading official ntfs-3g_ntfsprogs release tarball..."
mkdir -p "$PREFIX/bin"
curl -fL "$TARBALL_URL" -o "$BUILD_DIR/ntfs-3g.tgz"
tar -xzf "$BUILD_DIR/ntfs-3g.tgz" -C "$BUILD_DIR"
SRC_DIR="$(find "$BUILD_DIR" -maxdepth 1 -type d -name 'ntfs-3g*' | head -n 1)"
cd "$SRC_DIR"

echo "Configuring standalone userspace ntfsprogs (no FUSE, static libntfs-3g)..."
./configure \
  --prefix="$PREFIX" \
  --disable-ntfs-3g \
  --enable-ntfsprogs \
  --disable-crypto \
  --disable-ldconfig \
  --disable-shared \
  --enable-static \
  CFLAGS="-O2 -Wno-error=implicit-function-declaration -Wno-incompatible-pointer-types"

JOBS="$(sysctl -n hw.ncpu 2>/dev/null || echo 4)"
make -j"$JOBS"

# Install compiled static binaries directly (avoids libntfs-3g's Linux-only .so move hook)
for tool in ntfsresize ntfsfix mkntfs ntfslabel ntfsinfo ntfsclone; do
  if [[ -x "ntfsprogs/$tool" ]]; then
    cp "ntfsprogs/$tool" "$PREFIX/bin/$tool"
    chmod +x "$PREFIX/bin/$tool"
  fi
done

echo "Installed standalone ntfsprogs binaries:"
for tool in ntfsresize ntfsfix mkntfs ntfslabel ntfsinfo ntfsclone; do
  if [[ -x "$PREFIX/bin/$tool" ]]; then
    echo "  $PREFIX/bin/$tool"
    otool -L "$PREFIX/bin/$tool" || true
  fi
done

"$PREFIX/bin/ntfsresize" --version || true
"$PREFIX/bin/mkntfs" --version || true
